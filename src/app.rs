use crate::controller_view::ControllerView;
use dualshock_tools::device::{Session, SessionInfo};
use dualshock_tools::diag;
use dualshock_tools::hid::{enumerate, open_detected, DetectedDevice, NativeDevice};
use dualshock_tools::protocol::input::{parse_input, InputState, Link, TOUCH_RAW_H, TOUCH_RAW_W};
use dualshock_tools::protocol::nvs::NvStatus;
use dualshock_tools::protocol::Model;
use dualshock_tools::report_pdf;
use dualshock_tools::reveal;
use dualshock_tools::service_log::{
    blank_record, collect_circularity, identity_from_info, measurement, service_dir,
    ControllerIdentity, ServiceLog, StickMeasurement, CIRCULARITY_BINS,
};
use eframe::egui::{self, Color32, RichText, Sense, Stroke, Vec2};
use std::path::PathBuf;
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
        pid: u16,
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
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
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
                        pid: dev.pid,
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
    History,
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
        observe_stick(
            &mut self.left_bins,
            &mut self.left_cycles,
            input.left.x,
            input.left.y,
        );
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
    pid: u16,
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
    window_fitted: bool,
    cross_down: bool,
    cross_wait_release: bool,
    preview: bool,
    service_log: Option<ServiceLog>,
    log_warning: Option<String>,
    history_selected: Option<String>,
    logged_connection: bool,
    pending_before: Option<StickMeasurement>,
    pending_calibration: Option<String>,
    left_circ: [f32; CIRCULARITY_BINS],
    right_circ: [f32; CIRCULARITY_BINS],
    show_about: bool,
    show_settings: bool,
    settings: crate::ui_settings::UiSettings,
    last_report_path: Option<PathBuf>,
    show_export_dialog: bool,
}

