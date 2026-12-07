//! Widgets reutilizables (se envuelven aquí para amortiguar cambios de CPUI).

use cpui::{Bitmap, IconName, Rect, Response, Sizing, Ui};
use monitex_core::api_types::{ChannelDto, HeartbeatDto, IncidentDto, LastCheckDto, MonitorDto};

use crate::format::{age, clock, duration, latency};

/// Punto de estado (verde OK, rojo caído, gris sin datos).
pub fn status_dot(ui: &mut Ui<'_>, last: Option<&LastCheckDto>) {
    let theme = ui.theme();
    let color = match last {
        None => theme.muted_foreground,
        Some(check) if check.ok => theme.success,
        Some(_) => theme.danger,
    };
    ui.canvas(Sizing::Fixed(10.0), Sizing::Fixed(10.0))
        .paint(move |painter| {
            painter.rounded(Rect::new(0.0, 0.0, 10.0, 10.0), 5.0, color);
        });
}

/// Bloque gris con pulso mientras se cargan datos.
pub fn skeleton(ui: &mut Ui<'_>, width: impl Into<Sizing>, height: f32) {
    let color = ui.theme().muted_foreground;
    let phase = (ui.elapsed().as_secs_f32() * 2.2).sin() * 0.5 + 0.5;
    let alpha = 0.14 + 0.14 * phase;
    ui.canvas(width, height).rounded(6.0).paint(move |painter| {
        let (w, h) = painter.size();
        painter.rounded(Rect::new(0.0, 0.0, w, h), 6.0, color.alpha(alpha));
    });
    ui.request_repaint();
}

/// Tarjeta de monitor en estado de carga.
pub fn skeleton_monitor_card(ui: &mut Ui<'_>) {
    let theme = ui.theme();
    ui.row()
        .w_fill()
        .p(12)
        .gap(12)
        .rounded(10)
        .bg(theme.surface)
        .items_center()
        .children(|ui| {
            skeleton(ui, 10.0, 10.0);
            skeleton(ui, 18.0, 18.0);
            ui.column().w(Sizing::FILL).gap(6).children(|ui| {
                skeleton(ui, 150.0, 14.0);
                skeleton(ui, Sizing::FILL, 10.0);
            });
            skeleton(ui, 70.0, 24.0);
            skeleton(ui, 64.0, 26.0);
        });
}

/// Fila de canal en estado de carga.
pub fn skeleton_channel_row(ui: &mut Ui<'_>) {
    let theme = ui.theme();
    ui.row()
        .w_fill()
        .p(12)
        .gap(10)
        .rounded(10)
        .bg(theme.surface)
        .items_center()
        .children(|ui| {
            ui.column().w(Sizing::FILL).gap(6).children(|ui| {
                skeleton(ui, 140.0, 14.0);
                skeleton(ui, 220.0, 10.0);
            });
            skeleton(ui, 74.0, 20.0);
            skeleton(ui, 64.0, 20.0);
            skeleton(ui, 40.0, 26.0);
            skeleton(ui, 40.0, 26.0);
        });
}

/// Contenido del dashboard en estado de carga (la cabecera ya está dibujada).
pub fn skeleton_dashboard(ui: &mut Ui<'_>) {
    ui.column().w_fill().gap(8).children(|ui| {
        ui.row().items_center().gap(6).children(|ui| {
            skeleton(ui, 16.0, 16.0);
            skeleton(ui, 190.0, 12.0);
        });
        for _ in 0..2 {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                skeleton(ui, 18.0, 18.0);
                skeleton(ui, 170.0, 18.0);
                skeleton(ui, 24.0, 16.0);
            });
            skeleton_monitor_card(ui);
        }
    });
}

/// Lista de canales en estado de carga.
pub fn skeleton_channels(ui: &mut Ui<'_>) {
    for _ in 0..3 {
        skeleton_channel_row(ui);
    }
}

