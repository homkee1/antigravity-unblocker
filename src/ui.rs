use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::thread;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId,
    Frame, Layout, Margin, Painter, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Vec2,
};

use crate::patcher::{self, ActionOutcome, BinaryInspection};
use crate::win_utils;

// Flagship deep obsidian + electric indigo / emerald / amber palette
const BG_WINDOW: Color32 = Color32::from_rgb(10, 13, 20);
const BG_TITLEBAR: Color32 = Color32::from_rgb(12, 16, 25);
const BG_CARD: Color32 = Color32::from_rgb(17, 22, 34);
const BG_CARD_SUBTLE: Color32 = Color32::from_rgb(14, 18, 28);
const BORDER_SUBTLE: Color32 = Color32::from_rgb(31, 40, 58);
const BORDER_WINDOW: Color32 = Color32::from_rgb(38, 48, 70);

const TEXT_PRIMARY: Color32 = Color32::from_rgb(241, 245, 249);
const TEXT_SECONDARY: Color32 = Color32::from_rgb(148, 163, 184);
const TEXT_MUTED: Color32 = Color32::from_rgb(100, 116, 139);

const ACCENT_INDIGO: Color32 = Color32::from_rgb(99, 102, 241);
const ACCENT_INDIGO_HOVER: Color32 = Color32::from_rgb(122, 125, 255);
const ACCENT_EMERALD: Color32 = Color32::from_rgb(16, 185, 129);
const ACCENT_AMBER: Color32 = Color32::from_rgb(245, 158, 11);
const ACCENT_ROSE: Color32 = Color32::from_rgb(244, 63, 94);

#[derive(Debug)]
enum WorkerResult {
    Inspected(Result<BinaryInspection, String>),
    Patched(Result<ActionOutcome, String>),
    Restored(Result<ActionOutcome, String>),
    Launched(Result<ActionOutcome, String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BusyKind {
    None,
    Scanning,
    Patching,
    Restoring,
    Launching,
}

#[derive(Debug, Clone, Copy)]
enum BannerKind {
    Success,
    Error,
}

pub struct UnblockApp {
    custom_dir: Option<PathBuf>,
    custom_cli: Option<PathBuf>,
    inspection: Option<BinaryInspection>,
    last_error: Option<String>,
    banner: Option<(BannerKind, String)>,
    logs: Vec<String>,
    busy: BusyKind,
    rx: Option<Receiver<WorkerResult>>,

    auto_relaunch: bool,
    heal_proxy: bool,
    forward_proxy: bool,
    manual_proxy: String,
    show_details: bool,
}

impl UnblockApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        configure_fonts_and_style(&cc.egui_ctx);
        let mut app = Self {
            custom_dir: None,
            custom_cli: None,
            inspection: None,
            last_error: None,
            banner: None,
            logs: Vec::new(),
            busy: BusyKind::None,
            rx: None,
            auto_relaunch: true,
            heal_proxy: true,
            forward_proxy: true,
            manual_proxy: String::new(),
            show_details: false,
        };
        app.start_inspect(cc.egui_ctx.clone());
        app
    }

    fn effective_launch_proxy(&self) -> Option<String> {
        if !self.forward_proxy {
            return None;
        }
        if let Some(manual) = win_utils::normalize_proxy_url(&self.manual_proxy) {
            return Some(manual);
        }
        self.inspection
            .as_ref()
            .and_then(|i| i.detected_proxy.as_ref())
            .map(|p| p.url.clone())
    }

    fn push_log(&mut self, msg: impl Into<String>) {
        self.logs.push(msg.into());
        if self.logs.len() > 40 {
            let excess = self.logs.len() - 40;
            self.logs.drain(0..excess);
        }
    }

    fn start_inspect(&mut self, ctx: egui::Context) {
        if self.busy != BusyKind::None {
            return;
        }
        self.busy = BusyKind::Scanning;
        self.last_error = None;
        let dir = self.custom_dir.clone();
        let cli = self.custom_cli.clone();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        thread::spawn(move || {
            let res = patcher::inspect_targets(dir.as_deref(), cli.as_deref());
            let _ = tx.send(WorkerResult::Inspected(res));
            ctx.request_repaint();
        });
    }

    fn start_patch(&mut self, ctx: egui::Context) {
        if self.busy != BusyKind::None {
            return;
        }
        self.busy = BusyKind::Patching;
        self.banner = None;
        self.last_error = None;
        let dir = self.custom_dir.clone();
        let cli = self.custom_cli.clone();
        let heal = self.heal_proxy;
        let relaunch = self.auto_relaunch;
        let proxy = self.effective_launch_proxy();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        thread::spawn(move || {
            let res = patcher::apply_unlock(
                dir.as_deref(),
                cli.as_deref(),
                heal,
                relaunch,
                proxy.as_deref(),
            );
            let _ = tx.send(WorkerResult::Patched(res));
            ctx.request_repaint();
        });
    }

