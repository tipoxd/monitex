//! Pantallas de la app. Cada método se llama desde `MonitexApp::ui`.

use cpui::Ui;
use monitex_core::BRANDING;
use monitex_core::api_types::PlanInfoDto;

use crate::format::{clock, latency};
use crate::widgets::{channel_row, check_row, incident_row, monitor_card, sparkline};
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
                        ui.heading(BRANDING.product_name);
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
        let (email, server) = self
            .session
            .as_ref()
            .map(|session| (session.email.clone(), session.server.clone()))
            .unwrap_or_default();
        let mut action = None;

        ui.column().w_fill().h_fill().p(24).gap(14).children(|ui| {
            ui.row().w_fill().items_center().gap(10).children(|ui| {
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
                if ui.button("Actualizar").small().clicked() {
                    action = Some(Action::Refresh);
                }
                if ui.button("Canales").small().clicked() {
                    action = Some(Action::OpenChannels);
                }
                if ui.button("Salir").small().ghost().clicked() {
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
                    ui.text("Monitores").text_sm().muted();
                    ui.scroll().w_fill().max_h(380).gap(8).children(|ui| {
                        if summary.monitors.is_empty() {
                            ui.empty("Aún no hay monitores").description(
                                "Crea monitores con la CLI o la API; el formulario llega en F4.1.",
                            );
                        }
                        for monitor in &summary.monitors {
                            let project = summary
                                .projects
                                .iter()
                                .find(|project| project.id == monitor.project_id)
                                .map(|project| project.name.as_str())
                                .unwrap_or("—");
                            if monitor_card(ui, monitor, project, false) {
                                action = Some(Action::OpenMonitor(monitor.id));
                            }
                        }
                    });
                    if !summary.incidents.is_empty() {
                        ui.text("Incidentes recientes").text_sm().muted();
                        ui.scroll().w_fill().max_h(150).gap(6).children(|ui| {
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
                if ui.button("← Monitores").small().ghost().clicked() {
                    action = Some(Action::BackToDashboard);
                }
                ui.spacer();
                if ui.button("Actualizar").small().clicked() {
                    action = Some(Action::RefreshDetail);
                }
            });
            show_banner(ui, &banner);

            match &monitor {
                None => {
                    ui.empty("Monitor no encontrado");
                }
                Some(monitor) => {
                    ui.row().items_center().gap(10).children(|ui| {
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
                    if ui.button(label).small().clicked() {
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
        let mut action = None;

        ui.column().w_fill().h_fill().p(24).gap(12).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                if ui.button("← Monitores").small().ghost().clicked() {
                    action = Some(Action::BackToDashboard);
                }
                ui.heading("Canales");
                ui.spacer();
                if ui.button("Actualizar").small().clicked() {
                    action = Some(Action::RefreshChannels);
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
                        "Crea canales de Telegram o email con la CLI; el formulario llega en F4.1.",
                    );
                }
                for channel in &channels {
                    if channel_row(ui, channel) {
                        action = Some(Action::TestChannel(channel.id));
                    }
                }
            });
        });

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
