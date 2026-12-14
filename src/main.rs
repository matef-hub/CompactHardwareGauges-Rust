//! Compact Hardware Gauges — standalone Rust edition.
//!
//! Two independent borderless, transparent, always-on-top windows —
//! one per gauge (CPU in the root viewport, GPU in a child viewport) —
//! so each can be dragged anywhere on the desktop and remembers its
//! own position and size, like the two separate Rainmeter skins.
//! Right-click either gauge for its options menu, which is a separate
//! fixed-size window: its size and fonts never change with gauge
//! scale. Mouse wheel over a gauge resizes that gauge only.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod config;
mod diag;
mod gauge;
mod sensors;

use eframe::egui::{
    self, FontId, Pos2, Rect, TextStyle, Vec2, ViewportBuilder, ViewportCommand, ViewportId,
    WindowLevel,
};
use sensors::Reading;
use std::sync::mpsc::{channel, Receiver};

#[derive(Clone, Copy, PartialEq, Eq)]
enum GaugeKind {
    Cpu,
    Gpu,
}

impl GaugeKind {
    fn title(self) -> &'static str {
        match self {
            GaugeKind::Cpu => "CPU gauge",
            GaugeKind::Gpu => "GPU gauge",
        }
    }
}

struct MenuState {
    kind: GaugeKind,
    /// Screen position where the menu window opens (the right-click).
    pos: Pos2,
    /// Frames since opening; focus-loss only closes it after a grace
    /// period so the opening click cannot instantly dismiss it.
    age_frames: u32,
}

/// Fixed menu window size in points — deliberately independent of
/// gauge scale (Mohamed's screenshot showed the old in-window menu
/// growing/shrinking with the gauge).
const MENU_SIZE: Vec2 = Vec2::new(252.0, 430.0);

struct App {
    rx: Receiver<Reading>,
    reading: Reading,
    cfg: config::Config,
    selected_gpu: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    /// Last window sizes sent to the viewports, to avoid command spam.
    sent_cpu_size: Vec2,
    sent_gpu_size: Vec2,
    menu: Option<MenuState>,
    /// True once the GPU window has been placed (saved position, or
    /// beside the CPU gauge on first run).
    gpu_placed: bool,
    /// True once saved window positions have been checked against the
    /// monitors that actually exist in this session.
    positions_checked: bool,
}

fn gpu_viewport_id() -> ViewportId {
    ViewportId::from_hash_of("gpu-gauge")
}

fn menu_viewport_id() -> ViewportId {
    ViewportId::from_hash_of("gauge-menu")
}

impl App {
    fn scale(&self, kind: GaugeKind) -> f32 {
        match kind {
            GaugeKind::Cpu => self.cfg.cpu_scale,
            GaugeKind::Gpu => self.cfg.gpu_scale,
        }
    }

    fn set_scale(&mut self, kind: GaugeKind, scale: f32) {
        match kind {
            GaugeKind::Cpu => self.cfg.cpu_scale = scale.clamp(0.6, 2.5),
            GaugeKind::Gpu => self.cfg.gpu_scale = scale.clamp(0.6, 2.5),
        }
        config::save(&self.cfg);
    }

    fn dial(&self, kind: GaugeKind) -> f32 {
        gauge::GAUGE_SIZE * self.scale(kind)
    }