impl DualSenseApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_ui_style(&cc.egui_ctx);
        let (evt_tx, evt_rx) = mpsc::channel();
        let live = Arc::new(LiveInput::new());
        let worker = Worker::spawn(evt_tx, live.clone(), cc.egui_ctx.clone());
        worker.send(Cmd::Refresh);
        let mut app = Self {
            worker,
            evt_rx,
            live,
            devices: Vec::new(),
            selected: 0,
            connected: false,
            device_name: String::new(),
            model: None,
            pid: 0,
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
            window_fitted: false,
            cross_down: false,
            cross_wait_release: false,
            preview: false,
            service_log: None,
            log_warning: None,
            history_selected: None,
            logged_connection: false,
            pending_before: None,
            pending_calibration: None,
            left_circ: [0.0; CIRCULARITY_BINS],
            right_circ: [0.0; CIRCULARITY_BINS],
            show_about: false,
            show_settings: false,
            settings: crate::ui_settings::load(),
            last_report_path: None,
            show_export_dialog: false,
        };
        app.open_service_log();
        app.apply_preview_if_requested();
        app
    }

    fn apply_preview_if_requested(&mut self) {
        let Ok(mode) = std::env::var("DUALSHOCK_TOOLS_PREVIEW") else {
            return;
        };
        self.preview = true;
        self.connected = true;
        self.usb = true;
        self.model = Some(Model::Ds4);
        self.device_name = "Sony DualShock 4 V2 preview".into();
        self.input.left.x = -0.15;
        self.input.left.y = 0.10;
        self.input.right.x = 0.20;
        self.input.right.y = -0.05;
        self.tab = Tab::Calibrate;
        match mode.as_str() {
            "range" => {
                let mut wiz = CalibWizard::range();
                wiz.phase = WizardPhase::Sampling;
                wiz.started_write = true;
                wiz.range_started = Some(Instant::now());
                for bin in 0..14 {
                    wiz.left_bins[bin] = true;
                }
                for bin in 8..20 {
                    wiz.right_bins[bin] = true;
                }
                self.input.left.x = 0.92;
                self.input.left.y = 0.05;
                self.input.right.x = -0.10;
                self.input.right.y = -0.90;
                self.wizard = Some(wiz);
                self.arm_cross_gate();
                self.status = "Preview: range calibration wizard.".into();
            }
            "live" => {
                self.tab = Tab::Live;
                self.status = "Preview: live input.".into();
            }
            "calib" => {
                self.tab = Tab::Calibrate;
                self.unsaved = true;
                self.status = "Preview: calibration tab.".into();
            }
            "history" => {
                self.tab = Tab::History;
                self.seed_preview_history();
                self.status = "Preview: service history.".into();
            }
            _ => {
                let mut wiz = CalibWizard::center();
                wiz.phase = WizardPhase::Step;
                wiz.step = 1;
                wiz.started_write = true;
                self.wizard = Some(wiz);
                self.arm_cross_gate();
                self.status = "Preview: center calibration wizard.".into();
            }
        }
    }

    fn calibrating(&self) -> bool {
        self.wizard.as_ref().map(|w| w.active()).unwrap_or(false)
    }

    fn poll(&mut self) {
        if !self.preview {
            self.input = self.live.snapshot();
        }
        if self.connected {
            collect_circularity(&mut self.left_circ, self.input.left.x, self.input.left.y);
            collect_circularity(&mut self.right_circ, self.input.right.x, self.input.right.y);
        }
        if let Some(wiz) = self.wizard.as_mut() {
            if wiz.kind == WizardKind::Range && wiz.phase == WizardPhase::Sampling {
                wiz.observe_sticks(&self.input);
            }
        }
        while let Ok(evt) = self.evt_rx.try_recv() {
            if self.preview {
                continue;
            }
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
                Evt::Connected {
                    name,
                    model,
                    pid,
                    usb,
                } => {
                    self.connected = true;
                    self.device_name = name;
                    self.model = Some(model);
                    self.pid = pid;
                    self.usb = usb;
                    self.logged_connection = false;
                    self.left_circ = [0.0; CIRCULARITY_BINS];
                    self.right_circ = [0.0; CIRCULARITY_BINS];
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
                    if self.wizard.is_some() {
                        self.finish_calibration_log(
                            false,
                            Some("Controller disconnected during calibration.".into()),
                        );
                    }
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
                    self.log_connect_if_needed();
                }
                Evt::Nv(nv) => self.nv = Some(nv),
                Evt::Status(s) => {
                    self.status = s.clone();
                    self.error = None;
                    if s == "Changes saved permanently." {
                        self.log_permanent_save(true, None);
                    }
                    self.on_calib_status(true, s);
                }
                Evt::Error(e) => {
                    self.error = Some(e.clone());
                    if self.pending_calibration.is_some() {
                        self.finish_calibration_log(false, Some(e.clone()));
                    } else if e.contains("save") || e.contains("NVS") || e.contains("flash") {
                        self.log_permanent_save(false, Some(e.clone()));
                    }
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
                self.finish_calibration_log(true, None);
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
                self.finish_calibration_log(true, None);
            }
            PendingCalib::None => {}
        }
    }

    fn open_service_log(&mut self) {
        match service_dir().and_then(|dir| ServiceLog::open(&dir)) {
            Ok(log) => {
                if let Some(warning) = log.chain().warning.clone() {
                    self.log_warning = Some(warning);
                }
                self.service_log = Some(log);
            }
            Err(e) => {
                self.log_warning = Some(format!("Service log unavailable: {e}"));
            }
        }
    }

    fn current_identity(&self) -> ControllerIdentity {
        let model = self.model.unwrap_or(Model::Ds4);
        if let Some(info) = &self.info {
            identity_from_info(model, self.pid, self.usb, &info.info)
        } else {
            identity_from_info(model, self.pid, self.usb, &Default::default())
        }
    }

    fn current_measurement(&self) -> StickMeasurement {
        let right = self
            .model
            .map(|m| m.stick_count() == 2)
            .unwrap_or(true)
            .then_some((self.input.right.x, self.input.right.y));
        measurement(
            (self.input.left.x, self.input.left.y),
            right,
            &self.left_circ,
            &self.right_circ,
        )
    }

    fn append_log(&mut self, record: dualshock_tools::service_log::LogRecord) {
        if self.preview {
            return;
        }
        let Some(log) = self.service_log.as_mut() else {
            return;
        };
        if let Err(e) = log.append(record) {
            self.log_warning = Some(e);
        }
    }

    fn log_connect_if_needed(&mut self) {
        if self.logged_connection || self.preview {
            return;
        }
        self.logged_connection = true;
        let record = blank_record("connect", self.current_identity());
        self.append_log(record);
    }

    fn begin_calibration_log(&mut self, kind: &str) {
        self.pending_calibration = Some(kind.into());
        self.pending_before = Some(self.current_measurement());
        if kind == "range" {
            self.left_circ = [0.0; CIRCULARITY_BINS];
            self.right_circ = [0.0; CIRCULARITY_BINS];
        }
    }

    fn finish_calibration_log(&mut self, ok: bool, error: Option<String>) {
        let Some(kind) = self.pending_calibration.take() else {
            return;
        };
        let mut record = blank_record("calibration", self.current_identity());
        record.calibration = Some(kind);
        record.storage = Some("ram".into());
        record.result = Some(
            if ok {
                "ok"
            } else if error.as_deref() == Some("cancelled") {
                "cancelled"
            } else {
                "error"
            }
            .into(),
        );
        record.error = error;
        record.before = self.pending_before.take();
        record.after = Some(self.current_measurement());
        self.append_log(record);
    }

    fn log_permanent_save(&mut self, ok: bool, error: Option<String>) {
        let mut record = blank_record("save", self.current_identity());
        record.storage = Some("nvs".into());
        record.result = Some(if ok { "ok" } else { "error" }.into());
        record.error = error;
        record.after = Some(self.current_measurement());
        self.append_log(record);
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
        self.fit_window_to_monitor(ctx);
        self.poll();
        self.handle_ui_scale_shortcuts(ctx);
        ctx.set_zoom_factor(self.settings.ui_scale);
        log_scale_once(ctx);
        if self.connected {
            ctx.request_repaint_after(Duration::from_millis(8));
        } else {
            ctx.request_repaint_after(Duration::from_millis(50));
        }

        let locked = self.calibrating();

        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.add_enabled_ui(!locked, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.heading("DualShock Tools");
                    ui.label(RichText::new(env!("CARGO_PKG_VERSION")).weak());
                    ui.label(RichText::new("native Windows").weak());
                    ui.separator();
                    if ui.button("About").clicked() {
                        self.show_about = true;
                    }
                    if ui.button("Settings").clicked() {
                        self.show_settings = true;
                    }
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
                    warn_color(ui),
                    "Calibration is running. Other controls are disabled until it finishes or you cancel.",
                );
            }
            if let Some(warning) = &self.log_warning {
                ui.colored_label(error_color(ui), warning);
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
                        ui.colored_label(warn_color(ui), "Unsaved calibration in RAM");
                    }
                });
            }
        });

        egui::TopBottomPanel::bottom("bottom").show(ctx, |ui| {
            if let Some(err) = &self.error {
                ui.colored_label(error_color(ui), err);
            }
            ui.horizontal(|ui| {
                ui.label(&self.status);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    self.ui_scale_footer(ui);
                });
            });
            ui.label(
                RichText::new("Based on DualShock Tools (MIT, the_al). Writes can permanently change controller flash.")
                    .small()
                    .weak(),
            );
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.add_enabled_ui(!locked, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.selectable_value(&mut self.tab, Tab::Live, "Live input");
                    ui.selectable_value(&mut self.tab, Tab::Info, "Controller info");
                    ui.selectable_value(&mut self.tab, Tab::Calibrate, "Calibration");
                    ui.selectable_value(&mut self.tab, Tab::Advanced, "Advanced");
                    ui.selectable_value(&mut self.tab, Tab::History, "History");
                });
            });
            ui.separator();
            egui::ScrollArea::both()
                .id_salt("main-scroll")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                .auto_shrink([false, false])
                .show(ui, |ui| match self.tab {
                    Tab::Live => self.ui_live(ui),
                    Tab::Info => self.ui_info(ui),
                    Tab::Calibrate => self.ui_calib(ui),
                    Tab::Advanced => self.ui_advanced(ui),
                    Tab::History => self.ui_history(ui),
                });
        });

        self.ui_confirm(ctx);
        self.ui_wizard(ctx);
        self.ui_about(ctx);
        self.ui_settings(ctx);
        self.ui_export_dialog(ctx);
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
                    RichText::new(name)
                        .color(Color32::BLACK)
                        .background_color(Color32::LIGHT_BLUE)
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
                    RichText::new(format!("Raw range 0–{} × 0–{}", TOUCH_RAW_W, TOUCH_RAW_H))
                        .weak(),
                );
            });
        });
    }

    fn ui_info(&mut self, ui: &mut egui::Ui) {
        ui.add_enabled_ui(!self.calibrating(), |ui| {
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(self.connected, egui::Button::new("Reload info"))
                    .clicked()
                {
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
            ui.colored_label(
                error_color(ui),
                "This device looks like a clone. Calibration is disabled.",
            );
        }
        if info.info.outdated_firmware {
            ui.colored_label(
                warn_color(ui),
                "Firmware looks outdated (2020/2021). Update before calibrating.",
            );
        }
        egui::Grid::new("info").striped(true).show(ui, |ui| {
            for item in &info.info.items {
                if item.extra && !self.show_extra {
                    continue;
                }
                ui.label(&item.key);
                if item.danger {
                    ui.colored_label(error_color(ui), &item.value);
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
    }

    fn ui_calib(&mut self, ui: &mut egui::Ui) {
        ui.label("Calibration writes to RAM first. Unplug the controller to undo. Permanent save writes flash.");
        ui.label("Keep the battery connected and the cable seated. A disconnect during permanent save can brick the controller.");
        if !self.usb && self.connected {
            ui.colored_label(
                warn_color(ui),
                "Bluetooth is live-view only. Plug in USB to calibrate.",
            );
        }
        let allowed = self.writes_allowed() && !self.calibrating();
        ui.add_enabled_ui(allowed, |ui| {
            if calib_card(
                ui,
                "center-card",
                "Stick center",
                "Opens the center-calibration wizard: four stick-release steps, then store in RAM.",
                "Open center calibration wizard",
                allowed,
            ) {
                self.wizard = Some(CalibWizard::center());
                self.arm_cross_gate();
                self.tab = Tab::Calibrate;
            }
            if calib_card(
                ui,
                "range-card",
                "Stick range",
                "Opens the range-calibration wizard. Rotate each stick around the rim while the controller samples.",
                "Open range calibration wizard",
                allowed,
            ) {
                self.wizard = Some(CalibWizard::range());
                self.arm_cross_gate();
                self.tab = Tab::Calibrate;
            }
            draw_flow_arrow(ui);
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

    fn seed_preview_history(&mut self) {
        let dir = std::env::temp_dir().join("dualshock-tools-preview-history");
        let _ = std::fs::remove_dir_all(&dir);
        let Ok(mut log) = ServiceLog::open(&dir) else {
            return;
        };
        let identity = ControllerIdentity {
            id: "11:22:33:44:55:66".into(),
            id_kind: "bluetooth_mac".into(),
            model: "Sony DualShock 4 V2".into(),
            pid: "0x09CC".into(),
            firmware: "May  1 2019".into(),
            board: "JDM-055".into(),
            connection: "USB".into(),
        };
        let _ = log.append(blank_record("connect", identity.clone()));
        let mut before_bins = [0.0f32; CIRCULARITY_BINS];
        let mut after_bins = [0.95f32; CIRCULARITY_BINS];
        after_bins[0] = 1.08;
        after_bins[12] = 0.91;
        for slot in before_bins.iter_mut() {
            *slot = 0.4;
        }
        let mut calibration = blank_record("calibration", identity.clone());
        calibration.calibration = Some("center".into());
        calibration.storage = Some("ram".into());
        calibration.result = Some("ok".into());
        calibration.before = Some(measurement(
            (-0.18, 0.11),
            Some((0.09, -0.07)),
            &before_bins,
            &before_bins,
        ));
        calibration.after = Some(measurement(
            (-0.01, 0.00),
            Some((0.00, 0.01)),
            &after_bins,
            &after_bins,
        ));
        let _ = log.append(calibration);
        let mut save = blank_record("save", identity.clone());
        save.storage = Some("nvs".into());
        save.result = Some("ok".into());
        let _ = log.append(save);
        self.history_selected = Some(identity.id);
        self.service_log = Some(log);
        self.log_warning = None;
    }

    fn ui_settings(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        let mut open = true;
        let mut changed = false;
        egui::Window::new("Settings")
            .collapsible(false)
            .resizable(false)
            .default_width(420.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label("UI font");
                for choice in [
                    crate::ui_settings::UiFontChoice::Inter,
                    crate::ui_settings::UiFontChoice::System,
                ] {
                    if ui
                        .radio_value(&mut self.settings.font, choice, choice.label())
                        .changed()
                    {
                        changed = true;
                    }
                }
                ui.label("Inter is embedded and OFL-licensed. System prefers Segoe UI Variable Text, then Segoe UI.");
                if ui.button("Close").clicked() {
                    self.show_settings = false;
                }
            });
        if !open {
            self.show_settings = false;
        }
        if changed {
            self.settings = self.settings.clone().clamped();
            crate::fonts::install(ctx, self.settings.font);
            if let Err(e) = crate::ui_settings::save(&self.settings) {
                self.error = Some(e);
            }
        }
    }

    fn handle_ui_scale_shortcuts(&mut self, ctx: &egui::Context) {
        use egui::gui_zoom::kb_shortcuts;
        let mut zoom_in = false;
        let mut zoom_out = false;
        let mut reset = false;
        ctx.input_mut(|input| {
            if input.consume_shortcut(&kb_shortcuts::ZOOM_RESET) {
                reset = true;
            } else if input.consume_shortcut(&kb_shortcuts::ZOOM_IN)
                || input.consume_shortcut(&kb_shortcuts::ZOOM_IN_SECONDARY)
            {
                zoom_in = true;
            } else if input.consume_shortcut(&kb_shortcuts::ZOOM_OUT) {
                zoom_out = true;
            }
        });
        if reset {
            self.settings.reset_zoom();
            self.persist_ui_scale(ctx);
        } else if zoom_in {
            self.settings.zoom_in();
            self.persist_ui_scale(ctx);
        } else if zoom_out {
            self.settings.zoom_out();
            self.persist_ui_scale(ctx);
        }
    }

    fn ui_scale_footer(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.x = 4.0;
        let at_max = self.settings.ui_scale >= crate::ui_settings::MAX_UI_SCALE;
        let at_min = self.settings.ui_scale <= crate::ui_settings::MIN_UI_SCALE;
        if ui
            .add_enabled(!at_max, egui::Button::new("+").small())
            .on_hover_text("Zoom in (Ctrl++)")
            .clicked()
        {
            self.settings.zoom_in();
            self.persist_ui_scale(ui.ctx());
        }
        let percent = (self.settings.ui_scale * 100.0).round();
        if ui
            .add(egui::Button::new(format!("{percent:.0}%")).small().frame(false))
            .on_hover_text("Reset UI scale to 100% (Ctrl+0)")
            .clicked()
        {
            self.settings.reset_zoom();
            self.persist_ui_scale(ui.ctx());
        }
        let mut slider_percent = percent;
        let slider = egui::Slider::new(&mut slider_percent, 90.0..=150.0)
            .show_value(false)
            .trailing_fill(true);
        if ui
            .add_sized([88.0, 16.0], slider)
            .on_hover_text("UI scale, 90% to 150%")
            .changed()
        {
            self.settings.set_ui_scale(slider_percent / 100.0);
            self.persist_ui_scale(ui.ctx());
        }
        if ui
            .add_enabled(!at_min, egui::Button::new("-").small())
            .on_hover_text("Zoom out (Ctrl+-)")
            .clicked()
        {
            self.settings.zoom_out();
            self.persist_ui_scale(ui.ctx());
        }
        ui.label(RichText::new("Scale").small().weak())
            .on_hover_text("UI scale. Ctrl++, Ctrl+-, Ctrl+0.");
    }

    fn persist_ui_scale(&mut self, ctx: &egui::Context) {
        self.settings = self.settings.clone().clamped();
        ctx.set_zoom_factor(self.settings.ui_scale);
        if let Err(e) = crate::ui_settings::save(&self.settings) {
            self.error = Some(e);
        }
    }

    fn ui_about(&mut self, ctx: &egui::Context) {
        if !self.show_about {
            return;
        }
        let mut open = true;
        egui::Window::new(format!("About DualShock Tools {}", env!("CARGO_PKG_VERSION")))
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
                ui.label("Native Windows app for DualShock 4, DualSense, DualSense Edge, and PS VR2 controllers.");
                ui.label("Based on DualShock Tools, Copyright (c) 2024 the_al, MIT License.");
                ui.label("This build stays on this computer and does not contact any server.");
                ui.label("Writes can permanently change controller flash. Use at your own risk.");
                if ui.button("Close").clicked() {
                    self.show_about = false;
                }
            });
        if !open {
            self.show_about = false;
        }
    }

    fn ui_history(&mut self, ui: &mut egui::Ui) {
        ui.label(
            "Local service log. Records stay in Documents\\DualShock Tools and are not uploaded.",
        );
        if let Some(log) = &self.service_log {
            ui.label(
                egui::RichText::new(format!("Log file: {}", log.path().display())).monospace(),
            );
            if !log.chain().ok {
                ui.colored_label(
                    error_color(ui),
                    log.chain()
                        .warning
                        .clone()
                        .unwrap_or_else(|| "Service log hash chain is broken.".into()),
                );
            } else {
                ui.label(format!(
                    "Hash chain verified ({} records).",
                    log.chain().records
                ));
            }
        } else if let Some(warning) = &self.log_warning {
            ui.colored_label(error_color(ui), warning);
            return;
        }
        let summaries = self
            .service_log
            .as_ref()
            .map(|log| log.summaries())
            .unwrap_or_default();
        if summaries.is_empty() {
            ui.label(
                "No controllers have been recorded yet. Connect a controller to start the log.",
            );
            return;
        }
        if self.history_selected.is_none() {
            self.history_selected = summaries.first().map(|s| s.identity.id.clone());
        }
        ui.separator();
        ui.label(RichText::new("Known controllers").strong());
        for summary in &summaries {
            let selected = self.history_selected.as_deref() == Some(summary.identity.id.as_str());
            let label = format!(
                "{}  {}  first {}  last {}  sessions {}  calibrations {}",
                summary.identity.id,
                summary.identity.model,
                summary.first_seen,
                summary.last_seen,
                summary.sessions,
                summary.calibrations
            );
            if ui.selectable_label(selected, label).clicked() {
                self.history_selected = Some(summary.identity.id.clone());
            }
        }
        let Some(id) = self.history_selected.clone() else {
            return;
        };
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("Export report").clicked() {
                self.export_history_pdf(&id);
            }
            if ui.button("Export HTML").clicked() {
                self.export_history_html(&id);
            }
            if self.last_report_path.is_some() && ui.button("Show in folder").clicked() {
                self.reveal_last_report();
            }
        });
        if let Some(path) = &self.last_report_path {
            ui.label(format!("Last export: {}", path.display()));
        }
        ui.label(RichText::new("Timeline").strong());
        let timeline = self
            .service_log
            .as_ref()
            .map(|log| {
                log.timeline(&id)
                    .into_iter()
                    .map(|r| {
                        format!(
                            "{}  {}  {}",
                            r.local,
                            r.kind,
                            r.result
                                .clone()
                                .unwrap_or_else(|| r.identity.connection.clone())
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        for line in timeline {
            ui.label(line);
        }
        if let Some(log) = &self.service_log {
            for record in log.timeline(&id) {
                if record.kind != "calibration" && record.kind != "save" {
                    continue;
                }
                ui.group(|ui| {
                    ui.label(format!(
                        "{}  {}  {}",
                        record.local,
                        record.calibration.clone().unwrap_or_else(|| "save".into()),
                        record.storage.clone().unwrap_or_default()
                    ));
                    if let Some(before) = &record.before {
                        ui.label(measurement_line("Before", before));
                    }
                    if let Some(after) = &record.after {
                        ui.label(measurement_line("After", after));
                    }
                    if let Some(error) = &record.error {
                        ui.colored_label(error_color(ui), error);
                    }
                });
            }
        }
    }

    fn report_dest(&self, id: &str, extension: &str) -> Result<PathBuf, String> {
        let safe: String = id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        Ok(service_dir()?
            .join("reports")
            .join(format!("{safe}.{extension}")))
    }

    fn export_history_pdf(&mut self, id: &str) {
        let Some(log) = &self.service_log else {
            return;
        };
        let dest = match self.report_dest(id, "pdf") {
            Ok(dest) => dest,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        match report_pdf::export_pdf(log, id, &dest) {
            Ok(()) => {
                self.error = None;
                self.status = format!("PDF report written to {}", dest.display());
                self.last_report_path = Some(dest);
                self.show_export_dialog = true;
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn export_history_html(&mut self, id: &str) {
        let Some(log) = &self.service_log else {
            return;
        };
        let dest = match self.report_dest(id, "html") {
            Ok(dest) => dest,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        match log.export_html(id, &dest) {
            Ok(()) => {
                self.error = None;
                self.status = format!("HTML report written to {}", dest.display());
                self.last_report_path = Some(dest);
                self.show_export_dialog = true;
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn reveal_last_report(&mut self) {
        let Some(path) = self.last_report_path.clone() else {
            return;
        };
        match reveal::show_in_folder(&path) {
            Ok(()) => {
                self.error = None;
                self.status = format!("Opened folder for {}", path.display());
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn ui_export_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_export_dialog {
            return;
        }
        let Some(path) = self.last_report_path.clone() else {
            self.show_export_dialog = false;
            return;
        };
        let mut open = true;
        egui::Window::new("Report exported")
            .collapsible(false)
            .resizable(false)
            .default_width(460.0)
            .open(&mut open)
            .show(ctx, |ui| {
                ui.label("The report was written to:");
                ui.label(path.display().to_string());
                ui.horizontal(|ui| {
                    if ui.button("Show in folder").clicked() {
                        self.reveal_last_report();
                    }
                    if ui.button("Close").clicked() {
                        self.show_export_dialog = false;
                    }
                });
            });
        if !open {
            self.show_export_dialog = false;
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
        let screen = ctx.screen_rect();
        egui::Window::new(title)
            .collapsible(false)
            .resizable(true)
            .constrain(true)
            .constrain_to(screen)
            .vscroll(true)
            .max_size([screen.width() - 24.0, screen.height() - 24.0])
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

    fn fit_window_to_monitor(&mut self, ctx: &egui::Context) {
        if self.window_fitted {
            return;
        }
        if let Ok(spec) = std::env::var("DUALSHOCK_TOOLS_WINDOW") {
            if let Some((w, h)) = spec.split_once('x') {
                if let (Ok(w), Ok(h)) = (w.parse::<f32>(), h.parse::<f32>()) {
                    self.window_fitted = true;
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h)));
                    return;
                }
            }
        }
        let Some(monitor) = ctx.input(|i| i.viewport().monitor_size) else {
            return;
        };
        self.window_fitted = true;
        // Leave room for the taskbar and window chrome. Sizes are egui points, so
        // 1366x768 at 150% scaling is about 911x512 points.
        let width = (monitor.x * 0.94).clamp(560.0, 1100.0);
        let height = (monitor.y * 0.88).clamp(380.0, 780.0);
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(width, height)));
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(egui::vec2(
            560.0, 380.0,
        )));
    }

    fn arm_cross_gate(&mut self) {
        self.cross_down = self.input.pressed("cross");
        self.cross_wait_release = self.cross_down;
    }

    fn wizard_accepts_advance(&self) -> bool {
        let Some(wiz) = self.wizard.as_ref() else {
            return false;
        };
        if wiz.pending != PendingCalib::None || wiz.phase == WizardPhase::Busy {
            return false;
        }
        match (wiz.kind, wiz.phase) {
            (_, WizardPhase::Welcome) => self.writes_allowed() || self.preview,
            (WizardKind::Center, WizardPhase::Step) => true,
            (WizardKind::Range, WizardPhase::Sampling) => wiz.range_done_unlocked(),
            (_, WizardPhase::Success | WizardPhase::Failure | WizardPhase::Cancelled) => true,
            _ => false,
        }
    }

    fn poll_wizard_advance(&mut self, ctx: &egui::Context) -> bool {
        let cross = self.input.pressed("cross");
        let key = ctx.input(|i| i.key_pressed(egui::Key::Space) || i.key_pressed(egui::Key::Enter));
        if key {
            ctx.input_mut(|i| {
                i.consume_key(egui::Modifiers::NONE, egui::Key::Space);
                i.consume_key(egui::Modifiers::NONE, egui::Key::Enter);
            });
        }
        let was_down = self.cross_down;
        self.cross_down = cross;
        if self.cross_wait_release && !cross {
            self.cross_wait_release = false;
        }
        if !self.wizard_accepts_advance() {
            if cross {
                self.cross_wait_release = true;
            }
            return false;
        }
        let cross_ok = cross_advance_edge(cross, was_down, self.cross_wait_release);
        if key || cross_ok {
            if cross {
                self.cross_wait_release = true;
            }
            true
        } else {
            false
        }
    }

    fn ui_wizard(&mut self, ctx: &egui::Context) {
        let Some(kind) = self.wizard.as_ref().map(|w| w.kind) else {
            self.cross_down = self.input.pressed("cross");
            return;
        };
        let title = self
            .wizard
            .as_ref()
            .map(|w| w.title())
            .unwrap_or("Calibration");
        let advance = self.poll_wizard_advance(ctx);
        let mut close = false;
        let mut start_center = false;
        let mut start_quick = false;
        let mut continue_center = false;
        let mut start_range = false;
        let mut finish_range = false;
        let mut cancel = false;
        let screen = ctx.screen_rect();
        let max_w = (screen.width() - 8.0).max(300.0);
        let max_h = (screen.height() - 8.0).max(220.0);
        ctx.request_repaint();

        egui::Window::new(title)
            .collapsible(false)
            .resizable(true)
            .constrain(true)
            .constrain_to(screen)
            .default_size([max_w.min(740.0), max_h])
            .max_size([max_w, max_h])
            .max_height(max_h)
            .default_pos(screen.min + egui::vec2(4.0, 4.0))
            .vscroll(false)
            .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let footer_h = 58.0;
                let body_h = (ui.available_height() - footer_h)
                    .min(max_h - footer_h - 36.0)
                    .max(96.0);
                egui::ScrollArea::vertical()
                    .id_salt("wizard-scroll")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                    .max_height(body_h)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                let wiz = self.wizard.as_ref().unwrap();
                ui.colored_label(accent_color(ui), RichText::new(wiz.title()).heading());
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
                    }
                    WizardKind::Range => {
                        ui.label(RichText::new("Step 1 of 1").strong());
                        if wiz.phase == WizardPhase::Sampling {
                            let progress = wiz.range_progress() / 100.0;
                            ui.add(egui::ProgressBar::new(progress).show_percentage());
                        }
                    }
                }

                let wiz = self.wizard.as_ref().unwrap();
                let guide = stick_guide(wiz);
                if !matches!(guide, StickGuide::None) {
                    ui.add_space(4.0);
                    ui.label(RichText::new(guide.banner()).strong().color(warn_color(ui)));
                    ui.horizontal_wrapped(|ui| {
                        draw_calib_stick(
                            ui,
                            "Left stick",
                            self.input.left.x,
                            self.input.left.y,
                            guide,
                            true,
                            &wiz.left_bins,
                        );
                        if self.model.map(|m| m.stick_count() == 2).unwrap_or(true) {
                            draw_calib_stick(
                                ui,
                                "Right stick",
                                self.input.right.x,
                                self.input.right.y,
                                guide,
                                true,
                                &wiz.right_bins,
                            );
                        }
                        ui.vertical(|ui| {
                            ui.monospace(format!("LX: {:+.2}", self.input.left.x));
                            ui.monospace(format!("LY: {:+.2}", self.input.left.y));
                            ui.monospace(format!("RX: {:+.2}", self.input.right.x));
                            ui.monospace(format!("RY: {:+.2}", self.input.right.y));
                        });
                    });
                }

                ui.separator();
                let wiz = self.wizard.as_ref().unwrap();
                match wiz.kind {
                    WizardKind::Center => {
                        ui.add_space(2.0);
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
                                ui.colored_label(ok_color(ui), "Calibration completed successfully!");
                                ui.label("Have a nice day :)");
                                ui.label("Result: success. Stored in RAM only, not flash.");
                            }
                            WizardPhase::Failure => {
                                ui.colored_label(error_color(ui), "Calibration failed.");
                                ui.label(&wiz.message);
                                ui.label("Result: failure. Unplug the controller if a partial RAM calibration may have started.");
                            }
                            WizardPhase::Cancelled => {
                                ui.colored_label(warn_color(ui), "Calibration cancelled.");
                                ui.label("If calibration had already started, unplug the controller to revert RAM changes.");
                            }
                            WizardPhase::Sampling => {}
                        }
                    }
                    WizardKind::Range => {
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
                                ui.colored_label(warn_color(ui), RichText::new("The controller is now sampling data!").strong());
                                ui.label("Rotate the sticks slowly at least 2 times in one direction and 2 times in the other direction to cover the whole range.");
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
                                ui.colored_label(ok_color(ui), "Range calibration completed successfully!");
                                ui.label("Result: success. Stored in RAM only, not flash.");
                            }
                            WizardPhase::Failure => {
                                ui.colored_label(error_color(ui), "Range calibration failed.");
                                ui.label(&wiz.message);
                            }
                            WizardPhase::Cancelled => {
                                ui.colored_label(warn_color(ui), "Range calibration cancelled.");
                                ui.label("Unplug the controller to revert RAM changes if sampling had started.");
                            }
                            WizardPhase::Step => {}
                        }
                    }
                }

                if matches!(stick_guide(wiz), StickGuide::None) {
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        draw_stick(ui, "Left stick", self.input.left.x, self.input.left.y);
                        if self.model.map(|m| m.stick_count() == 2).unwrap_or(true) {
                            draw_stick(ui, "Right stick", self.input.right.x, self.input.right.y);
                        }
                    });
                }
                if let Some(model) = self.model {
                    self.wizard_view.show(ui, model, &self.input);
                }
                    },
                );

                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    let phase = self.wizard.as_ref().unwrap().phase;
                    let pending = self.wizard.as_ref().unwrap().pending;
                    let busy = phase == WizardPhase::Busy || pending != PendingCalib::None;
                    let can_write = self.writes_allowed() || self.preview;
                    if matches!(phase, WizardPhase::Welcome | WizardPhase::Step | WizardPhase::Sampling | WizardPhase::Busy) {
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    }
                    match (kind, phase) {
                        (WizardKind::Center, WizardPhase::Welcome) => {
                            if ui.add_enabled(!busy && can_write, egui::Button::new("Quick calibrate")).clicked() {
                                start_quick = true;
                            }
                            if ui.add_enabled(!busy && can_write, egui::Button::new("Start (Space / Cross)")).clicked()
                                || (advance && !busy && can_write)
                            {
                                start_center = true;
                            }
                        }
                        (WizardKind::Center, WizardPhase::Step) => {
                            if ui.add_enabled(!busy, egui::Button::new("Continue (Space / Cross)")).clicked()
                                || (advance && !busy)
                            {
                                continue_center = true;
                            }
                        }
                        (WizardKind::Range, WizardPhase::Welcome) => {
                            if ui.add_enabled(!busy && can_write, egui::Button::new("Start (Space / Cross)")).clicked()
                                || (advance && !busy && can_write)
                            {
                                start_range = true;
                            }
                        }
                        (WizardKind::Range, WizardPhase::Sampling) => {
                            let unlocked = self.wizard.as_ref().unwrap().range_done_unlocked();
                            let label = if unlocked {
                                "Done (Space / Cross)".to_string()
                            } else {
                                format!("Done ({})", self.wizard.as_ref().unwrap().range_seconds_left())
                            };
                            if ui.add_enabled(!busy && unlocked, egui::Button::new(label)).clicked()
                                || (advance && !busy && unlocked)
                            {
                                finish_range = true;
                            }
                        }
                        (_, WizardPhase::Success | WizardPhase::Failure | WizardPhase::Cancelled) => {
                            if ui.button("Close (Space / Cross)").clicked() || advance {
                                close = true;
                            }
                        }
                        _ => {}
                    }
                });
                ui.label(RichText::new("Space / Enter / Cross advances one step. Release Cross before the next step.").weak());
            });

        if start_center {
            if self.preview {
                if let Some(wiz) = self.wizard.as_mut() {
                    wiz.phase = WizardPhase::Step;
                    wiz.step = 1;
                    wiz.started_write = true;
                }
            } else if let Some(wiz) = self.wizard.as_mut() {
                wiz.phase = WizardPhase::Busy;
                wiz.pending = PendingCalib::CenterBegin;
                wiz.message = "Initializing...".into();
                self.begin_calibration_log("center");
                self.worker.send(Cmd::CenterBegin);
            }
        }
        if start_quick {
            if self.preview {
                if let Some(wiz) = self.wizard.as_mut() {
                    wiz.phase = WizardPhase::Success;
                    wiz.step = 5;
                }
            } else if let Some(wiz) = self.wizard.as_mut() {
                wiz.phase = WizardPhase::Busy;
                wiz.pending = PendingCalib::QuickCenter;
                wiz.message = "Recentering the controller sticks. Please do not close this window and do not disconnect your controller.".into();
                self.begin_calibration_log("quick-center");
                self.worker.send(Cmd::QuickCenter);
            }
        }
        if continue_center {
            let step = self.wizard.as_ref().map(|w| w.step).unwrap_or(0);
            if self.preview {
                if let Some(wiz) = self.wizard.as_mut() {
                    if step >= 4 {
                        wiz.phase = WizardPhase::Success;
                        wiz.step = 5;
                    } else {
                        wiz.step = step.saturating_add(1);
                        wiz.phase = WizardPhase::Step;
                    }
                }
            } else if let Some(wiz) = self.wizard.as_mut() {
                wiz.phase = WizardPhase::Busy;
                wiz.message = "Sampling...".into();
                if step >= 4 {
                    wiz.pending = PendingCalib::CenterSampleThenEnd;
                } else {
                    wiz.pending = PendingCalib::CenterSample;
                }
                self.worker.send(Cmd::CenterSample);
            }
        }
        if start_range {
            if self.preview {
                if let Some(wiz) = self.wizard.as_mut() {
                    wiz.phase = WizardPhase::Sampling;
                    wiz.started_write = true;
                    wiz.range_started = Some(Instant::now());
                }
            } else if let Some(wiz) = self.wizard.as_mut() {
                wiz.phase = WizardPhase::Busy;
                wiz.pending = PendingCalib::RangeBegin;
                wiz.message = "Starting range calibration...".into();
                self.begin_calibration_log("range");
                self.worker.send(Cmd::RangeBegin);
            }
        }
        if finish_range {
            if self.preview {
                if let Some(wiz) = self.wizard.as_mut() {
                    wiz.phase = WizardPhase::Success;
                }
            } else if let Some(wiz) = self.wizard.as_mut() {
                wiz.phase = WizardPhase::Busy;
                wiz.pending = PendingCalib::RangeEnd;
                wiz.message = "Storing range calibration...".into();
                self.worker.send(Cmd::RangeEnd);
            }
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
            self.finish_calibration_log(false, Some("cancelled".into()));
        }
        if start_center || start_quick || continue_center || start_range || finish_range {
            self.arm_cross_gate();
        }
        if close {
            self.wizard = None;
        }
    }
}

