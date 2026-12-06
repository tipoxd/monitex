//! Tests de integración de la API (router en memoria, SQLite in-memory).

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::response::Response;
use http_body_util::BodyExt;
use serde::de::DeserializeOwned;
use tower::ServiceExt;

use monitex_core::Store as _;
use monitex_core::api_types::{
    ApiErrorBody, ChannelDto, ForgotPasswordResponse, LoginResponse, MeResponse, MonitorDto,
    OkResponse, PlanInfoDto, ProjectDto, SecurityInfoResponse, SummaryDto, TwoFactorSetupResponse,
};
use monitex_core::ids::{AccountId, ChannelId, MonitorId};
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
