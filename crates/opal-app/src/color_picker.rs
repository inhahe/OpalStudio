//! The primary and secondary colors (design.md, *Painting*): the swatches that show them (in
//! the Tools group, and in the painting tools' settings) and the picker that changes them, its
//! first version: a square of saturation and brightness for the hue, sliders for the hue and
//! the opacity, and the color's sRGB values as hex and as numbers. D puts them back to black
//! and white, X swaps them.

use crate::state::AppState;
use eframe::egui::{self, Color32, Pos2, Rect, Sense, Stroke, Vec2};
use opal_core::tile::PixelF32;

/// `c` (linear, not premultiplied) as sRGB-encoded hue (0 to 1), saturation and value.
fn hsv(c: PixelF32) -> [f32; 3] {
    let [r, g, b] = [0, 1, 2].map(|i| opal_color::srgb_encode(f64::from(c[i].clamp(0.0, 1.0))) as f32);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if max == g {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    [h, if max == 0.0 { 0.0 } else { d / max }, max]
}

/// The color (linear, not premultiplied) of sRGB-encoded hue, saturation and value `hsv`, at
/// opacity `a`.
fn from_hsv([h, s, v]: [f32; 3], a: f32) -> PixelF32 {
    let f = |n: f32| {
        let k = (n + h * 6.0).rem_euclid(6.0);
        v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    let dec = |e: f32| opal_color::srgb_decode(f64::from(e)) as f32;
    [dec(f(5.0)), dec(f(3.0)), dec(f(1.0)), a]
}

/// The color as 8-bit sRGB values (red, green, blue).
fn srgb8(c: PixelF32) -> [u8; 3] {
    [0, 1, 2].map(|i| (opal_color::srgb_encode(f64::from(c[i].clamp(0.0, 1.0))) * 255.0).round() as u8)
}

/// The color (linear) of 8-bit sRGB values `rgb`, at opacity `a`.
fn from_srgb8(rgb: [u8; 3], a: f32) -> PixelF32 {
    let [r, g, b] = rgb.map(|v| opal_color::srgb_decode(f64::from(v) / 255.0) as f32);
    [r, g, b, a]
}

/// Which color it is, in words.
fn name(i: usize) -> &'static str {
    if i == 0 { "Primary color" } else { "Secondary color" }
}

/// Draws the two swatches in `rect`: the primary at the top left, the secondary behind it at
/// the bottom right. A click on one opens the picker on it.
pub fn swatches(ui: &mut egui::Ui, st: &mut AppState, rect: Rect) {
    let side = rect.width().min(rect.height()) * 0.66;
    let places = [
        Rect::from_min_size(rect.min, Vec2::splat(side)),
        Rect::from_min_size(rect.max - Vec2::splat(side), Vec2::splat(side)),
    ];
    // The secondary first, beneath.
    for i in [1, 0] {
        let r = places[i];
        let response = ui.interact(r, ui.scope_id().with(("swatch", i)), Sense::click());
        let tip = format!("{}: click to change it (D: black and white; X: swap them)", name(i));
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name(i)));
        let painter = ui.painter();
        checker(painter, r);
        painter.rect_filled(r, 2.0, crate::paint_tool::shown(st.colors[i]));
        painter.rect_stroke(r, 2.0, Stroke::new(1.0, Color32::from_gray(20)), egui::StrokeKind::Outside);
        painter.rect_stroke(r.shrink(1.0), 1.5, Stroke::new(1.0, Color32::from_gray(230)), egui::StrokeKind::Inside);
        if response.on_hover_text(tip).clicked() {
            st.picking = Some(i);
            st.picker_hsv = hsv(st.colors[i]);
        }
    }
}

/// A checkerboard under `r`, for a color not wholly opaque.
fn checker(painter: &egui::Painter, r: Rect) {
    let n = 4;
    let step = r.width() / n as f32;
    for y in 0..n {
        for x in 0..n {
            let shade = if (x + y) % 2 == 0 { 200 } else { 140 };
            let cell = Rect::from_min_size(r.min + Vec2::new(x as f32 * step, y as f32 * step), Vec2::splat(step));
            painter.rect_filled(cell, 0.0, Color32::from_gray(shade));
        }
    }
}

