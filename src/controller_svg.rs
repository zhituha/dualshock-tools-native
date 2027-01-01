//! Live controller artwork from the original DualShock Tools SVGs (MIT).
//!
//! The original web app recolors infill groups, translates the stick groups, and
//! draws touch circles on the trackpad. This module applies the same updates to
//! the SVG text, then rasterizes it for the native UI.

use crate::protocol::input::{InputState, TOUCH_RAW_H, TOUCH_RAW_W};
use crate::protocol::Model;

const DS4_SVG: &str = include_str!("../assets/dualshock-controller.svg");
const DS5_SVG: &str = include_str!("../assets/dualsense-controller.svg");
const EDGE_SVG: &str = include_str!("../assets/ds-edge-controller.svg");

const DEFAULT_INFILL: &str = "#2b3035";
const PRESSED_INFILL: &str = "#00ff00";
const BODY_FILL: &str = "#1b1f24";
const OUTLINE: &str = "#c5c9ce";

#[derive(Debug, Clone, Copy)]
struct TrackpadBox {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[derive(Debug, Clone, Copy)]
struct StickMove {
    max_offset: f32,
    ds5_scale: bool,
}

pub fn svg_source(model: Model) -> Option<&'static str> {
    match model {
        Model::Ds4 => Some(DS4_SVG),
        Model::Ds5 => Some(DS5_SVG),
        Model::Ds5Edge => Some(EDGE_SVG),
        Model::Vr2Left | Model::Vr2Right => None,
    }
}

fn trackpad_box(model: Model) -> Option<TrackpadBox> {
    match model {
        // dualshock-controller.svg Trackpad_infill path extents.
        Model::Ds4 => Some(TrackpadBox {
            x: 220.64,
            y: 128.64,
            w: 198.71,
            h: 113.73,
        }),
        // dualsense-controller.svg trackpad after translate(0,0.65) scale(0.70).
        Model::Ds5 => Some(TrackpadBox {
            x: 190.4,
            y: 102.9,
            w: 263.2,
            h: 128.1,
        }),
        Model::Ds5Edge => Some(TrackpadBox {
            x: 196.3,
            y: 117.4,
            w: 247.5,
            h: 123.6,
        }),
        Model::Vr2Left | Model::Vr2Right => None,
    }
}

fn stick_move(model: Model) -> Option<StickMove> {
    match model {
        Model::Ds4 | Model::Ds5Edge => Some(StickMove {
            max_offset: 25.0,
            ds5_scale: false,
        }),
        Model::Ds5 => Some(StickMove {
            max_offset: 25.0,
            ds5_scale: true,
        }),
        Model::Vr2Left | Model::Vr2Right => None,
    }
}

fn lerp_hex(a: &str, b: &str, t: f32) -> String {
    let parse = |s: &str| {
        let s = s.trim_start_matches('#');
        let n = u32::from_str_radix(s, 16).unwrap_or(0);
        [(n >> 16) as u8, (n >> 8) as u8, n as u8]
    };
    let ca = parse(a);
    let cb = parse(b);
    let t = t.clamp(0.0, 1.0);
    let mix = |i: usize| -> u8 { (ca[i] as f32 + (cb[i] as f32 - ca[i] as f32) * t).round() as u8 };
    format!("#{:02x}{:02x}{:02x}", mix(0), mix(1), mix(2))
}

fn infill_id_for_button(name: &str) -> Option<&'static str> {
    Some(match name {
        "up" => "Up_infill",
        "down" => "Down_infill",
        "left" => "Left_infill",
        "right" => "Right_infill",
        "square" => "Square_infill",
        "cross" => "Cross_infill",
        "circle" => "Circle_infill",
        "triangle" => "Triangle_infill",
        "l1" => "L1_infill",
        "r1" => "R1_infill",
        "l2" => "L2_infill",
        "r2" => "R2_infill",
        "share" | "create" => "Create_infill",
        "options" => "Options_infill",
        "ps" => "PS_infill",
        "touchpad" => "Trackpad_infill",
        "mute" => "Mute_infill",
        "l3" => "L3_infill",
        "r3" => "R3_infill",
        "fn_left" => "Fn_left_infill",
        "fn_right" => "Fn_right_infill",
        "paddle_left" => "Paddle_left_infill",
        "paddle_right" => "Paddle_right_infill",
        _ => return None,
    })
}

