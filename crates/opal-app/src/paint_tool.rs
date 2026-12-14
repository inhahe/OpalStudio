//! The painting tools (design.md, *Painting*): the Brush (its Pencil variant without a smooth
//! edge) and the Eraser, which paint strokes with the brush engine (`opal_core::paint`) on the
//! active layer's pixels, one history state a stroke; the Fill tool, which fills what is like
//! the pixel clicked; Select › Fill with Primary Color, and with Secondary; and the primary and
//! secondary colors they paint with, which
//! Alt+click picks from the image.

use crate::doc::{DocId, DocState, Drag};
use crate::state::AppState;
use crate::tools::ToolId;
use eframe::egui::{self, Color32, Pos2, Response, Stroke as Line};
use opal_core::document::{Document, LayerContent, LayerId, Object, ObjectId, ObjectKind, PixelObject};
use opal_core::mask::Extent;
use opal_core::paint::{Brush, Paint, Stroke};
use opal_core::raster::RasterImage;
use opal_core::tile::PixelF32;
use std::sync::Arc;

/// The colors a new image's painting tools start with: black, and white behind it (linear,
/// not premultiplied).
pub const DEFAULT_COLORS: [PixelF32; 2] = [[0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0, 1.0]];

/// What a stroke of the Brush or the Eraser paints with, as their settings say.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub brush: Brush,
    pub paint: Paint,
    /// The history state a stroke makes.
    pub label: &'static str,
}

impl Options {
    /// The options of `tool`, if it paints strokes, with `color` (the primary color).
    pub fn of(st: &AppState, tool: ToolId) -> Option<Options> {
        let (prefix, paint, label) = match tool {
            ToolId::Brush => ("brush", Paint::Color(st.colors[0]), "Brush stroke"),
            ToolId::Eraser => ("eraser", Paint::Erase, "Erase"),
            _ => return None,
        };
        let s = st.tool_settings(tool);
        let pct = |key: &str| (s.f64(&format!("{prefix}.{key}")) / 100.0) as f32;
        let brush = Brush {
            size: s.f64(&format!("{prefix}.size")),
            hardness: pct("hardness"),
            opacity: pct("opacity"),
            flow: pct("flow"),
            spacing: s.f64(&format!("{prefix}.spacing")) / 100.0,
            antialias: tool != ToolId::Brush || s.choice("brush.variant") != "pencil",
        };
        Some(Options { brush, paint, label })
    }
}

/// Where in a layer painting goes: its topmost pixel object (by its place among the layer's
/// objects), or a new one, which the first stroke makes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Onto {
    Object(usize),
    New(ObjectId),
}

/// Where painting goes in layer `layer` of `doc`, its bitmap and where that lies: its one pixel
/// object, or (it has none) a new one, at the document's corner, which is what `new` gives an
/// identifier to; or why it cannot be painted on: a group, a layer locked (or in a group that
/// is), hidden (or in a group that is), or holding an image kept whole or several objects (as
/// pixels a script puts go into no such layer: `api::pixels_go_into`).
pub fn target(
    doc: &Document,
    layer: LayerId,
    new: impl FnOnce() -> ObjectId,
) -> Result<(Onto, Arc<RasterImage>, [i64; 2]), String> {
    let l = doc.layer(layer).ok_or("Choose a layer to paint on.")?;
    let LayerContent::Objects(objects) = &l.content else {
        return Err("A group has no pixels of its own: choose a layer in it to paint on.".into());
    };
    if let Some(locked) = crate::commands::locked_for(doc, l) {
        return Err(format!("\"{}\" is locked: unlock it to paint on it.", locked.name));
    }
    let above = crate::commands::groups_above(doc, layer);
    if let Some(hidden) = std::iter::once(l).chain(above).find(|g| !g.visible) {
        return Err(format!("\"{}\" is hidden: show it to paint on it.", hidden.name));
    }
    match &objects[..] {
        [] => Ok((Onto::New(new()), Arc::new(RasterImage::new()), [0, 0])),
        [only] => match &only.kind {
            ObjectKind::Pixels(p) => Ok((Onto::Object(0), p.image.clone(), p.offset)),
            ObjectKind::Image(_) => Err(format!(
                "\"{}\" holds an image placed or transformed, kept whole: rasterize it to paint on it \
                 (Layer › Rasterize).",
                l.name
            )),
        },
        _ => Err(format!("\"{}\" holds several objects: rasterize it to paint on it (Layer › Rasterize).", l.name)),
    }
}