    fn start_launch(&mut self, ctx: egui::Context) {
        if self.busy != BusyKind::None {
            return;
        }
        self.busy = BusyKind::Launching;
        self.banner = None;
        self.last_error = None;
        let dir = self.custom_dir.clone();
        let cli = self.custom_cli.clone();
        let proxy = self.effective_launch_proxy();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        thread::spawn(move || {
            let res = patcher::launch_with_proxy(dir.as_deref(), cli.as_deref(), proxy.as_deref());
            let _ = tx.send(WorkerResult::Launched(res));
            ctx.request_repaint();
        });
    }

    fn start_restore(&mut self, ctx: egui::Context) {
        if self.busy != BusyKind::None {
            return;
        }
        self.busy = BusyKind::Restoring;
        self.banner = None;
        self.last_error = None;
        let dir = self.custom_dir.clone();
        let cli = self.custom_cli.clone();
        let relaunch = self.auto_relaunch;
        let proxy = self.effective_launch_proxy();
        let (tx, rx) = mpsc::channel();
        self.rx = Some(rx);
        thread::spawn(move || {
            let res = patcher::restore_original(
                dir.as_deref(),
                cli.as_deref(),
                relaunch,
                proxy.as_deref(),
            );
            let _ = tx.send(WorkerResult::Restored(res));
            ctx.request_repaint();
        });
    }

    fn poll_worker(&mut self) {
        let Some(rx) = &self.rx else { return };
        if let Ok(msg) = rx.try_recv() {
            self.rx = None;
            self.busy = BusyKind::None;
            match msg {
                WorkerResult::Inspected(Ok(info)) => {
                    for t in &info.targets {
                        self.push_log(format!(
                            "[{}] {} (вход: {}, env: {})",
                            t.target.label,
                            t.target.binary_path.display(),
                            if t.is_login_unlocked() {
                                "разблокирован"
                            } else {
                                "требуется патч"
                            },
                            if t.needs_proxy_heal() {
                                "AG_LS_PROXY"
                            } else {
                                "https_proxy"
                            },
                        ));
                    }
                    self.inspection = Some(info);
                    self.last_error = None;
                }
                WorkerResult::Inspected(Err(err)) => {
                    self.inspection = None;
                    self.last_error = Some(err.clone());
                    self.push_log(format!("Ошибка поиска: {err}"));
                }
                WorkerResult::Patched(Ok(outcome))
                | WorkerResult::Restored(Ok(outcome))
                | WorkerResult::Launched(Ok(outcome)) => {
                    for line in outcome.details {
                        self.push_log(line);
                    }
                    self.banner = Some((BannerKind::Success, outcome.summary));
                    self.inspection = Some(outcome.refreshed);
                }
                WorkerResult::Patched(Err(err))
                | WorkerResult::Restored(Err(err))
                | WorkerResult::Launched(Err(err)) => {
                    self.banner = Some((BannerKind::Error, err.clone()));
                    self.push_log(format!("Ошибка: {err}"));
                }
            }
        }
    }

    fn draw_titlebar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("custom_titlebar")
            .exact_height(44.0)
            .frame(
                Frame::new()
                    .fill(BG_TITLEBAR)
                    .inner_margin(Margin::symmetric(14, 0))
                    .stroke(Stroke::NONE),
            )
            .show(ctx, |ui| {
                // Bottom subtle divider
                let rect = ui.max_rect();
                ui.painter().line_segment(
                    [rect.left_bottom(), rect.right_bottom()],
                    Stroke::new(1.0_f32, BORDER_SUBTLE),
                );

                // Drag area covers titlebar minus right window buttons
                let drag_rect = Rect::from_min_max(
                    rect.min,
                    Pos2::new(rect.max.x - 84.0, rect.max.y),
                );
                let drag_resp = ui.interact(drag_rect, ui.id().with("tb_drag"), Sense::click_and_drag());
                if drag_resp.drag_started() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }

                ui.horizontal_centered(|ui| {
                    // Brand vector badge (22x22)
                    let (badge_rect, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                    paint_brand_badge(ui.painter(), badge_rect);
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Antigravity Unblock")
                            .font(FontId::new(13.5, FontFamily::Name("semibold".into())))
                            .color(TEXT_PRIMARY),
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        // Close button
                        if titlebar_icon_button(ui, true) {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        ui.add_space(4.0);
                        // Minimize button
                        if titlebar_icon_button(ui, false) {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        }
                    });
                });
            });
    }
}