    /// Draw one gauge window (root viewport for CPU, child for GPU).
    fn draw_gauge(&mut self, ctx: &egui::Context, kind: GaugeKind) {
        // Sensor thread polls every 3 s; wake up to repaint then.
        ctx.request_repaint_after(std::time::Duration::from_secs(3));

        let dial = self.dial(kind);
        let size = Vec2::splat(dial);
        let sent = match kind {
            GaugeKind::Cpu => &mut self.sent_cpu_size,
            GaugeKind::Gpu => &mut self.sent_gpu_size,
        };
        if (size - *sent).length() > 0.5 {
            *sent = size;
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
        }

        let reading = self.reading.clone();
        let response = egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let rect = Rect::from_min_size(ui.max_rect().min, Vec2::splat(dial));
                let painter = ui.painter();
                match kind {
                    GaugeKind::Cpu => gauge::paint(
                        painter,
                        rect,
                        &gauge::CPU,
                        reading.cpu_temp,
                        reading.cpu_load,
                        reading.cpu_hint,
                    ),
                    GaugeKind::Gpu => gauge::paint(
                        painter,
                        rect,
                        &gauge::GPU,
                        reading.gpu_temp,
                        reading.gpu_load,
                        reading.gpu_hint,
                    ),
                }
                ui.interact(rect, ui.id().with("drag"), egui::Sense::click_and_drag())
            })
            .inner;

        // Drag anywhere on the gauge to move its own window.
        if response.drag_started() {
            ctx.send_viewport_cmd(ViewportCommand::StartDrag);
        }

        // Mouse wheel over a gauge resizes that gauge only.
        if response.hovered() {
            let scroll = ctx.input(|i| i.smooth_scroll_delta.y);
            if scroll.abs() > 0.5 {
                let factor = if scroll > 0.0 { 1.05 } else { 1.0 / 1.05 };
                let scale = self.scale(kind) * factor;
                self.set_scale(kind, scale);
            }
        }

        // Right-click opens the fixed-size options menu window at the
        // pointer's screen position.
        if response.secondary_clicked() {
            if let (Some(pointer), Some(outer)) = (
                ctx.input(|i| i.pointer.hover_pos()),
                ctx.input(|i| i.viewport().outer_rect),
            ) {
                self.menu = Some(MenuState {
                    kind,
                    pos: outer.min + pointer.to_vec2(),
                    age_frames: 0,
                });
            }
        }

        // Remember this gauge's position whenever it settles somewhere
        // new (each window independently).
        if let Some(outer) = ctx.input(|i| i.viewport().outer_rect) {
            let (saved_x, saved_y) = match kind {
                GaugeKind::Cpu => (&mut self.cfg.cpu_x, &mut self.cfg.cpu_y),
                GaugeKind::Gpu => (&mut self.cfg.gpu_x, &mut self.cfg.gpu_y),
            };
            if *saved_x != Some(outer.min.x) || *saved_y != Some(outer.min.y) {
                *saved_x = Some(outer.min.x);
                *saved_y = Some(outer.min.y);
                config::save(&self.cfg);
            }
        }
    }

    /// The options menu: its own viewport with a fixed size and fixed
    /// font sizes, so gauge scale can never change how big it is.
    fn draw_menu(&mut self, ctx: &egui::Context, kind: GaugeKind) {
        let mut close = false;
        if let Some(menu) = &mut self.menu {
            menu.age_frames += 1;
            if menu.age_frames > 10
                && ctx.input(|i| i.viewport().focused) == Some(false)
            {
                close = true;
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close = true;
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            // Pin every text style: menu typography is constant at any
            // gauge scale and any OS zoom the app itself might apply.
            let style = ui.style_mut();
            style.text_styles.insert(
                TextStyle::Heading,
                FontId::proportional(15.0),
            );
            style
                .text_styles
                .insert(TextStyle::Body, FontId::proportional(13.0));
            style
                .text_styles
                .insert(TextStyle::Button, FontId::proportional(13.0));
            style
                .text_styles
                .insert(TextStyle::Small, FontId::proportional(11.0));

            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.heading(kind.title());
                ui.separator();
                ui.label("Gauge size");
                let mut scale = self.scale(kind);
                if ui
                    .add(egui::Slider::new(&mut scale, 0.6..=2.5).show_value(false))
                    .changed()
                {
                    self.set_scale(kind, scale);
                }
                ui.horizontal(|ui| {
                    for (label, value) in
                        [("Small", 0.8), ("Normal", 1.0), ("Large", 1.3), ("XL", 1.6)]
                    {
                        if ui.button(label).clicked() {
                            self.set_scale(kind, value);
                        }
                    }
                });
                ui.separator();
                if kind == GaugeKind::Gpu {
                    if let Some(name) = &self.reading.gpu_name {
                        ui.label(format!("GPU: {name}"));
                    }
                    if self.reading.gpu_adapters.len() > 1 {
                        ui.label("Graphics card");
                        let current = self.cfg.gpu_name.clone();
                        if ui.radio(current.is_none(), "Auto (discrete first)").clicked() {
                            self.cfg.gpu_name = None;
                            *self.selected_gpu.lock().unwrap_or_else(|e| e.into_inner()) = None;
                            config::save(&self.cfg);
                        }
                        for adapter in self.reading.gpu_adapters.clone() {
                            let label = if adapter.integrated {
                                format!("{} (integrated)", adapter.name)
                            } else {
                                adapter.name.clone()
                            };
                            if ui
                                .radio(current.as_deref() == Some(adapter.name.as_str()), label)
                                .clicked()
                            {
                                self.cfg.gpu_name = Some(adapter.name.clone());
                                *self.selected_gpu.lock().unwrap_or_else(|e| e.into_inner()) =
                                    Some(adapter.name.clone());
                                config::save(&self.cfg);
                            }
                        }
                        ui.separator();
                    }
                }
                let mut on_top = self.cfg.always_on_top;
                if ui.checkbox(&mut on_top, "Always on top").changed() {
                    self.cfg.always_on_top = on_top;
                    config::save(&self.cfg);
                    let level = if on_top {
                        WindowLevel::AlwaysOnTop
                    } else {
                        WindowLevel::Normal
                    };
                    ctx.send_viewport_cmd_to(
                        ViewportId::ROOT,
                        ViewportCommand::WindowLevel(level),
                    );
                    ctx.send_viewport_cmd_to(
                        gpu_viewport_id(),
                        ViewportCommand::WindowLevel(level),
                    );
                }
                if ui.button("Reset positions (side by side)").clicked() {
                    self.reset_positions(ctx);
                    close = true;
                }
                ui.separator();
                #[cfg(windows)]
                if ui.button("Restart as administrator").clicked() {
                    restart_elevated();
                    ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
                }
                if ui.button("Open diagnostics log").clicked() {
                    if let Some(path) = diag::log_path() {
                        let _ = std::process::Command::new("notepad.exe").arg(path).spawn();
                    }
                    close = true;
                }
                if ui.button("Exit").clicked() {
                    ctx.send_viewport_cmd_to(ViewportId::ROOT, ViewportCommand::Close);
                }
                if ui.button("Close menu").clicked() {
                    close = true;
                }
            });
        });
        if close {
            self.menu = None;
        }
    }

    /// A saved position can point at a monitor that is not attached any
    /// more (undocked laptop, unplugged second screen, resolution change).
    /// A gauge created there would never be visible again, so any gauge
    /// whose saved position lands on no monitor is moved back to the
    /// default layout once per session.
    fn ensure_gauges_on_a_monitor(&mut self, ctx: &egui::Context) {
        let ppp = ctx
            .input(|i| i.viewport().native_pixels_per_point)
            .unwrap_or(1.0);
        // Saved positions are egui points; the monitor API takes physical
        // pixels, so the dial's centre is converted before asking.
        let on_screen = |pos: Option<(f32, f32)>, dial: f32| match pos {
            Some((x, y)) => point_on_a_monitor(
                ((x + dial / 2.0) * ppp).round() as i32,
                ((y + dial / 2.0) * ppp).round() as i32,
            ),
            None => true, // no saved position: nothing to restore
        };
        let cpu_ok = on_screen(
            self.cfg.cpu_x.zip(self.cfg.cpu_y),
            self.dial(GaugeKind::Cpu),
        );
        let gpu_ok = on_screen(
            self.cfg.gpu_x.zip(self.cfg.gpu_y),
            self.dial(GaugeKind::Gpu),
        );
        if cpu_ok && gpu_ok {
            return;
        }
        diag::log(&format!(
            "window: saved position is on no attached monitor (cpu_ok={cpu_ok} gpu_ok={gpu_ok}); restoring the default layout"
        ));
        self.reset_positions(ctx);
    }

    /// Put both gauges back side by side at the top-right of the
    /// primary monitor (the original layout).
    fn reset_positions(&mut self, ctx: &egui::Context) {
        let monitor = ctx
            .input(|i| i.viewport().monitor_size)
            .unwrap_or(Vec2::new(1920.0, 1080.0));
        let cpu_dial = self.dial(GaugeKind::Cpu);
        let gpu_dial = self.dial(GaugeKind::Gpu);
        let gpu_pos = Pos2::new(monitor.x - gpu_dial - 16.0, 16.0);
        let cpu_pos = Pos2::new(gpu_pos.x - cpu_dial - 8.0, 16.0);
        self.cfg.cpu_x = Some(cpu_pos.x);
        self.cfg.cpu_y = Some(cpu_pos.y);
        self.cfg.gpu_x = Some(gpu_pos.x);
        self.cfg.gpu_y = Some(gpu_pos.y);
        self.gpu_placed = true;
        config::save(&self.cfg);
        ctx.send_viewport_cmd_to(
            ViewportId::ROOT,
            ViewportCommand::OuterPosition(cpu_pos),
        );
        ctx.send_viewport_cmd_to(
            gpu_viewport_id(),
            ViewportCommand::OuterPosition(gpu_pos),
        );
    }
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0] // transparent; only the dials are painted
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(r) = self.rx.try_recv() {
            self.reading = r;
        }

        if !self.positions_checked {
            self.positions_checked = true;
            self.ensure_gauges_on_a_monitor(ctx);
        }

        // Root viewport = CPU gauge.
        self.draw_gauge(ctx, GaugeKind::Cpu);

        // First run (no saved GPU position): place the GPU gauge beside
        // the CPU gauge once the root window's position is known. After
        // that each window is fully independent.
        if !self.gpu_placed {
            if let (Some(gx), Some(gy)) = (self.cfg.gpu_x, self.cfg.gpu_y) {
                let _ = (gx, gy);
                self.gpu_placed = true;
            } else if let Some(outer) = ctx.input(|i| i.viewport().outer_rect) {
                let pos = Pos2::new(outer.min.x + self.dial(GaugeKind::Cpu) + 8.0, outer.min.y);
                self.cfg.gpu_x = Some(pos.x);
                self.cfg.gpu_y = Some(pos.y);
                config::save(&self.cfg);
                ctx.send_viewport_cmd_to(
                    gpu_viewport_id(),
                    ViewportCommand::OuterPosition(pos),
                );
                self.gpu_placed = true;
            }
        }

        // Child viewport = GPU gauge, its own window.
        let gpu_dial = self.dial(GaugeKind::Gpu);
        let mut gpu_builder = ViewportBuilder::default()
            .with_title("Compact Hardware Gauges — GPU")
            .with_icon(std::sync::Arc::new(egui::IconData {
                rgba: include_bytes!(concat!(env!("OUT_DIR"), "/icon-64.rgba")).to_vec(),
                width: 64,
                height: 64,
            }))
            .with_inner_size([gpu_dial, gpu_dial])
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_taskbar(false)
            .with_window_level(if self.cfg.always_on_top {
                WindowLevel::AlwaysOnTop
            } else {
                WindowLevel::Normal
            });
        if let (Some(x), Some(y)) = (self.cfg.gpu_x, self.cfg.gpu_y) {
            gpu_builder = gpu_builder.with_position([x, y]);
        }
        ctx.show_viewport_immediate(gpu_viewport_id(), gpu_builder, |ctx, _class| {
            self.draw_gauge(ctx, GaugeKind::Gpu);
        });

        // Options menu window (fixed size), when open.
        if let Some(menu) = &self.menu {
            let (kind, pos) = (menu.kind, menu.pos);
            let builder = ViewportBuilder::default()
                .with_title("Gauge options")
                .with_inner_size(MENU_SIZE)
                .with_min_inner_size(MENU_SIZE)
                .with_max_inner_size(MENU_SIZE)
                .with_position(pos)
                .with_decorations(false)
                .with_resizable(false)
                .with_taskbar(false)
                .with_window_level(WindowLevel::AlwaysOnTop);
            ctx.show_viewport_immediate(menu_viewport_id(), builder, |ctx, _class| {
                self.draw_menu(ctx, kind);
            });
        }
    }
}

