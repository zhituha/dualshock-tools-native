use crate::controller_view::ControllerView;
use dualshock_tools::device::{Session, SessionInfo};
use dualshock_tools::diag;
use dualshock_tools::hid::{enumerate, open_detected, DetectedDevice, NativeDevice};
use dualshock_tools::protocol::input::{parse_input, InputState, Link, TOUCH_RAW_H, TOUCH_RAW_W};
use dualshock_tools::protocol::nvs::NvStatus;
use dualshock_tools::protocol::Model;
use eframe::egui::{self, Color32, RichText, Sense, Stroke, Vec2};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug)]
enum Cmd {
    Refresh,
    Connect(DetectedDevice),
    Disconnect,
    ReadInfo,
    QueryNv,
    CenterBegin,
    CenterSample,
    CenterEnd,
    QuickCenter,
    RangeBegin,
    RangeEnd,
    SavePermanent,
    NvsUnlock,
    NvsLock,
    Reset,
    WriteFinetune([u16; 12]),
}

#[derive(Debug, Clone)]
enum Evt {
    Devices(Vec<DetectedDevice>),
    Connected {
        name: String,
        model: Model,
        usb: bool,
    },
    Disconnected,
    Info(SessionInfo),
    Nv(NvStatus),
    Status(String),
    Error(String),
    Unsaved(bool),
}

struct LiveInput {
    state: Mutex<InputState>,
    seq: AtomicU64,
}

impl LiveInput {
    fn new() -> Self {
        Self {
            state: Mutex::new(InputState::default()),
            seq: AtomicU64::new(0),
        }
    }

    fn store(&self, state: InputState) {
        if let Ok(mut slot) = self.state.lock() {
            *slot = state;
        }
        self.seq.fetch_add(1, Ordering::Relaxed);
    }

    fn snapshot(&self) -> InputState {
        self.state
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    fn clear(&self) {
        self.store(InputState::default());
    }
}

struct Worker {
    tx: Sender<Cmd>,
}

impl Worker {
    fn spawn(evt_tx: Sender<Evt>, live: Arc<LiveInput>, ctx: egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("hid-worker".into())
            .spawn(move || worker_loop(rx, evt_tx, live, ctx))
            .expect("hid worker");
        Self { tx }
    }

    fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }
}