fn find_group_open(svg: &str, group_id: &str) -> Option<(usize, usize)> {
    let needle = format!("id=\"{group_id}\"");
    let id_pos = svg.find(&needle)?;
    let start = svg[..id_pos].rfind('<')?;
    let end = start + svg[start..].find('>')?;
    Some((start, end))
}

fn set_group_fill(svg: &mut String, group_id: &str, color: &str) {
    let Some((start, end)) = find_group_open(svg, group_id) else {
        return;
    };
    let tag = svg[start..=end].to_string();
    let new_tag = if let Some(fill_at) = tag.find("fill=\"") {
        let value_start = fill_at + 6;
        let value_end = tag[value_start..]
            .find('"')
            .map(|i| value_start + i)
            .unwrap_or(tag.len());
        format!("{}{}{}", &tag[..value_start], color, &tag[value_end..])
    } else {
        format!("{} fill=\"{}\"{}", &tag[..tag.len() - 1], color, ">")
    };
    svg.replace_range(start..=end, &new_tag);
}

fn set_group_transform(svg: &mut String, group_id: &str, transform: &str) {
    let Some((start, end)) = find_group_open(svg, group_id) else {
        return;
    };
    let tag = svg[start..=end].to_string();
    let new_tag = if let Some(tr_at) = tag.find("transform=\"") {
        let value_start = tr_at + 11;
        let value_end = tag[value_start..]
            .find('"')
            .map(|i| value_start + i)
            .unwrap_or(tag.len());
        format!("{}{}{}", &tag[..value_start], transform, &tag[value_end..])
    } else {
        format!(
            "{} transform=\"{}\"{}",
            &tag[..tag.len() - 1],
            transform,
            ">"
        )
    };
    svg.replace_range(start..=end, &new_tag);
}

fn inject_style(svg: &mut String) {
    let style = format!(
        "<style>\
         #Controller_infills path {{ fill: {BODY_FILL}; }}\
         #Outline path, #Button_outlines path, #Button_outlines_behind path, \
         #L3_outline path, #R3_outline path, #Trackpad_outline path {{ fill: none; stroke: {OUTLINE}; stroke-width: 1.4; }}\
         #Speaker_grill circle {{ fill: #6b7280; }}\
         </style>"
    );
    if let Some(pos) = svg.find('>') {
        svg.insert_str(pos + 1, &style);
    }
}

fn insert_touch_circles(svg: &mut String, model: Model, input: &InputState) {
    let Some(bbox) = trackpad_box(model) else {
        return;
    };
    let Some((_, end)) = find_group_open(svg, "Trackpad_infill") else {
        return;
    };
    let close = svg[end..]
        .find("</g>")
        .map(|i| end + i)
        .unwrap_or(svg.len());
    let radius = bbox.w * 0.05;
    let mut circles = String::new();
    for (idx, pt) in input.touch.iter().enumerate() {
        if !pt.active {
            continue;
        }
        let cx = bbox.x + radius + (pt.x as f32 / TOUCH_RAW_W as f32) * (bbox.w - radius * 2.0);
        let cy = bbox.y + radius + (pt.y as f32 / TOUCH_RAW_H as f32) * (bbox.h - radius * 2.0);
        let fill = if idx == 0 { "#2196f3" } else { "#e91e63" };
        circles.push_str(&format!(
            "<circle class=\"ds-touch\" cx=\"{cx:.2}\" cy=\"{cy:.2}\" r=\"{radius:.2}\" fill=\"{fill}\" fill-opacity=\"0.5\" stroke=\"#3399cc\" stroke-width=\"4\"/>"
        ));
    }
    if !circles.is_empty() {
        svg.insert_str(close, &circles);
    }
}