impl eframe::App for UnblockApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_worker();

        if self.busy != BusyKind::None {
            ctx.request_repaint();
        }

        // Outer border painted on foreground for crisp frameless window silhouette
        let screen = ctx.screen_rect();
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::new("win_border"),
        ))
        .rect_stroke(
            screen.shrink(0.5),
            CornerRadius::same(0),
            Stroke::new(1.0_f32, BORDER_WINDOW),
            StrokeKind::Inside,
        );

        self.draw_titlebar(ctx);

        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(BG_WINDOW)
                    .inner_margin(Margin::symmetric(22, 18)),
            )
            .show(ctx, |ui| {
                // Subtle ambient radial glow at top-center matching current state
                let hero_accent = self.current_accent_color();
                paint_ambient_backdrop(ui.painter(), ui.max_rect(), hero_accent);

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space(6.0);

                            // Animated hero emblem (76x76)
                            let (emblem_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(78.0), Sense::hover());
                            let t = ctx.input(|i| i.time) as f32;
                            paint_hero_emblem(
                                ui.painter(),
                                emblem_rect,
                                hero_accent,
                                self.busy != BusyKind::None,
                                self.inspection
                                    .as_ref()
                                    .is_some_and(BinaryInspection::is_all_ready),
                                self.inspection.is_none() && self.busy == BusyKind::None,
                                t,
                            );

                            ui.add_space(12.0);

                            let (headline, subtitle) = self.status_copy();
                            ui.label(
                                RichText::new(headline)
                                    .font(FontId::new(20.0, FontFamily::Name("semibold".into())))
                                    .color(TEXT_PRIMARY),
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(subtitle)
                                    .size(12.5)
                                    .color(TEXT_SECONDARY),
                            );
                        });

                        ui.add_space(18.0);

                        // Main status card
                        Frame::new()
                            .fill(BG_CARD)
                            .corner_radius(CornerRadius::same(14))
                            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                            .inner_margin(Margin::symmetric(16, 13))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                match &self.inspection {
                                    Some(info) => {
                                        let (desk_txt, desk_dot) = target_status_display(info.desktop());
                                        status_row(ui, "Desktop (language_server)", desk_txt, desk_dot);
                                        ui.add_space(8.0);
                                        divider_line(ui);
                                        ui.add_space(8.0);
                                        let (cli_txt, cli_dot) = target_status_display(info.cli());
                                        status_row(ui, "AG CLI (agy.exe)", cli_txt, cli_dot);
                                        ui.add_space(8.0);
                                        divider_line(ui);
                                        ui.add_space(8.0);
                                        let vpn_ok = !info.any_needs_proxy_heal();
                                        status_row(
                                            ui,
                                            "Совместимость с VPN",
                                            if vpn_ok {
                                                "В норме"
                                            } else {
                                                "Сбросить AG_LS_PROXY"
                                            },
                                            if vpn_ok { ACCENT_EMERALD } else { ACCENT_AMBER },
                                        );
                                        ui.add_space(8.0);
                                        divider_line(ui);
                                        ui.add_space(8.0);
                                        let (proxy_txt, proxy_dot) = match self.effective_launch_proxy() {
                                            Some(p) => (p, ACCENT_EMERALD),
                                            None if !self.forward_proxy => {
                                                ("Проброс выключен".to_string(), TEXT_MUTED)
                                            }
                                            None => ("Выкл (TUN / прямой)".to_string(), TEXT_SECONDARY),
                                        };
                                        status_row(ui, "Системный прокси", &proxy_txt, proxy_dot);
                                        ui.add_space(8.0);
                                        divider_line(ui);
                                        ui.add_space(8.0);
                                        let proc_txt = if info.running_processes == 0 {
                                            "Закрыты".to_string()
                                        } else {
                                            format!("Запущено ({})", info.running_processes)
                                        };
                                        status_row(
                                            ui,
                                            "Процессы",
                                            &proc_txt,
                                            if info.running_processes == 0 {
                                                TEXT_SECONDARY
                                            } else {
                                                ACCENT_INDIGO
                                            },
                                        );
                                    }
                                    None => {
                                        let msg = if self.busy == BusyKind::Scanning {
                                            "Поиск Antigravity Desktop и AG CLI..."
                                        } else {
                                            self.last_error
                                                .as_deref()
                                                .unwrap_or("Antigravity и agy.exe не обнаружены.")
                                        };
                                        ui.label(RichText::new(msg).size(12.5).color(TEXT_SECONDARY));
                                    }
                                }
                            });

                        // Feedback banner (if any)
                        if let Some((kind, text)) = &self.banner {
                            ui.add_space(12.0);
                            let (bg, border, fg) = match kind {
                                BannerKind::Success => (
                                    Color32::from_rgba_unmultiplied(16, 185, 129, 22),
                                    Color32::from_rgba_unmultiplied(16, 185, 129, 90),
                                    Color32::from_rgb(110, 231, 183),
                                ),
                                BannerKind::Error => (
                                    Color32::from_rgba_unmultiplied(244, 63, 94, 24),
                                    Color32::from_rgba_unmultiplied(244, 63, 94, 100),
                                    Color32::from_rgb(253, 164, 175),
                                ),
                            };
                            Frame::new()
                                .fill(bg)
                                .corner_radius(CornerRadius::same(10))
                                .stroke(Stroke::new(1.0_f32, border))
                                .inner_margin(Margin::symmetric(12, 9))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.label(RichText::new(text).size(12.2).color(fg));
                                });
                        }

                        ui.add_space(16.0);

                        // Primary CTA button
                        let is_busy = self.busy != BusyKind::None;
                        let fully_ready = self
                            .inspection
                            .as_ref()
                            .is_some_and(BinaryInspection::is_all_ready);
                        let has_desktop = self
                            .inspection
                            .as_ref()
                            .and_then(BinaryInspection::primary_launch_target)
                            .is_some();

                        let (primary_label, primary_fill, primary_hover) = if is_busy {
                            let lbl = match self.busy {
                                BusyKind::Scanning => "Проверка файлов...",
                                BusyKind::Patching => "Применение разблокировки...",
                                BusyKind::Restoring => "Восстановление оригинала...",
                                BusyKind::Launching => "Запуск Antigravity...",
                                BusyKind::None => "",
                            };
                            (lbl, Color32::from_rgb(51, 60, 88), Color32::from_rgb(51, 60, 88))
                        } else if self.inspection.is_none() {
                            ("Выбрать Antigravity или agy.exe", ACCENT_INDIGO, ACCENT_INDIGO_HOVER)
                        } else if fully_ready {
                            let has_proxy = self.effective_launch_proxy().is_some();
                            let running = self.inspection.as_ref().is_some_and(|i| i.running_processes > 0);
                            let lbl = if has_desktop {
                                match (has_proxy, running) {
                                    (true, true) => "Перезапустить с прокси",
                                    (true, false) => "Запустить с прокси",
                                    (false, true) => "Перезапустить Antigravity",
                                    (false, false) => "Запустить Antigravity",
                                }
                            } else {
                                "Всё разблокировано (CLI)"
                            };
                            (
                                lbl,
                                Color32::from_rgb(16, 152, 108),
                                ACCENT_EMERALD,
                            )
                        } else if self
                            .inspection
                            .as_ref()
                            .is_some_and(|i| i.any_login_unlocked() && i.any_needs_proxy_heal() && !i.any_needs_login_patch())
                        {
                            (
                                "Починить и разблокировать",
                                ACCENT_INDIGO,
                                ACCENT_INDIGO_HOVER,
                            )
                        } else {
                            ("Разблокировать вход", ACCENT_INDIGO, ACCENT_INDIGO_HOVER)
                        };

                        if primary_button(
                            ui,
                            primary_label,
                            primary_fill,
                            primary_hover,
                            !is_busy,
                        ) {
                            if self.inspection.is_none() {
                                if let Some(file) = rfd::FileDialog::new()
                                    .set_title("Выберите Antigravity.exe или agy.exe")
                                    .add_filter("Antigravity / agy.exe", &["exe"])
                                    .pick_file()
                                {
                                    let is_agy = file
                                        .file_name()
                                        .is_some_and(|n| n.to_string_lossy().to_ascii_lowercase().starts_with("agy"));
                                    if is_agy {
                                        self.custom_cli = Some(file);
                                    } else {
                                        self.custom_dir = file.parent().map(PathBuf::from);
                                    }
                                    self.start_inspect(ctx.clone());
                                }
                            } else if fully_ready {
                                self.start_launch(ctx.clone());
                            } else {
                                self.start_patch(ctx.clone());
                            }
                        }

                        ui.add_space(10.0);

                        // Secondary actions row (Rollback + Folder + agy.exe + Refresh)
                        ui.horizontal(|ui| {
                            let avail = ui.available_width();
                            let gap = 6.0;
                            let w_unit = avail - gap * 3.0;
                            let can_restore = !is_busy
                                && self.inspection.as_ref().is_some_and(BinaryInspection::any_can_restore);

                            if secondary_button(
                                ui,
                                "Откатить",
                                w_unit * 0.25,
                                can_restore,
                            ) {
                                self.start_restore(ctx.clone());
                            }
                            ui.add_space(gap);
                            if secondary_button(
                                ui,
                                "Папка...",
                                w_unit * 0.24,
                                !is_busy,
                            ) {
                                if let Some(folder) = rfd::FileDialog::new()
                                    .set_title("Выберите папку Antigravity Desktop")
                                    .pick_folder()
                                {
                                    self.custom_dir = Some(folder);
                                    self.banner = None;
                                    self.start_inspect(ctx.clone());
                                }
                            }
                            ui.add_space(gap);
                            if secondary_button(
                                ui,
                                "agy.exe...",
                                w_unit * 0.26,
                                !is_busy,
                            ) {
                                if let Some(file) = rfd::FileDialog::new()
                                    .set_title("Выберите бинарник Antigravity CLI (agy.exe)")
                                    .add_filter("AG CLI (agy.exe)", &["exe"])
                                    .pick_file()
                                {
                                    self.custom_cli = Some(file);
                                    self.banner = None;
                                    self.start_inspect(ctx.clone());
                                }
                            }
                            ui.add_space(gap);
                            if secondary_button(
                                ui,
                                "Обновить",
                                w_unit * 0.25,
                                !is_busy,
                            ) {
                                self.banner = None;
                                self.start_inspect(ctx.clone());
                            }
                        });

                        ui.add_space(14.0);

                        // Compact options card
                        Frame::new()
                            .fill(BG_CARD_SUBTLE)
                            .corner_radius(CornerRadius::same(12))
                            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                            .inner_margin(Margin::symmetric(14, 10))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                toggle_row(
                                    ui,
                                    "Перезапустить Antigravity после патча",
                                    &mut self.auto_relaunch,
                                );
                                ui.add_space(8.0);
                                toggle_row(
                                    ui,
                                    "Пробрасывать системный прокси при запуске",
                                    &mut self.forward_proxy,
                                );
                                if self.forward_proxy {
                                    ui.add_space(8.0);
                                    let hint = self
                                        .inspection
                                        .as_ref()
                                        .and_then(|i| i.detected_proxy.as_ref())
                                        .map(|p| format!("Авто: {}", p.url))
                                        .unwrap_or_else(|| {
                                            "Свой прокси (напр. 127.0.0.1:10808, если выкл. в Windows)"
                                                .to_string()
                                        });
                                    ui.add(
                                        egui::TextEdit::singleline(&mut self.manual_proxy)
                                            .desired_width(f32::INFINITY)
                                            .hint_text(hint)
                                            .margin(Margin::symmetric(10, 6)),
                                    );
                                }
                                if self
                                    .inspection
                                    .as_ref()
                                    .is_some_and(BinaryInspection::any_needs_proxy_heal)
                                {
                                    ui.add_space(8.0);
                                    toggle_row(
                                        ui,
                                        "Убрать старый AG_LS_PROXY (починить VPN)",
                                        &mut self.heal_proxy,
                                    );
                                }
                            });

                        ui.add_space(12.0);

                        // Collapsible details drawer
                        let details_label = if self.show_details {
                            "Скрыть подробности"
                        } else {
                            "Подробности и журнал"
                        };
                        let resp = ui.add(
                            egui::Label::new(
                                RichText::new(details_label)
                                    .size(12.0)
                                    .color(TEXT_MUTED),
                            )
                            .sense(Sense::click()),
                        );
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            self.show_details = !self.show_details;
                        }

                        if self.show_details {
                            ui.add_space(8.0);
                            Frame::new()
                                .fill(Color32::from_rgb(12, 15, 22))
                                .corner_radius(CornerRadius::same(10))
                                .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE))
                                .inner_margin(Margin::symmetric(12, 10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    if let Some(info) = &self.inspection {
                                        for t in &info.targets {
                                            let size_mb =
                                                t.file_size_bytes as f64 / (1024.0 * 1024.0);
                                            ui.label(
                                                RichText::new(format!(
                                                    "{}: {}",
                                                    t.target.label,
                                                    t.target.binary_path.display()
                                                ))
                                                .size(11.0)
                                                .color(TEXT_SECONDARY),
                                            );
                                            ui.label(
                                                RichText::new(format!(
                                                    "  {:.1} МБ | ineligible: {} | inexigible: {} | https_proxy: {} | AG_LS_PROXY: {} | бэкап: {}",
                                                    size_mb,
                                                    t.ineligible_count,
                                                    t.inexigible_count,
                                                    t.https_proxy_count,
                                                    t.ag_ls_proxy_count,
                                                    if t.has_backup { "есть" } else { "нет" }
                                                ))
                                                .size(10.8)
                                                .color(TEXT_MUTED),
                                            );
                                        }
                                        ui.add_space(6.0);
                                    }
                                    for line in self.logs.iter().rev().take(6).rev() {
                                        ui.label(
                                            RichText::new(format!("• {line}"))
                                                .size(11.0)
                                                .color(TEXT_MUTED),
                                        );
                                    }
                                });
                        }
                    });
            });
    }
}