fn worker_loop(rx: Receiver<Cmd>, evt: Sender<Evt>, live: Arc<LiveInput>, ctx: egui::Context) {
    let mut session: Option<Session<NativeDevice>> = None;
    loop {
        let wait_ms = if session.is_some() { 1 } else { 8 };
        match rx.recv_timeout(Duration::from_millis(wait_ms)) {
            Ok(cmd) => handle_cmd(cmd, &mut session, &evt, &live),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        while let Ok(cmd) = rx.try_recv() {
            handle_cmd(cmd, &mut session, &evt, &live);
        }
        if let Some(sess) = session.as_mut() {
            match sess.transport.read_latest_input(1) {
                Ok(Some(raw)) => {
                    if let Some(state) = parse_input(sess.model, &raw) {
                        live.store(state);
                        ctx.request_repaint();
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    let _ = evt.send(Evt::Error(format!("Controller disconnected: {e}")));
                    session = None;
                    live.clear();
                    let _ = evt.send(Evt::Disconnected);
                    ctx.request_repaint();
                }
            }
        }
    }
}

fn detect_usb_link(native: &NativeDevice) -> bool {
    for _ in 0..20 {
        match native.read_input(25) {
            Ok(Some(raw)) => {
                diag::info(&format!(
                    "first input report len={} id=0x{:02X}",
                    raw.len(),
                    raw.first().copied().unwrap_or(0)
                ));
                return raw.len() == 63 || raw.len() == 64;
            }
            Ok(None) => {}
            Err(e) => {
                diag::error(&format!("input read while detecting link: {e}"));
                break;
            }
        }
    }
    true
}

fn handle_cmd(
    cmd: Cmd,
    session: &mut Option<Session<NativeDevice>>,
    evt: &Sender<Evt>,
    live: &LiveInput,
) {
    let result = match cmd {
        Cmd::Refresh => {
            match enumerate() {
                Ok(list) => {
                    let _ = evt.send(Evt::Devices(list));
                }
                Err(e) => {
                    let _ = evt.send(Evt::Error(e.to_string()));
                }
            }
            return;
        }
        Cmd::Connect(dev) => {
            diag::info(&format!(
                "connect {:04X}:{:04X} iface={} path={}",
                dev.vid, dev.pid, dev.interface, dev.path
            ));
            match open_detected(&dev) {
                Ok(native) => {
                    let usb = detect_usb_link(&native);
                    let mut sess = Session::new(native, dev.model, dev.pid, usb);
                    if !usb {
                        let _ = sess.enable_full_bt_reports();
                    }
                    let name = format!(
                        "{} ({:04X}:{:04X})",
                        dev.model.display_name(dev.pid),
                        dev.vid,
                        dev.pid
                    );
                    let _ = evt.send(Evt::Connected {
                        name,
                        model: dev.model,
                        usb,
                    });
                    *session = Some(sess);
                    if let Some(s) = session.as_mut() {
                        match s.read_info() {
                            Ok(info) => {
                                let _ = evt.send(Evt::Info(info));
                            }
                            Err(e) => {
                                let _ = evt.send(Evt::Error(format!("Failed to read info: {e}")));
                            }
                        }
                    }
                }
                Err(e) => {
                    let _ = evt.send(Evt::Error(format!("Cannot open controller: {e}")));
                }
            }
            return;
        }
        Cmd::Disconnect => {
            *session = None;
            live.clear();
            let _ = evt.send(Evt::Disconnected);
            return;
        }
        other => other,
    };

    let Some(sess) = session.as_mut() else {
        let _ = evt.send(Evt::Error("No controller connected".into()));
        return;
    };

    let outcome: Result<String, String> = match result {
        Cmd::ReadInfo => sess.read_info().map(|info| {
            let _ = evt.send(Evt::Info(info));
            "Info refreshed".into()
        }),
        Cmd::QueryNv => sess.query_nv().map(|nv| {
            let _ = evt.send(Evt::Nv(nv));
            "NVS status updated".into()
        }),
        Cmd::CenterBegin => sess
            .calibrate_center_begin()
            .map(|_| "Center calibration started.".into()),
        Cmd::CenterSample => sess
            .calibrate_center_sample()
            .map(|_| "Center sample stored in RAM.".into()),
        Cmd::CenterEnd => sess.calibrate_center_end().map(|_| {
            let _ = evt.send(Evt::Unsaved(true));
            "Center calibration written to RAM. Unplug to revert, or save permanently.".into()
        }),
        Cmd::QuickCenter => sess.quick_center_calibrate().map(|_| {
            let _ = evt.send(Evt::Unsaved(true));
            "Quick center calibration written to RAM. Unplug to revert, or save permanently.".into()
        }),
        Cmd::RangeBegin => sess
            .calibrate_range_begin()
            .map(|_| "Range calibration started. The controller is sampling data.".into()),
        Cmd::RangeEnd => sess.calibrate_range_end().map(|_| {
            let _ = evt.send(Evt::Unsaved(true));
            "Range calibration written to RAM. Unplug to revert, or save permanently.".into()
        }),
        Cmd::SavePermanent => sess.save_permanent().map(|_| {
            let _ = evt.send(Evt::Unsaved(false));
            if let Ok(nv) = sess.query_nv() {
                let _ = evt.send(Evt::Nv(nv));
            }
            "Changes saved permanently.".into()
        }),
        Cmd::NvsUnlock => sess.nvs_unlock().map(|_| {
            if let Ok(nv) = sess.query_nv() {
                let _ = evt.send(Evt::Nv(nv));
            }
            "NVS unlocked.".into()
        }),
        Cmd::NvsLock => sess.nvs_lock().map(|_| {
            if let Ok(nv) = sess.query_nv() {
                let _ = evt.send(Evt::Nv(nv));
            }
            "NVS locked.".into()
        }),
        Cmd::Reset => sess
            .reset()
            .map(|_| "Reset command sent. Reconnect the controller.".into()),
        Cmd::WriteFinetune(data) => sess.write_finetune_values(&data).map(|_| {
            let _ = evt.send(Evt::Unsaved(true));
            "Finetune values written to RAM.".into()
        }),
        Cmd::Refresh | Cmd::Connect(_) | Cmd::Disconnect => unreachable!(),
    };

    match outcome {
        Ok(msg) => {
            let _ = evt.send(Evt::Status(msg));
        }
        Err(e) => {
            let _ = evt.send(Evt::Error(e));
        }
    }
}

#[derive(PartialEq, Eq)]
enum Tab {
    Live,
    Info,
    Calibrate,
    Advanced,
}

#[derive(PartialEq, Eq)]
enum Confirm {
    None,
    SavePermanent,
    NvsUnlock,
    Reset,
    Finetune,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WizardKind {
    Center,
    Range,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum WizardPhase {
    Welcome,
    Busy,
    Step,
    Sampling,
    Success,
    Failure,
    Cancelled,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PendingCalib {
    None,
    CenterBegin,
    CenterSample,
    CenterSampleThenEnd,
    CenterEnd,
    QuickCenter,
    RangeBegin,
    RangeEnd,
}

struct CalibWizard {
    kind: WizardKind,
    phase: WizardPhase,
    /// Center: 0 welcome, 1-4 corner steps, 5 completed.
    step: u8,
    pending: PendingCalib,
    message: String,
    started_write: bool,
    range_started: Option<Instant>,
    left_bins: [bool; 36],
    right_bins: [bool; 36],
    left_cycles: u8,
    right_cycles: u8,
}

impl CalibWizard {
    fn center() -> Self {
        Self {
            kind: WizardKind::Center,
            phase: WizardPhase::Welcome,
            step: 0,
            pending: PendingCalib::None,
            message: String::new(),
            started_write: false,
            range_started: None,
            left_bins: [false; 36],
            right_bins: [false; 36],
            left_cycles: 0,
            right_cycles: 0,
        }
    }

    fn range() -> Self {
        Self {
            kind: WizardKind::Range,
            phase: WizardPhase::Welcome,
            step: 0,
            pending: PendingCalib::None,
            message: String::new(),
            started_write: false,
            range_started: None,
            left_bins: [false; 36],
            right_bins: [false; 36],
            left_cycles: 0,
            right_cycles: 0,
        }
    }

    fn active(&self) -> bool {
        true
    }

    fn title(&self) -> &'static str {
        match (self.kind, self.phase) {
            (WizardKind::Center, WizardPhase::Welcome) => "Stick center calibration",
            (WizardKind::Center, WizardPhase::Success) => "Stick center calibration",
            (WizardKind::Center, _) => "Calibration in progress",
            (WizardKind::Range, _) => "Range calibration",
        }
    }

    fn center_instruction(&self) -> &'static str {
        match self.step {
            0 => "Welcome to the stick center-calibration wizard!",
            1 => "Please move both sticks to the top-left corner and release them.",
            2 => "Please move both sticks to the top-right corner and release them.",
            3 => "Please move both sticks to the bottom-left corner and release them.",
            4 => "Please move both sticks to the bottom-right corner and release them.",
            _ => "Calibration completed successfully!",
        }
    }

    fn range_progress(&self) -> f32 {
        let left_fill = self.left_bins.iter().filter(|b| **b).count() as f32 / 36.0;
        let right_fill = self.right_bins.iter().filter(|b| **b).count() as f32 / 36.0;
        let left = (self.left_cycles.min(4) as f32 / 4.0) * 50.0 + left_fill * (50.0 / 4.0);
        let right = (self.right_cycles.min(4) as f32 / 4.0) * 50.0 + right_fill * (50.0 / 4.0);
        (left.min(50.0) + right.min(50.0)).min(100.0)
    }

    fn observe_sticks(&mut self, input: &InputState) {
        observe_stick(&mut self.left_bins, &mut self.left_cycles, input.left.x, input.left.y);
        observe_stick(
            &mut self.right_bins,
            &mut self.right_cycles,
            input.right.x,
            input.right.y,
        );
    }

    fn range_done_unlocked(&self) -> bool {
        if self.range_progress() >= 100.0 {
            return true;
        }
        self.range_started
            .map(|t| t.elapsed() >= Duration::from_secs(15))
            .unwrap_or(false)
    }

    fn range_seconds_left(&self) -> u64 {
        let Some(start) = self.range_started else {
            return 15;
        };
        15u64.saturating_sub(start.elapsed().as_secs())
    }
}

fn observe_stick(bins: &mut [bool; 36], cycles: &mut u8, x: f32, y: f32) {
    let mag = (x * x + y * y).sqrt();
    if mag < 0.80 {
        return;
    }
    let mut ang = y.atan2(x);
    if ang < 0.0 {
        ang += std::f32::consts::TAU;
    }
    let idx = ((ang / std::f32::consts::TAU) * 36.0).floor() as usize % 36;
    bins[idx] = true;
    let filled = bins.iter().filter(|b| **b).count();
    if filled as f32 / 36.0 >= 0.95 {
        *cycles = cycles.saturating_add(1);
        *bins = [false; 36];
    }
}

pub struct DualSenseApp {
    worker: Worker,
    evt_rx: Receiver<Evt>,
    live: Arc<LiveInput>,
    devices: Vec<DetectedDevice>,
    selected: usize,
    connected: bool,
    device_name: String,
    model: Option<Model>,
    usb: bool,
    info: Option<SessionInfo>,
    nv: Option<NvStatus>,
    input: InputState,
    status: String,
    error: Option<String>,
    unsaved: bool,
    tab: Tab,
    confirm: Confirm,
    confirm_checked: bool,
    wizard: Option<CalibWizard>,
    finetune_edit: [u16; 12],
    show_extra: bool,
    controller_view: ControllerView,
    wizard_view: ControllerView,
}

impl DualSenseApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let (evt_tx, evt_rx) = mpsc::channel();
        let live = Arc::new(LiveInput::new());
        let worker = Worker::spawn(evt_tx, live.clone(), cc.egui_ctx.clone());
        worker.send(Cmd::Refresh);
        Self {
            worker,
            evt_rx,
            live,
            devices: Vec::new(),
            selected: 0,
            connected: false,
            device_name: String::new(),
            model: None,
            usb: true,
            info: None,
            nv: None,
            input: InputState::default(),
            status: "Connect a Sony controller over USB, then press Refresh.".into(),
            error: None,
            unsaved: false,
            tab: Tab::Live,
            confirm: Confirm::None,
            confirm_checked: false,
            wizard: None,
            finetune_edit: [0; 12],
            show_extra: false,
            controller_view: ControllerView::default(),
            wizard_view: ControllerView::default(),
        }
    }

    fn calibrating(&self) -> bool {
        self.wizard.as_ref().map(|w| w.active()).unwrap_or(false)
    }

    fn poll(&mut self) {
        self.input = self.live.snapshot();
        if let Some(wiz) = self.wizard.as_mut() {
            if wiz.kind == WizardKind::Range && wiz.phase == WizardPhase::Sampling {
                wiz.observe_sticks(&self.input);
            }
        }
        while let Ok(evt) = self.evt_rx.try_recv() {
            match evt {
                Evt::Devices(list) => {
                    self.devices = list;
                    if self.selected >= self.devices.len() {
                        self.selected = 0;
                    }
                    if self.devices.is_empty() {
                        self.status = "No supported Sony controller found.".into();
                    } else {
                        self.status = format!("Found {} controller(s).", self.devices.len());
                    }
                }
                Evt::Connected { name, model, usb } => {
                    self.connected = true;
                    self.device_name = name;
                    self.model = Some(model);
                    self.usb = usb;
                    self.error = None;
                    self.status = if usb {
                        "Connected over USB.".into()
                    } else {
                        "Connected over Bluetooth. Live view is available; calibration and NVS writes need USB, matching the original web app.".into()
                    };
                }
                Evt::Disconnected => {
                    self.connected = false;
                    self.info = None;
                    self.nv = None;
                    self.model = None;
                    self.unsaved = false;
                    if let Some(wiz) = self.wizard.as_mut() {
                        wiz.phase = WizardPhase::Failure;
                        wiz.pending = PendingCalib::None;
                        wiz.message = "Controller disconnected during calibration.".into();
                    }
                    self.status = "Disconnected.".into();
                }
                Evt::Info(info) => {
                    if let Some(ft) = info.finetune {
                        self.finetune_edit = ft;
                    }
                    if let Some(nv) = info.nv.clone() {
                        self.nv = Some(nv);
                    }
                    self.info = Some(info);
                }
                Evt::Nv(nv) => self.nv = Some(nv),
                Evt::Status(s) => {
                    self.status = s.clone();
                    self.error = None;
                    self.on_calib_status(true, s);
                }
                Evt::Error(e) => {
                    self.error = Some(e.clone());
                    self.on_calib_status(false, e);
                }
                Evt::Unsaved(v) => self.unsaved = v,
            }
        }
    }

    fn on_calib_status(&mut self, ok: bool, message: String) {
        let Some(wiz) = self.wizard.as_mut() else {
            return;
        };
        if wiz.pending == PendingCalib::None {
            return;
        }
        if !ok {
            wiz.phase = WizardPhase::Failure;
            wiz.pending = PendingCalib::None;
            wiz.message = message;
            return;
        }
        match wiz.pending {
            PendingCalib::CenterBegin => {
                wiz.pending = PendingCalib::None;
                wiz.phase = WizardPhase::Step;
                wiz.step = 1;
                wiz.started_write = true;
                wiz.message = "When the sticks are back in the center, press Continue.".into();
            }
            PendingCalib::CenterSample => {
                wiz.pending = PendingCalib::None;
                wiz.phase = WizardPhase::Step;
                wiz.step = wiz.step.saturating_add(1);
                wiz.message = "When the sticks are back in the center, press Continue.".into();
            }
            PendingCalib::CenterSampleThenEnd => {
                wiz.pending = PendingCalib::CenterEnd;
                self.worker.send(Cmd::CenterEnd);
                wiz.phase = WizardPhase::Busy;
                wiz.message = "Storing calibration...".into();
            }
            PendingCalib::CenterEnd | PendingCalib::QuickCenter => {
                wiz.pending = PendingCalib::None;
                wiz.phase = WizardPhase::Success;
                wiz.step = 5;
                wiz.message = "Calibration completed successfully! Have a nice day :)".into();
            }
            PendingCalib::RangeBegin => {
                wiz.pending = PendingCalib::None;
                wiz.phase = WizardPhase::Sampling;
                wiz.started_write = true;
                wiz.range_started = Some(Instant::now());
                wiz.message = "The controller is now sampling data!".into();
            }
            PendingCalib::RangeEnd => {
                wiz.pending = PendingCalib::None;
                wiz.phase = WizardPhase::Success;
                wiz.message = "Range calibration completed. Changes are in RAM only.".into();
            }
            PendingCalib::None => {}
        }
    }

    fn writes_allowed(&self) -> bool {
        self.connected
            && self.usb
            && self
                .info
                .as_ref()
                .map(|i| i.info.disable_bits == 0)
                .unwrap_or(true)
    }
}

impl eframe::App for DualSenseApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        if self.connected {
            ctx.request_repaint_after(Duration::from_millis(8));
        } else {
            ctx.request_repaint_after(Duration::from_millis(50));
        }

        let locked = self.calibrating();

        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.add_enabled_ui(!locked, |ui| {
                ui.horizontal(|ui| {
                    ui.heading("DualShock Tools");
                    ui.label(RichText::new("native Windows").weak());
                    ui.separator();
                    if ui.button("Refresh").clicked() {
                        self.worker.send(Cmd::Refresh);
                    }
                    if !self.connected {
                        egui::ComboBox::from_id_salt("devs")
                            .selected_text(self.devices.get(self.selected).map(|d| {
                                format!(
                                    "{} [{:04X}:{:04X}]",
                                    d.model.display_name(d.pid),
                                    d.vid,
                                    d.pid
                                )
                            }).unwrap_or_else(|| "No device".into()))
                            .show_ui(ui, |ui| {
                                for (i, d) in self.devices.iter().enumerate() {
                                    ui.selectable_value(
                                        &mut self.selected,
                                        i,
                                        format!("{}  {}", d.model.display_name(d.pid), d.path),
                                    );
                                }
                            });
                        if ui
                            .add_enabled(!self.devices.is_empty(), egui::Button::new("Connect"))
                            .clicked()
                        {
                            if let Some(dev) = self.devices.get(self.selected).cloned() {
                                self.worker.send(Cmd::Connect(dev));
                            }
                        }
                    } else if ui.button("Disconnect").clicked() {
                        self.worker.send(Cmd::Disconnect);
                    }
                });
            });
            if locked {
                ui.colored_label(
                    Color32::YELLOW,
                    "Calibration is running. Other controls are disabled until it finishes or you cancel.",
                );
            }
            if self.connected {
                ui.horizontal(|ui| {
                    ui.label(&self.device_name);
                    ui.label(if self.usb { "USB" } else { "Bluetooth" });
                    if let Some(nv) = &self.nv {
                        ui.label(format!("NVS: {}", nv.label()));
                    }
                    ui.label(format!(
                        "Battery: {}%{}",
                        self.input.battery.charge_level,
                        if self.input.battery.is_charging { " charging" } else { "" }
                    ));
                    if self.unsaved {
                        ui.colored_label(Color32::YELLOW, "Unsaved calibration in RAM");
                    }
                });
            }
        });

        egui::TopBottomPanel::bottom("bottom").show(ctx, |ui| {
            if let Some(err) = &self.error {
                ui.colored_label(Color32::LIGHT_RED, err);
            }
            ui.label(&self.status);
            ui.label(
                RichText::new("Based on DualShock Tools (MIT, the_al). Writes can permanently change controller flash.")
                    .small()
                    .weak(),
            );
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_enabled_ui(!locked, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.tab, Tab::Live, "Live input");
                    ui.selectable_value(&mut self.tab, Tab::Info, "Controller info");
                    ui.selectable_value(&mut self.tab, Tab::Calibrate, "Calibration");
                    ui.selectable_value(&mut self.tab, Tab::Advanced, "Advanced");
                });
            });
            ui.separator();
            match self.tab {
                Tab::Live => self.ui_live(ui),
                Tab::Info => self.ui_info(ui),
                Tab::Calibrate => self.ui_calib(ui),
                Tab::Advanced => self.ui_advanced(ui),
            }
        });

        self.ui_confirm(ctx);
        self.ui_wizard(ctx);
    }
}

