use crate::fetch::{spawn_fetch, FetchEvent};
use crate::model::{PaceGrain, ProviderId, ProviderReport, Window};
use chrono::{DateTime, Local, Utc};
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Frame, Margin, Pos2, RichText, Sense, Stroke, Ui,
};
use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");
const REFRESH_EVERY: Duration = Duration::from_secs(120);

fn glog(msg: impl AsRef<str>) {
    use std::io::Write;
    let path = std::env::temp_dir().join("remain-gui.log");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(
            f,
            "{} {}",
            Local::now().format("%H:%M:%S%.3f"),
            msg.as_ref()
        );
    }
}

#[derive(Clone)]
struct Slot {
    report: Option<ProviderReport>,
    error: Option<String>,
}

pub fn run(providers: Vec<ProviderId>) -> eframe::Result<()> {
    hide_console();
    glog("run() start");
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([740.0, 660.0])
        .with_min_inner_size([520.0, 480.0])
        .with_title("remain")
        .with_decorations(true)
        .with_resizable(true);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(ICON_PNG) {
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        ..Default::default()
    };
    let result = eframe::run_native(
        "remain",
        options,
        Box::new(move |cc| Ok(Box::new(RemainApp::new(cc, providers)))),
    );
    glog(format!("run_native returned: {result:?}"));
    result
}

struct RemainApp {
    providers: Vec<ProviderId>,
    slots: HashMap<ProviderId, Slot>,
    loading: bool,
    fetched_at: Option<DateTime<Local>>,
    last_finished: Option<Instant>,
    tx: Sender<FetchEvent>,
    rx: Receiver<FetchEvent>,
}

impl RemainApp {
    fn new(cc: &eframe::CreationContext<'_>, providers: Vec<ProviderId>) -> Self {
        apply_theme(&cc.egui_ctx);
        glog("app new");
        let (tx, rx) = mpsc::channel();
        spawn_fetch(providers.clone(), tx.clone());
        Self {
            providers,
            slots: HashMap::new(),
            loading: true,
            fetched_at: None,
            last_finished: None,
            tx,
            rx,
        }
    }

    fn refresh(&mut self) {
        if self.loading {
            return;
        }
        self.loading = true;
        spawn_fetch(self.providers.clone(), self.tx.clone());
    }

    fn drain_events(&mut self, ctx: &egui::Context) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                FetchEvent::Started => {
                    self.loading = true;
                    self.slots.clear();
                }
                FetchEvent::Report(report) => {
                    glog(format!("report {}", report.id.as_str()));
                    self.slots.insert(
                        report.id,
                        Slot {
                            report: Some(report),
                            error: None,
                        },
                    );
                }
                FetchEvent::Error(id, message) => {
                    glog(format!("error {} {message}", id.as_str()));
                    let previous = self.slots.remove(&id);
                    match previous {
                        Some(mut slot) if slot.report.is_some() => {
                            slot.error = Some(message);
                            self.slots.insert(id, slot);
                        }
                        _ => {
                            self.slots.insert(
                                id,
                                Slot {
                                    report: None,
                                    error: Some(message),
                                },
                            );
                        }
                    }
                }
                FetchEvent::Finished => {
                    glog("finished");
                    self.loading = false;
                    self.fetched_at = Some(Local::now());
                    self.last_finished = Some(Instant::now());
                }
            }
            ctx.request_repaint();
        }
    }
}

impl eframe::App for RemainApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_events(ctx);

        if !self.loading {
            if let Some(done) = self.last_finished {
                if done.elapsed() >= REFRESH_EVERY {
                    self.refresh();
                }
            }
        }

        ctx.request_repaint_after(Duration::from_millis(400));

        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(Color32::from_rgb(12, 14, 18))
                    .inner_margin(Margin::same(8)),
            )
            .show(ctx, |ui| {
                header(ui, self);
                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.slots.is_empty() && self.loading {
                            ui.add_space(24.0);
                            ui.vertical_centered(|ui| {
                                ui.spinner();
                                ui.add_space(8.0);
                                ui.label(
                                    RichText::new("Reading leftover quota…")
                                        .color(MUTED)
                                        .size(15.0),
                                );
                            });
                            return;
                        }
                        let ids = self.providers.clone();
                        let (left, right) = split_columns(&ids);
                        let paint_col = |ui: &mut Ui, col: &[ProviderId]| {
                            for id in col {
                                match self.slots.get(id).cloned() {
                                    Some(slot) => provider_card(ui, *id, &slot),
                                    None if self.loading => pending_card(ui, *id),
                                    None => {}
                                }
                                ui.add_space(4.0);
                            }
                        };
                        if !right.is_empty() {
                            ui.columns(2, |cols| {
                                paint_col(&mut cols[0], &left);
                                paint_col(&mut cols[1], &right);
                            });
                        } else {
                            paint_col(ui, &left);
                        }
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(
                                "5h bars: leftover % per hour. Week/month bars: leftover % per day.",
                            )
                            .size(11.0)
                            .color(MUTED),
                        );
                    });
            });
    }
}