#[derive(Clone, Copy)]
enum StickGuide {
    None,
    CenterRelease,
    Corner { x: f32, y: f32, label: &'static str },
    Range,
}

impl StickGuide {
    fn banner(self) -> &'static str {
        match self {
            Self::None => "Live sticks",
            Self::CenterRelease => "Release both sticks to the center target",
            Self::Corner { label, .. } => label,
            Self::Range => "Rotate both sticks around the full outer ring",
        }
    }
}

fn stick_guide(wiz: &CalibWizard) -> StickGuide {
    match (wiz.kind, wiz.phase, wiz.step) {
        (WizardKind::Center, WizardPhase::Step, 1) => StickGuide::Corner {
            x: -0.78,
            y: -0.78,
            label: "Move both sticks to the TOP-LEFT target, then release to center",
        },
        (WizardKind::Center, WizardPhase::Step, 2) => StickGuide::Corner {
            x: 0.78,
            y: -0.78,
            label: "Move both sticks to the TOP-RIGHT target, then release to center",
        },
        (WizardKind::Center, WizardPhase::Step, 3) => StickGuide::Corner {
            x: -0.78,
            y: 0.78,
            label: "Move both sticks to the BOTTOM-LEFT target, then release to center",
        },
        (WizardKind::Center, WizardPhase::Step, 4) => StickGuide::Corner {
            x: 0.78,
            y: 0.78,
            label: "Move both sticks to the BOTTOM-RIGHT target, then release to center",
        },
        (WizardKind::Center, WizardPhase::Welcome | WizardPhase::Busy, _) => {
            StickGuide::CenterRelease
        }
        (WizardKind::Range, WizardPhase::Sampling | WizardPhase::Welcome, _) => StickGuide::Range,
        _ => StickGuide::None,
    }
}