impl UnblockApp {
    fn current_accent_color(&self) -> Color32 {
        if self.busy != BusyKind::None {
            return ACCENT_INDIGO;
        }
        match &self.inspection {
            Some(i) if i.is_all_ready() => ACCENT_EMERALD,
            Some(_) => ACCENT_AMBER,
            None => ACCENT_ROSE,
        }
    }

    fn status_copy(&self) -> (&'static str, &'static str) {
        match self.busy {
            BusyKind::Scanning => ("Проверка установки...", "Ищу Antigravity Desktop и AG CLI (agy.exe)"),
            BusyKind::Patching => (
                "Разблокировка входа...",
                "Сохраняю бэкапы и обновляю бинарники",
            ),
            BusyKind::Restoring => (
                "Откат изменений...",
                "Возвращаю оригинальные бинарники из бэкапа",
            ),
            BusyKind::Launching => (
                "Запуск Antigravity...",
                "Передаю параметры прокси движку",
            ),
            BusyKind::None => match &self.inspection {
                Some(i) if i.is_all_ready() => {
                    if i.primary_launch_target().is_some() && self.effective_launch_proxy().is_some() {
                        (
                            "Готово к работе с прокси",
                            "Запустите Antigravity кнопкой ниже — движок увидит ваш прокси без 400",
                        )
                    } else if i.cli().is_some() && i.desktop().is_none() {
                        (
                            "AG CLI разблокирован",
                            "Запускайте agy в терминале под VPN (или с HTTPS_PROXY)",
                        )
                    } else {
                        (
                            "Вход разблокирован",
                            "Включите TUN-VPN или системный прокси (и нажмите «Обновить»)",
                        )
                    }
                }
                Some(i) if !i.any_needs_login_patch() && i.any_needs_proxy_heal() => (
                    "Нужно убрать AG_LS_PROXY",
                    "Нажмите кнопку ниже, чтобы движок снова видел HTTPS_PROXY и VPN",
                ),
                Some(_) => (
                    "Требуется разблокировка",
                    "Один клик снимет блокировку входа для Desktop и AG CLI",
                ),
                None => (
                    "Antigravity не найден",
                    "Укажите папку Antigravity или бинарник agy.exe вручную",
                ),
            },
        }
    }
}