/// Puts `image` in place of what painting goes `into` in layer `layer` of `doc` (a new object
/// made the first time, at `offset`); one with the very tiles it has is left as it was, so that
/// painting that changes nothing makes no history state.
pub fn put(doc: &mut Document, layer: LayerId, into: Onto, image: RasterImage, offset: [i64; 2]) {
    let Some(l) = doc.layer_mut(layer) else { return };
    let LayerContent::Objects(objects) = &mut l.content else { return };
    let image = Arc::new(image);
    match into {
        Onto::Object(i) => {
            if let Some(ObjectKind::Pixels(p)) = objects.get_mut(i).map(|o| &mut o.kind)
                && !crate::select::same_tiles(&p.image, &image)
            {
                p.image = image;
            }
        }
        Onto::New(id) => match objects.iter_mut().find(|o| o.id == id) {
            Some(o) => o.kind = ObjectKind::Pixels(PixelObject { image, offset }),
            None => objects.push(Object { id, kind: ObjectKind::Pixels(PixelObject { image, offset }) }),
        },
    }
}

/// A stroke being painted with the Brush or the Eraser: on which layer, into what, and the
/// stroke.
#[derive(Clone)]
pub struct PaintDrag {
    layer: LayerId,
    into: Onto,
    offset: [i64; 2],
    stroke: Stroke,
    label: &'static str,
}

impl std::fmt::Debug for PaintDrag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PaintDrag").field("layer", &self.layer).field("label", &self.label).finish_non_exhaustive()
    }
}

impl PaintDrag {
    /// The label of the edit a stroke keeps pending, which giving it up discards.
    pub fn label(&self) -> &'static str {
        self.label
    }
}

/// Begins a stroke on image `d` with `opts` at `at` (document coordinates), from `from` (a line
/// to `at`, if given: Shift+click from where the last stroke ended); or why it cannot.
pub fn begin(d: &mut DocState, opts: Options, from: Option<[f64; 2]>, at: [f64; 2]) -> Result<(), String> {
    let layer = d.active_layer().ok_or("Choose a layer to paint on.")?;
    let mut ids = d.ids.clone();
    let (into, before, offset) = target(d.doc(), layer, || ids.object())?;
    d.ids = ids;
    let within = d.pixel_selection().map(|s| s.mask().clone());
    let mut stroke = Stroke::new(opts.brush, opts.paint, before, offset, within);
    stroke.to(from.unwrap_or(at));
    stroke.to(at);
    let drag = PaintDrag { layer, into, offset, stroke, label: opts.label };
    show(d, &drag);
    d.drag = Some(Drag::Paint(Box::new(drag)));
    Ok(())
}

/// Shows `drag`'s stroke as it is, as the edit pending.
fn show(d: &mut DocState, drag: &PaintDrag) {
    let image = drag.stroke.result().clone();
    d.edit_pending(drag.label, |doc| put(doc, drag.layer, drag.into, image, drag.offset));
}

/// Carries the stroke under way on `d`, if one is, on to `at`.
pub fn carry(d: &mut DocState, at: [f64; 2]) {
    let Some(Drag::Paint(mut drag)) = d.drag.take() else { return };
    if drag.stroke.to(at) {
        show(d, &drag);
    }
    d.drag = Some(Drag::Paint(drag));
}

/// Ends the stroke under way on `d`, if one is: one history state. Where it ended is where
/// Shift+click draws the next from.
pub fn end(d: &mut DocState, at: [f64; 2]) {
    if !matches!(d.drag, Some(Drag::Paint(_))) {
        return;
    }
    carry(d, at);
    d.drag = None;
    d.commit_pending();
    d.painted_to = Some(at);
}