/// The picker, while one is open (see [`swatches`]): it changes its color as it goes.
pub fn picker(ctx: &egui::Context, st: &mut AppState) {
    let Some(i) = st.picking else { return };
    let mut open = true;
    let mut c = st.colors[i];
    // Changed elsewhere (swapped, reset, picked, by a script): its hue, saturation and value
    // taken anew, a grey's hue kept.
    let mut hsv = st.picker_hsv;
    if srgb8(from_hsv(hsv, c[3])) != srgb8(c) {
        hsv = keeping_hue(hsv, c);
    }
    let window = egui::Window::new(name(i)).open(&mut open).resizable(false).collapsible(false);
    window.default_pos(ctx.content_rect().center() - Vec2::new(110.0, 160.0)).show(ctx, |ui| {
        let changed_sv = sv_square(ui, &mut hsv);
        let changed_h = hue_strip(ui, &mut hsv);
        if changed_sv || changed_h {
            c = from_hsv(hsv, c[3]);
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let label = ui.label("Opacity");
            let mut pct = f64::from(c[3]) * 100.0;
            if ui.add(egui::Slider::new(&mut pct, 0.0..=100.0).suffix("%")).labelled_by(label.id).changed() {
                c[3] = (pct / 100.0) as f32;
            }
        });
        let mut rgb = srgb8(c);
        let mut typed = false;
        ui.horizontal(|ui| {
            for (j, channel) in ["R", "G", "B"].iter().enumerate() {
                let label = ui.label(*channel);
                typed |= ui.add(egui::DragValue::new(&mut rgb[j]).range(0..=255)).labelled_by(label.id).changed();
            }
        });
        // While it is typed in, the text as typed (six digits not there yet, the color stays),
        // unless the color has changed since.
        let hex_id = ui.make_persistent_id(("hex", i));
        let typing = ui.memory(|m| m.has_focus(hex_id));
        let mut hex = typing
            .then(|| ui.data(|d| d.get_temp::<(String, [u8; 3])>(hex_id)))
            .flatten()
            .filter(|(_, of)| *of == rgb)
            .map_or_else(|| format!("{:02X}{:02X}{:02X}", rgb[0], rgb[1], rgb[2]), |(text, _)| text);
        ui.horizontal(|ui| {
            let label = ui.label("Hex");
            let edit =
                ui.add(egui::TextEdit::singleline(&mut hex).id(hex_id).desired_width(70.0)).labelled_by(label.id);
            if edit.changed()
                && let Some(parsed) = parse_hex(&hex)
            {
                rgb = parsed;
                typed = true;
            }
            if edit.has_focus() {
                ui.data_mut(|d| d.insert_temp(hex_id, (hex.clone(), rgb)));
            } else {
                ui.data_mut(|d| d.remove::<(String, [u8; 3])>(hex_id));
            }
        });
        if typed {
            c = from_srgb8(rgb, c[3]);
            hsv = keeping_hue(hsv, c);
        }
    });
    st.colors[i] = c;
    st.picker_hsv = hsv;
    if !open {
        st.picking = None;
    }
}

/// `c`'s hue, saturation and value; a grey's (it has no hue) `was`'s hue, and a black's (it has
/// no saturation either) `was`'s saturation too, so that a color taken grey or black and back
/// keeps where it was in the picker.
fn keeping_hue(was: [f32; 3], c: PixelF32) -> [f32; 3] {
    match hsv(c) {
        [_, _, 0.0] => [was[0], was[1], 0.0],
        [_, 0.0, v] => [was[0], 0.0, v],
        h => h,
    }
}