fn target_status_display(target: Option<&patcher::TargetStatus>) -> (&'static str, Color32) {
    match target {
        Some(t) if t.is_ready() => ("Разблокирован", ACCENT_EMERALD),
        Some(t) if t.needs_proxy_heal() && !t.needs_login_patch() => {
            ("Сбросить AG_LS_PROXY", ACCENT_AMBER)
        }
        Some(_) => ("Требуется патч", ACCENT_AMBER),
        None => ("Не найден", TEXT_MUTED),
    }
}

fn configure_fonts_and_style(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    // Load native Windows Segoe UI for razor-sharp Russian Cyrillic rendering
    if let Ok(regular) = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf") {
        fonts
            .font_data
            .insert("segoe_regular".to_owned(), FontData::from_owned(regular).into());
        if let Some(fam) = fonts.families.get_mut(&FontFamily::Proportional) {
            fam.insert(0, "segoe_regular".to_owned());
        }
    }

    let semibold_bytes = std::fs::read(r"C:\Windows\Fonts\seguisb.ttf")
        .or_else(|_| std::fs::read(r"C:\Windows\Fonts\segoeuib.ttf"));
    if let Ok(sb) = semibold_bytes {
        fonts
            .font_data
            .insert("segoe_semibold".to_owned(), FontData::from_owned(sb).into());
        fonts.families.insert(
            FontFamily::Name("semibold".into()),
            vec!["segoe_semibold".to_owned(), "segoe_regular".to_owned()],
        );
    } else {
        fonts.families.insert(
            FontFamily::Name("semibold".into()),
            fonts
                .families
                .get(&FontFamily::Proportional)
                .cloned()
                .unwrap_or_default(),
        );
    }

    ctx.set_fonts(fonts);

    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.window_fill = BG_WINDOW;
    style.visuals.panel_fill = BG_WINDOW;
    style.visuals.override_text_color = Some(TEXT_PRIMARY);
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    ctx.set_style(style);
}