/// Cuerpo del detalle en estado de carga (la cabecera ya está dibujada).
pub fn skeleton_detail(ui: &mut Ui<'_>) {
    ui.row().items_center().gap(10).children(|ui| {
        skeleton(ui, 24.0, 24.0);
        skeleton(ui, 180.0, 22.0);
        skeleton(ui, 56.0, 20.0);
    });
    skeleton(ui, Sizing::FILL, 12.0);
    skeleton(ui, 260.0, 10.0);
    ui.separator();
    skeleton(ui, Sizing::FILL, 90.0);
    ui.separator();
    for _ in 0..4 {
        ui.row().gap(10).children(|ui| {
            skeleton(ui, 34.0, 18.0);
            skeleton(ui, 70.0, 12.0);
            skeleton(ui, 54.0, 12.0);
        });
    }
}

/// Resultado de una tarjeta de monitor.
pub struct MonitorCard {
    /// Se pulsó "Detalle".
    pub open: bool,
    /// Respuesta del contenedor.
    pub response: Response,
    /// Asa de arrastre (solo desde aquí se inicia el movimiento).
    pub handle: Response,
    /// Botón de acciones (menú desplegable).
    pub menu: Response,
}

impl std::fmt::Debug for MonitorCard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MonitorCard")
            .field("open", &self.open)
            .finish_non_exhaustive()
    }
}

/// Icono del tipo de página que vigila el monitor.
pub fn monitor_kind_icon(monitor: &MonitorDto) -> IconName {
    match monitor.kind.as_str() {
        "tcp" => IconName::Server,
        "heartbeat" => IconName::Zap,
        _ => IconName::Globe,
    }
}

/// Tarjeta de un monitor en el dashboard.
pub fn monitor_card(
    ui: &mut Ui<'_>,
    monitor: &MonitorDto,
    project_name: &str,
    selected: bool,
    compact: bool,
    favicon: Option<&Bitmap>,
) -> MonitorCard {
    let theme = ui.theme();
    let type_icon = monitor_kind_icon(monitor);
    let background = if selected { theme.muted } else { theme.surface };
    let mut handle: Option<Response> = None;
    let mut menu: Option<Response> = None;
    let (open, response) = ui
        .row()
        .w_fill()
        .p(12)
        .gap(12)
        .rounded(10)
        .bg(background)
        .items_center()
        .children_with_response(|ui| {
            let mut open = false;
            let (_, drag_response) = ui
                .row()
                .w(36)
                .h(36)
                .p(8)
                .rounded(6)
                .items_center()
                .justify_center()
                .children_with_response(|ui| {
                    ui.icon(IconName::GripVertical);
                });
            ui.tooltip(&drag_response, "Mantén y arrastra para mover de proyecto");
            handle = Some(drag_response);
            if compact {
                status_dot(ui, monitor.last_check.as_ref());
                if let Some(favicon) = favicon {
                    ui.image(favicon).size(20, 20);
                } else {
                    ui.icon(type_icon);
                }
                ui.column().w(Sizing::FILL).gap(2).children(|ui| {
                    ui.row().w_fill().items_center().gap(6).children(|ui| {
                        ui.text(&monitor.name).truncate();
                        ui.spacer();
                        ui.row()
                            .w(72.0)
                            .justify_end()
                            .children(|ui| badge_monitor(ui, monitor));
                        if ui
                            .button("Detalle")
                            .small()
                            .icon_only()
                            .tooltip("Detalle")
                            .w(40.0)
                            .icon(IconName::ArrowRight)
                            .clicked()
                        {
                            open = true;
                        }
                        menu = Some(
                            ui.button("Más")
                                .small()
                                .ghost()
                                .icon_only()
                                .tooltip("Acciones del monitor")
                                .w(28.0)
                                .icon(IconName::More)
                                .response(),
                        );
                    });
                    ui.text(format_args!(
                        "{} · {} · cada {}s",
                        project_name, monitor.target, monitor.interval_s
                    ))
                    .text_sm()
                    .muted()
                    .truncate();
                });
            } else {
                status_dot(ui, monitor.last_check.as_ref());
                if let Some(favicon) = favicon {
                    ui.image(favicon).size(20, 20);
                } else {
                    ui.icon(type_icon);
                }
                ui.column().w(Sizing::FILL).gap(2).children(|ui| {
                    ui.text(&monitor.name).truncate();
                    ui.text(format_args!(
                        "{} · {} · cada {}s",
                        project_name, monitor.target, monitor.interval_s
                    ))
                    .text_sm()
                    .muted()
                    .truncate();
                });
                if let Some(last) = &monitor.last_check {
                    ui.column().w(104).gap(2).items_end().children(|ui| {
                        let status = last
                            .status_code
                            .map(|code| format!(" · {code}"))
                            .unwrap_or_default();
                        ui.text(format_args!("{}{}", latency(last.latency_ms), status))
                            .text_sm();
                        ui.text(age(last.checked_at)).text_sm().muted();
                    });
                }
                ui.row()
                    .w(200.0)
                    .gap(6)
                    .items_center()
                    .justify_end()
                    .children(|ui| {
                        ui.row()
                            .w(76.0)
                            .justify_end()
                            .children(|ui| badge_monitor(ui, monitor));
                        if ui
                            .button("Detalle")
                            .small()
                            .w(72.0)
                            .icon(IconName::ArrowRight)
                            .clicked()
                        {
                            open = true;
                        }
                        menu = Some(
                            ui.button("Más")
                                .small()
                                .ghost()
                                .icon_only()
                                .tooltip("Acciones del monitor")
                                .w(28.0)
                                .icon(IconName::More)
                                .response(),
                        );
                    });
            }
            open
        });
    MonitorCard {
        open,
        response,
        handle: handle.unwrap_or(response),
        menu: menu.unwrap_or(response),
    }
}