/// Six hex digits (an optional `#` before them) as 8-bit sRGB values.
fn parse_hex(text: &str) -> Option<[u8; 3]> {
    let t = text.trim().trim_start_matches('#');
    if t.len() != 6 || !t.is_ascii() {
        return None;
    }
    let v = |k: usize| u8::from_str_radix(&t[k..k + 2], 16).ok();
    Some([v(0)?, v(2)?, v(4)?])
}

/// The square of saturation (across) and value (up) for `hsv`'s hue, dragged in; whether it
/// changed `hsv`.
fn sv_square(ui: &mut egui::Ui, hsv: &mut [f32; 3]) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(200.0), Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, "Saturation and brightness"));
    let hue = crate::paint_tool::shown(from_hsv([hsv[0], 1.0, 1.0], 1.0));
    let mut mesh = egui::Mesh::default();
    for (p, c) in [
        (rect.left_top(), Color32::WHITE),
        (rect.right_top(), hue),
        (rect.right_bottom(), Color32::BLACK),
        (rect.left_bottom(), Color32::BLACK),
    ] {
        mesh.colored_vertex(p, c);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(mesh);
    let mut changed = false;
    if let Some(p) = response.interact_pointer_pos().filter(|_| response.is_pointer_button_down_on()) {
        hsv[1] = ((p.x - rect.left()) / rect.width()).clamp(0.0, 1.0);
        hsv[2] = 1.0 - ((p.y - rect.top()) / rect.height()).clamp(0.0, 1.0);
        changed = true;
    }
    let at = Pos2::new(rect.left() + hsv[1] * rect.width(), rect.top() + (1.0 - hsv[2]) * rect.height());
    ui.painter().circle_stroke(at, 5.0, Stroke::new(2.0, Color32::BLACK));
    ui.painter().circle_stroke(at, 4.0, Stroke::new(1.5, Color32::WHITE));
    changed
}

/// The strip of hues, dragged in; whether it changed `hsv`'s hue.
fn hue_strip(ui: &mut egui::Ui, hsv: &mut [f32; 3]) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(200.0, 16.0), Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, "Hue"));
    let mut mesh = egui::Mesh::default();
    let n = 12;
    for k in 0..=n {
        let t = k as f32 / n as f32;
        let c = crate::paint_tool::shown(from_hsv([t, 1.0, 1.0], 1.0));
        let x = rect.left() + t * rect.width();
        mesh.colored_vertex(Pos2::new(x, rect.top()), c);
        mesh.colored_vertex(Pos2::new(x, rect.bottom()), c);
        if k > 0 {
            let b = (2 * k) as u32;
            mesh.add_triangle(b - 2, b - 1, b);
            mesh.add_triangle(b - 1, b + 1, b);
        }
    }
    ui.painter().add(mesh);
    let mut changed = false;
    if let Some(p) = response.interact_pointer_pos().filter(|_| response.is_pointer_button_down_on()) {
        hsv[0] = ((p.x - rect.left()) / rect.width()).clamp(0.0, 0.9999);
        changed = true;
    }
    let x = rect.left() + hsv[0] * rect.width();
    ui.painter().vline(x, rect.y_range(), Stroke::new(2.0, Color32::WHITE));
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_go_to_hue_saturation_value_and_back_and_hex_is_read() {
        for c in [[1.0, 0.0, 0.0, 1.0], [0.2, 0.5, 0.05, 0.5], [0.0, 0.0, 0.0, 1.0], [0.7, 0.7, 0.7, 1.0]] {
            let back = from_hsv(hsv(c), c[3]);
            assert!(back.iter().zip(c).all(|(a, b)| (a - b).abs() < 1e-4), "{c:?} came back {back:?}");
        }
        assert_eq!(parse_hex("#FF8000"), Some([255, 128, 0]));
        assert_eq!(parse_hex("ff8000"), Some([255, 128, 0]));
        assert_eq!(parse_hex("ff80"), None);
        assert_eq!(srgb8(from_srgb8([12, 200, 99], 1.0)), [12, 200, 99]);
    }
}