/// Whether a point in physical pixels falls on an attached monitor.
#[cfg(windows)]
fn point_on_a_monitor(x: i32, y: i32) -> bool {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONULL};
    // SAFETY: plain query with a stack value; no handle is retained.
    unsafe { !MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONULL).is_invalid() }
}

#[cfg(not(windows))]
fn point_on_a_monitor(_x: i32, _y: i32) -> bool {
    true
}

/// Relaunch this exe elevated (UAC prompt). CPU temperature needs admin
/// rights for the PawnIO device; the installer's logon task normally
/// handles this, but a manually launched copy can fix itself here.
#[cfg(windows)]
fn restart_elevated() {
    use windows::core::PCWSTR;
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let verb: Vec<u16> = "runas\0".encode_utf16().collect();
    let file: Vec<u16> = exe.to_string_lossy().encode_utf16().chain([0]).collect();
    // SAFETY: standard ShellExecuteW "runas" relaunch with valid strings.
    unsafe {
        ShellExecuteW(
            None,
            PCWSTR(verb.as_ptr()),
            PCWSTR(file.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
    }
}

fn main() -> eframe::Result {
    let cfg = config::load();
    let selected_gpu = std::sync::Arc::new(std::sync::Mutex::new(cfg.gpu_name.clone()));
    let (tx, rx) = channel();
    sensors::spawn(tx, selected_gpu.clone());

    let cpu_dial = gauge::GAUGE_SIZE * cfg.cpu_scale;
    let gpu_dial = gauge::GAUGE_SIZE * cfg.gpu_scale;
    let mut viewport = ViewportBuilder::default()
        .with_title("Compact Hardware Gauges — CPU")
        .with_icon(std::sync::Arc::new(egui::IconData {
            rgba: include_bytes!(concat!(env!("OUT_DIR"), "/icon-64.rgba")).to_vec(),
            width: 64,
            height: 64,
        }))
        .with_inner_size([cpu_dial, cpu_dial])
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false)
        .with_taskbar(false)
        .with_window_level(if cfg.always_on_top {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        });
    if let (Some(x), Some(y)) = (cfg.cpu_x, cfg.cpu_y) {
        viewport = viewport.with_position([x, y]);
    }

    eframe::run_native(
        "Compact Hardware Gauges",
        eframe::NativeOptions {
            viewport,
            ..Default::default()
        },
        Box::new(move |_cc| {
            Ok(Box::new(App {
                rx,
                reading: Reading::default(),
                cfg,
                selected_gpu,
                sent_cpu_size: Vec2::splat(cpu_dial),
                sent_gpu_size: Vec2::splat(gpu_dial),
                menu: None,
                gpu_placed: false,
                positions_checked: false,
            }))
        }),
    )
}