/// What a click with a painting tool asks of the editor, beyond the image: a color picked,
/// or a fill.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Asked {
    /// Alt+click: the color the image shows there, as the primary color.
    Pick([f64; 2]),
    /// The Fill tool's click there.
    Fill([f64; 2]),
}

/// The Brush, the Eraser or the Fill tool (`tool`) on image `d`'s canvas: a drag paints a
/// stroke (`opts`), Shift+click a straight one from where the last ended, Alt+click picks a
/// color; the Fill tool's click fills. What it asks of the editor beyond the image, or why it
/// could not paint (`notice`).
pub fn canvas(
    ctx: &egui::Context,
    d: &mut DocState,
    response: &Response,
    to_doc: &dyn Fn(Pos2) -> [f64; 2],
    tool: ToolId,
    opts: Option<Options>,
    notice: &mut Option<String>,
) -> Option<Asked> {
    let (pressed, down, modifiers) =
        ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.primary_down(), i.modifiers));
    let at = ctx.input(|i| i.pointer.latest_pos()).map(to_doc);
    let origin = ctx.input(|i| i.pointer.press_origin().or(i.pointer.interact_pos())).map(to_doc);
    if pressed && response.contains_pointer() && !modifiers.command && d.drag.is_none() {
        let at = origin?;
        if modifiers.alt {
            return Some(Asked::Pick(at));
        }
        match (tool, opts) {
            (ToolId::Fill, _) => return Some(Asked::Fill(at)),
            (_, Some(opts)) => {
                let from = if modifiers.shift { d.painted_to } else { None };
                if let Err(why) = begin(d, opts, from, at) {
                    *notice = Some(why);
                }
            }
            _ => {}
        }
        return None;
    }
    if let (Some(Drag::Paint(_)), Some(at)) = (&d.drag, at) {
        if down {
            carry(d, at);
        } else {
            end(d, at);
        }
    }
    None
}

/// Draws the brush's outline round the pointer at `at` (on the screen), `size` across in the
/// image, which `to_screen` lays on the screen.
pub fn draw_tip(
    ui: &egui::Ui,
    at: Pos2,
    doc_at: [f64; 2],
    size: f64,
    clip: egui::Rect,
    to_screen: &dyn Fn([f64; 2]) -> Pos2,
) {
    let r = to_screen([doc_at[0] + size / 2.0, doc_at[1]]).distance(to_screen(doc_at)).max(1.0);
    let painter = ui.painter().with_clip_rect(clip);
    painter.circle_stroke(at, r, Line::new(2.5, Color32::from_black_alpha(150)));
    painter.circle_stroke(at, r, Line::new(1.0, Color32::WHITE));
}