const MUTED: Color32 = Color32::from_rgb(148, 156, 170);
const CARD: Color32 = Color32::from_rgb(22, 26, 34);
const TEAL: Color32 = Color32::from_rgb(62, 224, 176);
const AMBER: Color32 = Color32::from_rgb(240, 176, 64);
const RED: Color32 = Color32::from_rgb(240, 88, 88);
const TEXT: Color32 = Color32::from_rgb(236, 240, 244);

fn hide_console() {
    #[cfg(windows)]
    unsafe {
        let hwnd = windows_sys::Win32::System::Console::GetConsoleWindow();
        if hwnd != std::ptr::null_mut() {
            windows_sys::Win32::UI::WindowsAndMessaging::ShowWindow(hwnd, 0);
        }
    }
}

fn apply_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = Color32::from_rgb(12, 14, 18);
    visuals.window_fill = Color32::from_rgb(12, 14, 18);
    visuals.override_text_color = Some(TEXT);
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(32, 38, 48);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(42, 50, 64);
    visuals.widgets.active.bg_fill = Color32::from_rgb(48, 58, 74);
    ctx.set_visuals(visuals);
}

fn header(ui: &mut Ui, app: &mut RemainApp) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("remain")
                .font(FontId::proportional(22.0))
                .color(TEAL)
                .strong(),
        );
        ui.label(RichText::new("leftover quota").size(15.0).color(MUTED));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let label = if app.loading { "Reading…" } else { "Refresh" };
            if ui
                .add_enabled(!app.loading, egui::Button::new(label))
                .clicked()
            {
                app.refresh();
            }
        });
    });
    let when = match app.fetched_at {
        Some(t) => format!("updated {}", t.format("%H:%M")),
        None => "waiting for first read".into(),
    };
    ui.label(RichText::new(when).size(12.0).color(MUTED));
}

fn pending_card(ui: &mut Ui, id: ProviderId) {
    card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(display_name(id)).size(16.0).strong());
            ui.label(RichText::new("reading…").size(13.0).color(MUTED));
        });
    });
}

fn provider_card(ui: &mut Ui, id: ProviderId, slot: &Slot) {
    card_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(RichText::new(display_name(id)).size(16.0).strong());
            if let Some(report) = &slot.report {
                if let Some(plan) = report.plan.as_deref() {
                    ui.label(
                        RichText::new(plan)
                            .size(12.0)
                            .color(Color32::from_rgb(18, 20, 24))
                            .background_color(TEAL),
                    );
                }
            }
        });
        if let Some(err) = &slot.error {
            if slot.report.is_none() {
                ui.add_space(6.0);
                ui.label(RichText::new("Could not read this login").size(13.0).color(RED));
                ui.label(RichText::new(err).size(12.0).color(MUTED));
                return;
            }
            ui.label(
                RichText::new(format!("refresh missed · {err}"))
                    .size(11.0)
                    .color(AMBER),
            );
        }
        let Some(report) = &slot.report else { return };
        if report.windows.is_empty() {
            ui.label(
                RichText::new(report.notes.join("; "))
                    .size(13.0)
                    .color(MUTED),
            );
            return;
        }
        for w in &report.windows {
            ui.add_space(2.0);
            let left = w.left_percent();
            let color = left_color(left);
            let remain = w
                .remaining_label_at(Utc::now())
                .unwrap_or_else(|| "—".into());
            ui.horizontal(|ui| {
                ui.label(RichText::new(&w.name).size(13.0).color(MUTED));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format!("{left:.0}% left"))
                            .size(16.0)
                            .color(color)
                            .strong(),
                    );
                });
            });
            leftover_bar(ui, w, left, color);
            ui.label(
                RichText::new(format!(
                    "{:.0}% used · {remain} · {}",
                    w.used_percent,
                    w.resets_local()
                ))
                .size(11.0)
                .color(MUTED),
            );
        }
        if !report.notes.is_empty() {
            ui.add_space(4.0);
            ui.label(RichText::new(report.notes.join("; ")).size(12.0).color(MUTED));
        }
    });
}