fn draw_stick(ui: &mut egui::Ui, label: &str, x: f32, y: f32) {
    draw_calib_stick(ui, label, x, y, StickGuide::None, false, &[false; 36]);
}

fn draw_calib_stick(
    ui: &mut egui::Ui,
    label: &str,
    x: f32,
    y: f32,
    guide: StickGuide,
    involved: bool,
    bins: &[bool; 36],
) {
    ui.vertical(|ui| {
        let title = if involved && !matches!(guide, StickGuide::None) {
            RichText::new(label).strong().color(warn_color(ui))
        } else {
            RichText::new(label)
        };
        ui.label(title);
        let size = Vec2::splat(132.0);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let painter = ui.painter_at(rect);
        let c = rect.center();
        let r = 54.0;
        let mark = mark_color(ui);
        if involved && !matches!(guide, StickGuide::None) {
            painter.circle_stroke(c, r + 6.0, Stroke::new(3.0_f32, mark));
        }
        painter.circle_stroke(c, r, Stroke::new(1.5_f32, Color32::GRAY));
        painter.line_segment(
            [egui::pos2(c.x - r, c.y), egui::pos2(c.x + r, c.y)],
            Stroke::new(1.0_f32, Color32::DARK_GRAY),
        );
        painter.line_segment(
            [egui::pos2(c.x, c.y - r), egui::pos2(c.x, c.y + r)],
            Stroke::new(1.0_f32, Color32::DARK_GRAY),
        );

        let center_mark = ok_color(ui);
        let target_mark = mark_color(ui);
        let arrow_mark = if ui.visuals().dark_mode {
            Color32::WHITE
        } else {
            Color32::BLACK
        };
        match guide {
            StickGuide::CenterRelease => {
                painter.circle_stroke(c, 16.0, Stroke::new(2.5_f32, center_mark));
                painter.circle_filled(c, 5.0, center_mark);
            }
            StickGuide::Corner { x: tx, y: ty, .. } => {
                painter.circle_stroke(c, 14.0, Stroke::new(2.0_f32, center_mark));
                painter.circle_filled(c, 4.0, center_mark);
                let target = egui::pos2(c.x + tx * r, c.y + ty * r);
                painter.line_segment([c, target], Stroke::new(2.0_f32, target_mark));
                painter.circle_filled(target, 11.0, target_mark);
                painter.circle_stroke(target, 15.0, Stroke::new(2.5_f32, arrow_mark));
            }
            StickGuide::Range => {
                for (i, filled) in bins.iter().enumerate() {
                    let a0 = (i as f32 / 36.0) * std::f32::consts::TAU;
                    let a1 = ((i + 1) as f32 / 36.0) * std::f32::consts::TAU;
                    let color = if *filled { center_mark } else { target_mark };
                    let p0 = egui::pos2(c.x + a0.cos() * r, c.y + a0.sin() * r);
                    let p1 = egui::pos2(c.x + a1.cos() * r, c.y + a1.sin() * r);
                    painter.line_segment([p0, p1], Stroke::new(7.0_f32, color));
                }
                // Moving marker on the rim: follow it around the edge.
                let spin = ui.input(|i| i.time) as f32 * 1.8;
                let tip = egui::pos2(c.x + spin.cos() * r, c.y + spin.sin() * r);
                let ahead = spin + 0.35;
                let wing_a = egui::pos2(
                    c.x + (ahead - 0.22).cos() * (r - 9.0),
                    c.y + (ahead - 0.22).sin() * (r - 9.0),
                );
                let wing_b = egui::pos2(
                    c.x + (ahead - 0.22).cos() * (r + 9.0),
                    c.y + (ahead - 0.22).sin() * (r + 9.0),
                );
                let nose = egui::pos2(c.x + ahead.cos() * r, c.y + ahead.sin() * r);
                painter.circle_filled(tip, 4.0, arrow_mark);
                painter.line_segment([wing_a, nose], Stroke::new(2.5_f32, arrow_mark));
                painter.line_segment([wing_b, nose], Stroke::new(2.5_f32, arrow_mark));
            }
            StickGuide::None => {}
        }

        let px = c.x + x * r;
        let py = c.y + y * r;
        let stick_dot = if ui.visuals().dark_mode {
            Color32::from_rgb(120, 190, 255)
        } else {
            Color32::from_rgb(0, 70, 160)
        };
        painter.circle_filled(egui::pos2(px, py), 6.0, stick_dot);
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
    let colors = [
        Color32::from_rgb(33, 150, 243),
        Color32::from_rgb(233, 30, 99),
    ];
    for (i, pt) in input.touch.iter().enumerate() {
        if !pt.active {
            continue;
        }
        let x = rect.left() + (pt.x as f32 / TOUCH_RAW_W as f32) * rect.width();
        let y = rect.top() + (pt.y as f32 / TOUCH_RAW_H as f32) * rect.height();
        painter.circle_filled(egui::pos2(x, y), 8.0, colors[i]);
    }
}

/// Apply scrollbars and contrast colors for both the light and dark themes.
/// egui follows the system theme, so a light Windows theme must stay readable.
pub fn apply_ui_style(ctx: &egui::Context) {
    let settings = crate::ui_settings::load();
    crate::fonts::install(ctx, settings.font);
    ctx.set_zoom_factor(settings.ui_scale);
    ctx.options_mut(|options| options.zoom_with_keyboard = false);
    if let Ok(theme) = std::env::var("DUALSHOCK_TOOLS_THEME") {
        match theme.as_str() {
            "light" => ctx.set_theme(egui::ThemePreference::Light),
            "dark" => ctx.set_theme(egui::ThemePreference::Dark),
            _ => {}
        }
    }
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        ctx.style_mut_of(theme, |style| {
            let mut scroll = egui::style::ScrollStyle::solid();
            scroll.bar_width = 12.0;
            scroll.handle_min_length = 28.0;
            style.spacing.scroll = scroll;
            if theme == egui::Theme::Light {
                style.visuals.warn_fg_color = Color32::BLACK;
                style.visuals.error_fg_color = Color32::from_rgb(150, 0, 0);
                style.visuals.override_text_color = Some(Color32::BLACK);
            } else {
                style.visuals.warn_fg_color = Color32::from_rgb(255, 210, 80);
                style.visuals.error_fg_color = Color32::from_rgb(255, 150, 150);
            }
        });
    }
}

fn log_scale_once(ctx: &egui::Context) {
    static LOGGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let ppp = ctx.pixels_per_point();
    let native = ctx.native_pixels_per_point().unwrap_or(ppp);
    dualshock_tools::diag::info(&format!(
        "display scale pixels_per_point={ppp:.3} native_pixels_per_point={native:.3}"
    ));
}

fn warn_color(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(255, 210, 80)
    } else {
        Color32::BLACK
    }
}