/// Tarjeta compacta de un monitor para la vista de cuadrícula.
pub fn monitor_grid_card(
    ui: &mut Ui<'_>,
    monitor: &MonitorDto,
    project_name: &str,
    width: f32,
    favicon: Option<&Bitmap>,
) -> MonitorCard {
    let theme = ui.theme();
    let type_icon = monitor_kind_icon(monitor);
    let mut handle: Option<Response> = None;
    let mut menu: Option<Response> = None;
    let (open, response) = ui
        .column()
        .w(width)
        .h(178.0)
        .p(12)
        .gap(6)
        .rounded(10)
        .bg(theme.surface)
        .children_with_response(|ui| {
            let mut open = false;
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                let (_, drag_response) = ui
                    .row()
                    .w(28)
                    .h(28)
                    .p(6)
                    .rounded(6)
                    .items_center()
                    .justify_center()
                    .children_with_response(|ui| {
                        ui.icon(IconName::GripVertical);
                    });
                ui.tooltip(&drag_response, "Mantén y arrastra para mover de proyecto");
                handle = Some(drag_response);
                status_dot(ui, monitor.last_check.as_ref());
                if let Some(favicon) = favicon {
                    ui.image(favicon).size(18, 18);
                } else {
                    ui.icon(type_icon);
                }
                ui.spacer();
                badge_monitor(ui, monitor);
                menu = Some(
                    ui.button("Más")
                        .small()
                        .ghost()
                        .icon_only()
                        .tooltip("Acciones del monitor")
                        .w(28.0)
                        .icon(IconName::More)
                        .response(),
                );
            });
            ui.text(&monitor.name).truncate();
            ui.text(project_name).text_sm().muted().truncate();
            ui.text(&monitor.target).text_sm().muted().truncate();
            ui.spacer();
            if ui
                .button("Detalle")
                .small()
                .w_fill()
                .icon(IconName::ArrowRight)
                .clicked()
            {
                open = true;
            }
            open
        });
    MonitorCard {
        open,
        response,
        handle: handle.unwrap_or(response),
        menu: menu.unwrap_or(response),
    }
}

fn badge_monitor(ui: &mut Ui<'_>, monitor: &MonitorDto) {
    if !monitor.enabled {
        ui.badge("pausado").warning();
        return;
    }
    match &monitor.last_check {
        None => {
            ui.badge("sin datos");
        }
        Some(check) if check.ok => {
            ui.badge("OK").success();
        }
        Some(_) => {
            ui.badge("CAÍDO").danger();
        }
    }
}

/// Fila de incidente para el detalle.
pub fn incident_row(ui: &mut Ui<'_>, incident: &IncidentDto) {
    let theme = ui.theme();
    ui.row()
        .w_fill()
        .p(8)
        .gap(8)
        .rounded(8)
        .bg(theme.surface)
        .items_center()
        .children(|ui| {
            if incident.resolved_at.is_some() {
                ui.badge("resuelto").success();
            } else {
                ui.badge("abierto").danger();
            }
            ui.column().w(Sizing::FILL).gap(2).children(|ui| {
                ui.text(format_args!(
                    "{} · {}",
                    clock(incident.started_at),
                    incident
                        .cause
                        .clone()
                        .unwrap_or_else(|| "causa desconocida".to_owned())
                ));
                ui.text(format_args!("duración {}", duration(incident.duration_ms)))
                    .text_sm()
                    .muted();
            });
        });
}