impl DualSenseApp {
    fn ui_live(&mut self, ui: &mut egui::Ui) {
        if !self.connected {
            ui.label("Connect a controller to see live sticks and buttons.");
            return;
        }
        if let Some(model) = self.model {
            self.controller_view.show(ui, model, &self.input);
        }
        ui.horizontal(|ui| {
            draw_stick(ui, "Left", self.input.left.x, self.input.left.y);
            if self.model.map(|m| m.stick_count() == 2).unwrap_or(true) {
                draw_stick(ui, "Right", self.input.right.x, self.input.right.y);
            }
        });
        ui.label(format!(
            "L stick {:+.2} {:+.2}    R stick {:+.2} {:+.2}    L2 {}  R2 {}",
            self.input.left.x,
            self.input.left.y,
            self.input.right.x,
            self.input.right.y,
            self.input.l2,
            self.input.r2
        ));
        ui.horizontal_wrapped(|ui| {
            for (name, pressed) in &self.input.buttons {
                let text = if *pressed {
                    RichText::new(name).color(Color32::BLACK).background_color(Color32::LIGHT_BLUE)
                } else {
                    RichText::new(name).weak()
                };
                ui.label(text);
            }
        });
        self.ui_touchpad(ui);
        if self.model.map(|m| m.is_edge()).unwrap_or(false) {
            ui.label(format!(
                "Trigger stops  L2={}  R2={}",
                self.input.l2_stop, self.input.r2_stop
            ));
        }
        ui.label(format!(
            "Gyro {:6.1} {:6.1} {:6.1}    Accel {:5.2} {:5.2} {:5.2}",
            self.input.gyro[0],
            self.input.gyro[1],
            self.input.gyro[2],
            self.input.accel[0],
            self.input.accel[1],
            self.input.accel[2]
        ));
        let link = match self.input.link {
            Link::Usb => "USB report",
            Link::Bluetooth => "Bluetooth report",
            Link::Unknown => "unknown report",
        };
        ui.label(RichText::new(link).weak());
    }