fn set_percentage(svg: &mut String, id: &str, value: u8) {
    let pct = ((value as u32 * 100) / 255) as u8;
    let needle = format!("id=\"{id}\"");
    let Some(id_pos) = svg.find(&needle) else {
        return;
    };
    let Some(start) = svg[..id_pos].rfind('<') else {
        return;
    };
    let Some(rel_end) = svg[start..].find('>') else {
        return;
    };
    let end = start + rel_end;
    let tag = svg[start..=end].to_string();
    let opacity = if pct > 0 { "1" } else { "0" };
    let fill = if pct < 35 { PRESSED_INFILL } else { "#ffffff" };
    let mut new_tag = tag.clone();
    if let Some(op_at) = new_tag.find("opacity=\"") {
        let vs = op_at + 9;
        if let Some(ve) = new_tag[vs..].find('"') {
            new_tag.replace_range(vs..vs + ve, opacity);
        }
    }
    if let Some(fill_at) = new_tag.find("fill=\"") {
        let vs = fill_at + 6;
        if let Some(ve) = new_tag[vs..].find('"') {
            new_tag.replace_range(vs..vs + ve, fill);
        }
    }
    svg.replace_range(start..=end, &new_tag);
    let text_start = end + 1;
    if let Some(text_end) = svg[text_start..].find("</text>") {
        svg.replace_range(text_start..text_start + text_end, &format!("{pct} %"));
    }
}

/// Apply live button, stick, trigger, and touch state to the original SVG.
pub fn prepare_svg(model: Model, input: &InputState) -> Option<String> {
    let mut svg = svg_source(model)?.to_string();
    inject_style(&mut svg);

    const INFILL_GROUPS: &[&str] = &[
        "Up_infill",
        "Down_infill",
        "Left_infill",
        "Right_infill",
        "Square_infill",
        "Cross_infill",
        "Circle_infill",
        "Triangle_infill",
        "L1_infill",
        "R1_infill",
        "L2_infill",
        "R2_infill",
        "Create_infill",
        "Options_infill",
        "PS_infill",
        "Trackpad_infill",
        "Mute_infill",
        "L3_infill",
        "R3_infill",
        "Fn_left_infill",
        "Fn_right_infill",
        "Paddle_left_infill",
        "Paddle_right_infill",
    ];
    for id in INFILL_GROUPS {
        set_group_fill(&mut svg, id, DEFAULT_INFILL);
    }

    for (name, pressed) in &input.buttons {
        if matches!(name.as_str(), "l2" | "r2") {
            continue;
        }
        if *pressed {
            if let Some(id) = infill_id_for_button(name) {
                set_group_fill(&mut svg, id, PRESSED_INFILL);
            }
        }
    }

    let l2_t = input.l2 as f32 / 255.0;
    let r2_t = input.r2 as f32 / 255.0;
    set_group_fill(&mut svg, "L2_infill", &lerp_hex(DEFAULT_INFILL, PRESSED_INFILL, l2_t));
    set_group_fill(&mut svg, "R2_infill", &lerp_hex(DEFAULT_INFILL, PRESSED_INFILL, r2_t));
    set_percentage(&mut svg, "L2_percentage", input.l2);
    set_percentage(&mut svg, "R2_percentage", input.r2);

    if let Some(mv) = stick_move(model) {
        let dx_l = input.left.x * mv.max_offset;
        let dy_l = input.left.y * mv.max_offset;
        let dx_r = input.right.x * mv.max_offset;
        let dy_r = input.right.y * mv.max_offset;
        if mv.ds5_scale {
            set_group_transform(
                &mut svg,
                "L3",
                &format!("translate({dx_l:.2},{dy_l:.2}) translate(0,0.65) scale(0.70)"),
            );
            set_group_transform(
                &mut svg,
                "R3",
                &format!("translate({dx_r:.2},{dy_r:.2}) translate(0,0.65) scale(0.70)"),
            );
        } else {
            set_group_transform(&mut svg, "L3", &format!("translate({dx_l:.2},{dy_l:.2})"));
            set_group_transform(&mut svg, "R3", &format!("translate({dx_r:.2},{dy_r:.2})"));
        }
    }

    insert_touch_circles(&mut svg, model, input);
    Some(svg)
}

