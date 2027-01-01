use dualshock_tools::device::{Session, SessionInfo};
use dualshock_tools::diag;
use dualshock_tools::hid::{enumerate, open_detected, DetectedDevice, NativeDevice};
use dualshock_tools::protocol::input::{parse_input, InputState, Link};
use dualshock_tools::protocol::nvs::NvStatus;
use dualshock_tools::protocol::Model;
use eframe::egui::{self, Color32, RichText, Sense, Stroke, Vec2};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;
use std::time::Duration;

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
    Input(InputState),
    Status(String),
    Error(String),
    Unsaved(bool),
}

struct Worker {
    tx: Sender<Cmd>,
}

impl Worker {
    fn spawn(evt_tx: Sender<Evt>) -> Self {
        let (tx, rx) = mpsc::channel();
        thread::Builder::new()
            .name("hid-worker".into())
            .spawn(move || worker_loop(rx, evt_tx))
            .expect("hid worker");
        Self { tx }
    }

    fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }
}

fn worker_loop(rx: Receiver<Cmd>, evt: Sender<Evt>) {
    let mut session: Option<Session<NativeDevice>> = None;
    loop {
        // Drain commands, then poll input if connected.
        match rx.recv_timeout(Duration::from_millis(8)) {
            Ok(cmd) => handle_cmd(cmd, &mut session, &evt),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        while let Ok(cmd) = rx.try_recv() {
            handle_cmd(cmd, &mut session, &evt);
        }
        if let Some(sess) = session.as_mut() {
            match sess.transport.read_input(1) {
                Ok(Some(raw)) => {
                    if let Some(state) = parse_input(sess.model, &raw) {
                        let _ = evt.send(Evt::Input(state));
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    let _ = evt.send(Evt::Error(format!("Controller disconnected: {e}")));
                    session = None;
                    let _ = evt.send(Evt::Disconnected);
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
    // No report yet: USB is the required path for the first hardware test.
    true
}

fn handle_cmd(cmd: Cmd, session: &mut Option<Session<NativeDevice>>, evt: &Sender<Evt>) {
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
                    // First input report tells USB vs Bluetooth, matching the original
                    // `reportLen != 63` check (WebHID USB payload is 63 bytes).
                    // DS4 v2 USB hidapi reports are 64 bytes including report ID 0x01.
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
        Cmd::CenterBegin => sess.calibrate_center_begin().map(|_| "Center calibration started. Leave sticks untouched.".into()),
        Cmd::CenterSample => sess.calibrate_center_sample().map(|_| "Center sample stored in RAM.".into()),
        Cmd::CenterEnd => sess.calibrate_center_end().map(|_| {
            let _ = evt.send(Evt::Unsaved(true));
            "Center calibration written to RAM. Unplug to revert, or save permanently.".into()
        }),
        Cmd::QuickCenter => sess.quick_center_calibrate().map(|_| {
            let _ = evt.send(Evt::Unsaved(true));
            "Quick center calibration written to RAM. Unplug to revert, or save permanently.".into()
        }),
        Cmd::RangeBegin => sess.calibrate_range_begin().map(|_| "Range calibration started. Rotate both sticks fully.".into()),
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
        Cmd::Reset => sess.reset().map(|_| "Reset command sent. Reconnect the controller.".into()),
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
    CenterStart,
    RangeStart,
    Finetune,
}

pub struct DualSenseApp {
    worker: Worker,
    evt_rx: Receiver<Evt>,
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
    center_step: u8,
    range_active: bool,
    finetune_edit: [u16; 12],
    show_extra: bool,
}

impl DualSenseApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let (evt_tx, evt_rx) = mpsc::channel();
        let worker = Worker::spawn(evt_tx);
        worker.send(Cmd::Refresh);
        Self {
            worker,
            evt_rx,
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
            center_step: 0,
            range_active: false,
            finetune_edit: [0; 12],
            show_extra: false,
        }
    }

    fn poll(&mut self) {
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
                    self.center_step = 0;
                    self.range_active = false;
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
                Evt::Input(state) => self.input = state,
                Evt::Status(s) => {
                    self.status = s;
                    self.error = None;
                }
                Evt::Error(e) => self.error = Some(e),
                Evt::Unsaved(v) => self.unsaved = v,
            }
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
        ctx.request_repaint_after(Duration::from_millis(16));

        egui::TopBottomPanel::top("top").show(ctx, |ui| {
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
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tab, Tab::Live, "Live input");
                ui.selectable_value(&mut self.tab, Tab::Info, "Controller info");
                ui.selectable_value(&mut self.tab, Tab::Calibrate, "Calibration");
                ui.selectable_value(&mut self.tab, Tab::Advanced, "Advanced");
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
    }
}

impl DualSenseApp {
    fn ui_live(&mut self, ui: &mut egui::Ui) {
        if !self.connected {
            ui.label("Connect a controller to see live sticks and buttons.");
            return;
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

    fn ui_info(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.add_enabled(self.connected, egui::Button::new("Reload info")).clicked() {
                self.worker.send(Cmd::ReadInfo);
            }
            ui.checkbox(&mut self.show_extra, "Show extra fields");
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
        let allowed = self.writes_allowed();
        ui.add_enabled_ui(allowed, |ui| {
            ui.group(|ui| {
                ui.heading("Stick center");
                ui.label("Leave both sticks untouched. Sample several times, then store.");
                ui.horizontal(|ui| {
                    if ui.button("Start center calibration").clicked() {
                        self.confirm = Confirm::CenterStart;
                        self.confirm_checked = false;
                    }
                    if ui
                        .add_enabled(self.center_step > 0, egui::Button::new("Sample"))
                        .clicked()
                    {
                        self.worker.send(Cmd::CenterSample);
                        self.center_step = self.center_step.saturating_add(1);
                    }
                    if ui
                        .add_enabled(self.center_step > 0, egui::Button::new("Store in RAM"))
                        .clicked()
                    {
                        self.worker.send(Cmd::CenterEnd);
                        self.center_step = 0;
                    }
                    if ui.button("Quick center (DS5 default)").clicked() {
                        self.confirm = Confirm::CenterStart;
                        self.confirm_checked = false;
                        self.center_step = 255;
                    }
                });
            });
            ui.group(|ui| {
                ui.heading("Stick range");
                ui.label("After Start, rotate each stick slowly around the rim in both directions, then Finish.");
                ui.horizontal(|ui| {
                    if ui.button("Start range calibration").clicked() {
                        self.confirm = Confirm::RangeStart;
                        self.confirm_checked = false;
                    }
                    if ui
                        .add_enabled(self.range_active, egui::Button::new("Finish range"))
                        .clicked()
                    {
                        self.worker.send(Cmd::RangeEnd);
                        self.range_active = false;
                    }
                });
            });
            ui.group(|ui| {
                ui.heading("Save permanently");
                ui.label("This unlocks NVS and locks it again, matching the original Save changes action.");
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
            ui.group(|ui| {
                ui.heading("Finetune (RAM)");
                ui.label("Twelve little-endian values: LL LT RL RT LR LB RR RB LX LY RX RY");
                ui.horizontal_wrapped(|ui| {
                    for (i, v) in self.finetune_edit.iter_mut().enumerate() {
                        ui.add(egui::DragValue::new(v).prefix(format!("{i}:")));
                    }
                });
                if ui
                    .add_enabled(allowed, egui::Button::new("Write finetune to RAM"))
                    .clicked()
                {
                    self.confirm = Confirm::Finetune;
                    self.confirm_checked = false;
                }
            });
        }
    }

    fn ui_advanced(&mut self, ui: &mut egui::Ui) {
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
    }

    fn ui_confirm(&mut self, ctx: &egui::Context) {
        if self.confirm == Confirm::None {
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
            Confirm::CenterStart => (
                "Start center calibration?",
                "This starts a factory calibration command. Results stay in RAM until you save permanently. Leave sticks untouched.",
                false,
            ),
            Confirm::RangeStart => (
                "Start range calibration?",
                "Rotate sticks fully around the rim before finishing. Results stay in RAM until you save permanently.",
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
                            Confirm::CenterStart => {
                                if self.center_step == 255 {
                                    self.worker.send(Cmd::QuickCenter);
                                    self.center_step = 0;
                                } else {
                                    self.worker.send(Cmd::CenterBegin);
                                    self.center_step = 1;
                                }
                            }
                            Confirm::RangeStart => {
                                self.worker.send(Cmd::RangeBegin);
                                self.range_active = true;
                            }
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