fn paint_ambient_backdrop(painter: &Painter, rect: Rect, accent: Color32) {
    let center = Pos2::new(rect.center().x, rect.top() + 52.0);
    for (r, a) in [(170.0, 9u8), (120.0, 14u8), (74.0, 22u8)] {
        painter.circle_filled(
            center,
            r,
            Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), a),
        );
    }
}

fn paint_brand_badge(painter: &Painter, rect: Rect) {
    painter.rect_filled(rect, CornerRadius::same(6), ACCENT_INDIGO);
    let c = rect.center();
    // Stylized "A" / spark vector chevron inside badge
    let stroke = Stroke::new(1.9_f32, Color32::WHITE);
    painter.line_segment([Pos2::new(c.x - 4.5, c.y + 4.0), Pos2::new(c.x, c.y - 4.8)], stroke);
    painter.line_segment([Pos2::new(c.x, c.y - 4.8), Pos2::new(c.x + 4.5, c.y + 4.0)], stroke);
    painter.line_segment(
        [Pos2::new(c.x - 2.6, c.y + 1.4), Pos2::new(c.x + 2.6, c.y + 1.4)],
        Stroke::new(1.5_f32, Color32::from_rgb(214, 222, 255)),
    );
}

fn paint_hero_emblem(
    painter: &Painter,
    rect: Rect,
    accent: Color32,
    busy: bool,
    unlocked: bool,
    missing: bool,
    time_sec: f32,
) {
    let c = rect.center();
    let pulse = (time_sec * 2.2).sin() * 0.5 + 0.5;
    let outer_r = 36.0 + if unlocked { pulse * 2.5 } else { 0.0 };

    painter.circle_filled(
        c,
        outer_r,
        Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 20),
    );
    painter.circle_filled(
        c,
        29.0,
        Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 36),
    );
    painter.circle_stroke(
        c,
        29.0,
        Stroke::new(1.4_f32,
            Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 150),
        ),
    );

    if busy {
        // Smooth rotating orbital arc
        let start = time_sec * 4.2;
        let segs = 22;
        let sweep = std::f32::consts::PI * 1.15;
        let r = 16.0;
        let mut pts = Vec::with_capacity(segs + 1);
        for i in 0..=segs {
            let ang = start + sweep * (i as f32 / segs as f32);
            pts.push(Pos2::new(c.x + ang.cos() * r, c.y + ang.sin() * r));
        }
        painter.add(egui::Shape::line(pts, Stroke::new(2.8_f32, TEXT_PRIMARY)));
    } else if unlocked {
        // Crisp vector checkmark
        let st = Stroke::new(3.0_f32, Color32::from_rgb(167, 243, 208));
        let p1 = Pos2::new(c.x - 10.5, c.y + 0.5);
        let p2 = Pos2::new(c.x - 2.5, c.y + 8.5);
        let p3 = Pos2::new(c.x + 11.5, c.y - 7.5);
        painter.line_segment([p1, p2], st);
        painter.line_segment([p2, p3], st);
    } else if missing {
        // Crisp vector X
        let st = Stroke::new(2.8_f32, Color32::from_rgb(254, 205, 211));
        painter.line_segment([Pos2::new(c.x - 8.5, c.y - 8.5), Pos2::new(c.x + 8.5, c.y + 8.5)], st);
        painter.line_segment([Pos2::new(c.x + 8.5, c.y - 8.5), Pos2::new(c.x - 8.5, c.y + 8.5)], st);
    } else {
        // Crisp vector padlock
        let st = Stroke::new(2.4_f32, Color32::from_rgb(253, 230, 138));
        // Shackle arc
        let mut arc = Vec::new();
        for i in 0..=14 {
            let a = std::f32::consts::PI + std::f32::consts::PI * (i as f32 / 14.0);
            arc.push(Pos2::new(c.x + a.cos() * 7.0, c.y - 4.0 + a.sin() * 7.0));
        }
        painter.add(egui::Shape::line(arc, st));
        painter.line_segment([Pos2::new(c.x - 7.0, c.y - 4.0), Pos2::new(c.x - 7.0, c.y + 0.5)], st);
        painter.line_segment([Pos2::new(c.x + 7.0, c.y - 4.0), Pos2::new(c.x + 7.0, c.y + 0.5)], st);
        // Body
        let body = Rect::from_center_size(Pos2::new(c.x, c.y + 7.5), Vec2::new(22.0, 15.0));
        painter.rect_stroke(body, CornerRadius::same(4), st, StrokeKind::Inside);
        painter.circle_filled(Pos2::new(c.x, c.y + 7.5), 2.2, Color32::from_rgb(253, 230, 138));
    }
}

