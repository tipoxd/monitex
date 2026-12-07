//! Pantallas de la app. Cada método se llama desde `MonitexApp::ui`.

use std::collections::{BTreeMap, BTreeSet};

use cpui::{FileDialog, IconName, Ui};
use monitex_core::BRANDING;
use monitex_core::api_types::{DailyReportRowDto, MonitorDto, PlanInfoDto};

use crate::format::{clock, date, latency};
use crate::widgets::{
    ChannelRowAction, channel_row, check_row, incident_row, monitor_card, monitor_grid_card,
    qr_code, skeleton, skeleton_channels, skeleton_dashboard, skeleton_detail, sparkline,
};
use crate::{
    Action, DashboardView, DragState, MonitexApp, PendingMove, PendingProjectDelete, ServerMode,
};

impl MonitexApp {
    pub(crate) fn login_ui(&mut self, ui: &mut Ui<'_>) {
        let mut submit = false;
        let mut forgot_clicked = false;
        let error = self.login.error.clone();
        let loading = self.login.loading;
        let window = ui.available_width();
        let narrow = window < 620.0;
        let pad = if narrow { 14 } else { 32 };
        let card_width = (window - pad as f32 * 2.0).clamp(280.0, 440.0);
        {
            let login = &mut self.login;
            ui.column()
                .w_fill()
                .h_fill()
                .p(pad)
                .justify_center()
                .items_center()
                .children(|ui| {
                    ui.card()
                        .w(card_width)
                        .p(if narrow { 16 } else { 24 })
                        .gap(10)
                        .children(|ui| {
                            ui.row().items_center().gap(8).children(|ui| {
                                ui.icon(IconName::Power);
                                ui.heading(BRANDING.product_name);
                            });
                            ui.text(BRANDING.tagline).muted();
                            ui.separator();
                            ui.text("Modo").text_sm().muted();
                            ui.select(
                                &mut login.mode,
                                &[
                                    (ServerMode::SelfHosted, "Self-hosted"),
                                    (ServerMode::Cloud, "Monitex Cloud"),
                                ],
                            )
                            .w_fill();
                            match login.mode {
                                ServerMode::SelfHosted => {
                                    ui.text("Servidor").text_sm().muted();
                                    ui.text_input(&mut login.server)
                                        .placeholder("http://IP-DEL-SERVIDOR:8787");
                                    ui.text("Email").text_sm().muted();
                                    ui.text_input(&mut login.email).placeholder("yo@ejemplo.com");
                                    ui.text("Contraseña").text_sm().muted();
                                    ui.text_input(&mut login.password).password();
                                }
                                ServerMode::Cloud => {
                                    ui.alert(
                                        "Monitex Cloud estará disponible en F8. Por ahora elige self-hosted y escribe la URL de tu servidor.",
                                    )
                                    .warning();
                                }
                            }
                            if let Some(error) = &error {
                                ui.alert(error).danger();
                            }
                            if ui
                                .button("Entrar")
                                .primary()
                                .w_fill()
                                .icon(IconName::ArrowRight)
                                .loading(loading)
                                .disabled(loading || login.mode == ServerMode::Cloud)
                                .clicked()
                            {
                                submit = true;
                            }
                            if ui
                                .button("¿Olvidaste tu contraseña?")
                                .ghost()
                                .w_fill()
                                .clicked()
                            {
                                forgot_clicked = true;
                            }
                            ui.text(
                                "La sesión se guarda de forma local y segura en este dispositivo.",
                            )
                            .text_sm()
                            .muted();
                        });
                });
        }
        if submit && !loading {
            self.handle_action(Action::SubmitLogin);
        }
        if forgot_clicked {
            self.handle_action(Action::OpenForgot);
        }
    }