fn measurement_line(label: &str, m: &StickMeasurement) -> String {
    let pct = |v: Option<f32>| {
        v.map(|n| format!("{n:.2}%"))
            .unwrap_or_else(|| "n/a".into())
    };
    let cover = |v: Option<f32>| {
        v.map(|n| format!("{:.0}%", n * 100.0))
            .unwrap_or_else(|| "n/a".into())
    };
    format!(
        "{label}: L offset {:.3}  R offset {}  L circularity {}  R circularity {}  L range {}  R range {}",
        m.left_center.offset,
        m.right_center
            .as_ref()
            .map(|r| format!("{:.3}", r.offset))
            .unwrap_or_else(|| "n/a".into()),
        pct(m.left_circularity_error),
        pct(m.right_circularity_error),
        cover(m.left_range_coverage),
        cover(m.right_range_coverage),
    )
}

fn error_color(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(255, 150, 150)
    } else {
        Color32::from_rgb(150, 0, 0)
    }
}

fn ok_color(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(120, 220, 140)
    } else {
        Color32::from_rgb(0, 100, 0)
    }
}

fn accent_color(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(140, 200, 255)
    } else {
        Color32::from_rgb(0, 60, 130)
    }
}

fn mark_color(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(255, 196, 0)
    } else {
        Color32::from_rgb(140, 80, 0)
    }
}