fn titlebar_icon_button(ui: &mut egui::Ui, is_close: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(28.0, 24.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        let bg = if is_close {
            Color32::from_rgba_unmultiplied(244, 63, 94, 200)
        } else {
            Color32::from_rgb(30, 38, 56)
        };
        ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
    }
    let fg = if resp.hovered() {
        Color32::WHITE
    } else {
        TEXT_SECONDARY
    };
    let c = rect.center();
    let st = Stroke::new(1.5_f32, fg);
    if is_close {
        ui.painter()
            .line_segment([Pos2::new(c.x - 4.2, c.y - 4.2), Pos2::new(c.x + 4.2, c.y + 4.2)], st);
        ui.painter()
            .line_segment([Pos2::new(c.x + 4.2, c.y - 4.2), Pos2::new(c.x - 4.2, c.y + 4.2)], st);
    } else {
        ui.painter()
            .line_segment([Pos2::new(c.x - 4.8, c.y + 1.0), Pos2::new(c.x + 4.8, c.y + 1.0)], st);
    }
    resp.clicked()
}

fn status_row(ui: &mut egui::Ui, label: &str, value: &str, dot_color: Color32) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.8).color(TEXT_SECONDARY));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(value)
                    .font(FontId::new(12.8, FontFamily::Name("semibold".into())))
                    .color(TEXT_PRIMARY),
            );
            ui.add_space(6.0);
            let (dot_rect, _) = ui.allocate_exact_size(Vec2::splat(9.0), Sense::hover());
            let c = dot_rect.center();
            ui.painter().circle_filled(
                c,
                4.5,
                Color32::from_rgba_unmultiplied(dot_color.r(), dot_color.g(), dot_color.b(), 60),
            );
            ui.painter().circle_filled(c, 3.0, dot_color);
        });
    });
}