/// `color` (linear, not premultiplied) as egui shows it.
pub fn shown(color: PixelF32) -> Color32 {
    let enc = |v: f32| (opal_color::srgb_encode(f64::from(v.clamp(0.0, 1.0))) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(
        enc(color[0]),
        enc(color[1]),
        enc(color[2]),
        (color[3].clamp(0.0, 1.0) * 255.0).round() as u8,
    )
}

impl AppState {
    /// The color image `doc` shows at `at` (document coordinates), opaque, as the primary
    /// color: Alt+click with a painting tool. Nothing shown there, nothing changes.
    pub(crate) fn pick_color(&mut self, doc: DocId, at: [f64; 2]) {
        let Some(d) = self.doc(doc) else { return };
        let (x, y) = (at[0].floor() as i64, at[1].floor() as i64);
        // (Off the canvas the image shows nothing, whatever a layer reaches there.)
        if !d.doc().canvas.rect().contains(x, y) {
            return;
        }
        let c = opal_core::tile::TileCoord::containing(x, y);
        let Some(t) = opal_core::composite::composite_tile(&d.doc().layers, c) else { return };
        let r = c.rect(0);
        let [pr, pg, pb, a] = opal_core::tile::pixel_to_f32(t.get((x - r.x0) as u32, (y - r.y0) as u32));
        if a <= 0.0 {
            return;
        }
        self.colors[0] = [pr / a, pg / a, pb / a, 1.0];
    }

    /// Fills what is like the pixel at `at` (document coordinates) in image `doc` with the
    /// primary color, on the active layer, as the Fill tool's settings say (or `given`, a
    /// script's): what is within the tolerance of its color, joined to it or anywhere, in the
    /// layer or in the image as it shows, on the canvas and within the selection; why not, if
    /// it cannot be (off the canvas, no layer that takes paint, not memory enough). An edit off the
    /// interface thread, one history state.
    pub(crate) fn bucket_fill(&mut self, doc: DocId, at: [f64; 2], given: Option<FillOptions>) -> Result<(), String> {
        let o = given.unwrap_or_else(|| FillOptions::of(self.tool_settings(ToolId::Fill)));
        let color = self.colors[0];
        let d = self.doc(doc).ok_or("The image is not open.")?;
        let canvas = d.doc().canvas.rect();
        let (x, y) = (at[0].floor() as i64, at[1].floor() as i64);
        if !canvas.contains(x, y) {
            return Err("Click on the canvas to fill.".into());
        }
        let layer = d.active_layer().ok_or("Choose a layer to fill on.")?;
        // (Checked now, so that a fill that cannot be is not begun.)
        target(d.doc(), layer, || ObjectId(0))?;
        // What it holds at once over the canvas: the pixels looked at (twice, for the image's,
        // composited first), their 8-bit picture, and what the fill reaches.
        let pixels = (canvas.width() * canvas.height()) as u64;
        let need = pixels * (if o.sample_image { 16 } else { 8 } + 4 + 1);
        crate::memory::Measure::here().check(need)?;
        let work = move |doc: &mut Document, ids: &mut opal_core::document::IdGen, progress: &opal_io::Progress| {
            let (into, before, offset) = target(doc, layer, || ids.object())?;
            let (w, h) = (canvas.width() as usize, canvas.height() as usize);
            // What it looks at: the layer's pixels, or the image as it shows, on the canvas.
            let seen: Vec<opal_core::tile::Pixel> = match o.sample_image {
                true => opal_core::composite::flatten(&doc.layers, &canvas),
                false => before.read_rect(&canvas.translate(-offset[0], -offset[1])),
            };
            if progress.is_cancelled() {
                return Err(crate::edits::CANCELLED.to_owned());
            }
            let enc = |v: f32| (opal_color::srgb_encode(f64::from(v.clamp(0.0, 1.0))) * 255.0).round() as u8;
            let picture: Vec<[u8; 4]> = seen
                .iter()
                .map(|&p| {
                    let [r, g, b, a] = opal_core::tile::pixel_to_f32(p);
                    let un = |v: f32| if a > 0.0 { enc(v / a) } else { 0 };
                    [un(r), un(g), un(b), (a.clamp(0.0, 1.0) * 255.0).round() as u8]
                })
                .collect();
            let seed = ((x - canvas.x0) as usize, (y - canvas.y0) as usize);
            let reached = opal_core::paint::flood(&picture, w, h, seed, o.tolerance, o.contiguous);
            let cover = |px: i64, py: i64| {
                if reached[(py - canvas.y0) as usize * w + (px - canvas.x0) as usize] { 1.0 } else { 0.0 }
            };
            let within = doc.selection.as_ref().map(|s| s.mask().clone());
            let image = opal_core::paint::lay(
                &before,
                offset,
                &canvas,
                &cover,
                Paint::Color(color),
                o.opacity,
                within.as_deref(),
            );
            put(doc, layer, into, image, offset);
            Ok(())
        };
        self.edit_later(doc, "Fill", crate::memory::Allowance::now(), work, |_, _, ()| {});
        Ok(())
    }

    /// Fills what is selected on the active layer (the canvas, if nothing is) with the primary
    /// color (or the secondary, `secondary`): Select › Fill with Primary Color, with Secondary
    /// Color. One history state.
    pub(crate) fn fill_selected(&mut self, secondary: bool) {
        let color = self.colors[usize::from(secondary)];
        let d = self.active_mut().expect("available");
        let canvas = d.doc().canvas.rect();
        let Some(layer) = d.active_layer() else {
            return self.notify("Choose a layer to fill on.");
        };
        let within = d.pixel_selection().map(|s| s.mask().clone());
        // What is selected, on the canvas and past it; nothing selected, the canvas.
        let area = match within.as_ref().map(|m| m.extent()) {
            None => canvas,
            Some(Extent::Within(r)) => r,
            Some(Extent::Unbounded) => canvas,
            Some(Extent::Nothing) => return self.notify("The selection selects no pixel."),
        };
        let mut why = None;
        let _ = d.apply("Fill", |doc, ids| {
            let (into, before, offset) = match target(doc, layer, || ids.object()) {
                Ok(t) => t,
                Err(w) => {
                    why = Some(w);
                    return Err(());
                }
            };
            let image =
                opal_core::paint::lay(&before, offset, &area, &|_, _| 1.0, Paint::Color(color), 1.0, within.as_deref());
            put(doc, layer, into, image, offset);
            Ok(())
        });
        if let Some(why) = why {
            self.notify(why);
        }
    }

    /// Paints one stroke through `points` (document coordinates) on image `doc`'s active layer
    /// with `opts` (a script's `paint`): one history state. Why not, if it cannot.
    pub(crate) fn paint_stroke(&mut self, doc: DocId, points: &[[f64; 2]], opts: Options) -> Result<(), String> {
        let d = self.doc_mut(doc).ok_or("The image is not open.")?;
        let first = *points.first().ok_or("Give a point at least.")?;
        // A path so long that its dabs alone would not fit is refused.
        let step = (opts.brush.size * opts.brush.spacing).max(0.5);
        let length: f64 = points.windows(2).map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1])).sum();
        if length / step > MOST_DABS {
            return Err(format!("The stroke is too long: it would lay more than {MOST_DABS} dabs."));
        }
        let layer = d.active_layer().ok_or("Choose a layer to paint on.")?;
        let mut ids = d.ids.clone();
        let (into, before, offset) = target(d.doc(), layer, || ids.object())?;
        d.ids = ids;
        let within = d.pixel_selection().map(|s| s.mask().clone());
        let mut stroke = Stroke::new(opts.brush, opts.paint, before, offset, within);
        for &p in std::iter::once(&first).chain(&points[1..]) {
            stroke.to(p);
        }
        let image = stroke.result().clone();
        d.apply(opts.label, |doc, _| {
            put(doc, layer, into, image, offset);
            Ok::<(), std::convert::Infallible>(())
        })
        .map_err(|e| e.to_string())?;
        d.painted_to = points.last().copied();
        Ok(())
    }
}

