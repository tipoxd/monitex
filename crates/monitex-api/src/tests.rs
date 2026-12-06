//! Tests de integración de la API (router en memoria, SQLite in-memory).

use std::collections::BTreeMap;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;
use serde::de::DeserializeOwned;
use tower::ServiceExt;

use monitex_core::Store as _;
use monitex_core::api_types::{
    ApiErrorBody, ChannelDto, DailyReportResponse, ForgotPasswordResponse, LoginResponse,
    MeResponse, MonitorDto, OkResponse, PlanInfoDto, ProjectDto, SecurityInfoResponse, SummaryDto,
    TwoFactorSetupResponse,
};
use monitex_core::check::{CheckResult, ErrorKind};
use monitex_core::ids::{AccountId, ChannelId, MonitorId};
use monitex_core::transfer::{ImportReport, MonitorExport, ProjectExport, ProjectsExport};
use monitex_notify::Cipher;
use monitex_store::SqliteStore;

use crate::auth::hash_password;
use crate::{AppState, router};

const EMAIL: &str = "yo@ejemplo.com";
const PASSWORD: &str = "secreto123";

async fn setup() -> (Router, SqliteStore, AccountId, String) {
    let store = SqliteStore::open_in_memory().await.expect("store");
    store.migrate().await.expect("migrate");
    let account = store.bootstrap().await.expect("account");
    let hash = hash_password(PASSWORD).expect("hash");
    store
        .create_user(account.id, EMAIL, &hash, "owner")
        .await
        .expect("user");
    let state = AppState::new(
        store.clone(),
        Cipher::from_key_bytes(&[7_u8; 32]).expect("cipher"),
    );
    let app = router(state);
    let token = login_ok(&app).await;
    (app, store, account.id, token)
}

fn login_request(email: &str, password: &str) -> Request<Body> {
    let body = serde_json::json!({ "email": email, "password": password }).to_string();
    Request::builder()
        .method("POST")
        .uri("/api/v1/auth/login")
        .header("content-type", "application/json")
        .body(Body::from(body))
        .expect("request")
}

async fn login_ok(app: &Router) -> String {
    let response = app
        .clone()
        .oneshot(login_request(EMAIL, PASSWORD))
        .await
        .expect("login");
    assert_eq!(response.status(), StatusCode::OK);
    let login: LoginResponse = json(response).await;
    login.token
}

fn authed(method: &str, uri: &str, token: &str, body: Option<String>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header("authorization", format!("Bearer {token}"));
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    builder
        .body(Body::from(body.unwrap_or_default()))
        .expect("request")
}

async fn json<T: DeserializeOwned>(response: Response) -> T {
    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("body")
        .to_bytes();
    serde_json::from_slice(&bytes).expect("json")
}

#[tokio::test]
async fn health_es_publico() {
    let (app, _store, _account, _token) = setup().await;
    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/health")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let json: serde_json::Value = json(response).await;
    assert_eq!(json["status"], "ok");
}