fn leftover_bar(ui: &mut Ui, window: &Window, left: f64, color: Color32) {
    let height = 12.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), Sense::hover());
    let rounding = CornerRadius::same(4);
    let track = Color32::from_rgb(16, 18, 24);
    ui.painter().rect_filled(rect, rounding, track);
    let frac = (left / 100.0).clamp(0.0, 1.0) as f32;
    let now = Utc::now();
    let mut filled = rect;
    filled.max.x = rect.left() + rect.width() * frac;
    if frac > 0.0 {
        ui.painter().rect_filled(filled, rounding, color);
        if let Some(hours) = window.hours_until_reset_at(now) {
            let tick = Color32::from_rgba_unmultiplied(12, 14, 18, 150);
            match window.pace_grain() {
                PaceGrain::Hour if (1.0..12.0).contains(&hours) => {
                    draw_ticks(ui, filled, hours, hours.floor() as i32, tick);
                }
                PaceGrain::Day => {
                    let days = hours / 24.0;
                    if (1.0..16.0).contains(&days) {
                        draw_ticks(ui, filled, days, days.floor() as i32, tick);
                    }
                }
                _ => {}
            }
        }
    }
    if let Some(pace) = window.pace_label_at(now) {
        let on_fill = frac >= 0.42;
        let text_color = if on_fill {
            Color32::from_rgb(12, 14, 18)
        } else {
            TEXT
        };
        let pos = if on_fill {
            Pos2::new(filled.left() + filled.width() * 0.5, rect.center().y)
        } else {
            let empty_left = filled.right();
            Pos2::new((empty_left + rect.right()) * 0.5, rect.center().y)
        };
        ui.painter().text(
            pos,
            Align2::CENTER_CENTER,
            pace,
            FontId::proportional(12.0),
            text_color,
        );
    }
    if let Some(hours) = window.hours_until_reset_at(now) {
        let hover = match window.pace_grain() {
            PaceGrain::Hour => window.leftover_per_hour_at(now).map(|rate| {
                format!("{left:.0}% leftover over {hours:.1}h = {rate:.2}% per hour until reset")
            }),
            PaceGrain::Day => window.leftover_per_day_at(now).map(|rate| {
                let days = hours / 24.0;
                format!("{left:.0}% leftover over {days:.1}d = {rate:.2}% per day until reset")
            }),
        };
        if let Some(text) = hover {
            resp.on_hover_text(text);
        }
    }
}

fn draw_ticks(ui: &Ui, filled: egui::Rect, span: f64, n: i32, tick: Color32) {
    for i in 1..=n {
        let t = (i as f32) / (span as f32);
        if t >= 0.98 {
            continue;
        }
        let x = filled.left() + filled.width() * t;
        ui.painter().line_segment(
            [Pos2::new(x, filled.top() + 2.0), Pos2::new(x, filled.bottom() - 2.0)],
            Stroke::new(1.0_f32, tick),
        );
    }
}

fn card_frame() -> Frame {
    Frame::new()
        .fill(CARD)
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::symmetric(8, 6))
        .stroke(Stroke::new(1.0_f32, Color32::from_rgb(36, 42, 54)))
}

fn left_color(left: f64) -> Color32 {
    if left >= 50.0 {
        TEAL
    } else if left >= 20.0 {
        AMBER
    } else {
        RED
    }
}

fn split_columns(ids: &[ProviderId]) -> (Vec<ProviderId>, Vec<ProviderId>) {
    if ids.len() > 2 {
        let mid = (ids.len() + 1) / 2;
        return (ids[..mid].to_vec(), ids[mid..].to_vec());
    }
    (ids.to_vec(), Vec::new())
}

fn display_name(id: ProviderId) -> &'static str {
    match id {
        ProviderId::Codex => "Codex",
        ProviderId::Claude => "Claude",
        ProviderId::Agy => "Antigravity",
        ProviderId::Cursor => "Cursor",
        ProviderId::Grok => "Grok",
    }
}