    fn ui_touchpad(&self, ui: &mut egui::Ui) {
        ui.separator();
        ui.heading("Touchpad");
        let click = self.input.touchpad_clicked();
        ui.label(format!(
            "Click: {}",
            if click { "pressed" } else { "released" }
        ));
        ui.horizontal(|ui| {
            draw_touchpad(ui, &self.input);
            ui.vertical(|ui| {
                for (i, pt) in self.input.touch.iter().enumerate() {
                    if pt.active {
                        ui.label(format!(
                            "Finger {}: active  id {}  x {}  y {}",
                            i + 1,
                            pt.id,
                            pt.x,
                            pt.y
                        ));
                    } else {
                        ui.label(format!("Finger {}: inactive", i + 1));
                    }
                }
                ui.label(
                    RichText::new(format!(
                        "Raw range 0–{} × 0–{}",
                        TOUCH_RAW_W, TOUCH_RAW_H
                    ))
                    .weak(),
                );
            });
        });
    }

    fn ui_info(&mut self, ui: &mut egui::Ui) {
        ui.add_enabled_ui(!self.calibrating(), |ui| {
            ui.horizontal(|ui| {
                if ui.add_enabled(self.connected, egui::Button::new("Reload info")).clicked() {
                    self.worker.send(Cmd::ReadInfo);
                }
                ui.checkbox(&mut self.show_extra, "Show extra fields");
            });
        });
        let Some(info) = &self.info else {
            ui.label("No info loaded.");
            return;
        };
        if info.info.is_clone {
            ui.colored_label(Color32::LIGHT_RED, "This device looks like a clone. Calibration is disabled.");
        }
        if info.info.outdated_firmware {
            ui.colored_label(Color32::YELLOW, "Firmware looks outdated (2020/2021). Update before calibrating.");
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("info").striped(true).show(ui, |ui| {
                for item in &info.info.items {
                    if item.extra && !self.show_extra {
                        continue;
                    }
                    ui.label(&item.key);
                    if item.danger {
                        ui.colored_label(Color32::LIGHT_RED, &item.value);
                    } else {
                        ui.label(&item.value);
                    }
                    ui.end_row();
                }
            });
            if let Some(ft) = info.finetune {
                ui.separator();
                ui.label("In-memory stick finetune (read-only view):");
                ui.monospace(format!("{ft:?}"));
            }
        });
    }

    fn ui_calib(&mut self, ui: &mut egui::Ui) {
        ui.label("Calibration writes to RAM first. Unplug the controller to undo. Permanent save writes flash.");
        ui.label("Keep the battery connected and the cable seated. A disconnect during permanent save can brick the controller.");
        if !self.usb && self.connected {
            ui.colored_label(Color32::YELLOW, "Bluetooth is live-view only. Plug in USB to calibrate.");
        }
        let allowed = self.writes_allowed() && !self.calibrating();
        ui.add_enabled_ui(allowed, |ui| {
            ui.group(|ui| {
                ui.heading("Stick center");
                ui.label("Opens the center-calibration wizard: four stick-release steps, then store in RAM.");
                if ui.button("Open center calibration wizard").clicked() {
                    self.wizard = Some(CalibWizard::center());
                    self.tab = Tab::Calibrate;
                }
            });
            ui.group(|ui| {
                ui.heading("Stick range");
                ui.label("Opens the range-calibration wizard. Rotate each stick around the rim while the controller samples.");
                if ui.button("Open range calibration wizard").clicked() {
                    self.wizard = Some(CalibWizard::range());
                    self.tab = Tab::Calibrate;
                }
            });
            ui.group(|ui| {
                ui.heading("Save permanently");
                ui.label("This unlocks NVS and locks it again, matching the original Save changes action.");
                ui.label("Calibration results stay temporary (RAM) until you save. Unplug to discard RAM changes.");
                if ui
                    .add_enabled(self.unsaved, egui::Button::new("Save changes permanently"))
                    .clicked()
                {
                    self.confirm = Confirm::SavePermanent;
                    self.confirm_checked = false;
                }
            });
        });
        if self.model.map(|m| m.supports_finetune()).unwrap_or(false) {
            ui.add_enabled_ui(allowed, |ui| {
                ui.group(|ui| {
                    ui.heading("Finetune (RAM)");
                    ui.label("Twelve little-endian values: LL LT RL RT LR LB RR RB LX LY RX RY");
                    ui.horizontal_wrapped(|ui| {
                        for (i, v) in self.finetune_edit.iter_mut().enumerate() {
                            ui.add(egui::DragValue::new(v).prefix(format!("{i}:")));
                        }
                    });
                    if ui.button("Write finetune to RAM").clicked() {
                        self.confirm = Confirm::Finetune;
                        self.confirm_checked = false;
                    }
                });
            });
        }
    }

    fn ui_advanced(&mut self, ui: &mut egui::Ui) {
        ui.add_enabled_ui(!self.calibrating(), |ui| {
            ui.label("These commands match the original debug buttons. Permanent writes need confirmation.");
            ui.horizontal(|ui| {
                if ui.add_enabled(self.connected, egui::Button::new("Query NVS status")).clicked() {
                    self.worker.send(Cmd::QueryNv);
                }
                if ui
                    .add_enabled(self.writes_allowed(), egui::Button::new("NVS unlock"))
                    .clicked()
                {
                    self.confirm = Confirm::NvsUnlock;
                    self.confirm_checked = false;
                }
                if ui
                    .add_enabled(self.writes_allowed(), egui::Button::new("NVS lock"))
                    .clicked()
                {
                    self.worker.send(Cmd::NvsLock);
                }
                if ui
                    .add_enabled(self.writes_allowed(), egui::Button::new("Reboot controller"))
                    .clicked()
                {
                    self.confirm = Confirm::Reset;
                    self.confirm_checked = false;
                }
            });
            if let Some(nv) = &self.nv {
                ui.label(format!(
                    "NVS {}  locked={:?}  code={}  raw={:?}",
                    nv.label(),
                    nv.locked,
                    nv.code,
                    nv.raw
                ));
            }
        });
    }

    fn ui_confirm(&mut self, ctx: &egui::Context) {
        if self.confirm == Confirm::None || self.calibrating() {
            return;
        }
        let (title, body, permanent) = match self.confirm {
            Confirm::SavePermanent => (
                "Save permanently?",
                "This writes calibration to controller flash. If the cable disconnects during the write, the controller can be bricked. Keep the battery connected.",
                true,
            ),
            Confirm::NvsUnlock => (
                "Unlock NVS?",
                "Unlocking NVS allows permanent flash writes. Leave it locked unless you intend to save.",
                true,
            ),
            Confirm::Reset => (
                "Reboot controller?",
                "Unsaved RAM calibration will be lost.",
                false,
            ),
            Confirm::Finetune => (
                "Write finetune values?",
                "This writes stick finetune values to RAM. Save permanently afterwards if you want them to survive a reboot.",
                false,
            ),
            Confirm::None => return,
        };
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                ui.label(body);
                if permanent {
                    ui.checkbox(
                        &mut self.confirm_checked,
                        "I understand this writes to the controller and can be permanent.",
                    );
                } else {
                    self.confirm_checked = true;
                }
                ui.horizontal(|ui| {
                    if ui.button("Cancel").clicked() {
                        self.confirm = Confirm::None;
                    }
                    if ui
                        .add_enabled(self.confirm_checked, egui::Button::new("Confirm"))
                        .clicked()
                    {
                        match self.confirm {
                            Confirm::SavePermanent => self.worker.send(Cmd::SavePermanent),
                            Confirm::NvsUnlock => self.worker.send(Cmd::NvsUnlock),
                            Confirm::Reset => self.worker.send(Cmd::Reset),
                            Confirm::Finetune => {
                                self.worker.send(Cmd::WriteFinetune(self.finetune_edit));
                            }
                            Confirm::None => {}
                        }
                        self.confirm = Confirm::None;
                    }
                });
            });
    }

    fn ui_wizard(&mut self, ctx: &egui::Context) {
        let Some(kind) = self.wizard.as_ref().map(|w| w.kind) else {
            return;
        };
        let title = self.wizard.as_ref().map(|w| w.title()).unwrap_or("Calibration");
        let mut close = false;
        let mut start_center = false;
        let mut start_quick = false;
        let mut continue_center = false;
        let mut start_range = false;
        let mut finish_range = false;
        let mut cancel = false;

        egui::Window::new(title)
            .collapsible(false)
            .resizable(true)
            .default_width(720.0)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let wiz = self.wizard.as_ref().unwrap();
                ui.colored_label(Color32::LIGHT_BLUE, RichText::new(wiz.title()).heading());
                ui.label("These changes are temporary (RAM). They are not saved permanently until you use Save changes permanently. Unplug to revert RAM changes.");
                ui.separator();

                match wiz.kind {
                    WizardKind::Center => {
                        let step_label = match wiz.phase {
                            WizardPhase::Welcome => "Welcome".to_string(),
                            WizardPhase::Success => "Completed".to_string(),
                            WizardPhase::Failure => "Failed".to_string(),
                            WizardPhase::Cancelled => "Cancelled".to_string(),
                            _ => format!("Step {} of 4", wiz.step.max(1).min(4)),
                        };
                        ui.label(RichText::new(step_label).strong());
                        let progress = match wiz.phase {
                            WizardPhase::Welcome => 0.0,
                            WizardPhase::Success => 1.0,
                            _ => (wiz.step.min(4) as f32) / 4.0,
                        };
                        ui.add(egui::ProgressBar::new(progress).show_percentage());
                        ui.add_space(6.0);
                        match wiz.phase {
                            WizardPhase::Welcome => {
                                ui.label("This tool will guide you in re-centering the analog sticks of your controller. It consists of four steps: you will be asked to move both sticks in a direction and release them.");
                                ui.label("Press Start to begin calibration. You can cancel before or during the wizard. If you cancel after Start, unplug the controller to discard any partial RAM calibration.");
                                ui.label(RichText::new("Press Start to begin calibration.").strong());
                            }
                            WizardPhase::Busy => {
                                ui.label(&wiz.message);
                                ui.spinner();
                            }
                            WizardPhase::Step => {
                                ui.label(RichText::new(wiz.center_instruction()).strong());
                                ui.label("When the sticks are back in the center, press Continue.");
                            }
                            WizardPhase::Success => {
                                ui.colored_label(Color32::LIGHT_GREEN, "Calibration completed successfully!");
                                ui.label("Have a nice day :)");
                                ui.label("Result: success. Stored in RAM only, not flash.");
                            }
                            WizardPhase::Failure => {
                                ui.colored_label(Color32::LIGHT_RED, "Calibration failed.");
                                ui.label(&wiz.message);
                                ui.label("Result: failure. Unplug the controller if a partial RAM calibration may have started.");
                            }
                            WizardPhase::Cancelled => {
                                ui.colored_label(Color32::YELLOW, "Calibration cancelled.");
                                ui.label("If calibration had already started, unplug the controller to revert RAM changes.");
                            }
                            WizardPhase::Sampling => {}
                        }
                    }
                    WizardKind::Range => {
                        ui.label(RichText::new("Step 1 of 1").strong());
                        match wiz.phase {
                            WizardPhase::Welcome => {
                                ui.label("Range calibration measures the full stick travel.");
                                ui.label("After Start, rotate the sticks slowly at least 2 times in one direction and 2 times in the other direction to cover the whole range.");
                                ui.label("Changes stay in RAM until you save permanently.");
                            }
                            WizardPhase::Busy => {
                                ui.label(&wiz.message);
                                ui.spinner();
                            }
                            WizardPhase::Sampling => {
                                ui.colored_label(Color32::YELLOW, RichText::new("The controller is now sampling data!").strong());
                                ui.label("Rotate the sticks slowly at least 2 times in one direction and 2 times in the other direction to cover the whole range.");
                                let progress = wiz.range_progress() / 100.0;
                                ui.add(egui::ProgressBar::new(progress).show_percentage());
                                ui.label(format!(
                                    "Progress: {:.0}% (L:{}/4, R:{}/4)",
                                    wiz.range_progress(),
                                    wiz.left_cycles.min(4),
                                    wiz.right_cycles.min(4)
                                ));
                                ui.label("Keep rotating the sticks even if you see no progress!");
                                if !wiz.range_done_unlocked() {
                                    ui.label(format!(
                                        "The Done button will unlock after at most 15 seconds ({} s left). If you press Done without rotating the sticks, the calibration will be incomplete and you will need to repeat it.",
                                        wiz.range_seconds_left()
                                    ));
                                }
                            }
                            WizardPhase::Success => {
                                ui.colored_label(Color32::LIGHT_GREEN, "Range calibration completed successfully!");
                                ui.label("Result: success. Stored in RAM only, not flash.");
                            }
                            WizardPhase::Failure => {
                                ui.colored_label(Color32::LIGHT_RED, "Range calibration failed.");
                                ui.label(&wiz.message);
                            }
                            WizardPhase::Cancelled => {
                                ui.colored_label(Color32::YELLOW, "Range calibration cancelled.");
                                ui.label("Unplug the controller to revert RAM changes if sampling had started.");
                            }
                            WizardPhase::Step => {}
                        }
                    }
                }

                ui.separator();
                ui.label("Live sticks");
                ui.horizontal(|ui| {
                    draw_stick(ui, "Left", self.input.left.x, self.input.left.y);
                    if self.model.map(|m| m.stick_count() == 2).unwrap_or(true) {
                        draw_stick(ui, "Right", self.input.right.x, self.input.right.y);
                    }
                    ui.vertical(|ui| {
                        ui.monospace(format!("LX: {:+.2}", self.input.left.x));
                        ui.monospace(format!("LY: {:+.2}", self.input.left.y));
                        ui.monospace(format!("RX: {:+.2}", self.input.right.x));
                        ui.monospace(format!("RY: {:+.2}", self.input.right.y));
                    });
                });
                if let Some(model) = self.model {
                    self.wizard_view.show(ui, model, &self.input);
                }

                ui.separator();
                ui.horizontal(|ui| {
                    let phase = self.wizard.as_ref().unwrap().phase;
                    let pending = self.wizard.as_ref().unwrap().pending;
                    let busy = phase == WizardPhase::Busy || pending != PendingCalib::None;
                    if matches!(phase, WizardPhase::Welcome | WizardPhase::Step | WizardPhase::Sampling | WizardPhase::Busy) {
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    }
                    match (kind, phase) {
                        (WizardKind::Center, WizardPhase::Welcome) => {
                            if ui.add_enabled(!busy && self.writes_allowed(), egui::Button::new("Quick calibrate")).clicked() {
                                start_quick = true;
                            }
                            if ui.add_enabled(!busy && self.writes_allowed(), egui::Button::new("Start")).clicked() {
                                start_center = true;
                            }
                        }
                        (WizardKind::Center, WizardPhase::Step) => {
                            if ui.add_enabled(!busy, egui::Button::new("Continue")).clicked() {
                                continue_center = true;
                            }
                        }
                        (WizardKind::Range, WizardPhase::Welcome) => {
                            if ui.add_enabled(!busy && self.writes_allowed(), egui::Button::new("Start")).clicked() {
                                start_range = true;
                            }
                        }
                        (WizardKind::Range, WizardPhase::Sampling) => {
                            let unlocked = self.wizard.as_ref().unwrap().range_done_unlocked();
                            let label = if unlocked {
                                "Done".to_string()
                            } else {
                                format!("Done ({})", self.wizard.as_ref().unwrap().range_seconds_left())
                            };
                            if ui.add_enabled(!busy && unlocked, egui::Button::new(label)).clicked() {
                                finish_range = true;
                            }
                        }
                        (_, WizardPhase::Success | WizardPhase::Failure | WizardPhase::Cancelled) => {
                            if ui.button("Close").clicked() {
                                close = true;
                            }
                        }
                        _ => {}
                    }
                });
            });

        if start_center {
            if let Some(wiz) = self.wizard.as_mut() {
                wiz.phase = WizardPhase::Busy;
                wiz.pending = PendingCalib::CenterBegin;
                wiz.message = "Initializing...".into();
            }
            self.worker.send(Cmd::CenterBegin);
        }
        if start_quick {
            if let Some(wiz) = self.wizard.as_mut() {
                wiz.phase = WizardPhase::Busy;
                wiz.pending = PendingCalib::QuickCenter;
                wiz.message = "Recentering the controller sticks. Please do not close this window and do not disconnect your controller.".into();
            }
            self.worker.send(Cmd::QuickCenter);
        }
        if continue_center {
            let step = self.wizard.as_ref().map(|w| w.step).unwrap_or(0);
            if let Some(wiz) = self.wizard.as_mut() {
                wiz.phase = WizardPhase::Busy;
                wiz.message = "Sampling...".into();
                if step >= 4 {
                    wiz.pending = PendingCalib::CenterSampleThenEnd;
                } else {
                    wiz.pending = PendingCalib::CenterSample;
                }
            }
            self.worker.send(Cmd::CenterSample);
        }
        if start_range {
            if let Some(wiz) = self.wizard.as_mut() {
                wiz.phase = WizardPhase::Busy;
                wiz.pending = PendingCalib::RangeBegin;
                wiz.message = "Starting range calibration...".into();
            }
            self.worker.send(Cmd::RangeBegin);
        }
        if finish_range {
            if let Some(wiz) = self.wizard.as_mut() {
                wiz.phase = WizardPhase::Busy;
                wiz.pending = PendingCalib::RangeEnd;
                wiz.message = "Storing range calibration...".into();
            }
            self.worker.send(Cmd::RangeEnd);
        }
        if cancel {
            let sampling = self
                .wizard
                .as_ref()
                .map(|w| w.kind == WizardKind::Range && w.started_write)
                .unwrap_or(false);
            if sampling {
                self.worker.send(Cmd::RangeEnd);
            }
            if let Some(wiz) = self.wizard.as_mut() {
                wiz.phase = WizardPhase::Cancelled;
                wiz.pending = PendingCalib::None;
                wiz.message = "Cancelled.".into();
            }
        }
        if close {
            self.wizard = None;
        }
    }
}