/// Rasterize a prepared SVG to un-premultiplied RGBA.
pub fn rasterize_svg(svg: &str, width: u32, height: u32) -> Result<Vec<u8>, String> {
    let opt = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_str(svg, &opt).map_err(|e| e.to_string())?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| "could not allocate SVG pixmap".to_string())?;
    let sx = width as f32 / tree.size().width();
    let sy = height as f32 / tree.size().height();
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(sx, sy),
        &mut pixmap.as_mut(),
    );
    Ok(unpremultiply(pixmap.data()))
}

fn unpremultiply(data: &[u8]) -> Vec<u8> {
    let mut out = data.to_vec();
    for px in out.chunks_exact_mut(4) {
        let a = px[3] as u16;
        if a == 0 {
            px[0] = 0;
            px[1] = 0;
            px[2] = 0;
        } else if a < 255 {
            px[0] = ((px[0] as u16 * 255) / a).min(255) as u8;
            px[1] = ((px[1] as u16 * 255) / a).min(255) as u8;
            px[2] = ((px[2] as u16 * 255) / a).min(255) as u8;
        }
    }
    out
}

pub fn render_controller(model: Model, input: &InputState, width: u32, height: u32) -> Result<Vec<u8>, String> {
    let svg = prepare_svg(model, input).ok_or_else(|| "no controller artwork for this model".to_string())?;
    rasterize_svg(&svg, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::input::{parse_input, TouchPoint};

    #[test]
    fn ds4_svg_highlights_cross_and_moves_left_stick() {
        let mut input = InputState::default();
        input.buttons.push(("cross".into(), true));
        input.left.x = 1.0;
        input.left.y = -1.0;
        let svg = prepare_svg(Model::Ds4, &input).unwrap();
        assert!(svg.contains("id=\"Cross_infill\" fill=\"#00ff00\"") || svg.contains("fill=\"#00ff00\""));
        assert!(svg.contains("translate(25.00,-25.00)"));
        let pixels = rasterize_svg(&svg, 320, 259).unwrap();
        assert_eq!(pixels.len(), 320 * 259 * 4);
        assert!(pixels.iter().any(|b| *b != 0));
    }

    #[test]
    fn ds4_touch_circles_use_original_raw_range() {
        let mut raw = vec![0u8; 64];
        raw[0] = 0x01;
        // payload offset 34 -> raw index 35. Finger 0 down at x=528, y=1027.
        raw[35] = 0x05;
        raw[36] = 0x10;
        raw[37] = 0x32;
        raw[38] = 0x40;
        raw[39] = 0x80; // finger 1 lifted
        let state = parse_input(Model::Ds4, &raw).unwrap();
        assert!(state.touch[0].active);
        assert_eq!(state.touch[0].x, 528);
        assert_eq!(state.touch[0].y, 1027);
        let svg = prepare_svg(Model::Ds4, &state).unwrap();
        assert!(svg.contains("class=\"ds-touch\""));
        assert!(svg.contains("#2196f3"));
    }

    #[test]
    fn inactive_touch_is_not_drawn() {
        let mut input = InputState::default();
        input.touch[0] = TouchPoint {
            active: false,
            id: 1,
            x: 100,
            y: 100,
        };
        let svg = prepare_svg(Model::Ds4, &input).unwrap();
        assert!(!svg.contains("class=\"ds-touch\""));
    }
}
