//! egui widget that shows the original controller SVG with live input.

use dualshock_tools::controller_svg::render_controller;
use dualshock_tools::protocol::input::InputState;
use dualshock_tools::protocol::Model;
use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions, Vec2};

pub struct ControllerView {
    texture: Option<TextureHandle>,
    last_key: u64,
    last_model: Option<Model>,
    error: Option<String>,
}

impl Default for ControllerView {
    fn default() -> Self {
        Self {
            texture: None,
            last_key: 0,
            last_model: None,
            error: None,
        }
    }
}

impl ControllerView {
    pub fn show(&mut self, ui: &mut egui::Ui, model: Model, input: &InputState) {
        if matches!(model, Model::Vr2Left | Model::Vr2Right) {
            ui.label("VR2 controllers have no DualShock/DualSense artwork.");
            return;
        }
        let key = input_key(input);
        if self.texture.is_none() || self.last_key != key || self.last_model != Some(model) {
            match render_controller(model, input, 640, 518) {
                Ok(rgba) => {
                    let image = ColorImage::from_rgba_unmultiplied([640, 518], &rgba);
                    let tex = ui.ctx().load_texture(
                        "controller-svg",
                        image,
                        TextureOptions::LINEAR,
                    );
                    self.texture = Some(tex);
                    self.last_key = key;
                    self.last_model = Some(model);
                    self.error = None;
                }
                Err(e) => self.error = Some(e),
            }
        }
        if let Some(err) = &self.error {
            let err_color = if ui.visuals().dark_mode {
                egui::Color32::from_rgb(255, 140, 140)
            } else {
                egui::Color32::from_rgb(150, 0, 0)
            };
            ui.colored_label(err_color, err);
        }
        if let Some(tex) = &self.texture {
            let avail = ui.available_width().min(640.0).max(220.0);
            let size = Vec2::new(avail, avail * 518.0 / 640.0);
            ui.image((tex.id(), size));
        }
    }
}

fn input_key(input: &InputState) -> u64 {
    let mut h = 0xcbf29ce484222325u64;
    let mix = |h: &mut u64, v: u64| {
        *h ^= v;
        *h = h.wrapping_mul(0x100000001b3);
    };
    mix(&mut h, (input.left.x * 200.0) as i16 as u64);
    mix(&mut h, (input.left.y * 200.0) as i16 as u64);
    mix(&mut h, (input.right.x * 200.0) as i16 as u64);
    mix(&mut h, (input.right.y * 200.0) as i16 as u64);
    mix(&mut h, input.l2 as u64);
    mix(&mut h, input.r2 as u64);
    for (i, (name, pressed)) in input.buttons.iter().enumerate() {
        if *pressed {
            mix(&mut h, (i as u64) + 1);
            mix(&mut h, name.len() as u64);
        }
    }
    for (i, pt) in input.touch.iter().enumerate() {
        mix(&mut h, i as u64);
        mix(&mut h, pt.active as u64);
        mix(&mut h, pt.x as u64);
        mix(&mut h, pt.y as u64);
        mix(&mut h, pt.id as u64);
    }
    h
}