fn draw_stick(ui: &mut egui::Ui, label: &str, x: f32, y: f32) {
    ui.vertical(|ui| {
        ui.label(label);
        let size = Vec2::splat(160.0);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let painter = ui.painter_at(rect);
        let c = rect.center();
        let r = 70.0;
        painter.circle_stroke(c, r, Stroke::new(1.5_f32, Color32::GRAY));
        painter.line_segment(
            [egui::pos2(c.x - r, c.y), egui::pos2(c.x + r, c.y)],
            Stroke::new(1.0_f32, Color32::DARK_GRAY),
        );
        painter.line_segment(
            [egui::pos2(c.x, c.y - r), egui::pos2(c.x, c.y + r)],
            Stroke::new(1.0_f32, Color32::DARK_GRAY),
        );
        let px = c.x + x * r;
        let py = c.y + y * r;
        painter.circle_filled(egui::pos2(px, py), 6.0, Color32::LIGHT_BLUE);
    });
}

fn draw_touchpad(ui: &mut egui::Ui, input: &InputState) {
    let size = Vec2::new(240.0, 118.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);
    let fill = if input.touchpad_clicked() {
        Color32::from_rgb(0, 180, 80)
    } else {
        Color32::from_rgb(40, 44, 52)
    };
    painter.rect_filled(rect, 6.0, fill);
    painter.rect_stroke(rect, 6.0, Stroke::new(1.5_f32, Color32::GRAY));
    let colors = [Color32::from_rgb(33, 150, 243), Color32::from_rgb(233, 30, 99)];
    for (i, pt) in input.touch.iter().enumerate() {
        if !pt.active {
            continue;
        }
        let x = rect.left() + (pt.x as f32 / TOUCH_RAW_W as f32) * rect.width();
        let y = rect.top() + (pt.y as f32 / TOUCH_RAW_H as f32) * rect.height();
        painter.circle_filled(egui::pos2(x, y), 8.0, colors[i]);
    }
}