/// Fila de chequeo reciente.
pub fn check_row(ui: &mut Ui<'_>, check: &HeartbeatDto) {
    let theme = ui.theme();
    let (badge_text, ok) = if check.ok {
        ("OK", true)
    } else {
        ("FALLO", false)
    };
    ui.row()
        .w_fill()
        .py(4)
        .gap(8)
        .items_center()
        .children(|ui| {
            if ok {
                ui.badge(badge_text).success();
            } else {
                ui.badge(badge_text).danger();
            }
            ui.text(clock(check.checked_at)).text_sm().muted();
            ui.text(latency(check.latency_ms)).text_sm();
            let detail = match (&check.error_kind, check.status_code) {
                (Some(error), _) => error.clone(),
                (None, Some(status)) => format!("HTTP {status}"),
                (None, None) => "—".to_owned(),
            };
            ui.text(detail).text_sm().text_color(if ok {
                theme.muted_foreground
            } else {
                theme.danger
            });
        });
}

/// Barras de estado (verde/rojo) de los últimos chequeos, con texto alternativo
/// en la pantalla de detalle. Las barras no son el único indicador de estado.
pub fn status_bars(ui: &mut Ui<'_>, checks: &[HeartbeatDto]) {
    let theme = ui.theme();
    let ok_color = theme.success;
    let down_color = theme.danger;
    let empty = theme.muted_foreground;
    let bars: Vec<bool> = checks.iter().take(60).rev().map(|check| check.ok).collect();
    ui.canvas(Sizing::FILL, Sizing::Fixed(26.0))
        .rounded(6)
        .paint(move |painter| {
            let (width, height) = painter.size();
            let baseline = height - 2.0;
            painter.rounded(Rect::new(0.0, baseline, width, 2.0), 1.0, empty);
            if bars.is_empty() {
                return;
            }
            let slot = (width / bars.len() as f32).max(3.0);
            let bar_width = (slot * 0.68).max(2.0);
            for (index, ok) in bars.iter().enumerate() {
                let x = index as f32 * slot + (slot - bar_width) / 2.0;
                let color = if *ok { ok_color } else { down_color };
                painter.rounded(
                    Rect::new(x, baseline - (height - 5.0), bar_width, height - 5.0),
                    1.5,
                    color,
                );
            }
        });
}

/// Barras de latencia de los últimos chequeos.
pub fn sparkline(ui: &mut Ui<'_>, checks: &[HeartbeatDto]) {
    let theme = ui.theme();
    let accent = theme.accent;
    let danger = theme.danger;
    let empty = theme.muted_foreground;
    let bars: Vec<(bool, u32)> = checks
        .iter()
        .take(60)
        .rev()
        .map(|check| (check.ok, check.latency_ms))
        .collect();
    ui.canvas(Sizing::FILL, Sizing::Fixed(72.0))
        .rounded(8)
        .paint(move |painter| {
            let (width, height) = painter.size();
            painter.rounded(Rect::new(0.0, height - 3.0, width, 2.0), 1.0, empty);
            if bars.is_empty() {
                return;
            }
            let peak = bars
                .iter()
                .map(|(_, value)| *value)
                .max()
                .unwrap_or(1)
                .max(1);
            let slot = (width / bars.len() as f32).min(14.0);
            let bar_width = (slot - 3.0).max(2.0);
            for (index, (ok, value)) in bars.iter().enumerate() {
                let ratio = (*value as f32 / peak as f32).clamp(0.08, 1.0);
                let bar_height = (height - 10.0) * ratio;
                let x = index as f32 * slot + (slot - bar_width) / 2.0;
                let y = height - bar_height - 4.0;
                let color = if *ok { accent } else { danger };
                painter.rounded(Rect::new(x, y, bar_width, bar_height), 2.0, color);
            }
        });
}

