//! Pantallas de la app. Cada método se llama desde `MonitexApp::ui`.

use cpui::{IconName, Ui};
use monitex_core::BRANDING;
use monitex_core::api_types::PlanInfoDto;

use crate::format::{clock, latency};
use crate::widgets::{
    ChannelRowAction, channel_row, check_row, incident_row, monitor_card, sparkline,
};
use crate::{Action, MonitexApp};

impl MonitexApp {
    pub(crate) fn login_ui(&mut self, ui: &mut Ui<'_>) {
        let mut submit = false;
        let error = self.login.error.clone();
        let loading = self.login.loading;
        {
            let login = &mut self.login;
            ui.column()
                .w_fill()
                .h_fill()
                .p(32)
                .justify_center()
                .items_center()
                .children(|ui| {
                    ui.card().w(440).p(24).gap(12).children(|ui| {
                        ui.row().items_center().gap(8).children(|ui| {
                            ui.icon(IconName::Power);
                            ui.heading(BRANDING.product_name);
                        });
                        ui.text(BRANDING.tagline).muted();
                        ui.separator();
                        ui.text("Servidor").text_sm().muted();
                        ui.text_input(&mut login.server)
                            .placeholder("http://127.0.0.1:8787");
                        ui.text("Email").text_sm().muted();
                        ui.text_input(&mut login.email)
                            .placeholder("yo@ejemplo.com");
                        ui.text("Contraseña").text_sm().muted();
                        ui.text_input(&mut login.password).password();
                        if let Some(error) = &error {
                            ui.alert(error).danger();
                        }
                        if ui
                            .button("Entrar")
                            .primary()
                            .w_fill()
                            .icon(IconName::ArrowRight)
                            .loading(loading)
                            .disabled(loading)
                            .clicked()
                        {
                            submit = true;
                        }
                        ui.text("El token se guarda en ~/.config/monitex/session.json (0600).")
                            .text_sm()
                            .muted();
                    });
                });
        }
        if submit && !loading {
            self.handle_action(Action::SubmitLogin);
        }
    }