/// The most dabs a script's stroke may lay (see `paint_stroke`).
const MOST_DABS: f64 = 1_000_000.0;

/// The Fill tool's settings: how near a color must be to the one clicked to be filled (0 to
/// 255 on each channel), whether only what is joined to it, whether what the image shows is
/// looked at (else the layer's own pixels), and the fill's opacity.
#[derive(Clone, Copy, Debug)]
pub struct FillOptions {
    pub tolerance: u8,
    pub contiguous: bool,
    pub sample_image: bool,
    pub opacity: f32,
}

impl FillOptions {
    /// As the Fill tool's settings `s` say.
    pub fn of(s: &crate::settings::Settings) -> FillOptions {
        FillOptions {
            tolerance: s.f64("fill.tolerance").round().clamp(0.0, 255.0) as u8,
            contiguous: s.bool("fill.contiguous"),
            sample_image: s.choice("fill.sample") == "image",
            opacity: (s.f64("fill.opacity") / 100.0) as f32,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::Reply;
    use crate::state::{Background, NewImage};
    use serde_json::{Value, json};

    /// An editor with a 400 × 300 white image open.
    fn editor() -> AppState {
        let mut st = AppState::new();
        st.create_image(&NewImage { width: 400, height: 300, background: Background::White, resolution: 72.0 });
        st
    }

    fn call(st: &mut AppState, name: &str, given: Value) -> Result<Value, String> {
        let args = serde_json::from_value(given).unwrap();
        match st.call(name, &args, &egui::Context::default()) {
            Reply::Now(r) => r,
            Reply::Later(n) => {
                st.finish_edits();
                let i = st.answered.iter().position(|(m, _)| *m == n).expect("answered");
                st.answered.remove(i).1
            }
        }
    }

    /// What the image shows at `(x, y)`, sRGB 8-bit.
    fn shows(st: &AppState, x: i64, y: i64) -> [u8; 4] {
        let d = st.active().unwrap();
        let px = opal_core::composite::flatten(&d.doc().layers, &opal_core::geom::IRect::new(x, y, x + 1, y + 1));
        let [r, g, b, a] = opal_core::tile::pixel_to_f32(px[0]);
        let enc = |v: f32| if a > 0.0 { (opal_color::srgb_encode(f64::from(v / a)) * 255.0).round() as u8 } else { 0 };
        [enc(r), enc(g), enc(b), (a * 255.0).round() as u8]
    }

    #[test]
    fn a_stroke_paints_the_primary_color_as_one_state_within_the_selection_and_erases_too() {
        let mut st = editor();
        let states = st.active().unwrap().history.nodes().count();
        call(&mut st, "set_colors", json!({ "primary": [255, 0, 0] })).unwrap();
        call(&mut st, "paint", json!({ "points": [[50, 50], [350, 50]], "size": 20, "hardness": 100 })).unwrap();
        assert_eq!(shows(&st, 200, 50), [255, 0, 0, 255]);
        assert_eq!(shows(&st, 200, 80), [255, 255, 255, 255]);
        let d = st.active().unwrap();
        assert_eq!((d.history.nodes().count(), d.history.undo_label()), (states + 1, Some("Brush stroke")));
        // Within a selection: only there.
        let left = opal_core::mask::Shape::rectangle(&opal_core::geom::IRect::new(0, 0, 200, 300).to_f(), false);
        let s = opal_core::selection::Selection::new(opal_core::selection::Step::Shape {
            shape: left,
            combine: opal_core::mask::Combine::Replace,
        });
        st.active_mut().unwrap().set_pixel_selection(Some(s), "Select");
        call(&mut st, "set_colors", json!({ "primary": [0, 0, 255, 255] })).unwrap();
        call(&mut st, "paint", json!({ "points": [[100, 150], [300, 150]], "size": 20 })).unwrap();
        assert_eq!(shows(&st, 150, 150), [0, 0, 255, 255]);
        assert_eq!(shows(&st, 250, 150), [255, 255, 255, 255], "painted outside the selection");
        // Erased: to transparency, within the selection still.
        call(&mut st, "paint", json!({ "points": [[150, 50], [250, 50]], "size": 20, "erase": true })).unwrap();
        assert_eq!(shows(&st, 150, 50)[3], 0);
        assert_eq!(shows(&st, 250, 50), [255, 0, 0, 255]);
        assert_eq!(st.active().unwrap().history.undo_label(), Some("Erase"));
    }

    #[test]
    fn painting_needs_a_layer_that_can_take_it_and_makes_its_pixels_if_it_has_none() {
        let mut st = editor();
        // A new layer, empty: its first stroke makes its pixels.
        st.run(crate::commands::Cmd::NewLayer, &egui::Context::default());
        call(&mut st, "paint", json!({ "points": [[10, 10]], "size": 4 })).unwrap();
        assert_eq!(shows(&st, 10, 10), [0, 0, 0, 255]);
        let d = st.active_mut().unwrap();
        let layer = d.active_layer().unwrap();
        let _ = d.apply("Lock", |doc, _| {
            doc.layer_mut(layer).unwrap().locked = true;
            Ok::<(), ()>(())
        });
        let why = call(&mut st, "paint", json!({ "points": [[20, 20]] })).unwrap_err();
        assert!(why.contains("locked"), "{why}");
    }

    /// Makes the layer whose identifier `of` gives the active and only selected layer.
    fn activate(st: &mut AppState, of: impl Fn(&opal_core::document::Document) -> LayerId) {
        let d = st.active_mut().unwrap();
        let l = of(d.doc());
        d.set_layer_selection_state((Some(l), [l].into()));
    }

    /// Changes layer `layer` of the active image, as a history state.
    fn change(st: &mut AppState, layer: LayerId, f: impl FnOnce(&mut opal_core::document::Layer, ObjectId)) {
        let _ = st.active_mut().unwrap().apply("Change", |doc, ids| {
            f(doc.layer_mut(layer).unwrap(), ids.object());
            Ok::<(), ()>(())
        });
    }

    #[test]
    fn a_group_locked_or_hidden_a_layer_of_several_objects_and_a_point_off_the_canvas_are_refused() {
        let mut st = editor();
        let ctx = egui::Context::default();
        st.run(crate::commands::Cmd::NewLayer, &ctx);
        call(&mut st, "paint", json!({ "points": [[10, 10]], "size": 4 })).unwrap();
        let layer = st.active().unwrap().active_layer().unwrap();
        st.run(crate::commands::Cmd::GroupLayers, &ctx);
        let group = crate::commands::groups_above(st.active().unwrap().doc(), layer)[0].id;
        activate(&mut st, |_| layer);
        // The group locked: what it holds is part of it.
        change(&mut st, group, |g, _| g.locked = true);
        let fills = |st: &mut AppState| {
            let at = [5.0, 5.0];
            let doc = st.active().unwrap().id;
            [
                call(st, "paint", json!({ "points": [[20, 20]] })).unwrap_err(),
                call(st, "bucket_fill", json!({ "x": 5, "y": 5 })).unwrap_err(),
                call(st, "fill_primary", json!({})).unwrap_err(),
                st.bucket_fill(doc, at, None).unwrap_err(),
            ]
        };
        for why in fills(&mut st) {
            assert!(why.contains("locked"), "{why}");
        }
        // Hidden: painting on what does not show.
        change(&mut st, group, |g, _| (g.locked, g.visible) = (false, false));
        for why in fills(&mut st) {
            assert!(why.contains("hidden"), "{why}");
        }
        change(&mut st, group, |g, _| g.visible = true);
        // Off the canvas: no fill, no color picked.
        let why = call(&mut st, "bucket_fill", json!({ "x": -10, "y": 5 })).unwrap_err();
        assert!(why.contains("canvas"), "{why}");
        let doc = st.active().unwrap().id;
        let _ = st.active_mut().unwrap().apply("Move", |doc, _| {
            if let opal_core::document::LayerContent::Objects(o) = &mut doc.layer_mut(layer).unwrap().content
                && let ObjectKind::Pixels(p) = &mut o[0].kind
            {
                p.offset = [-20, 0];
            }
            Ok::<(), ()>(())
        });
        call(&mut st, "set_colors", json!({ "primary": [255, 0, 0] })).unwrap();
        st.pick_color(doc, [-10.5, 10.5]);
        assert_eq!(call(&mut st, "colors", json!({})).unwrap()["primary"], json!([255, 0, 0, 255]), "picked off the canvas");
        // Two objects in it: which would paint go into?
        change(&mut st, layer, |l, id| {
            if let opal_core::document::LayerContent::Objects(o) = &mut l.content {
                let mut second = o[0].clone();
                second.id = id;
                o.push(second);
            }
        });
        let why = call(&mut st, "paint", json!({ "points": [[20, 20]] })).unwrap_err();
        assert!(why.contains("several objects"), "{why}");
    }

    #[test]
    fn painting_or_filling_what_is_there_already_keeps_its_tiles_and_a_stroke_too_long_is_refused() {
        let mut st = editor();
        let tiles = |st: &AppState| {
            let d = st.active().unwrap();
            let l = d.doc().layer(d.active_layer().unwrap()).unwrap();
            match &l.content {
                opal_core::document::LayerContent::Objects(o) => match &o[0].kind {
                    ObjectKind::Pixels(p) => p.image.clone(),
                    ObjectKind::Image(_) => unreachable!(),
                },
                _ => unreachable!(),
            }
        };
        // White on white, filled white: the layer's tiles the very ones they were.
        let before = tiles(&st);
        call(&mut st, "set_colors", json!({ "primary": [255, 255, 255] })).unwrap();
        call(&mut st, "bucket_fill", json!({ "x": 5, "y": 5 })).unwrap();
        call(&mut st, "paint", json!({ "points": [[50, 50], [150, 60]], "size": 30 })).unwrap();
        let after = tiles(&st);
        assert!(Arc::ptr_eq(&before, &after) || crate::select::same_tiles(&before, &after), "tiles made anew");
        // A path whose dabs would be far too many.
        let why = call(&mut st, "paint", json!({ "points": [[-1e7, -1e7], [1e7, 1e7]], "size": 1 })).unwrap_err();
        assert!(why.contains("too long"), "{why}");
    }

    #[test]
    fn a_fill_without_the_memory_it_takes_is_refused_before_it_begins() {
        let mut st = editor();
        let states = st.active().unwrap().history.nodes().count();
        // (Less than a byte a canvas pixel.)
        let _short = crate::memory::testing::pretend_free(Some(400 * 300 / 2));
        let why = call(&mut st, "bucket_fill", json!({ "x": 5, "y": 5 })).unwrap_err();
        assert!(why.contains("would need"), "{why}");
        assert_eq!(st.active().unwrap().history.nodes().count(), states);
    }

    #[test]
    fn set_colors_refused_changes_neither_color() {
        let mut st = editor();
        let was = call(&mut st, "colors", json!({})).unwrap();
        for given in [
            json!({ "primary": [255, 0, 0], "secondary": [300, 0, 0] }),
            json!({ "primary": [255, "x", 0, 0] }),
        ] {
            assert!(call(&mut st, "set_colors", given.clone()).is_err(), "{given} accepted");
            assert_eq!(call(&mut st, "colors", json!({})).unwrap(), was, "{given} changed a color");
        }
    }

    #[test]
    fn a_fill_fills_what_is_like_the_pixel_clicked_and_edit_fill_what_is_selected() {
        let mut st = editor();
        // A black square in the white.
        call(&mut st, "set_colors", json!({ "primary": [0, 0, 0] })).unwrap();
        call(&mut st, "paint", json!({ "points": [[100, 100]], "size": 60, "hardness": 100, "pencil": true })).unwrap();
        call(&mut st, "set_colors", json!({ "primary": [0, 255, 0] })).unwrap();
        // Joined to the white clicked: all but the black.
        call(&mut st, "bucket_fill", json!({ "x": 5, "y": 5, "contiguous": true, "tolerance": 10 })).unwrap();
        assert_eq!(shows(&st, 300, 250), [0, 255, 0, 255]);
        assert_eq!(shows(&st, 100, 100), [0, 0, 0, 255]);
        assert_eq!(st.active().unwrap().history.undo_label(), Some("Fill"));
        // The black, anywhere like it.
        call(&mut st, "set_colors", json!({ "primary": [0, 0, 255] })).unwrap();
        call(&mut st, "bucket_fill", json!({ "x": 100, "y": 100, "contiguous": false, "tolerance": 0 })).unwrap();
        assert_eq!(shows(&st, 100, 100), [0, 0, 255, 255]);
        assert_eq!(shows(&st, 300, 250), [0, 255, 0, 255]);
        // Select › Fill with Secondary Color: nothing selected, the canvas.
        call(&mut st, "swap_colors", json!({})).unwrap();
        assert_eq!(call(&mut st, "colors", json!({})).unwrap()["secondary"], json!([0, 0, 255, 255]));
        call(&mut st, "fill_secondary", json!({})).unwrap();
        assert_eq!(shows(&st, 100, 100), [0, 0, 255, 255]);
        assert_eq!(shows(&st, 300, 250), [0, 0, 255, 255]);
        call(&mut st, "reset_colors", json!({})).unwrap();
        assert_eq!(
            call(&mut st, "colors", json!({})).unwrap(),
            json!({ "primary": [0, 0, 0, 255], "secondary": [255, 255, 255, 255] })
        );
    }

    #[test]
    fn alt_click_picks_the_color_shown() {
        let mut st = editor();
        call(&mut st, "set_colors", json!({ "primary": [10, 200, 30] })).unwrap();
        call(&mut st, "paint", json!({ "points": [[100, 100]], "size": 40 })).unwrap();
        call(&mut st, "reset_colors", json!({})).unwrap();
        let doc = st.active().unwrap().id;
        st.pick_color(doc, [100.5, 100.5]);
        assert_eq!(call(&mut st, "colors", json!({})).unwrap()["primary"], json!([10, 200, 30, 255]));
    }
}