/// Acción pedida desde una fila de canal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelRowAction {
    /// Enviar prueba.
    Test,
    /// Activar o pausar.
    Toggle,
    /// Borrar (pide confirmación en la pantalla).
    Delete,
}

/// Fila resumen de un canal.
pub fn channel_row(
    ui: &mut Ui<'_>,
    channel: &ChannelDto,
    pending_delete: bool,
    compact: bool,
) -> Option<ChannelRowAction> {
    let theme = ui.theme();
    let mut action = None;
    ui.row()
        .w_fill()
        .p(12)
        .gap(10)
        .rounded(10)
        .bg(theme.surface)
        .items_center()
        .children(|ui| {
            ui.column().w(Sizing::FILL).gap(2).children(|ui| {
                ui.text(&channel.name);
                ui.text(format_args!(
                    "{} · secreto {}",
                    channel.kind,
                    if channel.has_secret {
                        "cifrado"
                    } else {
                        "sin configurar"
                    }
                ))
                .text_sm()
                .muted();
            });
            match channel.kind.as_str() {
                "telegram" => {
                    ui.badge("telegram").primary();
                }
                "email" => {
                    ui.badge("email");
                }
                _ => {
                    ui.badge(channel.kind.clone());
                }
            }
            if channel.enabled {
                ui.badge("activo").success();
            } else {
                ui.badge("pausado").warning();
            }
            let test = if compact {
                ui.button("Probar")
                    .small()
                    .icon_only()
                    .tooltip("Probar canal")
            } else {
                ui.button("Probar").small()
            };
            if test.icon(IconName::Send).clicked() {
                action = Some(ChannelRowAction::Test);
            }
            let (toggle_label, toggle_icon) = if channel.enabled {
                ("Pausar", IconName::Pause)
            } else {
                ("Activar", IconName::Play)
            };
            let toggle = if compact {
                ui.button(toggle_label)
                    .small()
                    .ghost()
                    .icon_only()
                    .tooltip("Activar o pausar")
            } else {
                ui.button(toggle_label).small().ghost()
            };
            if toggle.icon(toggle_icon).clicked() {
                action = Some(ChannelRowAction::Toggle);
            }
            let delete = if compact {
                ui.button("Borrar")
                    .small()
                    .danger()
                    .icon_only()
                    .tooltip("Borrar canal")
            } else {
                ui.button(if pending_delete {
                    "¿Seguro?"
                } else {
                    "Borrar"
                })
                .small()
                .danger()
            };
            if delete.icon(IconName::Trash).clicked() {
                action = Some(ChannelRowAction::Delete);
            }
        });
    action
}

/// Matriz de un código QR (módulos oscuros) lista para dibujar.
#[derive(Debug, Clone)]
pub struct QrMatrix {
    /// Lado en módulos.
    pub size: usize,
    /// Módulos en fila (`true` = oscuro).
    pub cells: Vec<bool>,
}

/// Genera la matriz QR de un texto (p. ej. la URI `otpauth://`).
pub fn qr_matrix(text: &str) -> Option<QrMatrix> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    let size = code.width();
    let cells = code
        .to_colors()
        .into_iter()
        .map(|color| matches!(color, qrcode::types::Color::Dark))
        .collect();
    Some(QrMatrix { size, cells })
}

/// Dibuja un QR con fondo blanco y zona de silencio (escaneable en cualquier tema).
pub fn qr_code(ui: &mut Ui<'_>, qr: &QrMatrix, pixels: f32) {
    const QUIET: usize = 4;
    let modules = qr.size + QUIET * 2;
    let cell = (pixels / modules as f32).floor().max(1.0);
    let side = cell * modules as f32;
    let (size, cells) = (qr.size, qr.cells.clone());
    ui.canvas(side, side).rounded(4.0).paint(move |painter| {
        painter.rect(Rect::new(0.0, 0.0, side, side), cpui::Color::hex(0xffffff));
        for row in 0..size {
            for column in 0..size {
                if cells[row * size + column] {
                    let x = (column + QUIET) as f32 * cell;
                    let y = (row + QUIET) as f32 * cell;
                    painter.rect(Rect::new(x, y, cell, cell), cpui::Color::hex(0x000000));
                }
            }
        }
    });
}