fn divider_line(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment(
        [rect.left_center(), rect.right_center()],
        Stroke::new(1.0_f32, Color32::from_rgb(26, 33, 49)),
    );
}

fn primary_button(
    ui: &mut egui::Ui,
    text: &str,
    fill: Color32,
    hover_fill: Color32,
    enabled: bool,
) -> bool {
    let size = Vec2::new(ui.available_width(), 46.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let hovered = enabled && resp.hovered();
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let bg = if hovered { hover_fill } else { fill };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(12), bg);
    // Subtle top highlight for tactile depth
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(12),
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 28)),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::new(14.5, FontFamily::Name("semibold".into())),
        if enabled { Color32::WHITE } else { TEXT_SECONDARY },
    );
    enabled && resp.clicked()
}

fn secondary_button(ui: &mut egui::Ui, text: &str, width: f32, enabled: bool) -> bool {
    let size = Vec2::new(width.max(40.0), 36.0);
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    let hovered = enabled && resp.hovered();
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let bg = if hovered {
        Color32::from_rgb(28, 36, 54)
    } else {
        BG_CARD
    };
    let border = if hovered {
        Color32::from_rgb(56, 70, 102)
    } else {
        BORDER_SUBTLE
    };
    ui.painter().rect_filled(rect, CornerRadius::same(10), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.0_f32, border),
        StrokeKind::Inside,
    );
    let fg = if !enabled {
        Color32::from_rgb(71, 85, 105)
    } else if hovered {
        TEXT_PRIMARY
    } else {
        TEXT_SECONDARY
    };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::new(12.2, FontFamily::Name("semibold".into())),
        fg,
    );
    enabled && resp.clicked()
}

fn toggle_row(ui: &mut egui::Ui, label: &str, value: &mut bool) {
    ui.horizontal(|ui| {
        ui.label(RichText::new(label).size(12.3).color(TEXT_SECONDARY));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let (rect, resp) = ui.allocate_exact_size(Vec2::new(36.0, 20.0), Sense::click());
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                *value = !*value;
            }
            let anim = ui.ctx().animate_bool_with_time(resp.id, *value, 0.14);
            let track_bg = lerp_color(Color32::from_rgb(38, 47, 66), ACCENT_INDIGO, anim);
            ui.painter()
                .rect_filled(rect, CornerRadius::same(10), track_bg);
            let thumb_x = egui::lerp((rect.left() + 10.0)..=(rect.right() - 10.0), anim);
            ui.painter()
                .circle_filled(Pos2::new(thumb_x, rect.center().y), 7.2, Color32::WHITE);
        });
    });
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgb(
        (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t) as u8,
        (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t) as u8,
        (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t) as u8,
    )
}
