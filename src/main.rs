#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod controller_view;
mod fonts;
mod ui_settings;

use app::DualSenseApp;
use dualshock_tools::diag;
use dualshock_tools::hid;
use eframe::egui;

fn main() {
    let args = diag::parse_args(std::env::args());
    diag::init(&args);
    if args.help {
        println!("{}", diag::help_text());
        return;
    }

    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(
        if args.debug || args.smoke_test {
            "info"
        } else {
            "warn"
        },
    ))
    .try_init();

    if args.smoke_test {
        if let Err(e) = run_smoke_test() {
            diag::fatal(&format!("smoke test failed: {e}"));
        }
        diag::stage("smoke test passed");
        std::process::exit(0);
    }

    if let Err(e) = run_gui() {
        diag::fatal(&format!("UI failed to start: {e}"));
    }
}

fn run_gui() -> Result<(), String> {
    diag::stage("hidapi init");
    match hid::enumerate() {
        Ok(list) => {
            diag::stage("device enumeration");
            diag::info(&format!("found {} matching HID collection(s)", list.len()));
            for dev in &list {
                diag::info(&format!(
                    "hid {:04X}:{:04X} iface={} usage={:04X}:{:04X} path={}",
                    dev.vid, dev.pid, dev.interface, dev.usage_page, dev.usage, dev.path
                ));
            }
        }
        Err(e) => diag::error(&format!("hidapi enumeration failed: {e}")),
    }

    run_with_renderer_fallback(false)
}

fn run_smoke_test() -> Result<(), String> {
    diag::stage("smoke: hidapi init");
    let list = hid::enumerate().map_err(|e| format!("hidapi init/enumerate failed: {e}"))?;
    diag::stage("smoke: device enumeration");
    diag::info(&format!(
        "smoke: enumerated {} matching HID collection(s)",
        list.len()
    ));
    for dev in &list {
        diag::info(&format!(
            "smoke hid {:04X}:{:04X} iface={} path={}",
            dev.vid, dev.pid, dev.interface, dev.path
        ));
    }
    diag::stage("smoke: renderer init");
    run_with_renderer_fallback(true)
}

fn run_with_renderer_fallback(smoke: bool) -> Result<(), String> {
    let attempts = renderer_attempts();
    let mut errors = Vec::new();
    for attempt in attempts {
        diag::stage(&format!("renderer init {}", attempt.name));
        diag::set_suppress_dialog(true);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_native(attempt, smoke)));
        diag::set_suppress_dialog(false);
        match result {
            Ok(Ok(())) => {
                diag::info(&format!("renderer {} succeeded", attempt.name));
                return Ok(());
            }
            Ok(Err(e)) => {
                diag::error(&format!("renderer {} failed: {e}", attempt.name));
                errors.push(format!("{}: {e}", attempt.name));
            }
            Err(_) => {
                diag::error(&format!("renderer {} panicked", attempt.name));
                errors.push(format!("{}: panicked", attempt.name));
            }
        }
    }
    Err(format!(
        "all renderers failed:\n{}",
        errors.join("\n")
    ))
}

#[derive(Clone, Copy)]
struct RendererAttempt {
    name: &'static str,
    renderer: eframe::Renderer,
    hardware_acceleration: eframe::HardwareAcceleration,
    glow_only_gl: bool,
}

fn renderer_attempts() -> Vec<RendererAttempt> {
    vec![
        RendererAttempt {
            name: "wgpu-dx12-vulkan-gl",
            renderer: eframe::Renderer::Wgpu,
            hardware_acceleration: eframe::HardwareAcceleration::Preferred,
            glow_only_gl: false,
        },
        RendererAttempt {
            name: "wgpu-gl",
            renderer: eframe::Renderer::Wgpu,
            hardware_acceleration: eframe::HardwareAcceleration::Preferred,
            glow_only_gl: true,
        },
        RendererAttempt {
            name: "glow",
            renderer: eframe::Renderer::Glow,
            hardware_acceleration: eframe::HardwareAcceleration::Preferred,
            glow_only_gl: false,
        },
        RendererAttempt {
            name: "glow-software",
            renderer: eframe::Renderer::Glow,
            hardware_acceleration: eframe::HardwareAcceleration::Off,
            glow_only_gl: false,
        },
    ]
}

fn run_native(attempt: RendererAttempt, smoke: bool) -> Result<(), String> {
    let mut options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(if smoke { [480.0, 240.0] } else { [920.0, 640.0] })
            .with_min_inner_size(if smoke { [400.0, 200.0] } else { [560.0, 380.0] })
            .with_title(if smoke {
                "DualShock Tools smoke test".to_string()
            } else {
                format!("DualShock Tools {}", env!("CARGO_PKG_VERSION"))
            }),
        renderer: attempt.renderer,
        hardware_acceleration: attempt.hardware_acceleration,
        centered: true,
        ..Default::default()
    };
    if attempt.renderer == eframe::Renderer::Wgpu {
        options.wgpu_options.supported_backends = if attempt.glow_only_gl {
            eframe::wgpu::Backends::GL
        } else {
            eframe::wgpu::Backends::PRIMARY | eframe::wgpu::Backends::GL
        };
        options.wgpu_options.power_preference = eframe::wgpu::PowerPreference::LowPower;
    }

    let creator: eframe::AppCreator = if smoke {
        Box::new(|cc| {
            diag::stage("smoke: UI creation");
            Ok(Box::new(SmokeApp::new(cc)))
        })
    } else {
        Box::new(|cc| {
            diag::stage("UI creation");
            Ok(Box::new(DualSenseApp::new(cc)))
        })
    };

    eframe::run_native(
        &format!("DualShock Tools {}", env!("CARGO_PKG_VERSION")),
        options,
        creator,
    )
    .map_err(|e| e.to_string())
}

struct SmokeApp {
    frames: u8,
}

impl SmokeApp {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        app::apply_ui_style(&cc.egui_ctx);
        Self { frames: 0 }
    }
}

impl eframe::App for SmokeApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.frames = self.frames.saturating_add(1);
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("DualShock Tools");
            ui.label("Smoke test: renderer and HID initialized.");
        });
        if self.frames >= 3 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}