    pub(crate) fn dashboard_ui(&mut self, ui: &mut Ui<'_>) {
        let summary = self.dash.summary.clone();
        let loading = self.dash.loading;
        let banner = self.banner.clone();
        let has_projects = summary
            .as_ref()
            .map(|summary| !summary.projects.is_empty())
            .unwrap_or(false);
        let (email, server) = self
            .session
            .as_ref()
            .map(|session| (session.email.clone(), session.server.clone()))
            .unwrap_or_default();
        let mut action = None;

        ui.column().w_fill().h_fill().p(24).gap(14).children(|ui| {
            ui.row().w_fill().items_center().gap(10).children(|ui| {
                ui.icon(IconName::Home);
                ui.column().gap(2).children(|ui| {
                    ui.heading(BRANDING.product_name);
                    ui.text(format_args!("{email} · {server}"))
                        .text_sm()
                        .muted();
                });
                ui.spacer();
                if let Some(summary) = &summary {
                    plan_badges(ui, &summary.plan);
                }
                if ui
                    .button("Actualizar")
                    .small()
                    .icon(IconName::Refresh)
                    .clicked()
                {
                    action = Some(Action::Refresh);
                }
                if ui.button("Canales").small().icon(IconName::Bell).clicked() {
                    action = Some(Action::OpenChannels);
                }
                if ui
                    .button("Proyecto")
                    .small()
                    .ghost()
                    .icon(IconName::Plus)
                    .clicked()
                {
                    action = Some(Action::NewProject);
                }
                if ui
                    .button("Monitor")
                    .small()
                    .primary()
                    .icon(IconName::Plus)
                    .disabled(!has_projects)
                    .clicked()
                {
                    action = Some(Action::NewMonitor);
                }
                if ui
                    .button("Salir")
                    .small()
                    .ghost()
                    .icon(IconName::LogOut)
                    .clicked()
                {
                    action = Some(Action::Logout);
                }
            });

            show_banner(ui, &banner);
            if loading {
                ui.row().gap(8).items_center().children(|ui| {
                    ui.spinner();
                    ui.text("cargando…").text_sm().muted();
                });
            }

            match &summary {
                None => {
                    ui.empty("Sin datos")
                        .description("Pulsa Actualizar o espera a que cargue el panel.");
                }
                Some(summary) => {
                    ui.row().items_center().gap(6).children(|ui| {
                        ui.icon(IconName::List);
                        ui.text("Monitores por proyecto").text_sm().muted();
                    });
                    ui.scroll().w_fill().max_h(380).gap(8).children(|ui| {
                        if summary.monitors.is_empty() {
                            ui.empty("Aún no hay monitores")
                                .description("Usa «Monitor» para crear el primero.");
                        }
                        for project in &summary.projects {
                            let monitors: Vec<_> = summary
                                .monitors
                                .iter()
                                .filter(|monitor| monitor.project_id == project.id)
                                .collect();
                            let title = format!(
                                "{}   ·   {} monitor{}",
                                project.name,
                                monitors.len(),
                                if monitors.len() == 1 { "" } else { "es" }
                            );
                            ui.collapsible(title).default_open(true).children(|ui| {
                                ui.column().w_fill().pl(10).gap(8).children(|ui| {
                                    if monitors.is_empty() {
                                        ui.text("Sin monitores en este proyecto").text_sm().muted();
                                    }
                                    for monitor in &monitors {
                                        if monitor_card(ui, monitor, &project.name, false) {
                                            action = Some(Action::OpenMonitor(monitor.id));
                                        }
                                    }
                                });
                            });
                        }
                        let orphans: Vec<_> = summary
                            .monitors
                            .iter()
                            .filter(|monitor| {
                                !summary
                                    .projects
                                    .iter()
                                    .any(|project| project.id == monitor.project_id)
                            })
                            .collect();
                        if !orphans.is_empty() {
                            ui.collapsible(format!("Sin proyecto · {}", orphans.len()))
                                .default_open(true)
                                .children(|ui| {
                                    ui.column().w_fill().pl(10).gap(8).children(|ui| {
                                        for monitor in &orphans {
                                            if monitor_card(ui, monitor, "—", false) {
                                                action = Some(Action::OpenMonitor(monitor.id));
                                            }
                                        }
                                    });
                                });
                        }
                    });
                    if !summary.incidents.is_empty() {
                        ui.text("Incidentes recientes").text_sm().muted();
                        ui.scroll().w_fill().max_h(200).gap(6).children(|ui| {
                            for incident in &summary.incidents {
                                incident_row(ui, incident);
                            }
                        });
                    }
                }
            }
        });

        if let Some(action) = action {
            self.handle_action(action);
        }
    }