fn calib_card(
    ui: &mut egui::Ui,
    id_salt: &str,
    title: &str,
    body: &str,
    action: &str,
    enabled: bool,
) -> bool {
    let id = ui.make_persistent_id(id_salt);
    let state = ui.data(|d| d.get_temp::<u8>(id).unwrap_or(0));
    let dark = ui.visuals().dark_mode;
    let (fill, stroke) = if !enabled {
        let visuals = ui.visuals();
        (
            visuals.widgets.noninteractive.bg_fill,
            visuals.widgets.noninteractive.bg_stroke,
        )
    } else if state == 2 {
        if dark {
            (
                Color32::from_rgb(70, 90, 120),
                Stroke::new(2.0_f32, Color32::from_rgb(180, 210, 255)),
            )
        } else {
            (
                Color32::from_rgb(186, 210, 240),
                Stroke::new(2.0_f32, Color32::from_rgb(0, 60, 130)),
            )
        }
    } else if state == 1 {
        if dark {
            (
                Color32::from_rgb(55, 62, 74),
                Stroke::new(2.0_f32, Color32::from_rgb(160, 190, 230)),
            )
        } else {
            (
                Color32::from_rgb(226, 236, 248),
                Stroke::new(2.0_f32, Color32::from_rgb(0, 80, 150)),
            )
        }
    } else if dark {
        (
            Color32::from_rgb(40, 44, 52),
            Stroke::new(1.0_f32, Color32::from_rgb(90, 96, 108)),
        )
    } else {
        (
            Color32::from_rgb(245, 245, 245),
            Stroke::new(1.0_f32, Color32::from_rgb(120, 120, 120)),
        )
    };
    let inner = egui::Frame::group(ui.style())
        .fill(fill)
        .stroke(stroke)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.heading(title);
            ui.label(body);
            ui.label(RichText::new(action).strong());
        });
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let response = ui.interact(inner.response.rect, id, sense);
    let next = if !enabled {
        0
    } else if response.is_pointer_button_down_on() {
        2
    } else if response.hovered() {
        1
    } else {
        0
    };
    if next != state {
        ui.data_mut(|d| d.insert_temp(id, next));
        ui.ctx().request_repaint();
    }
    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    enabled && response.clicked()
}