    pub(crate) fn dashboard_ui(&mut self, ui: &mut Ui<'_>) {
        let summary = self.dash.summary.clone();
        let loading = self.dash.loading;
        let banner = self.banner.clone();
        let collapsed = self.collapsed_projects.clone();
        let pending_move = self.pending_move.clone();
        let dragging = self.drag.as_ref().filter(|drag| drag.active).cloned();
        let previous_rects = self.project_rects.clone();
        let icons = self.icons.clone();
        let mut search = self.dash.search.clone();
        let mut project_filter = self.dash.project_filter;
        let mut only_failures = self.dash.only_failures;
        let mut view = self.dash.view;
        let project_options: Vec<(Option<i64>, String)> =
            std::iter::once((None, "Todos los proyectos".to_owned()))
                .chain(
                    summary
                        .as_ref()
                        .map(|summary| {
                            summary
                                .projects
                                .iter()
                                .map(|project| (Some(project.id), project.name.clone()))
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default(),
                )
                .collect();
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
        // El sistema responde a los diálogos de archivo en un frame posterior.
        if let Some([path]) = ui.file_dialog_result(EXPORT_DIALOG) {
            action = Some(Action::ExportProjects { path: path.clone() });
        }
        if let Some([path]) = ui.file_dialog_result(IMPORT_DIALOG) {
            action = Some(Action::ImportProjects { path: path.clone() });
        }
        let mut project_rects: Vec<(cpui::Rect, i64)> = Vec::new();
        let mut pressed_monitor: Option<(i64, i64)> = None;
        let mut toggle_project: Option<i64> = None;
        let mut delete_request: Option<(i64, String, Vec<String>)> = None;
        let narrow = ui.available_width() < 620.0;

        ui.column()
            .w_fill()
            .h_fill()
            .p(if narrow { 14 } else { 24 })
            .gap(if narrow { 10 } else { 14 })
            .children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.icon(IconName::Home);
                ui.column().gap(2).children(|ui| {
                    ui.heading(BRANDING.product_name);
                    if narrow {
                        ui.text(&email).text_sm().muted();
                        if let Some(summary) = &summary {
                            ui.row().items_center().gap(6).children(|ui| {
                                plan_badges(ui, &summary.plan);
                            });
                        }
                    } else {
                        ui.text(format_args!("{email} · {server}"))
                            .text_sm()
                            .muted();
                    }
                });
                ui.spacer();
                if narrow {
                    // Una acción primaria visible + menú de desbordamiento:
                    // menos ruido y objetivos táctiles claros.
                    if ui
                        .button("Monitor")
                        .primary()
                        .icon(IconName::Plus)
                        .disabled(!has_projects)
                        .clicked()
                    {
                        action = Some(Action::NewMonitor);
                    }
                    let more = ui
                        .button("Más")
                        .small()
                        .icon_only()
                        .tooltip("Más acciones")
                        .icon(IconName::More)
                        .response();
                    ui.dropdown_menu(&more).children(|ui| {
                        if ui.menu_item("Actualizar").clicked() {
                            action = Some(Action::Refresh);
                        }
                        if ui.menu_item("Canales").clicked() {
                            action = Some(Action::OpenChannels);
                        }
                        if ui.menu_item("Nuevo proyecto").clicked() {
                            action = Some(Action::NewProject);
                        }
                        if ui.menu_item("Reportes").clicked() {
                            action = Some(Action::OpenReports);
                        }
                        ui.menu_separator();
                        project_transfer_menu(ui);
                        if ui.menu_item("Cuenta").clicked() {
                            action = Some(Action::OpenAccount);
                        }
                        ui.menu_separator();
                        if ui.menu_item("Salir").danger().clicked() {
                            action = Some(Action::Logout);
                        }
                    });
                } else {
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
                        .button("Monitor")
                        .small()
                        .primary()
                        .icon(IconName::Plus)
                        .disabled(!has_projects)
                        .clicked()
                    {
                        action = Some(Action::NewMonitor);
                    }
                    let more = ui
                        .button("Más")
                        .small()
                        .icon_only()
                        .tooltip("Más acciones")
                        .icon(IconName::More)
                        .response();
                    ui.dropdown_menu(&more).children(|ui| {
                        if ui.menu_item("Nuevo proyecto").clicked() {
                            action = Some(Action::NewProject);
                        }
                        if ui.menu_item("Reportes").clicked() {
                            action = Some(Action::OpenReports);
                        }
                        ui.menu_separator();
                        project_transfer_menu(ui);
                        if ui.menu_item("Cuenta").clicked() {
                            action = Some(Action::OpenAccount);
                        }
                        ui.menu_separator();
                        if ui.menu_item("Salir").danger().clicked() {
                            action = Some(Action::Logout);
                        }
                    });
                }
            });

            show_banner(ui, &banner);

            match &summary {
                None if loading => skeleton_dashboard(ui),
                None => {
                    ui.empty("Sin datos")
                        .description("Pulsa Actualizar o espera a que cargue el panel.");
                }
                Some(summary) => {
                    if let Some(dragging) = &dragging {
                        let name = summary
                            .monitors
                            .iter()
                            .find(|monitor| monitor.id == dragging.monitor_id)
                            .map(|monitor| monitor.name.clone())
                            .unwrap_or_default();
                        ui.alert(format!(
                            "Arrastrando «{name}»: suelta sobre otro proyecto para moverlo"
                        ))
                        .warning();
                    }
                    if let Some(pending) = &pending_move {
                        ui.alert(format!(
                            "El proyecto «{}» quedará vacío y se eliminará al mover el monitor a «{}».",
                            pending.source_name, pending.target_name
                        ))
                        .warning();
                        ui.row().gap(8).children(|ui| {
                            if ui
                                .button("Mover y borrar proyecto")
                                .small()
                                .danger()
                                .clicked()
                            {
                                action = Some(Action::ConfirmPendingMove);
                            }
                            if ui.button("Cancelar").small().ghost().clicked() {
                                action = Some(Action::CancelPendingMove);
                            }
                        });
                    }
                    ui.row().w_fill().items_center().gap(8).children(|ui| {
                        ui.icon(IconName::Search);
                        ui.text_input(&mut search)
                            .placeholder("Buscar por nombre o URL…")
                            .w_fill();
                    });
                    ui.row().w_fill().items_center().gap(8).children(|ui| {
                        ui.select(&mut project_filter, &project_options).w_fill();
                        ui.checkbox(&mut only_failures, "Solo con fallos");
                    });
                    ui.row().w_fill().items_center().gap(6).children(|ui| {
                        ui.icon(IconName::List);
                        ui.text("Monitores por proyecto").text_sm().muted();
                        ui.spacer();
                        if ui
                            .button("Vista")
                            .small()
                            .ghost()
                            .icon_only()
                            .tooltip(view.toggle_tooltip())
                            .icon(view.toggle_icon())
                            .clicked()
                        {
                            view = view.toggle();
                        }
                    });
                    ui.scroll().w_fill().h_fill().gap(8).children(|ui| {
                        let query = search.trim().to_lowercase();
                        let matches = |monitor: &MonitorDto| {
                            let text_ok = query.is_empty()
                                || monitor.name.to_lowercase().contains(&query)
                                || monitor.target.to_lowercase().contains(&query);
                            let project_ok =
                                project_filter.is_none_or(|id| monitor.project_id == id);
                            let status_ok = !only_failures
                                || !monitor.enabled
                                || monitor
                                    .last_check
                                    .as_ref()
                                    .is_some_and(|check| !check.ok);
                            text_ok && project_ok && status_ok
                        };
                        let any_matches = summary.monitors.iter().any(matches);
                        if summary.monitors.is_empty() {
                            ui.empty("Aún no hay monitores")
                                .description("Usa «Monitor» para crear el primero.");
                        } else if !any_matches {
                            ui.empty("Sin resultados")
                                .description("Prueba con otro texto o cambia los filtros.");
                        }
                        let filtering = !query.is_empty() || only_failures;
                        for project in &summary.projects {
                            let monitors: Vec<_> = summary
                                .monitors
                                .iter()
                                .filter(|monitor| {
                                    monitor.project_id == project.id && matches(monitor)
                                })
                                .collect();
                            let selected = project_filter == Some(project.id);
                            if !selected && filtering && monitors.is_empty() {
                                continue;
                            }
                            if project_filter.is_some() && !selected {
                                continue;
                            }
                            let is_collapsed =
                                collapsed.contains(&project.id) && !filtering;
                            let drop_hover = dragging.as_ref().is_some_and(|drag| {
                                drag.source_project != project.id
                                    && ui.input().pointer.is_some_and(|point| {
                                        previous_rects.iter().any(|(rect, id)| {
                                            *id == project.id && rect_contains(*rect, point)
                                        })
                                    })
                            });
                            let theme = ui.theme();
                            let background = if drop_hover {
                                theme.muted
                            } else {
                                theme.surface
                            };
                            let project_monitors: Vec<_> = summary
                                .monitors
                                .iter()
                                .filter(|monitor| monitor.project_id == project.id)
                                .collect();
                            let (_, response) = ui
                                .row()
                                .w_fill()
                                .p(8)
                                .gap(8)
                                .rounded(8)
                                .bg(background)
                                .items_center()
                                .children_with_response(|ui| {
                                    ui.icon(if is_collapsed {
                                        IconName::ArrowRight
                                    } else {
                                        IconName::ArrowDown
                                    });
                                    ui.icon(IconName::Folder);
                                    ui.text(&project.name);
                                    ui.badge(format!("{}", monitors.len()));
                                    if drop_hover {
                                        ui.text("suelta aquí").text_sm().muted();
                                    }
                                    ui.spacer();
                                    if ui
                                        .button("Eliminar proyecto")
                                        .small()
                                        .ghost()
                                        .icon_only()
                                        .icon(IconName::Trash)
                                        .tooltip("Eliminar proyecto")
                                        .clicked()
                                    {
                                        delete_request = Some((
                                            project.id,
                                            project.name.clone(),
                                            project_monitors
                                                .iter()
                                                .map(|monitor| monitor.name.clone())
                                                .collect(),
                                        ));
                                    }
                                });
                            project_rects.push((response.rect(), project.id));
                            if response.clicked() && dragging.is_none() {
                                toggle_project = Some(project.id);
                            }
                            if !is_collapsed {
                                ui.column().w_fill().pl(16).gap(8).children(|ui| {
                                    if monitors.is_empty() {
                                        ui.text("Sin monitores en este proyecto")
                                            .text_sm()
                                            .muted();
                                    }
                                    if view == DashboardView::Grid {
                                        let columns = if narrow { 2 } else { 3 };
                                        let gap = 8.0;
                                        let width = ((ui.available_width()
                                            - gap * (columns as f32 - 1.0))
                                            / columns as f32)
                                            .max(140.0);
                                        for chunk in monitors.chunks(columns) {
                                            ui.row().w_fill().gap(gap).children(|ui| {
                                                for monitor in chunk {
                                                    let monitor = *monitor;
                                                    let card = monitor_grid_card(
                                                        ui,
                                                        monitor,
                                                        &project.name,
                                                        width,
                                                        icons
                                                            .get(&monitor.id)
                                                            .and_then(|icon| icon.as_ref()),
                                                    );
                                                    if card.open {
                                                        action = Some(Action::OpenMonitor(monitor.id));
                                                    }
                                                    if card.handle.pressed() {
                                                        pressed_monitor =
                                                            Some((monitor.id, project.id));
                                                    }
                                                }
                                            });
                                        }
                                    } else {
                                        for monitor in &monitors {
                                            let card = monitor_card(
                                                ui,
                                                monitor,
                                                &project.name,
                                                false,
                                                narrow,
                                                icons
                                                    .get(&monitor.id)
                                                    .and_then(|icon| icon.as_ref()),
                                            );
                                            if card.open {
                                                action = Some(Action::OpenMonitor(monitor.id));
                                            }
                                            if card.handle.pressed() {
                                                pressed_monitor = Some((monitor.id, project.id));
                                            }
                                        }
                                    }
                                });
                            }
                        }
                        let orphans: Vec<_> = summary
                            .monitors
                            .iter()
                            .filter(|monitor| {
                                !summary
                                    .projects
                                    .iter()
                                    .any(|project| project.id == monitor.project_id)
                                    && matches(monitor)
                            })
                            .collect();
                        if !orphans.is_empty() {
                            ui.row().items_center().gap(6).children(|ui| {
                                ui.icon(IconName::List);
                                ui.text("Sin proyecto").text_sm().muted();
                            });
                            ui.column().w_fill().pl(16).gap(8).children(|ui| {
                                if view == DashboardView::Grid {
                                    let columns = if narrow { 2 } else { 3 };
                                    let gap = 8.0;
                                    let width = ((ui.available_width()
                                        - gap * (columns as f32 - 1.0))
                                        / columns as f32)
                                        .max(140.0);
                                    for chunk in orphans.chunks(columns) {
                                        ui.row().w_fill().gap(gap).children(|ui| {
                                            for monitor in chunk {
                                                let monitor = *monitor;
                                                let card = monitor_grid_card(
                                                    ui,
                                                    monitor,
                                                    "—",
                                                    width,
                                                    icons
                                                        .get(&monitor.id)
                                                        .and_then(|icon| icon.as_ref()),
                                                );
                                                if card.open {
                                                    action = Some(Action::OpenMonitor(monitor.id));
                                                }
                                                if card.handle.pressed() {
                                                    pressed_monitor =
                                                        Some((monitor.id, monitor.project_id));
                                                }
                                            }
                                        });
                                    }
                                } else {
                                    for monitor in &orphans {
                                        let card = monitor_card(
                                            ui,
                                            monitor,
                                            "—",
                                            false,
                                            narrow,
                                            icons.get(&monitor.id).and_then(|icon| icon.as_ref()),
                                        );
                                        if card.open {
                                            action = Some(Action::OpenMonitor(monitor.id));
                                        }
                                    }
                                }
                            });
                        }
                        if !summary.incidents.is_empty() {
                            ui.separator();
                            ui.text("Incidentes recientes").text_sm().muted();
                            for incident in &summary.incidents {
                                incident_row(ui, incident);
                            }
                        }
                    });
                }
            }
        });

        self.dash.search = search;
        self.dash.project_filter = project_filter;
        self.dash.only_failures = only_failures;
        self.dash.view = view;
        if let Some((project_id, name, monitors)) = delete_request {
            self.pending_project_delete = Some(PendingProjectDelete {
                project_id,
                name,
                monitors,
            });
            ui.open_dialog("delete-project");
        }
        if self.dev_open_delete_dialog {
            ui.open_dialog("delete-project");
            self.dev_open_delete_dialog = false;
        }
        if let Some(pending) = self.pending_project_delete.clone() {
            let description = if pending.monitors.is_empty() {
                "El proyecto está vacío. Esta acción no se puede deshacer.".to_owned()
            } else {
                format!(
                    "Se eliminarán también {} monitor{}: {}. Esta acción no se puede deshacer.",
                    pending.monitors.len(),
                    if pending.monitors.len() == 1 {
                        ""
                    } else {
                        "es"
                    },
                    pending.monitors.join(", ")
                )
            };
            let confirmed = ui
                .alert_dialog(
                    "delete-project",
                    format_args!("¿Eliminar «{}»?", pending.name),
                )
                .description(description)
                .confirm("Eliminar")
                .danger()
                .confirmed();
            if confirmed {
                self.handle_action(Action::ConfirmDeleteProject);
            } else if !ui.is_dialog_open("delete-project") {
                self.pending_project_delete = None;
            }
        }

        if let Some(id) = toggle_project
            && !self.collapsed_projects.remove(&id)
        {
            self.collapsed_projects.insert(id);
        }
        self.project_rects = project_rects;

        // Arrastrar y soltar monitores entre proyectos.
        let pointer = ui.input().pointer;
        let (down, released) = (ui.input().down, ui.input().released);
        if let Some((monitor_id, source_project)) = pressed_monitor
            && self.drag.is_none()
        {
            self.drag = Some(DragState {
                monitor_id,
                source_project,
                start: pointer.unwrap_or((0.0, 0.0)),
                active: false,
            });
        }
        let mut pending_alert: Option<(String, bool)> = None;
        if let Some(mut drag) = self.drag.take() {
            if down {
                if let Some(point) = pointer
                    && !drag.active
                {
                    let dx = point.0 - drag.start.0;
                    let dy = point.1 - drag.start.1;
                    if dx * dx + dy * dy > 100.0 {
                        drag.active = true;
                    }
                }
                self.drag = Some(drag);
            } else if drag.active
                && released
                && let Some(point) = pointer
                && let Some((_, target)) = self
                    .project_rects
                    .iter()
                    .find(|(rect, _)| rect_contains(*rect, point))
                && *target != drag.source_project
            {
                let info = self.dash.summary.as_ref().map(|summary| {
                    let count = summary
                        .monitors
                        .iter()
                        .filter(|monitor| monitor.project_id == drag.source_project)
                        .count();
                    let name = |id: i64| {
                        summary
                            .projects
                            .iter()
                            .find(|project| project.id == id)
                            .map(|project| project.name.clone())
                            .unwrap_or_else(|| "—".to_owned())
                    };
                    (count, name(drag.source_project), name(*target))
                });
                if let Some((source_count, source_name, target_name)) = info {
                    if source_count <= 1 {
                        pending_alert = Some((
                            format!(
                                "El proyecto «{source_name}» quedará vacío y se eliminará al mover el monitor a «{target_name}»."
                            ),
                            false,
                        ));
                        self.pending_move = Some(PendingMove {
                            monitor_id: drag.monitor_id,
                            source_project: drag.source_project,
                            target_project: *target,
                            source_name,
                            target_name,
                        });
                    } else {
                        self.handle_action(Action::MoveMonitor {
                            monitor_id: drag.monitor_id,
                            project_id: *target,
                            delete_source: None,
                        });
                    }
                }
            }
        }
        if let Some((message, ok)) = pending_alert {
            self.banner = Some((message, ok));
        }
        if let Some(action) = action {
            self.handle_action(action);
        }
    }

    pub(crate) fn detail_ui(&mut self, ui: &mut Ui<'_>) {
        let monitor = self.detail.monitor.clone();
        let checks = self.detail.checks.clone();
        let incidents = self.detail.incidents.clone();
        let stats = self.detail.stats.clone();
        let loading = self.detail.loading;
        let banner = self.banner.clone();
        let mut action = None;
        let narrow = ui.available_width() < 620.0;
        let icons = self.icons.clone();

        ui.column()
            .w_fill()
            .h_fill()
            .p(if narrow { 14 } else { 24 })
            .gap(10)
            .children(|ui| {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    if narrow {
                        if ui
                            .button("Monitores")
                            .small()
                            .ghost()
                            .icon_only()
                            .tooltip("Volver a monitores")
                            .icon(IconName::ArrowLeft)
                            .clicked()
                        {
                            action = Some(Action::BackToDashboard);
                        }
                    } else if ui
                        .button("Monitores")
                        .small()
                        .ghost()
                        .icon(IconName::ArrowLeft)
                        .clicked()
                    {
                        action = Some(Action::BackToDashboard);
                    }
                    ui.spacer();
                    if narrow {
                        if ui
                            .button("Actualizar")
                            .small()
                            .icon_only()
                            .tooltip("Actualizar")
                            .icon(IconName::Refresh)
                            .clicked()
                        {
                            action = Some(Action::RefreshDetail);
                        }
                        if ui
                            .button("Editar")
                            .small()
                            .icon_only()
                            .tooltip("Editar")
                            .icon(IconName::Edit)
                            .clicked()
                        {
                            action = Some(Action::EditMonitor);
                        }
                    } else {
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
                    }
                });
                show_banner(ui, &banner);

                match &monitor {
                    None if loading => skeleton_detail(ui),
                    None => {
                        ui.empty("Monitor no encontrado");
                    }
                    Some(monitor) => {
                        ui.row().items_center().gap(10).children(|ui| {
                            if let Some(icon) =
                                icons.get(&monitor.id).and_then(|icon| icon.as_ref())
                            {
                                ui.image(icon).size(22, 22);
                            } else {
                                ui.icon(IconName::Monitor);
                            }
                            ui.heading(&monitor.name);
                            let failures = checks.iter().take_while(|check| !check.ok).count();
                            if !monitor.enabled {
                                ui.badge("pausado").warning();
                            } else if monitor.last_check.is_none() {
                                ui.badge("sin datos");
                            } else if failures == 0 {
                                ui.badge("OK").success();
                            } else if failures < usize::from(monitor.retries_down) {
                                ui.badge(format!("fallo {failures}/{}", monitor.retries_down))
                                    .warning();
                            } else {
                                ui.badge("CAÍDO").danger();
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

                        // Resumen de disponibilidad y latencia.
                        if let Some(stats) = &stats {
                            let uptime = |value: Option<f64>| {
                                value.map_or_else(|| "—".to_owned(), |p| format!("{p:.2} %"))
                            };
                            let ms = |value: Option<f64>| {
                                value.map_or_else(|| "—".to_owned(), |v| format!("{v:.0} ms"))
                            };
                            let cards = [
                                ("Uptime 24 h", uptime(stats.uptime_24h)),
                                ("Uptime 7 días", uptime(stats.uptime_7d)),
                                ("Uptime 30 días", uptime(stats.uptime_30d)),
                                ("Incidentes 30 d", stats.incidents_30d.to_string()),
                            ];
                            stat_cards(ui, &cards, narrow, 4);
                            let detail_cards = [
                                ("Latencia media", ms(stats.avg_latency_ms)),
                                (
                                    "p95",
                                    stats
                                        .p95_latency_ms
                                        .map_or_else(|| "—".to_owned(), |v| format!("{v} ms")),
                                ),
                                (
                                    "Mínima",
                                    stats
                                        .min_latency_ms
                                        .map_or_else(|| "—".to_owned(), |v| format!("{v} ms")),
                                ),
                                (
                                    "Máxima",
                                    stats
                                        .max_latency_ms
                                        .map_or_else(|| "—".to_owned(), |v| format!("{v} ms")),
                                ),
                                ("Chequeos 24 h", stats.checks_24h.to_string()),
                            ];
                            stat_cards(ui, &detail_cards, narrow, 5);
                        } else if loading {
                            ui.row().gap(8).items_center().children(|ui| {
                                ui.spinner();
                                ui.text("cargando estadísticas…").text_sm().muted();
                            });
                        }

                        ui.separator();
                        ui.text(format_args!(
                            "Latencia · {} chequeos recientes",
                            checks.len()
                        ))
                        .text_sm()
                        .muted();
                        let latency_summary = match &stats {
                            Some(stats) if stats.avg_latency_ms.is_some() => format!(
                                "media {:.0} ms · p95 {} ms · mín {} ms · máx {} ms",
                                stats.avg_latency_ms.unwrap_or_default(),
                                stats.p95_latency_ms.unwrap_or_default(),
                                stats.min_latency_ms.unwrap_or_default(),
                                stats.max_latency_ms.unwrap_or_default()
                            ),
                            _ => "sin datos de latencia en 24 h".to_owned(),
                        };
                        ui.text(latency_summary).text_sm().muted();
                        sparkline(ui, &checks);

                        ui.separator();
                        ui.row().w_fill().items_center().gap(6).children(|ui| {
                            ui.text("Incidentes").text_sm().muted();
                            if let Some(stats) = &stats {
                                ui.badge(format!("{} en 30 d", stats.incidents_30d));
                            }
                        });
                        if incidents.is_empty() {
                            ui.text("Sin incidentes registrados").text_sm().muted();
                        } else {
                            ui.scroll().w_fill().max_h(170).gap(6).children(|ui| {
                                for incident in &incidents {
                                    incident_row(ui, incident);
                                }
                            });
                        }

                        ui.separator();
                        ui.text("Chequeos recientes").text_sm().muted();
                        if loading {
                            ui.row().gap(8).children(|ui| {
                                ui.spinner();
                                ui.text("cargando…").text_sm().muted();
                            });
                        }
                        ui.row().w_fill().py(2).gap(8).children(|ui| {
                            ui.text("Estado").text_sm().muted();
                            ui.text("Hora").text_sm().muted();
                            ui.text("Latencia").text_sm().muted();
                            ui.text("Detalle").text_sm().muted();
                        });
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
        let narrow = ui.available_width() < 620.0;

        ui.column()
            .w_fill()
            .h_fill()
            .p(if narrow { 14 } else { 24 })
            .gap(12)
            .children(|ui| {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    if narrow {
                        if ui
                            .button("Monitores")
                            .small()
                            .ghost()
                            .icon_only()
                            .tooltip("Volver a monitores")
                            .icon(IconName::ArrowLeft)
                            .clicked()
                        {
                            action = Some(Action::BackToDashboard);
                        }
                    } else if ui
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
                    if narrow {
                        if ui
                            .button("Actualizar")
                            .small()
                            .icon_only()
                            .tooltip("Actualizar")
                            .icon(IconName::Refresh)
                            .clicked()
                        {
                            action = Some(Action::RefreshChannels);
                        }
                        if ui
                            .button("Canal")
                            .small()
                            .primary()
                            .icon_only()
                            .tooltip("Nuevo canal")
                            .icon(IconName::Plus)
                            .clicked()
                        {
                            action = Some(Action::NewChannel);
                        }
                    } else {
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
                    }
                });
                show_banner(ui, &banner);
                ui.scroll().w_fill().h_fill().gap(8).children(|ui| {
                    if loading && channels.is_empty() {
                        skeleton_channels(ui);
                    } else if channels.is_empty() {
                        ui.empty("Sin canales").description(
                            "Crea un canal de Telegram o email con «+ Canal» y asígnalo a un monitor al crearlo.",
                        );
                    }
                    for channel in &channels {
                        match channel_row(ui, channel, pending_delete == Some(channel.id), narrow) {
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

    /// Reportes diarios de uptime y latencia agrupados por día UTC.
    pub(crate) fn reports_ui(&mut self, ui: &mut Ui<'_>) {
        let rows = self.reports.rows.clone();
        let loading = self.reports.loading;
        let banner = self.banner.clone();
        let mut days = self.reports.days;
        let requested = days;
        let mut action = None;
        let narrow = ui.available_width() < 620.0;
        let totals = report_totals(&rows);

        ui.column()
            .w_fill()
            .h_fill()
            .p(if narrow { 14 } else { 24 })
            .gap(if narrow { 10 } else { 14 })
            .children(|ui| {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    if narrow {
                        if ui
                            .button("Panel")
                            .small()
                            .ghost()
                            .icon_only()
                            .tooltip("Volver al panel")
                            .icon(IconName::ArrowLeft)
                            .clicked()
                        {
                            action = Some(Action::BackToDashboard);
                        }
                    } else if ui
                        .button("Panel")
                        .small()
                        .ghost()
                        .icon(IconName::ArrowLeft)
                        .clicked()
                    {
                        action = Some(Action::BackToDashboard);
                    }
                    ui.icon(IconName::Table);
                    ui.heading("Reportes");
                    ui.spacer();
                    if !narrow {
                        reports_period_tabs(ui, &mut days);
                    }
                    let refresh = if narrow {
                        ui.button("Actualizar")
                            .small()
                            .icon_only()
                            .tooltip("Actualizar reporte")
                            .icon(IconName::Refresh)
                    } else {
                        ui.button("Actualizar").small().icon(IconName::Refresh)
                    };
                    if refresh.loading(loading).disabled(loading).clicked() {
                        action = Some(Action::LoadReports { days });
                    }
                });
                if narrow {
                    reports_period_tabs(ui, &mut days);
                }
                show_banner(ui, &banner);

                if loading && rows.is_empty() {
                    reports_skeleton(ui);
                } else if rows.is_empty() {
                    ui.empty("Sin datos para este periodo").description(
                        "Prueba con otro periodo o pulsa «Actualizar» cuando el servidor tenga datos.",
                    );
                } else {
                    if loading {
                        ui.row().items_center().gap(8).children(|ui| {
                            ui.spinner();
                            ui.text("actualizando reporte…").text_sm().muted();
                        });
                    }
                    let uptime = totals
                        .uptime
                        .map_or_else(|| "sin datos".to_owned(), |value| format!("{value:.2} %"));
                    let cards = [
                        ("Uptime del periodo", uptime),
                        ("Monitores", totals.monitors.to_string()),
                        ("Días con datos", totals.days.to_string()),
                        ("Chequeos", totals.checks.to_string()),
                    ];
                    stat_cards(ui, &cards, narrow, 4);
                    if !narrow {
                        reports_header_row(ui);
                    }
                    ui.scroll().w_fill().h_fill().gap(10).children(|ui| {
                        for (day_start, day_rows) in report_days(&rows) {
                            reports_day_header(ui, day_start, &day_rows);
                            if narrow {
                                ui.column().w_fill().gap(8).children(|ui| {
                                    for row in &day_rows {
                                        report_card(ui, row);
                                    }
                                });
                            } else {
                                for row in &day_rows {
                                    report_row(ui, row);
                                }
                            }
                        }
                    });
                }
            });

        // Cambiar de periodo recarga el reporte (el botón de volver manda).
        if days != requested && !matches!(action, Some(Action::BackToDashboard)) {
            action = Some(Action::LoadReports { days });
        }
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
            let narrow = ui.available_width() < 620.0;
            let width =
                (ui.available_width() - if narrow { 28.0 } else { 48.0 }).clamp(280.0, 520.0);
            ui.column()
                .w_fill()
                .h_fill()
                .p(if narrow { 14 } else { 24 })
                .gap(12)
                .children(|ui| {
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
                    ui.card().w(width).p(20).gap(10).children(|ui| {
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
            let narrow = ui.available_width() < 620.0;
            let width =
                (ui.available_width() - if narrow { 28.0 } else { 48.0 }).clamp(280.0, 880.0);

            ui.column()
                .w_fill()
                .h_fill()
                .p(if narrow { 14 } else { 24 })
                .gap(12)
                .children(|ui| {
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
                        ui.card().w(width).p(20).gap(10).children(|ui| {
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
                                ui.text(
                                    "Para cambiar target, tipo o método: borra y crea el monitor.",
                                )
                                .text_sm()
                                .muted();
                            }
                            ui.text("Nombre").text_sm().muted();
                            ui.text_input(&mut form.name).placeholder("api-pagos");
                            if narrow {
                                ui.column().gap(8).children(|ui| {
                                    ui.column().gap(4).children(|ui| {
                                        ui.text("Intervalo (s)").text_sm().muted();
                                        ui.number_input(&mut form.interval_s, 30..=86_400).w(180);
                                    });
                                    ui.column().gap(4).children(|ui| {
                                        ui.text("Timeout (ms)").text_sm().muted();
                                        ui.number_input(&mut form.timeout_ms, 1_000..=60_000)
                                            .w(180);
                                    });
                                    ui.column().gap(4).children(|ui| {
                                        ui.text("Fallos para caída").text_sm().muted();
                                        ui.number_input(&mut form.retries_down, 1..=10).w(180);
                                    });
                                    ui.column().gap(4).children(|ui| {
                                        ui.text("Éxitos para recuperar").text_sm().muted();
                                        ui.number_input(&mut form.retries_up, 1..=10).w(180);
                                    });
                                });
                            } else {
                                ui.row().gap(16).children(|ui| {
                                    ui.column().gap(4).children(|ui| {
                                        ui.text("Intervalo (s)").text_sm().muted();
                                        ui.number_input(&mut form.interval_s, 30..=86_400).w(130);
                                    });
                                    ui.column().gap(4).children(|ui| {
                                        ui.text("Timeout (ms)").text_sm().muted();
                                        ui.number_input(&mut form.timeout_ms, 1_000..=60_000)
                                            .w(140);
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
                            }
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
            let narrow = ui.available_width() < 620.0;
            let width =
                (ui.available_width() - if narrow { 28.0 } else { 48.0 }).clamp(280.0, 660.0);
            ui.column()
                .w_fill()
                .h_fill()
                .p(if narrow { 14 } else { 24 })
                .gap(12)
                .children(|ui| {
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
                        ui.card().w(width).p(20).gap(10).children(|ui| {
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
                                    .placeholder("-1001234567890 o 123456789");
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

/// Clave del diálogo de exportación (la misma que usa `file_dialog_result`).
const EXPORT_DIALOG: &str = "export-projects";
/// Clave del diálogo de importación.
const IMPORT_DIALOG: &str = "import-projects";

/// Ítems del menú «Más» para exportar e importar proyectos.
///
/// Abre el diálogo del sistema; el resultado se recoge en cada frame en
/// [`MonitexApp::dashboard_ui`]. El aviso de cabeceras se muestra como segunda
/// línea pequeña del ítem de exportación.
fn project_transfer_menu(ui: &mut Ui<'_>) {
    // CPUI no implementa FileDialog en Android/iOS: no mostramos acciones
    // que no pueden completarse ahí (la CLI/API siguen disponibles).
    if cfg!(any(target_os = "android", target_os = "ios")) {
        return;
    }
    if ui
        .menu_item("Exportar proyectos…")
        .description("El archivo puede incluir cabeceras con tokens")
        .clicked()
    {
        ui.show_file_dialog(
            EXPORT_DIALOG,
            FileDialog::save_file()
                .title("Exportar proyectos")
                .file_name("monitex-proyectos.json")
                .filter("JSON", &["json"]),
        );
    }
    if ui.menu_item("Importar proyectos…").clicked() {
        ui.show_file_dialog(
            IMPORT_DIALOG,
            FileDialog::open_file()
                .title("Importar proyectos")
                .filter("JSON", &["json"]),
        );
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

/// ¿El punto cae dentro del rectángulo?
fn rect_contains(rect: cpui::Rect, point: (f32, f32)) -> bool {
    point.0 >= rect.x
        && point.0 <= rect.x + rect.w
        && point.1 >= rect.y
        && point.1 <= rect.y + rect.h
}

impl MonitexApp {
    /// Pantalla de recuperación de contraseña (sin sesión).
    pub(crate) fn forgot_password_ui(&mut self, ui: &mut Ui<'_>) {
        let window = ui.available_width();
        let narrow = window < 620.0;
        let pad = if narrow { 14 } else { 32 };
        let width = (window - pad as f32 * 2.0).clamp(280.0, 440.0);
        let mut action = None;
        {
            let forgot = &mut self.forgot;
            ui.column()
                .w_fill()
                .h_fill()
                .p(pad)
                .justify_center()
                .items_center()
                .children(|ui| {
                    ui.card()
                        .w(width)
                        .p(if narrow { 16 } else { 24 })
                        .gap(10)
                        .children(|ui| {
                            ui.row().items_center().gap(8).children(|ui| {
                                ui.icon(IconName::Power);
                                ui.heading("Recuperar contraseña");
                            });
                            ui.text("Te enviamos un código por email o usamos tu 2FA.")
                                .text_sm()
                                .muted();
                            ui.text("Servidor").text_sm().muted();
                            ui.text_input(&mut forgot.server)
                                .placeholder("http://IP-DEL-SERVIDOR:8787");
                            ui.text("Email").text_sm().muted();
                            ui.text_input(&mut forgot.email)
                                .placeholder("yo@ejemplo.com");
                            if let Some(message) = &forgot.message {
                                ui.alert(message).primary();
                            }
                            if let Some(error) = &forgot.error {
                                ui.alert(error).danger();
                            }
                            if forgot.method.is_none() {
                                if ui
                                    .button("Enviar código")
                                    .primary()
                                    .w_fill()
                                    .icon(IconName::Send)
                                    .loading(forgot.loading)
                                    .disabled(forgot.loading)
                                    .clicked()
                                {
                                    action = Some(Action::SubmitForgot);
                                }
                            } else {
                                ui.text("Código (email o app 2FA)").text_sm().muted();
                                ui.text_input(&mut forgot.code).placeholder("123456");
                                ui.text("Contraseña nueva").text_sm().muted();
                                ui.text_input(&mut forgot.new_password).password();
                                if ui
                                    .button("Cambiar contraseña")
                                    .primary()
                                    .w_fill()
                                    .icon(IconName::Check)
                                    .loading(forgot.loading)
                                    .disabled(forgot.loading)
                                    .clicked()
                                {
                                    action = Some(Action::SubmitForgotReset);
                                }
                            }
                            if ui
                                .button("Volver al login")
                                .ghost()
                                .w_fill()
                                .icon(IconName::ArrowLeft)
                                .clicked()
                            {
                                action = Some(Action::BackToLogin);
                            }
                        });
                });
        }
        if let Some(action) = action {
            self.handle_action(action);
        }
    }

    /// Panel de cuenta: cambiar contraseña y 2FA.
    pub(crate) fn account_ui(&mut self, ui: &mut Ui<'_>) {
        let window = ui.available_width();
        let narrow = window < 620.0;
        let pad = if narrow { 14 } else { 24 };
        let width = (window - pad as f32 * 2.0).clamp(280.0, 560.0);
        let banner = self.banner.clone();
        let info = self.account.info.clone();
        let loading = self.account.loading;
        let mut action = None;
        {
            let account = &mut self.account;
            ui.column().w_fill().h_fill().p(pad).gap(10).children(|ui| {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    if ui
                        .button("Panel")
                        .small()
                        .ghost()
                        .icon_only()
                        .icon(IconName::ArrowLeft)
                        .tooltip("Volver al panel")
                        .clicked()
                    {
                        action = Some(Action::BackToDashboard);
                    }
                    ui.icon(IconName::Settings);
                    ui.heading("Cuenta");
                    ui.spacer();
                    if ui
                        .button("Actualizar")
                        .small()
                        .icon_only()
                        .icon(IconName::Refresh)
                        .tooltip("Recargar seguridad")
                        .clicked()
                    {
                        action = Some(Action::RefreshSecurity);
                    }
                });
                show_banner(ui, &banner);
                ui.scroll().w_fill().h_fill().children(|ui| {
                    ui.card().w(width).p(16).gap(6).children(|ui| {
                        ui.text("Cuenta").text_sm().muted();
                        if let Some(info) = &info {
                            ui.text(&info.email);
                            if info.two_factor_enabled {
                                ui.badge("2FA activo").success();
                            } else {
                                ui.badge("sin 2FA").warning();
                            }
                        } else {
                            ui.row().gap(8).items_center().children(|ui| {
                                ui.spinner();
                                ui.text("cargando…").text_sm().muted();
                            });
                        }
                    });

                    ui.card().w(width).p(16).gap(8).children(|ui| {
                        ui.text("Cambiar contraseña").text_sm().muted();
                        ui.text("Contraseña actual").text_sm().muted();
                        ui.text_input(&mut account.current_password).password();
                        ui.text("Verificación").text_sm().muted();
                        let by_email = account.method == "email";
                        ui.row().gap(6).children(|ui| {
                            if by_email {
                                if ui.button("Código por email").small().primary().clicked() {
                                    action = Some(Action::RequestChangeCode);
                                }
                            } else if ui.button("Código por email").small().ghost().clicked() {
                                account.method = "email".to_owned();
                            }
                            if by_email {
                                if ui.button("App 2FA").small().ghost().clicked() {
                                    account.method = "totp".to_owned();
                                }
                            } else if ui.button("App 2FA").small().primary().clicked() {
                                action = Some(Action::RequestChangeCode);
                            }
                        });
                        if by_email {
                            if ui
                                .button("Enviar código al correo")
                                .small()
                                .icon(IconName::Send)
                                .disabled(loading)
                                .clicked()
                            {
                                action = Some(Action::RequestChangeCode);
                            }
                        } else {
                            ui.text("Usa el código de 6 dígitos de tu app de autenticación.")
                                .text_sm()
                                .muted();
                        }
                        ui.text("Código").text_sm().muted();
                        ui.text_input(&mut account.code).placeholder("123456");
                        ui.text("Contraseña nueva").text_sm().muted();
                        ui.text_input(&mut account.new_password).password();
                        if ui
                            .button("Cambiar contraseña")
                            .primary()
                            .w_fill()
                            .icon(IconName::Check)
                            .loading(loading)
                            .disabled(loading)
                            .clicked()
                        {
                            action = Some(Action::SubmitChangePassword);
                        }
                        ui.text("Al cambiarla se cierran todas tus sesiones.")
                            .text_sm()
                            .muted();
                    });

                    ui.card().w(width).p(16).gap(8).children(|ui| {
                        ui.text("Doble factor (TOTP)").text_sm().muted();
                        let enabled = info.as_ref().is_some_and(|info| info.two_factor_enabled);
                        if enabled {
                            ui.text(
                                "Introduce tu contraseña y el código actual para desactivarlo.",
                            )
                            .text_sm()
                            .muted();
                            ui.text("Contraseña").text_sm().muted();
                            ui.text_input(&mut account.disable_password).password();
                            ui.text("Código TOTP").text_sm().muted();
                            ui.text_input(&mut account.disable_code)
                                .placeholder("123456");
                            if ui
                                .button("Desactivar 2FA")
                                .danger()
                                .w_fill()
                                .disabled(loading)
                                .clicked()
                            {
                                action = Some(Action::DisableTwoFactor);
                            }
                        } else if let Some(setup) = &account.setup {
                            ui.text("Escanea este QR con tu app de autenticación:")
                                .text_sm()
                                .muted();
                            if let Some(qr) = &account.setup_qr {
                                ui.row().w_fill().justify_center().children(|ui| {
                                    qr_code(ui, qr, if narrow { 190.0 } else { 220.0 });
                                });
                            }
                            ui.text("Si no puedes escanearlo, añade el secreto a mano:")
                                .text_sm()
                                .muted();
                            ui.text(&setup.secret).text_sm();
                            ui.text(&setup.otpauth_uri).text_sm().muted().truncate();
                            ui.text("Código de la app").text_sm().muted();
                            ui.text_input(&mut account.setup_code).placeholder("123456");
                            if ui
                                .button("Activar 2FA")
                                .primary()
                                .w_fill()
                                .disabled(loading)
                                .clicked()
                            {
                                action = Some(Action::EnableTwoFactor);
                            }
                        } else if ui
                            .button("Configurar 2FA")
                            .w_fill()
                            .ghost()
                            .disabled(loading)
                            .clicked()
                        {
                            action = Some(Action::StartTwoFactorSetup);
                        }
                    });

                    if ui
                        .button("Cerrar sesión")
                        .ghost()
                        .w_fill()
                        .icon(IconName::LogOut)
                        .clicked()
                    {
                        action = Some(Action::Logout);
                    }
                    ui.text(format_args!(
                        "Monitex v{} · actualizaciones automáticas activas",
                        monitex_core::VERSION
                    ))
                    .text_sm()
                    .muted();
                });
            });
        }
        if let Some(action) = action {
            self.handle_action(action);
        }
    }
}

/// Tarjetas de estadísticas: en fila si hay ancho, apiladas en móvil.
fn stat_cards(ui: &mut Ui<'_>, cards: &[(&str, String)], narrow: bool, per_row: usize) {
    if narrow {
        let gap = 8.0;
        let width = ((ui.available_width() - gap) / 2.0).max(130.0);
        for chunk in cards.chunks(2) {
            ui.row().w_fill().gap(gap).children(|ui| {
                for (label, value) in chunk {
                    ui.card().w(width).p(10).gap(2).children(|ui| {
                        ui.text(*label).text_sm().muted();
                        ui.text(value);
                    });
                }
            });
        }
    } else {
        let gap = 8.0;
        let width =
            ((ui.available_width() - gap * (per_row as f32 - 1.0)) / per_row as f32).max(120.0);
        for chunk in cards.chunks(per_row) {
            ui.row().w_fill().gap(gap).children(|ui| {
                for (label, value) in chunk {
                    ui.card().w(width).p(10).gap(2).children(|ui| {
                        ui.text(*label).text_sm().muted();
                        ui.text(value);
                    });
                }
            });
        }
    }
}

/// Totales del reporte (uptime global calculado con los conteos del periodo).
#[derive(Debug, Default)]
struct ReportTotals {
    /// Uptime del periodo (0–100) o `None` sin chequeos.
    uptime: Option<f64>,
    /// Monitores distintos con datos.
    monitors: usize,
    /// Días UTC distintos con datos.
    days: usize,
    /// Chequeos totales (arriba + abajo).
    checks: i64,
}

/// Suma los conteos de `rows` (sin promediar percentiles entre monitores).
fn report_totals<'a>(rows: impl IntoIterator<Item = &'a DailyReportRowDto>) -> ReportTotals {
    let mut up = 0_i64;
    let mut down = 0_i64;
    let mut monitors = BTreeSet::new();
    let mut days = BTreeSet::new();
    for row in rows {
        up += row.checks_up;
        down += row.checks_down;
        monitors.insert(row.monitor_id);
        days.insert(row.day_start);
    }
    let checks = up + down;
    ReportTotals {
        uptime: (checks > 0).then(|| up as f64 / checks as f64 * 100.0),
        monitors: monitors.len(),
        days: days.len(),
        checks,
    }
}

/// Agrupa las filas por día UTC, del más reciente al más antiguo.
fn report_days(rows: &[DailyReportRowDto]) -> Vec<(i64, Vec<&DailyReportRowDto>)> {
    let mut by_day: BTreeMap<i64, Vec<&DailyReportRowDto>> = BTreeMap::new();
    for row in rows {
        by_day.entry(row.day_start).or_default().push(row);
    }
    let mut groups: Vec<(i64, Vec<&DailyReportRowDto>)> = by_day.into_iter().collect();
    groups.sort_by_key(|group| std::cmp::Reverse(group.0));
    for (_, day_rows) in &mut groups {
        day_rows.sort_by(|a, b| {
            a.project_name
                .cmp(&b.project_name)
                .then_with(|| a.monitor_name.cmp(&b.monitor_name))
        });
    }
    groups
}

/// Selector de periodo (7 / 30 / 90 días).
fn reports_period_tabs(ui: &mut Ui<'_>, days: &mut u32) {
    ui.tabs(
        days,
        &[(7_u32, "7 días"), (30_u32, "30 días"), (90_u32, "90 días")],
    );
}

/// Cabecera de columnas de la tabla de reportes (escritorio).
fn reports_header_row(ui: &mut Ui<'_>) {
    ui.row()
        .w_fill()
        .py(2)
        .gap(8)
        .items_center()
        .children(|ui| {
            ui.text("Proyecto")
                .text_sm()
                .muted()
                .w(REPORT_PROJECT_WIDTH);
            ui.text("Monitor").text_sm().muted().w_fill();
            report_number_header(ui, "Uptime", REPORT_UPTIME_WIDTH);
            report_number_header(ui, "Up", REPORT_COUNT_WIDTH);
            report_number_header(ui, "Down", REPORT_COUNT_WIDTH);
            report_number_header(ui, "p50", REPORT_LATENCY_WIDTH);
            report_number_header(ui, "p95", REPORT_LATENCY_WIDTH);
        });
}

/// Cabecera de una columna numérica (alineada a la derecha).
fn report_number_header(ui: &mut Ui<'_>, label: &str, width: f32) {
    ui.row().w(width).justify_end().children(|ui| {
        ui.text(label).text_sm().muted();
    });
}

/// Celda numérica alineada a la derecha.
fn report_number(ui: &mut Ui<'_>, text: String, width: f32) {
    ui.row().w(width).justify_end().children(|ui| {
        ui.text(text).text_sm();
    });
}

/// Cabecera de un día UTC con el resumen del día.
fn reports_day_header(ui: &mut Ui<'_>, day_start: i64, rows: &[&DailyReportRowDto]) {
    let totals = report_totals(rows.iter().copied());
    let uptime = totals
        .uptime
        .map_or_else(|| "sin datos".to_owned(), |value| format!("{value:.2} %"));
    let plural = if totals.monitors == 1 { "" } else { "es" };
    ui.row()
        .w_fill()
        .items_center()
        .gap(8)
        .pt(6)
        .children(|ui| {
            ui.icon(IconName::Calendar);
            ui.text(date(day_start)).font_medium();
            ui.text(format!(
                "· {} monitor{plural} · uptime {uptime}",
                totals.monitors
            ))
            .text_sm()
            .muted();
        });
}

/// Fila de la tabla de reportes (escritorio).
fn report_row(ui: &mut Ui<'_>, row: &DailyReportRowDto) {
    let theme = ui.theme();
    ui.row()
        .w_fill()
        .p(8)
        .gap(8)
        .rounded(8)
        .bg(theme.surface)
        .items_center()
        .children(|ui| {
            ui.text(&row.project_name)
                .text_sm()
                .muted()
                .truncate()
                .w(REPORT_PROJECT_WIDTH);
            ui.text(&row.monitor_name).truncate().w_fill();
            report_number(ui, uptime_text(row), REPORT_UPTIME_WIDTH);
            report_number(ui, row.checks_up.to_string(), REPORT_COUNT_WIDTH);
            report_number(ui, row.checks_down.to_string(), REPORT_COUNT_WIDTH);
            report_number(ui, latency_text(row.latency_p50_ms), REPORT_LATENCY_WIDTH);
            report_number(ui, latency_text(row.latency_p95_ms), REPORT_LATENCY_WIDTH);
        });
}

/// Tarjeta compacta de un monitor-día (móvil).
fn report_card(ui: &mut Ui<'_>, row: &DailyReportRowDto) {
    let theme = ui.theme();
    ui.column()
        .w_fill()
        .p(10)
        .gap(4)
        .rounded(8)
        .bg(theme.surface)
        .children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                ui.text(&row.monitor_name).truncate().w_fill();
                ui.text(uptime_text(row)).text_sm();
            });
            ui.text(&row.project_name).text_sm().muted().truncate();
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                ui.text(format!("{} OK", row.checks_up))
                    .text_sm()
                    .text_color(theme.success);
                ui.text(format!("{} fallos", row.checks_down))
                    .text_sm()
                    .text_color(theme.danger);
                ui.spacer();
                ui.text(format!("p50 {}", latency_text(row.latency_p50_ms)))
                    .text_sm()
                    .muted();
                ui.text(format!("p95 {}", latency_text(row.latency_p95_ms)))
                    .text_sm()
                    .muted();
            });
        });
}

/// Esqueleto de carga del reporte.
fn reports_skeleton(ui: &mut Ui<'_>) {
    ui.column().w_fill().gap(8).children(|ui| {
        ui.row().w_fill().gap(8).children(|ui| {
            for _ in 0..3 {
                ui.card().p(10).gap(4).children(|ui| {
                    skeleton(ui, 90.0, 10.0);
                    skeleton(ui, 60.0, 16.0);
                });
            }
        });
        for _ in 0..6 {
            ui.row()
                .w_fill()
                .p(10)
                .gap(8)
                .items_center()
                .rounded(8)
                .children(|ui| {
                    skeleton(ui, 120.0, 12.0);
                    skeleton(ui, 180.0, 12.0);
                    skeleton(ui, 60.0, 12.0);
                });
        }
    });
}

/// Uptime de una fila con dos decimales (`—` sin datos).
fn uptime_text(row: &DailyReportRowDto) -> String {
    row.uptime_percent
        .map_or_else(|| "—".to_owned(), |value| format!("{value:.2} %"))
}

/// Latencia de una fila con el formato de la app (`—` sin datos).
fn latency_text(ms: Option<i64>) -> String {
    ms.map_or_else(
        || "—".to_owned(),
        |ms| latency(u32::try_from(ms.clamp(0, i64::from(u32::MAX))).unwrap_or_default()),
    )
}

/// Ancho de la columna de proyecto en la tabla de escritorio.
const REPORT_PROJECT_WIDTH: f32 = 108.0;
/// Ancho de la columna de uptime.
const REPORT_UPTIME_WIDTH: f32 = 72.0;
/// Ancho de las columnas de conteos (up/down).
const REPORT_COUNT_WIDTH: f32 = 48.0;
/// Ancho de las columnas de latencia (p50/p95).
const REPORT_LATENCY_WIDTH: f32 = 64.0;

#[cfg(test)]
mod tests {
    use super::*;

    fn row(
        monitor_id: i64,
        name: &str,
        project: &str,
        day: i64,
        up: i64,
        down: i64,
    ) -> DailyReportRowDto {
        let checks = up + down;
        DailyReportRowDto {
            monitor_id,
            monitor_name: name.to_owned(),
            project_name: project.to_owned(),
            day_start: day,
            checks_up: up,
            checks_down: down,
            uptime_percent: (checks > 0).then(|| up as f64 / checks as f64 * 100.0),
            latency_p50_ms: Some(10),
            latency_p95_ms: None,
        }
    }

    #[test]
    fn totales_del_periodo() {
        let rows = vec![
            row(1, "api", "P1", 0, 90, 10),
            row(2, "web", "P1", 0, 50, 0),
            row(1, "api", "P1", 86_400_000, 100, 0),
        ];
        let totals = report_totals(&rows);
        let uptime = totals.uptime.expect("hay chequeos");
        assert!((uptime - 96.0).abs() < 1e-9, "uptime {uptime}");
        assert_eq!(totals.monitors, 2);
        assert_eq!(totals.days, 2);
        assert_eq!(totals.checks, 250);

        let empty = report_totals(std::iter::empty());
        assert_eq!(empty.uptime, None);
        assert_eq!(empty.checks, 0);
    }

    #[test]
    fn agrupa_por_dia_mas_reciente_y_ordena() {
        let rows = vec![
            row(2, "zeta", "Proyecto B", 0, 10, 0),
            row(1, "alfa", "Proyecto B", 0, 10, 0),
            row(3, "beta", "Proyecto A", 0, 10, 0),
            row(4, "ayer", "Proyecto A", 86_400_000, 10, 0),
        ];
        let groups = report_days(&rows);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, 86_400_000, "el día más reciente va primero");
        let today = &groups[1].1;
        let names: Vec<&str> = today.iter().map(|row| row.monitor_name.as_str()).collect();
        assert_eq!(names, ["beta", "alfa", "zeta"]);
    }

    #[test]
    fn textos_de_uptime_y_latencia() {
        let mut sample = row(1, "api", "P1", 0, 99, 1);
        assert_eq!(uptime_text(&sample), "99.00 %");
        sample.uptime_percent = None;
        assert_eq!(uptime_text(&sample), "—");
        assert_eq!(latency_text(Some(1_500)), "1.50 s");
        assert_eq!(latency_text(Some(182)), "182 ms");
        assert_eq!(latency_text(None), "—");
    }
}