#[tokio::test]
async fn login_incorrecto_y_sin_token_dan_401() {
    let (app, _store, _account, _token) = setup().await;

    let response = app
        .clone()
        .oneshot(login_request(EMAIL, "mala"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = app
        .clone()
        .oneshot(login_request("no-existe@ejemplo.com", PASSWORD))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = app
        .oneshot(
            Request::builder()
                .uri("/api/v1/plan")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn me_y_plan() {
    let (app, _store, _account, token) = setup().await;

    let me: MeResponse = json(
        app.clone()
            .oneshot(authed("GET", "/api/v1/auth/me", &token, None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(me.user.email, EMAIL);
    assert_eq!(me.account.plan_code, "selfhosted");

    let plan: PlanInfoDto = json(
        app.oneshot(authed("GET", "/api/v1/plan", &token, None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(plan.plan.code, "selfhosted");
    assert_eq!(plan.usage.projects, 0);
}

#[tokio::test]
async fn crea_proyecto_monitor_y_summary() {
    let (app, _store, _account, token) = setup().await;

    let project: ProjectDto = json(
        app.clone()
            .oneshot(authed(
                "POST",
                "/api/v1/projects",
                &token,
                Some(r#"{"name":"APIs Laravel"}"#.to_owned()),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(project.slug, "apis-laravel");

    let monitor: MonitorDto = json(
        app.clone()
            .oneshot(authed(
                "POST",
                "/api/v1/monitors",
                &token,
                Some(
                    serde_json::json!({
                        "project_id": project.id,
                        "name": "api-pagos",
                        "kind": "http",
                        "target": "https://api.ejemplo.com/health",
                        "headers": [["Authorization", "Bearer super-secreto"]],
                        "interval_s": 60
                    })
                    .to_string(),
                ),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(monitor.name, "api-pagos");
    assert!(monitor.has_headers);
    assert_eq!(monitor.interval_s, 60);

    let monitors: Vec<MonitorDto> = json(
        app.clone()
            .oneshot(authed("GET", "/api/v1/monitors", &token, None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(monitors.len(), 1);

    let summary: SummaryDto = json(
        app.clone()
            .oneshot(authed("GET", "/api/v1/summary", &token, None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(summary.projects.len(), 1);
    assert_eq!(summary.monitors.len(), 1);
    assert_eq!(summary.plan.usage.monitors, 1);

    let checks: Vec<serde_json::Value> = json(
        app.oneshot(authed(
            "GET",
            &format!("/api/v1/monitors/{}/checks", monitor.id),
            &token,
            None,
        ))
        .await
        .unwrap(),
    )
    .await;
    assert!(checks.is_empty());
}

#[tokio::test]
async fn cuota_del_plan_se_respeta() {
    let (app, store, account, token) = setup().await;
    store
        .set_account_plan(account, "free")
        .await
        .expect("plan free");

    let first = app
        .clone()
        .oneshot(authed(
            "POST",
            "/api/v1/projects",
            &token,
            Some(r#"{"name":"Uno"}"#.to_owned()),
        ))
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::OK);

    let second = app
        .oneshot(authed(
            "POST",
            "/api/v1/projects",
            &token,
            Some(r#"{"name":"Dos"}"#.to_owned()),
        ))
        .await
        .unwrap();
    assert_eq!(second.status(), StatusCode::PAYMENT_REQUIRED);
    let error: ApiErrorBody = json(second).await;
    assert_eq!(error.error, "plan_limit");
    assert_eq!(error.limit.as_deref(), Some("projects"));
    assert_eq!(error.allowed, Some(1));
}

#[tokio::test]
async fn canal_no_expone_secreto() {
    let (app, _store, _account, token) = setup().await;
    let body = serde_json::json!({
        "name": "Telegram",
        "config": { "type": "telegram", "chat_id": "42", "silent": false },
        "secret": { "type": "telegram", "bot_token": "123456:SUPERSECRETO" }
    })
    .to_string();
    let response = app
        .oneshot(authed("POST", "/api/v1/channels", &token, Some(body)))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let (text, channel) = {
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let text = String::from_utf8_lossy(&bytes).to_string();
        let channel: ChannelDto = serde_json::from_slice(&bytes).expect("channel");
        (text, channel)
    };
    assert!(channel.has_secret);
    assert!(!text.contains("SUPERSECRETO"));
    assert!(!text.contains("bot_token"));
}

#[tokio::test]
async fn logout_revoca_token() {
    let (app, _store, _account, token) = setup().await;
    let response = app
        .clone()
        .oneshot(authed("POST", "/api/v1/auth/logout", &token, None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let response = app
        .oneshot(authed("GET", "/api/v1/plan", &token, None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn monitor_inexistente_es_404() {
    let (app, _store, _account, token) = setup().await;
    let response = app
        .oneshot(authed("GET", "/api/v1/monitors/999/checks", &token, None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn monitor_con_canales_y_gestion_de_canal() {
    let (app, store, _account, token) = setup().await;

    let project: ProjectDto = json(
        app.clone()
            .oneshot(authed(
                "POST",
                "/api/v1/projects",
                &token,
                Some(r#"{"name":"APIs"}"#.to_owned()),
            ))
            .await
            .unwrap(),
    )
    .await;

    let channel: ChannelDto = json(
        app.clone()
            .oneshot(authed(
                "POST",
                "/api/v1/channels",
                &token,
                Some(
                    serde_json::json!({
                        "name": "TG",
                        "config": { "type": "telegram", "chat_id": "42", "silent": false },
                        "secret": { "type": "telegram", "bot_token": "1:a" }
                    })
                    .to_string(),
                ),
            ))
            .await
            .unwrap(),
    )
    .await;

    let monitor: MonitorDto = json(
        app.clone()
            .oneshot(authed(
                "POST",
                "/api/v1/monitors",
                &token,
                Some(
                    serde_json::json!({
                        "project_id": project.id,
                        "name": "mon",
                        "kind": "http",
                        "target": "https://x.dev",
                        "channel_ids": [channel.id]
                    })
                    .to_string(),
                ),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(
        store
            .channels_for_monitor(MonitorId::new(monitor.id))
            .await
            .unwrap(),
        vec![ChannelId::new(channel.id)]
    );

    let paused: ChannelDto = json(
        app.clone()
            .oneshot(authed(
                "PATCH",
                &format!("/api/v1/channels/{}", channel.id),
                &token,
                Some(r#"{"enabled":false}"#.to_owned()),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert!(!paused.enabled);

    let response = app
        .oneshot(authed(
            "DELETE",
            &format!("/api/v1/channels/{}", channel.id),
            &token,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    assert!(
        store
            .channels_for_monitor(MonitorId::new(monitor.id))
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn login_tiene_rate_limit() {
    let (app, _store, _account, _token) = setup().await;
    for intento in 1..=5 {
        let response = app
            .clone()
            .oneshot(login_request(EMAIL, "mala"))
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::UNAUTHORIZED,
            "intento {intento}"
        );
    }
    let response = app.oneshot(login_request(EMAIL, "mala")).await.unwrap();
    assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(response.headers().get("retry-after").is_some());
}

#[tokio::test]
async fn mueve_monitor_y_borra_proyecto_vacio() {
    let (app, _store, _account, token) = setup().await;

    let mut projects = Vec::new();
    for name in ["Origen", "Destino"] {
        let project: ProjectDto = json(
            app.clone()
                .oneshot(authed(
                    "POST",
                    "/api/v1/projects",
                    &token,
                    Some(serde_json::json!({ "name": name }).to_string()),
                ))
                .await
                .unwrap(),
        )
        .await;
        projects.push(project);
    }

    let monitor: MonitorDto = json(
        app.clone()
            .oneshot(authed(
                "POST",
                "/api/v1/monitors",
                &token,
                Some(
                    serde_json::json!({
                        "project_id": projects[0].id,
                        "name": "movible",
                        "kind": "http",
                        "target": "https://ejemplo.com",
                        "interval_s": 60
                    })
                    .to_string(),
                ),
            ))
            .await
            .unwrap(),
    )
    .await;

    // Mover el monitor al proyecto destino.
    let moved: MonitorDto = json(
        app.clone()
            .oneshot(authed(
                "PATCH",
                &format!("/api/v1/monitors/{}", monitor.id),
                &token,
                Some(serde_json::json!({ "project_id": projects[1].id }).to_string()),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(moved.project_id, projects[1].id);

    // El origen queda vacío y se puede borrar.
    let response = app
        .clone()
        .oneshot(authed(
            "DELETE",
            &format!("/api/v1/projects/{}", projects[0].id),
            &token,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    // El destino no se puede borrar mientras tenga el monitor.
    let response = app
        .clone()
        .oneshot(authed(
            "DELETE",
            &format!("/api/v1/projects/{}", projects[1].id),
            &token,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);

    // Sin monitor, sí.
    let response = app
        .clone()
        .oneshot(authed(
            "DELETE",
            &format!("/api/v1/monitors/{}", monitor.id),
            &token,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
    let response = app
        .oneshot(authed(
            "DELETE",
            &format!("/api/v1/projects/{}", projects[1].id),
            &token,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn borra_proyecto_con_monitores_con_with_monitors() {
    let (app, _store, _account, token) = setup().await;
    let project: ProjectDto = json(
        app.clone()
            .oneshot(authed(
                "POST",
                "/api/v1/projects",
                &token,
                Some(serde_json::json!({ "name": "Con monitores" }).to_string()),
            ))
            .await
            .unwrap(),
    )
    .await;
    let _monitor: MonitorDto = json(
        app.clone()
            .oneshot(authed(
                "POST",
                "/api/v1/monitors",
                &token,
                Some(
                    serde_json::json!({
                        "project_id": project.id,
                        "name": "se-va",
                        "kind": "http",
                        "target": "https://ejemplo.com",
                        "interval_s": 60
                    })
                    .to_string(),
                ),
            ))
            .await
            .unwrap(),
    )
    .await;

    // Sin el parámetro, 409.
    let response = app
        .clone()
        .oneshot(authed(
            "DELETE",
            &format!("/api/v1/projects/{}", project.id),
            &token,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::CONFLICT);

    // Con with_monitors, borra proyecto y monitor en cascada.
    let response = app
        .clone()
        .oneshot(authed(
            "DELETE",
            &format!("/api/v1/projects/{}?with_monitors=true", project.id),
            &token,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NO_CONTENT);

    let monitors: Vec<MonitorDto> = json(
        app.clone()
            .oneshot(authed("GET", "/api/v1/monitors", &token, None))
            .await
            .unwrap(),
    )
    .await;
    assert!(monitors.is_empty());
}

#[tokio::test]
async fn sirve_icono_del_monitor() {
    let (app, store, _account, token) = setup().await;
    let project: ProjectDto = json(
        app.clone()
            .oneshot(authed(
                "POST",
                "/api/v1/projects",
                &token,
                Some(serde_json::json!({ "name": "Iconos" }).to_string()),
            ))
            .await
            .unwrap(),
    )
    .await;
    let monitor: MonitorDto = json(
        app.clone()
            .oneshot(authed(
                "POST",
                "/api/v1/monitors",
                &token,
                Some(
                    serde_json::json!({
                        "project_id": project.id,
                        "name": "con-icono",
                        "kind": "http",
                        "target": "https://ejemplo.com",
                        "interval_s": 60
                    })
                    .to_string(),
                ),
            ))
            .await
            .unwrap(),
    )
    .await;

    // Sin icono todavía → 404.
    let response = app
        .clone()
        .oneshot(authed(
            "GET",
            &format!("/api/v1/monitors/{}/icon", monitor.id),
            &token,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::NOT_FOUND);

    let png = [0x89_u8, 0x50, 0x4e, 0x47, 1, 2, 3];
    store
        .set_monitor_icon(monitex_core::ids::MonitorId::new(monitor.id), &png, 0)
        .await
        .unwrap();

    let response = app
        .oneshot(authed(
            "GET",
            &format!("/api/v1/monitors/{}/icon", monitor.id),
            &token,
            None,
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    use http_body_util::BodyExt as _;
    let body = response.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(body.as_ref(), png);
}

async fn activar_2fa(app: &Router, token: &str) -> String {
    let setup: TwoFactorSetupResponse = json(
        app.clone()
            .oneshot(authed(
                "POST",
                "/api/v1/auth/2fa/setup",
                token,
                Some("{}".to_owned()),
            ))
            .await
            .unwrap(),
    )
    .await;
    let code = crate::auth::totp_now(&setup.secret).expect("totp");
    let response = app
        .clone()
        .oneshot(authed(
            "POST",
            "/api/v1/auth/2fa/enable",
            token,
            Some(serde_json::json!({ "code": code }).to_string()),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    setup.secret
}

#[tokio::test]
async fn flujo_2fa_recuperacion_de_contrasena() {
    let (app, _store, _account, token) = setup().await;
    let _secret = activar_2fa(&app, &token).await;

    let info: SecurityInfoResponse = json(
        app.clone()
            .oneshot(authed("GET", "/api/v1/auth/security", &token, None))
            .await
            .unwrap(),
    )
    .await;
    assert!(info.two_factor_enabled);

    // Recuperación: con 2FA pide TOTP, no email.
    let forgot: ForgotPasswordResponse = json(
        app.clone()
            .oneshot(authed(
                "POST",
                "/api/v1/auth/forgot-password",
                &token,
                Some(serde_json::json!({ "email": EMAIL }).to_string()),
            ))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(forgot.method, "totp");

    let secret = _secret;
    let code = crate::auth::totp_now(&secret).expect("totp");
    let response = app
        .clone()
        .oneshot(authed(
            "POST",
            "/api/v1/auth/reset-password",
            &token,
            Some(
                serde_json::json!({
                    "email": EMAIL,
                    "code": code,
                    "new_password": "nueva-clave-123"
                })
                .to_string(),
            ),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let _: OkResponse = json(response).await;

    // La contraseña vieja ya no vale y la nueva sí.
    let response = app
        .clone()
        .oneshot(login_request(EMAIL, PASSWORD))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    let response = app
        .oneshot(login_request(EMAIL, "nueva-clave-123"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn flujo_2fa_cambio_de_contrasena_invalida_sesiones() {
    let (app, _store, _account, token) = setup().await;
    let secret = activar_2fa(&app, &token).await;

    let response = app
        .clone()
        .oneshot(authed(
            "POST",
            "/api/v1/auth/change-password/code",
            &token,
            Some(serde_json::json!({ "method": "totp" }).to_string()),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let code = crate::auth::totp_now(&secret).expect("totp");
    let response = app
        .clone()
        .oneshot(authed(
            "POST",
            "/api/v1/auth/change-password",
            &token,
            Some(
                serde_json::json!({
                    "current_password": PASSWORD,
                    "method": "totp",
                    "code": code,
                    "new_password": "otra-clave-456"
                })
                .to_string(),
            ),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    // La sesión anterior queda invalidada.
    let response = app
        .clone()
        .oneshot(authed("GET", "/api/v1/auth/me", &token, None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let response = app
        .oneshot(login_request(EMAIL, "otra-clave-456"))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn estadisticas_del_monitor() {
    let (app, _store, _account, token) = setup().await;
    let project: ProjectDto = json(
        app.clone()
            .oneshot(authed(
                "POST",
                "/api/v1/projects",
                &token,
                Some(serde_json::json!({ "name": "Stats" }).to_string()),
            ))
            .await
            .unwrap(),
    )
    .await;
    let monitor: MonitorDto = json(
        app.clone()
            .oneshot(authed(
                "POST",
                "/api/v1/monitors",
                &token,
                Some(
                    serde_json::json!({
                        "project_id": project.id,
                        "name": "stats",
                        "kind": "http",
                        "target": "https://ejemplo.com",
                        "interval_s": 60
                    })
                    .to_string(),
                ),
            ))
            .await
            .unwrap(),
    )
    .await;
    let stats: monitex_core::api_types::MonitorStatsDto = json(
        app.oneshot(authed(
            "GET",
            &format!("/api/v1/monitors/{}/stats", monitor.id),
            &token,
            None,
        ))
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(stats.checks_24h, 0);
    assert_eq!(stats.uptime_24h, None);
    assert_eq!(stats.p95_latency_ms, None);
    assert_eq!(stats.incidents_30d, 0);
}

#[tokio::test]
async fn reporte_diario_protegido_y_valores() {
    let (app, store, _account, token) = setup().await;

    // Sin token: 401.
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/reports/daily?days=30")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    // Proyecto y monitor creados por la API.
    let project: ProjectDto = json(
        app.clone()
            .oneshot(authed(
                "POST",
                "/api/v1/projects",
                &token,
                Some(serde_json::json!({ "name": "Reportes" }).to_string()),
            ))
            .await
            .unwrap(),
    )
    .await;
    let monitor: MonitorDto = json(
        app.clone()
            .oneshot(authed(
                "POST",
                "/api/v1/monitors",
                &token,
                Some(
                    serde_json::json!({
                        "project_id": project.id,
                        "name": "reporte",
                        "kind": "http",
                        "target": "https://ejemplo.com",
                        "interval_s": 60
                    })
                    .to_string(),
                ),
            ))
            .await
            .unwrap(),
    )
    .await;

    // Sin datos: 200, días por defecto 30 y lista vacía.
    let report: DailyReportResponse = json(
        app.clone()
            .oneshot(authed("GET", "/api/v1/reports/daily", &token, None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(report.days, 30);
    assert!(report.rows.is_empty());

    // Chequeos de hoy: 4 OK (p50=20, p95=40) y 1 fallo.
    let now = monitex_core::time::unix_ms();
    for latency in [10_u32, 20, 30, 40] {
        store
            .insert_check(&CheckResult {
                monitor_id: MonitorId::new(monitor.id),
                checked_at: now,
                ok: true,
                latency_ms: latency,
                status_code: Some(200),
                error_kind: None,
                tls_days: None,
            })
            .await
            .expect("check ok");
    }
    store
        .insert_check(&CheckResult {
            monitor_id: MonitorId::new(monitor.id),
            checked_at: now,
            ok: false,
            latency_ms: 99,
            status_code: None,
            error_kind: Some(ErrorKind::Timeout),
            tls_days: None,
        })
        .await
        .expect("check down");

    let response = app
        .clone()
        .oneshot(authed("GET", "/api/v1/reports/daily?days=7", &token, None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let report: DailyReportResponse = json(response).await;
    assert_eq!(report.days, 7);
    assert_eq!(report.rows.len(), 1);
    let row = &report.rows[0];
    assert_eq!(row.monitor_id, monitor.id);
    assert_eq!(row.monitor_name, "reporte");
    assert_eq!(row.project_name, "Reportes");
    assert_eq!(row.day_start % 86_400_000, 0);
    assert!(row.day_start <= now);
    assert_eq!(row.checks_up, 4);
    assert_eq!(row.checks_down, 1);
    let uptime = row.uptime_percent.expect("uptime");
    assert!((uptime - 80.0).abs() < 1e-9, "uptime = {uptime}");
    assert_eq!(row.latency_p50_ms, Some(20));
    assert_eq!(row.latency_p95_ms, Some(40));

    // days fuera de rango se recorta a 1..=365.
    let report: DailyReportResponse = json(
        app.clone()
            .oneshot(authed("GET", "/api/v1/reports/daily?days=0", &token, None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(report.days, 1);
    let report: DailyReportResponse = json(
        app.oneshot(authed(
            "GET",
            "/api/v1/reports/daily?days=9999",
            &token,
            None,
        ))
        .await
        .unwrap(),
    )
    .await;
    assert_eq!(report.days, 365);
    assert_eq!(report.rows.len(), 1);
}

// --------------------------------------------------------------------------
// Exportación/importación de proyectos (monitex.projects v1)
// --------------------------------------------------------------------------

fn export_de_ejemplo() -> ProjectsExport {
    ProjectsExport {
        format: "monitex.projects".to_owned(),
        version: 1,
        exported_at: 0,
        projects: vec![ProjectExport {
            name: "Importados".to_owned(),
            color: Some("#00ff00".to_owned()),
            monitors: vec![MonitorExport {
                name: "api-importada".to_owned(),
                kind: "http".to_owned(),
                target: "https://importada.ejemplo.com/health".to_owned(),
                method: Some("GET".to_owned()),
                headers: BTreeMap::from([(
                    "Authorization".to_owned(),
                    "Bearer super-secreto".to_owned(),
                )]),
                expected_status: Some(200),
                keyword: None,
                interval_s: 60,
                timeout_ms: 10_000,
                retries_down: 3,
                retries_up: 2,
                enabled: true,
            }],
        }],
    }
}

#[tokio::test]
async fn export_sin_token_da_401_y_con_token_200() {
    let (app, _store, _account, token) = setup().await;

    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/v1/projects/export")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    let project: ProjectDto = json(
        app.clone()
            .oneshot(authed(
                "POST",
                "/api/v1/projects",
                &token,
                Some(r#"{"name":"APIs Laravel"}"#.to_owned()),
            ))
            .await
            .unwrap(),
    )
    .await;
    let body = serde_json::json!({
        "project_id": project.id,
        "name": "api-pagos",
        "kind": "http",
        "target": "https://api.ejemplo.com/health",
        "headers": [["Authorization", "Bearer super-secreto"]],
        "interval_s": 60
    })
    .to_string();
    let response = app
        .clone()
        .oneshot(authed("POST", "/api/v1/monitors", &token, Some(body)))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    let response = app
        .oneshot(authed("GET", "/api/v1/projects/export", &token, None))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let export: ProjectsExport = json(response).await;
    assert_eq!(export.format, "monitex.projects");
    assert_eq!(export.version, 1);
    assert_eq!(export.projects.len(), 1);
    assert_eq!(export.projects[0].name, "APIs Laravel");
    assert_eq!(export.projects[0].monitors.len(), 1);
    assert_eq!(export.projects[0].monitors[0].name, "api-pagos");
    assert_eq!(
        export.projects[0].monitors[0]
            .headers
            .get("Authorization")
            .map(String::as_str),
        Some("Bearer super-secreto")
    );
}

#[tokio::test]
async fn import_redondo_por_api_y_export_incluye_lo_importado() {
    let (app, _store, _account, token) = setup().await;
    let body = serde_json::to_string(&export_de_ejemplo()).expect("json");

    // Sin token: 401.
    let response = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/projects/import")
                .header("content-type", "application/json")
                .body(Body::from(body.clone()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);

    // Con token: 200 y reporte.
    let response = app
        .clone()
        .oneshot(authed(
            "POST",
            "/api/v1/projects/import",
            &token,
            Some(body),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let report: ImportReport = json(response).await;
    assert_eq!(report.projects_created, 1);
    assert_eq!(report.projects_skipped, 0);
    assert_eq!(report.monitors_created, 1);
    assert_eq!(report.monitors_skipped, 0);
    assert!(report.warnings.is_empty());

    // El export posterior incluye el proyecto y el monitor importados.
    let export: ProjectsExport = json(
        app.clone()
            .oneshot(authed("GET", "/api/v1/projects/export", &token, None))
            .await
            .unwrap(),
    )
    .await;
    assert_eq!(export.projects.len(), 1);
    assert_eq!(export.projects[0].name, "Importados");
    assert_eq!(export.projects[0].color.as_deref(), Some("#00ff00"));
    assert_eq!(export.projects[0].monitors.len(), 1);
    assert_eq!(export.projects[0].monitors[0].name, "api-importada");
    assert_eq!(
        export.projects[0].monitors[0]
            .headers
            .get("Authorization")
            .map(String::as_str),
        Some("Bearer super-secreto")
    );

    // Repetir la importación salta el proyecto ya existente.
    let response = app
        .oneshot(authed(
            "POST",
            "/api/v1/projects/import",
            &token,
            Some(serde_json::to_string(&export_de_ejemplo()).expect("json")),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let report: ImportReport = json(response).await;
    assert_eq!(report.projects_created, 0);
    assert_eq!(report.projects_skipped, 1);
    assert_eq!(report.monitors_created, 0);
    assert!(
        report
            .warnings
            .iter()
            .any(|warning| warning.contains("Importados")),
        "{:?}",
        report.warnings
    );
}

#[tokio::test]
async fn import_con_formato_o_version_invalidos_da_400() {
    let (app, _store, _account, token) = setup().await;

    let mut export = export_de_ejemplo();
    export.format = "otra.herramienta".to_owned();
    let response = app
        .clone()
        .oneshot(authed(
            "POST",
            "/api/v1/projects/import",
            &token,
            Some(serde_json::to_string(&export).expect("json")),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let error: ApiErrorBody = json(response).await;
    assert_eq!(error.error, "validation");
    assert!(error.message.contains("formato"), "{}", error.message);

    let mut export = export_de_ejemplo();
    export.version = 99;
    let response = app
        .oneshot(authed(
            "POST",
            "/api/v1/projects/import",
            &token,
            Some(serde_json::to_string(&export).expect("json")),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let error: ApiErrorBody = json(response).await;
    assert!(error.message.contains("versión"), "{}", error.message);
}

#[tokio::test]
async fn import_que_excede_la_cuota_da_402() {
    let (app, store, account, token) = setup().await;
    store
        .set_account_plan(account, "free")
        .await
        .expect("plan free");

    let mut export = export_de_ejemplo();
    export.projects.push(ProjectExport {
        name: "Otro".to_owned(),
        color: None,
        monitors: vec![],
    });
    let response = app
        .oneshot(authed(
            "POST",
            "/api/v1/projects/import",
            &token,
            Some(serde_json::to_string(&export).expect("json")),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PAYMENT_REQUIRED);
    let error: ApiErrorBody = json(response).await;
    assert_eq!(error.error, "plan_limit");
    assert_eq!(error.limit.as_deref(), Some("projects"));
}