fn draw_flow_arrow(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 42.0), Sense::hover());
    let painter = ui.painter_at(rect);
    let color = ui.visuals().text_color();
    let x = rect.center().x;
    let top = rect.top() + 2.0;
    let tip = rect.bottom() - 4.0;
    painter.line_segment(
        [egui::pos2(x, top), egui::pos2(x, tip - 8.0)],
        Stroke::new(3.0_f32, color),
    );
    painter.line_segment(
        [egui::pos2(x - 9.0, tip - 16.0), egui::pos2(x, tip)],
        Stroke::new(3.0_f32, color),
    );
    painter.line_segment(
        [egui::pos2(x + 9.0, tip - 16.0), egui::pos2(x, tip)],
        Stroke::new(3.0_f32, color),
    );
    painter.text(
        egui::pos2(x + 16.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        "Next: save permanently",
        egui::FontId::proportional(13.0),
        color,
    );
}

/// One Cross press advances at most once, and a held press is ignored until release.
pub fn cross_advance_edge(cross_down: bool, was_down: bool, wait_release: bool) -> bool {
    cross_down && !was_down && !wait_release
}

#[cfg(test)]
mod tests {
    use super::cross_advance_edge;

    #[test]
    fn held_cross_does_not_advance_again_until_release() {
        assert!(cross_advance_edge(true, false, false));
        assert!(!cross_advance_edge(true, true, true));
        assert!(!cross_advance_edge(false, true, true));
        assert!(cross_advance_edge(true, false, false));
    }

    #[test]
    fn press_that_opens_or_starts_is_ignored_until_release() {
        assert!(!cross_advance_edge(true, true, true));
        assert!(!cross_advance_edge(true, false, true));
    }
}