    pub(crate) fn detail_ui(&mut self, ui: &mut Ui<'_>) {
        let monitor = self.detail.monitor.clone();
        let checks = self.detail.checks.clone();
        let incidents = self.detail.incidents.clone();
        let loading = self.detail.loading;
        let banner = self.banner.clone();
        let mut action = None;

        ui.column().w_fill().h_fill().p(24).gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                if ui
                    .button("Monitores")
                    .small()
                    .ghost()
                    .icon(IconName::ArrowLeft)
                    .clicked()
                {
                    action = Some(Action::BackToDashboard);
                }
                ui.spacer();
                if ui
                    .button("Actualizar")
                    .small()
                    .icon(IconName::Refresh)
                    .clicked()
                {
                    action = Some(Action::RefreshDetail);
                }
                if ui.button("Editar").small().icon(IconName::Edit).clicked() {
                    action = Some(Action::EditMonitor);
                }
            });
            show_banner(ui, &banner);

            match &monitor {
                None => {
                    ui.empty("Monitor no encontrado");
                }
                Some(monitor) => {
                    ui.row().items_center().gap(10).children(|ui| {
                        ui.icon(IconName::Monitor);
                        ui.heading(&monitor.name);
                        match &monitor.last_check {
                            Some(check) if check.ok => {
                                ui.badge("OK").success();
                            }
                            Some(_) => {
                                ui.badge("CAÍDO").danger();
                            }
                            None => {
                                ui.badge("sin datos");
                            }
                        }
                        if !monitor.enabled {
                            ui.badge("pausado").warning();
                        }
                    });
                    ui.text(format_args!(
                        "{} · cada {}s · timeout {} ms · {} fallos / {} éxitos",
                        monitor.target,
                        monitor.interval_s,
                        monitor.timeout_ms,
                        monitor.retries_down,
                        monitor.retries_up
                    ))
                    .text_sm()
                    .muted();
                    if let Some(last) = &monitor.last_check {
                        ui.text(format_args!(
                            "último chequeo {} · {} · HTTP {}",
                            clock(last.checked_at),
                            latency(last.latency_ms),
                            last.status_code
                                .map(|code| code.to_string())
                                .unwrap_or_else(|| "—".into())
                        ))
                        .text_sm()
                        .muted();
                    }

                    let label = if monitor.enabled { "Pausar" } else { "Activar" };
                    let icon = if monitor.enabled {
                        IconName::Pause
                    } else {
                        IconName::Play
                    };
                    if ui.button(label).small().icon(icon).clicked() {
                        action = Some(Action::ToggleMonitor {
                            id: monitor.id,
                            enabled: !monitor.enabled,
                        });
                    }
                    ui.separator();
                    ui.text("Latencia · últimos chequeos").text_sm().muted();
                    sparkline(ui, &checks);
                    ui.text("Incidentes").text_sm().muted();
                    if incidents.is_empty() {
                        ui.text("Sin incidentes registrados").text_sm().muted();
                    } else {
                        ui.scroll().w_fill().max_h(170).gap(6).children(|ui| {
                            for incident in &incidents {
                                incident_row(ui, incident);
                            }
                        });
                    }
                    ui.text("Chequeos recientes").text_sm().muted();
                    if loading {
                        ui.row().gap(8).children(|ui| {
                            ui.spinner();
                            ui.text("cargando…").text_sm().muted();
                        });
                    }
                    ui.scroll().w_fill().h_fill().gap(2).children(|ui| {
                        if checks.is_empty() && !loading {
                            ui.text("Sin chequeos todavía").text_sm().muted();
                        }
                        for check in &checks {
                            check_row(ui, check);
                        }
                    });
                }
            }
        });

        if let Some(action) = action {
            self.handle_action(action);
        }
    }

    pub(crate) fn channels_ui(&mut self, ui: &mut Ui<'_>) {
        let channels = self.channels.channels.clone();
        let loading = self.channels.loading;
        let banner = self.banner.clone();
        let pending_delete = self.channels.pending_delete;
        let mut action = None;

        ui.column()
            .w_fill()
            .h_fill()
            .p(24)
            .gap(12)
            .children(|ui| {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    if ui
                        .button("Monitores")
                        .small()
                        .ghost()
                        .icon(IconName::ArrowLeft)
                        .clicked()
                    {
                        action = Some(Action::BackToDashboard);
                    }
                    ui.icon(IconName::Bell);
                    ui.heading("Canales");
                    ui.spacer();
                    if ui
                        .button("Actualizar")
                        .small()
                        .icon(IconName::Refresh)
                        .clicked()
                    {
                        action = Some(Action::RefreshChannels);
                    }
                    if ui
                        .button("Canal")
                        .small()
                        .primary()
                        .icon(IconName::Plus)
                        .clicked()
                    {
                        action = Some(Action::NewChannel);
                    }
                });
                show_banner(ui, &banner);
                if loading {
                    ui.row().gap(8).items_center().children(|ui| {
                        ui.spinner();
                        ui.text("cargando…").text_sm().muted();
                    });
                }
                ui.scroll().w_fill().h_fill().gap(8).children(|ui| {
                    if channels.is_empty() && !loading {
                        ui.empty("Sin canales").description(
                            "Crea un canal de Telegram o email con «+ Canal» y asígnalo a un monitor al crearlo.",
                        );
                    }
                    for channel in &channels {
                        match channel_row(ui, channel, pending_delete == Some(channel.id)) {
                            Some(ChannelRowAction::Test) => {
                                action = Some(Action::TestChannel(channel.id));
                            }
                            Some(ChannelRowAction::Toggle) => {
                                action = Some(Action::ToggleChannel {
                                    id: channel.id,
                                    enabled: !channel.enabled,
                                });
                            }
                            Some(ChannelRowAction::Delete) => {
                                action = Some(Action::RequestDeleteChannel(channel.id));
                            }
                            None => {}
                        }
                    }
                });
            });

        if let Some(action) = action {
            self.handle_action(action);
        }
    }

    pub(crate) fn project_form_ui(&mut self, ui: &mut Ui<'_>) {
        let error = self.project_form.error.clone();
        let loading = self.project_form.loading;
        let banner = self.banner.clone();
        let mut action = None;
        {
            let form = &mut self.project_form;
            ui.column().w_fill().h_fill().p(24).gap(12).children(|ui| {
                ui.row().items_center().gap(8).children(|ui| {
                    if ui
                        .button("Monitores")
                        .small()
                        .ghost()
                        .icon(IconName::ArrowLeft)
                        .clicked()
                    {
                        action = Some(Action::BackToDashboard);
                    }
                    ui.icon(IconName::Folder);
                    ui.heading("Nuevo proyecto");
                });
                show_banner(ui, &banner);
                ui.card().w(520).p(20).gap(10).children(|ui| {
                    ui.text("Nombre").text_sm().muted();
                    ui.text_input(&mut form.name).placeholder("APIs Laravel");
                    if let Some(error) = &error {
                        ui.alert(error).danger();
                    }
                    ui.row().gap(8).children(|ui| {
                        if ui
                            .button("Crear")
                            .primary()
                            .icon(IconName::Check)
                            .loading(loading)
                            .disabled(loading)
                            .clicked()
                        {
                            action = Some(Action::SaveProject);
                        }
                        if ui.button("Cancelar").ghost().clicked() {
                            action = Some(Action::BackToDashboard);
                        }
                    });
                });
            });
        }
        if let Some(action) = action {
            self.handle_action(action);
        }
    }

    pub(crate) fn monitor_form_ui(&mut self, ui: &mut Ui<'_>) {
        let projects = self
            .dash
            .summary
            .as_ref()
            .map(|summary| summary.projects.clone())
            .unwrap_or_default();
        let channels = self.channels_cache.clone();
        let error = self.monitor_form.error.clone();
        let banner = self.banner.clone();
        let mut action = None;
        {
            let form = &mut self.monitor_form;
            let editing = form.editing;
            let loading = form.loading;
            let pending_delete = form.pending_delete;
            let project_name = form
                .project_id
                .and_then(|id| projects.iter().find(|project| project.id == id))
                .map(|project| project.name.clone())
                .unwrap_or_else(|| "—".to_owned());

            ui.column().w_fill().h_fill().p(24).gap(12).children(|ui| {
                ui.row().items_center().gap(8).children(|ui| {
                    if ui
                        .button("Monitores")
                        .small()
                        .ghost()
                        .icon(IconName::ArrowLeft)
                        .clicked()
                    {
                        action = Some(Action::BackToDashboard);
                    }
                    ui.icon(if editing.is_some() {
                        IconName::Edit
                    } else {
                        IconName::Monitor
                    });
                    ui.heading(if editing.is_some() {
                        "Editar monitor"
                    } else {
                        "Nuevo monitor"
                    });
                    if editing.is_some() {
                        ui.badge(&project_name);
                    }
                });
                show_banner(ui, &banner);
                ui.scroll().w_fill().h_fill().children(|ui| {
                    ui.card().w(880).p(20).gap(10).children(|ui| {
                        if editing.is_none() {
                            ui.text("Proyecto").text_sm().muted();
                            let options: Vec<(Option<i64>, String)> = projects
                                .iter()
                                .map(|project| (Some(project.id), project.name.clone()))
                                .collect();
                            ui.select(&mut form.project_id, &options);
                            ui.text("Tipo").text_sm().muted();
                            ui.select(&mut form.kind, &[(0_usize, "HTTP"), (1_usize, "TCP")]);
                            ui.text("Target · URL http(s) o host:puerto")
                                .text_sm()
                                .muted();
                            ui.text_input(&mut form.target)
                                .placeholder("https://api.ejemplo.com/health");
                            if form.kind == 0 {
                                ui.text("Método HTTP").text_sm().muted();
                                ui.select(
                                    &mut form.method,
                                    &[(0_usize, "GET"), (1_usize, "HEAD"), (2_usize, "POST")],
                                );
                            }
                        } else {
                            ui.text(format_args!("Target actual: {}", form.target))
                                .text_sm()
                                .muted();
                            ui.text("Para cambiar target, tipo o método: borra y crea el monitor.")
                                .text_sm()
                                .muted();
                        }
                        ui.text("Nombre").text_sm().muted();
                        ui.text_input(&mut form.name).placeholder("api-pagos");
                        ui.row().gap(16).children(|ui| {
                            ui.column().gap(4).children(|ui| {
                                ui.text("Intervalo (s)").text_sm().muted();
                                ui.number_input(&mut form.interval_s, 30..=86_400).w(130);
                            });
                            ui.column().gap(4).children(|ui| {
                                ui.text("Timeout (ms)").text_sm().muted();
                                ui.number_input(&mut form.timeout_ms, 1_000..=60_000).w(140);
                            });
                            ui.column().gap(4).children(|ui| {
                                ui.text("Fallos para caída").text_sm().muted();
                                ui.number_input(&mut form.retries_down, 1..=10).w(110);
                            });
                            ui.column().gap(4).children(|ui| {
                                ui.text("Éxitos para recuperar").text_sm().muted();
                                ui.number_input(&mut form.retries_up, 1..=10).w(110);
                            });
                        });
                        ui.checkbox(&mut form.enabled, "Monitor activo");
                        if editing.is_none() && !channels.is_empty() {
                            ui.text("Canales de alerta").text_sm().muted();
                            for channel in &channels {
                                let mut checked = form.channel_ids.contains(&channel.id);
                                if ui
                                    .checkbox(
                                        &mut checked,
                                        format_args!("{} ({})", channel.name, channel.kind),
                                    )
                                    .changed()
                                {
                                    if checked {
                                        form.channel_ids.push(channel.id);
                                    } else {
                                        form.channel_ids.retain(|id| *id != channel.id);
                                    }
                                }
                            }
                        }
                        if let Some(error) = &error {
                            ui.alert(error).danger();
                        }
                        ui.row().gap(8).children(|ui| {
                            if ui
                                .button(if editing.is_some() {
                                    "Guardar"
                                } else {
                                    "Crear"
                                })
                                .primary()
                                .icon(IconName::Check)
                                .loading(loading)
                                .disabled(loading)
                                .clicked()
                            {
                                action = Some(Action::SaveMonitor);
                            }
                            if ui.button("Cancelar").ghost().clicked() {
                                action = Some(if editing.is_some() {
                                    Action::OpenMonitor(form.editing.unwrap_or_default())
                                } else {
                                    Action::BackToDashboard
                                });
                            }
                            if editing.is_some() {
                                ui.spacer();
                                if ui
                                    .button(if pending_delete {
                                        "¿Borrar?"
                                    } else {
                                        "Borrar"
                                    })
                                    .danger()
                                    .icon(IconName::Trash)
                                    .disabled(loading)
                                    .clicked()
                                {
                                    action = Some(Action::RequestDeleteMonitor);
                                }
                            }
                        });
                    });
                });
            });
        }
        if let Some(action) = action {
            self.handle_action(action);
        }
    }

    pub(crate) fn channel_form_ui(&mut self, ui: &mut Ui<'_>) {
        let error = self.channel_form.error.clone();
        let banner = self.banner.clone();
        let mut action = None;
        {
            let form = &mut self.channel_form;
            let loading = form.loading;
            ui.column().w_fill().h_fill().p(24).gap(12).children(|ui| {
                ui.row().items_center().gap(8).children(|ui| {
                    if ui
                        .button("Canales")
                        .small()
                        .ghost()
                        .icon(IconName::ArrowLeft)
                        .clicked()
                    {
                        action = Some(Action::OpenChannels);
                    }
                    ui.icon(IconName::Bell);
                    ui.heading("Nuevo canal");
                });
                show_banner(ui, &banner);
                ui.scroll().w_fill().h_fill().children(|ui| {
                    ui.card().w(660).p(20).gap(10).children(|ui| {
                        ui.text("Tipo").text_sm().muted();
                        ui.select(
                            &mut form.kind,
                            &[(0_usize, "Telegram"), (1_usize, "Email SMTP")],
                        );
                        ui.text("Nombre").text_sm().muted();
                        ui.text_input(&mut form.name)
                            .placeholder("Telegram alertas");
                        if form.kind == 0 {
                            ui.text("chat_id").text_sm().muted();
                            ui.text_input(&mut form.chat_id)
                                .placeholder("-1000000000000 o -1001234567890");
                            ui.text("Token del bot").text_sm().muted();
                            ui.text_input(&mut form.token)
                                .placeholder("123456:ABC-DEF...");
                        } else {
                            ui.row().gap(12).children(|ui| {
                                ui.column().w(cpui::Sizing::FILL).gap(4).children(|ui| {
                                    ui.text("Host SMTP").text_sm().muted();
                                    ui.text_input(&mut form.host)
                                        .placeholder("smtp.ejemplo.com");
                                });
                                ui.column().gap(4).children(|ui| {
                                    ui.text("Puerto").text_sm().muted();
                                    ui.number_input(&mut form.port, 1..=65_535).w(110);
                                });
                                ui.column().gap(4).children(|ui| {
                                    ui.text("TLS").text_sm().muted();
                                    ui.select(
                                        &mut form.tls,
                                        &[
                                            (0_usize, "STARTTLS (587)"),
                                            (1_usize, "TLS implícito (465)"),
                                            (2_usize, "Sin TLS (LAN)"),
                                        ],
                                    );
                                });
                            });
                            ui.text("Remitente").text_sm().muted();
                            ui.text_input(&mut form.from)
                                .placeholder("Monitex <alertas@ejemplo.com>");
                            ui.text("Destinatarios (separados por coma)")
                                .text_sm()
                                .muted();
                            ui.text_input(&mut form.to)
                                .placeholder("yo@ejemplo.com, otro@ejemplo.com");
                            ui.text("Usuario SMTP").text_sm().muted();
                            ui.text_input(&mut form.username)
                                .placeholder("alertas@ejemplo.com");
                            ui.text("Contraseña SMTP").text_sm().muted();
                            ui.text_input(&mut form.password).password();
                        }
                        if let Some(error) = &error {
                            ui.alert(error).danger();
                        }
                        ui.row().gap(8).children(|ui| {
                            if ui
                                .button("Crear canal")
                                .primary()
                                .icon(IconName::Check)
                                .loading(loading)
                                .disabled(loading)
                                .clicked()
                            {
                                action = Some(Action::SaveChannel);
                            }
                            if ui.button("Cancelar").ghost().clicked() {
                                action = Some(Action::OpenChannels);
                            }
                        });
                    });
                });
            });
        }
        if let Some(action) = action {
            self.handle_action(action);
        }
    }
}

fn show_banner(ui: &mut Ui<'_>, banner: &Option<(String, bool)>) {
    if let Some((message, ok)) = banner {
        if *ok {
            ui.alert(message).success();
        } else {
            ui.alert(message).danger();
        }
    }
}

fn plan_badges(ui: &mut Ui<'_>, plan: &PlanInfoDto) {
    ui.badge(format!("plan {}", plan.plan.code)).primary();
    ui.text(format_args!(
        "{}/{} monitores",
        plan.usage.monitors,
        limit_text(plan.plan.max_monitors)
    ))
    .text_sm()
    .muted();
}

fn limit_text(limit: i64) -> String {
    if limit < 0 {
        "∞".to_owned()
    } else {
        limit.to_string()
    }
}
