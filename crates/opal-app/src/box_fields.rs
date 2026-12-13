//! Exact numbers for the boxes on the canvas: a box's position, size and angle typed in the
//! user's units. The transform box (a paste, Transform) and the crop box show them in the
//! tool settings panel, and in a panel that opens from the numbers button by the box; a
//! box of any later tool (a selection's) is meant to take the same fields.

use crate::doc::DocId;
use crate::edit_box::EditBox;
use crate::lengths;
use crate::number_field::NumberField;
use crate::state::AppState;
use crate::transform::Params;
use eframe::egui;
use opal_core::document::{BoxNumber, Document, Layer, LayerId};
use opal_core::expr::{Own, Scope};
use opal_core::units::Unit;

/// The farthest a box's corner may be put from the canvas's, in pixels: typed in its
/// fields, or given to a script's call.
pub const FAR: f64 = 1e7;

/// The points of a box its position can be given at, as `(id, label)`, row by row: the one
/// at `i` lies `i % 3` halves of the box's width and `i / 3` halves of its height from its
/// top-left corner. (Resize Canvas names its anchor by the same ids.)
pub const POINTS: [(&str, &str); 9] = [
    ("top-left", "Top left"),
    ("top", "Top"),
    ("top-right", "Top right"),
    ("left", "Left"),
    ("center", "Center"),
    ("right", "Right"),
    ("bottom-left", "Bottom left"),
    ("bottom", "Bottom"),
    ("bottom-right", "Bottom right"),
];

/// The point of a box called `id` (one of [`POINTS`]), as fractions of its width and height
/// from its top-left corner; the corner itself for any other.
pub fn point(id: &str) -> [f64; 2] {
    point_at(point_index(id))
}

/// Which of [`POINTS`] is called `id`: its index; the top-left corner's for any other name.
pub fn point_index(id: &str) -> usize {
    POINTS.iter().position(|(p, _)| *p == id).unwrap_or(0)
}

/// Which of [`POINTS`] lies `at` (fractions of a box's width and height from its top-left
/// corner, as [`point_at`] gives them): its index.
pub fn index_of(at: [f64; 2]) -> usize {
    let half = |v: f64| ((v * 2.0).round() as usize).min(2);
    half(at[1]) * 3 + half(at[0])
}

/// The point `POINTS[i]`, as fractions of a box's width and height from its top-left corner.
pub fn point_at(i: usize) -> [f64; 2] {
    assert!(i < POINTS.len(), "a box has no point {i}");
    [(i % 3) as f64 * 0.5, (i / 3) as f64 * 0.5]
}

/// What a box's position counts from: the canvas, or a layer, by the bounds of what it
/// holds. (A vector path's node, a text box's corner and a guide are to come as more.)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Base {
    #[default]
    Canvas,
    Layer(LayerId),
}

/// The point a box's position counts from: point `point` of `base`, an index into
/// [`POINTS`] (so less than nine: [`point_at`] asserts it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Origin {
    pub base: Base,
    pub point: usize,
}

impl Origin {
    /// Where it is in `doc`, in document pixels; `None` if its layer is gone, or holds
    /// nothing.
    pub fn locate(&self, doc: &Document) -> Option<[f64; 2]> {
        let r = match self.base {
            Base::Canvas => doc.canvas.rect().to_f(),
            Base::Layer(id) => doc.layer(id)?.bounds()?,
        };
        let [u, v] = point_at(self.point);
        Some([r.x0 + u * r.width(), r.y0 + v * r.height()])
    }
}

/// What can be counted from in `doc`, as the Layers panel lists layers (the top first, those
/// in a group after it, indented): the canvas, and the layers that hold something.
pub fn bases(doc: &Document) -> Vec<(Base, String)> {
    let mut out = vec![(Base::Canvas, "Canvas".to_owned())];
    fn walk(layers: &[std::sync::Arc<Layer>], depth: usize, out: &mut Vec<(Base, String)>) {
        for l in layers.iter().rev() {
            if l.bounds().is_some() {
                out.push((Base::Layer(l.id), format!("{}{}", "   ".repeat(depth), l.name)));
            }
            if let Some(children) = l.children() {
                walk(children, depth + 1, out);
            }
        }
    }
    walk(&doc.layers, 0, &mut out);
    out
}

/// What `base` is called in `doc`: "Canvas", or its layer's name.
fn base_name(doc: &Document, base: Base) -> String {
    match base {
        Base::Canvas => "Canvas".to_owned(),
        Base::Layer(id) => doc.layer(id).map_or_else(|| "Canvas".to_owned(), |l| l.name.clone()),
    }
}

/// How a box's numbers are measured, which its fields can change: in what unit, by which of
/// the box's points (an index into [`POINTS`]), and from what.
#[derive(Clone, Copy, PartialEq)]
pub struct Measure {
    pub unit: Unit,
    pub reference: usize,
    pub origin: Origin,
}

/// How a box's fields behave.
pub struct Fields<'a> {
    /// Keeps the width ÷ height while one side is typed, if given.
    pub keep: Option<f64>,
    /// The box's own width, for a scale field (in percent of it), if it has one.
    pub scale_of: Option<f64>,
    /// How many decimal places lengths show in pixels.
    pub px_decimals: usize,
    /// The sizes a side may have, in pixels.
    pub sides: std::ops::RangeInclusive<f64>,
    /// Keeps the fields' widgets apart from another set's on screen.
    pub salt: &'a str,
    /// The image whose box they are, whose canvas marks what they measure while they are in
    /// use (see [`paint_marks`]).
    pub doc: DocId,
}

/// Fields for the box `p` (its position that of its point `POINTS[m.reference]`, from
/// `m.origin`), in `m.unit` at `ppi`, and after them a menu of the units, a grid of the
/// box's points, and what the position counts from (the canvas or a layer of `doc`, the
/// image as it was before the box opened, and its point) with a button that puts the box's
/// point on it, as a two-column grid. Returns whether the user changed a number (choosing
/// another unit, point or origin changes none: the caller shows the box measured so, in the
/// pass this asks egui for at once); what was entered in the fields for the position, size
/// and angle goes into `entered` (aligning enters the x and y it gives). While the pointer
/// or the focus is in them, or the menu is open, [`paint_marks`] marks what they measure.
pub fn fields(
    ui: &mut egui::Ui,
    p: &mut Params,
    m: &mut Measure,
    doc: &Document,
    ppi: f64,
    how: &Fields,
    entered: &mut Vec<(BoxNumber, String)>,
) -> bool {
    let before = *p;
    // What is typed is worked out with positions from where `p`'s are (before another origin
    // is chosen), and the box as it is.
    let counted = m.origin.locate(doc).unwrap_or([0.0, 0.0]);
    let point = POINTS[m.reference].1.to_lowercase();
    let name = base_name(doc, m.origin.base);
    let of = match m.origin.base {
        Base::Canvas => "the canvas".to_owned(),
        Base::Layer(_) => format!("“{name}”"),
    };
    let from = format!("{} of {of}", POINTS[m.origin.point].1.to_lowercase());
    let measured = *m;
    let mut menu_open = false;
    let grid = egui::Grid::new(("box-numbers", how.salt)).num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
        // The numbers first, how they are measured after them: in a short panel, what shows
        // without scrolling is what is typed in most.
        let scope = Scope { doc: Some(doc), ppi, unit: m.unit, origin: counted, own: Some(own(&before)) };
        let mut field = |px: &mut f64, range, number: BoxNumber, ui: &mut egui::Ui| {
            let f = lengths::length_field(px, scope, range, how.px_decimals).remember(box_entries(number));
            let (r, text) = f.show_entered(ui);
            entered.extend(text.map(|t| (number, t)));
            r
        };
        ui.label("Position");
        ui.horizontal(|ui| {
            ui.label("x");
            field(&mut p.x, -FAR..=FAR, BoxNumber::X, ui);
            ui.label("y");
            field(&mut p.y, -FAR..=FAR, BoxNumber::Y, ui);
        })
        .response
        .on_hover_text(format!("Where the box's {point} is, from the {from}."));
        ui.end_row();
        ui.label("Size");
        ui.horizontal(|ui| {
            let w = field(&mut p.width, how.sides.clone(), BoxNumber::Width, ui);
            ui.label("×");
            let h = field(&mut p.height, how.sides.clone(), BoxNumber::Height, ui);
            if let Some(r) = how.keep {
                if w.changed() {
                    p.height = (p.width / r).clamp(*how.sides.start(), *how.sides.end());
                } else if h.changed() {
                    p.width = (p.height * r).clamp(*how.sides.start(), *how.sides.end());
                }
            }
        });
        ui.end_row();
        if let Some(own) = how.scale_of {
            ui.label("Scale");
            let mut pct = p.width / own * 100.0;
            let pick = NumberField::number(&mut pct, scope).speed(0.5).range(0.01..=1e6).suffix("%").decimals(0, 2);
            let r = ui.add(pick.remember("box.scale"));
            if r.changed() {
                let k = pct / 100.0 * own / p.width;
                p.width *= k;
                p.height *= k;
            }
            ui.end_row();
        }
        ui.label("Angle");
        let angle = NumberField::angle(&mut p.angle, scope).speed(0.5).range(-360.0..=360.0).remember("box.angle");
        let (r, text) = angle.show_entered(ui);
        r.on_hover_text(format!("Clockwise, about the box's {point}."));
        entered.extend(text.map(|t| (BoxNumber::Angle, t)));
        ui.end_row();
        ui.label("Units");
        lengths::unit_menu(ui, &mut m.unit, &format!("{}-unit", how.salt));
        ui.end_row();
        ui.label(BOX_POINT).on_hover_text(
            "The point of the box that x and y place; a size or angle typed scales and turns the box about it. \
             Choosing another moves nothing: x and y then give that point.",
        );
        reference_grid(ui, &mut m.reference, Some(BOX_POINT), how.salt);
        ui.end_row();
        ui.label(MEASURED_FROM).on_hover_text(
            "The point x and y count from: one of the canvas, or of what a layer holds (its bounds). \
             Choosing another moves nothing: x and y then count from it. Align puts the box's point on it.",
        );
        // The menu beside its label, the grid of its points in a row of its own below (in
        // one row, the grid would stand taller than the label's row).
        let menu = egui::ComboBox::from_id_salt(("box-from", how.salt))
            .selected_text(name.as_str())
            .width(110.0)
            .show_ui(ui, |ui| {
                // Listed only while the menu is open: a walk of every layer's bounds.
                for (b, name) in bases(doc) {
                    ui.selectable_value(&mut m.origin.base, b, name);
                }
            });
        menu.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, MEASURED_FROM));
        // Its list lies in a layer of its own, outside the fields.
        menu_open = menu.inner.is_some();
        ui.end_row();
        // In the labels' column, beside the grid (laid out in one row with the grid, it pushes
        // the grid down). Offered unless the box is aligned already, as the fields showed it.
        let target = aligned(&before, point_at(m.reference), counted);
        let there = (0..2).all(|k| (target[k] - [before.x, before.y][k]).abs() < 1e-9);
        let r = ui.add_enabled(!there, egui::Button::new("Align"));
        let tip = format!(
            "Move the box so that its {point} is on the {from}: x and y 0, or as near as keeps an upright box \
             on whole pixels."
        );
        if r.on_hover_text(tip).on_disabled_hover_text(format!("The box's {point} is on the {from} already.")).clicked()
        {
            [p.x, p.y] = target;
            let typed = |v: f64| if v == 0.0 { "0".to_owned() } else { format!("{v}px") };
            entered.extend([(BoxNumber::X, typed(p.x)), (BoxNumber::Y, typed(p.y))]);
            // The numbers above, and the box, were shown where it was: shown at once where it is.
            ui.ctx().request_discard("a box aligned");
        }
        reference_grid(ui, &mut m.origin.point, Some(MEASURED_FROM), &format!("{}-from", how.salt));
        ui.end_row();
    });
    // The numbers above were shown measured as before: shown again at once, measured so now
    // (by the caller, which measures them).
    if *m != measured {
        ui.ctx().request_discard("a box's numbers are measured otherwise");
    }
    if menu_open {
        note_engaged(ui.ctx(), how.doc);
    } else {
        engaged(ui, grid.response.rect, how.doc);
    }
    *p != before
}

/// What the grid of the box's points is called.
const BOX_POINT: &str = "Box point";
/// What the menu and grid of what the position counts from are called.
const MEASURED_FROM: &str = "Measured from";

/// Where Align puts the box `p` (its numbers, of its point `at`, measured from `counted`, in
/// the document), as its x and y: its point on the point measured from (0, 0), but on whole
/// pixels along each axis its upright side is whole along, rounding to the nearest (ties
/// toward the top left, as a paste is centered), so that a picture of odd size centered stays
/// sharp and a selection's edges whole.
fn aligned(p: &Params, at: [f64; 2], counted: [f64; 2]) -> [f64; 2] {
    let upright = p.angle.rem_euclid(360.0).min(360.0 - p.angle.rem_euclid(360.0)) < 1e-9;
    let mut xy = [0.0, 0.0];
    for (k, side) in [p.width, p.height].into_iter().enumerate() {
        if upright && (side - side.round()).abs() < 1e-9 {
            // The side's start, were its point on the point measured from.
            let start = counted[k] - at[k] * side;
            xy[k] = (start - 0.5).ceil() - start;
        }
    }
    xy
}

/// Notes, if the pointer or the focus is in a box's fields on document `doc` (which lie in
/// `rect`, as far as shown), that they are in use this pass, for [`paint_marks`].
fn engaged(ui: &egui::Ui, rect: egui::Rect, doc: DocId) {
    let ctx = ui.ctx();
    let shown = rect.intersect(ui.clip_rect());
    let focused = ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id));
    if ui.rect_contains_pointer(shown) || focused.is_some_and(|r| shown.contains_rect(r.rect)) {
        note_engaged(ctx, doc);
    }
}

/// Notes that a box's fields on document `doc` are in use this pass, for [`paint_marks`].
fn note_engaged(ctx: &egui::Context, doc: DocId) {
    // (Read outside `data_mut`, which holds the context's lock.)
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(engaged_id(), (pass, doc)));
}

/// Where the pass in which a box's fields were last in use, and their image, are kept.
fn engaged_id() -> egui::Id {
    egui::Id::unique("box-numbers-engaged")
}

/// Where the marks the canvases have queued this pass are kept.
fn marks_id() -> egui::Id {
    egui::Id::unique("box-numbers-marks")
}

/// What a box's position measures, as a canvas shows it: queued while the canvas is drawn,
/// painted once the panels whose fields it answers to have been (see [`paint_marks`]).
#[derive(Clone)]
struct Mark {
    doc: DocId,
    /// Where the canvas is painted, and its area on screen.
    layer: egui::LayerId,
    clip: egui::Rect,
    /// On screen: the point measured from, the corner x and y meet at, and the box's point.
    path: [egui::Pos2; 3],
    /// The image's x and y on screen, a point long each (the view may be turned).
    axes: [egui::Vec2; 2],
    accent: egui::Color32,
}

/// The point the boxes' positions on document `d` count from (shown in its stead, if that one
/// cannot be counted from, the canvas's top-left corner), and where it is in the document as
/// history has it (as the fields count from it).
pub fn counted(d: &crate::doc::DocState) -> (Origin, [f64; 2]) {
    let doc = d.history.doc();
    let origin = counted_from(d.origin, doc);
    (origin, origin.locate(doc).expect("counted_from gives one there"))
}

/// Queues, for [`paint_marks`], what the position of the box on document `d` measures, on its
/// canvas painted by `painter`: from the point it counts from to `point`, the box's point it
/// gives (in the document). `to_screen` turns document pixels into screen points.
pub fn mark(
    painter: &egui::Painter,
    d: &crate::doc::DocState,
    point: [f64; 2],
    accent: egui::Color32,
    to_screen: &dyn Fn([f64; 2]) -> egui::Pos2,
) {
    let (_, from) = counted(d);
    let a = to_screen(from);
    // Taken far apart, so that the directions hold at the farthest zoom.
    const FAR: f64 = 1e4;
    let axis = |to: [f64; 2]| (to_screen(to) - a).normalized();
    let m = Mark {
        doc: d.id,
        layer: painter.layer_id(),
        clip: painter.clip_rect(),
        path: [a, to_screen([point[0], from[1]]), to_screen(point)],
        axes: [axis([from[0] + FAR, from[1]]), axis([from[0], from[1] + FAR])],
        accent,
    };
    painter.ctx().data_mut(|data| data.get_temp_mut_or_default::<Vec<Mark>>(marks_id()).push(m));
}

/// Paints the marks the canvases queued this pass, over them, for each box whose numbers are
/// in use: open by it (`open_by_the_box`), or in use in the tool settings, on its image. A
/// cross on the point measured from, a ring round the box's point (round, not over, the
/// handle that may be there), and between them, dashed, x and then y. Called once the panels
/// have been drawn, which the canvases may be drawn before.
pub fn paint_marks(ctx: &egui::Context, open_by_the_box: bool) {
    use egui::{Color32, Shape, Stroke};
    let pass = ctx.cumulative_pass_nr();
    let marks = ctx.data_mut(|d| std::mem::take(d.get_temp_mut_or_default::<Vec<Mark>>(marks_id())));
    let engaged: Option<(u64, DocId)> = ctx.data(|d| d.get_temp(engaged_id()));
    let halo = |width| Stroke::new(width, Color32::from_black_alpha(110));
    for m in marks.into_iter().filter(|m| open_by_the_box || engaged == Some((pass, m.doc))) {
        let painter = ctx.layer_painter(m.layer).with_clip_rect(m.clip);
        let [a, corner, b] = m.path;
        // Only what is in view is dashed: a box far off at a close zoom is millions of points away.
        let view = m.clip.expand(8.0);
        for (from, to) in [(a, corner), (corner, b)].into_iter().filter_map(|(p, q)| clipped(p, q, view)) {
            for stroke in [halo(3.0), Stroke::new(1.0, m.accent)] {
                painter.extend(Shape::dashed_line(&[from, to], stroke, 5.0, 3.0));
            }
        }
        const ARM: f32 = 7.0;
        let [x, y] = m.axes.map(|v| v * ARM);
        for stroke in [halo(4.0), Stroke::new(2.0, m.accent)] {
            painter.line_segment([a - x, a + x], stroke);
            painter.line_segment([a - y, a + y], stroke);
        }
        // Wider than a handle's corners (a handle is 8 points square).
        const RING: f32 = 8.0;
        painter.circle_stroke(b, RING, halo(3.5));
        painter.circle_stroke(b, RING, Stroke::new(1.5, m.accent));
    }
}

/// The part of the line from `a` to `b` that lies in `r`, if any.
fn clipped(a: egui::Pos2, b: egui::Pos2, r: egui::Rect) -> Option<(egui::Pos2, egui::Pos2)> {
    let d = b - a;
    let (mut t0, mut t1) = (0.0_f32, 1.0_f32);
    // Each side in turn: how far along the line it is crossed, entering or leaving.
    for (toward, room) in [(-d.x, a.x - r.min.x), (d.x, r.max.x - a.x), (-d.y, a.y - r.min.y), (d.y, r.max.y - a.y)] {
        if toward == 0.0 {
            if room < 0.0 {
                return None;
            }
            continue;
        }
        let t = room / toward;
        if toward < 0.0 {
            t0 = t0.max(t);
        } else {
            t1 = t1.min(t);
        }
        if t0 > t1 {
            return None;
        }
    }
    Some((a + d * t0, a + d * t1))
}

/// The name what is entered for box number `n` is remembered under.
fn box_entries(n: BoxNumber) -> &'static str {
    match n {
        BoxNumber::X => "box.x",
        BoxNumber::Y => "box.y",
        BoxNumber::Width => "box.width",
        BoxNumber::Height => "box.height",
        BoxNumber::Angle => "box.angle",
    }
}

/// The box `p`, as an expression names its numbers.
fn own(p: &Params) -> Own {
    Own { x: p.x, y: p.y, width: p.width, height: p.height, angle: p.angle }
}

/// A 3 × 3 grid of a box's points (see [`POINTS`]), the one at `chosen` marked; clicking
/// another chooses it. Each is read out by its name, after `what` the grid chooses if it
/// says ("Measured from: Center"). (Resize Canvas's anchor is chosen with it too.)
///
/// Like a group of radio buttons, it is one stop for Tab, the point chosen; the arrow keys
/// move the choice, and the focus with it, to the next point that way.
pub fn reference_grid(ui: &mut egui::Ui, chosen: &mut usize, what: Option<&str>, salt: &str) {
    let mut ids = [egui::Id::NULL; 9];
    let mut focused = false;
    egui::Grid::new(("box-reference", salt)).spacing([1.0, 1.0]).show(ui, |ui| {
        for row in 0..3 {
            for col in 0..3 {
                let i = row * 3 + col;
                let on = *chosen == i;
                let glyph = if on { "●" } else { "○" };
                let sense = if on { egui::Sense::click() } else { egui::Sense::CLICK };
                let b = egui::Button::new(glyph).small().selected(on).min_size(egui::vec2(16.0, 16.0)).sense(sense);
                let r = ui.add(b).on_hover_text(POINTS[i].1);
                let name = what.map_or_else(|| POINTS[i].1.to_owned(), |w| format!("{w}: {}", POINTS[i].1));
                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, &name));
                ids[i] = r.id;
                focused |= on && r.has_focus();
                if on && r.gained_focus() {
                    // Another frame at once, which locks the arrows (below) before one comes.
                    ui.ctx().request_repaint();
                }
                if r.clicked() {
                    *chosen = i;
                }
            }
            ui.end_row();
        }
    });
    if !focused {
        return;
    }
    // The arrows are the grid's while it has the focus (from the frame after it got it): at
    // its edges, where they move nothing, egui would move the focus out of it by them.
    let arrows = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
    ui.memory_mut(|m| m.set_focus_lock_filter(ids[*chosen], arrows));
    // Each arrow pressed since the last frame, in turn.
    let next = ui.input_mut(|input| {
        let mut at = *chosen;
        input.events.retain(|e| {
            let egui::Event::Key { key, pressed: true, modifiers, .. } = e else { return true };
            let (row, col) = (at / 3, at % 3);
            let to = match key {
                egui::Key::ArrowLeft if modifiers.is_none() => (col > 0).then(|| at - 1),
                egui::Key::ArrowRight if modifiers.is_none() => (col < 2).then(|| at + 1),
                egui::Key::ArrowUp if modifiers.is_none() => (row > 0).then(|| at - 3),
                egui::Key::ArrowDown if modifiers.is_none() => (row < 2).then(|| at + 3),
                _ => return true,
            };
            at = to.unwrap_or(at);
            false
        });
        at
    });
    if next != *chosen {
        *chosen = next;
        ui.memory_mut(|m| m.request_focus(ids[next]));
        // Another frame at once, in which the point chosen locks the arrows.
        ui.ctx().request_repaint();
    }
}

/// The box point the preference chooses (the one boxes' positions give): its index in
/// [`POINTS`].
pub fn reference(st: &AppState) -> usize {
    point_index(&st.prefs.choice("transform.reference"))
}

/// Makes `POINTS[i]` the point the boxes' positions give, if it is another.
fn set_reference(st: &mut AppState, i: usize) {
    if i != reference(st) {
        st.prefs.set("transform.reference", crate::settings::Value::Choice(POINTS[i].0.to_owned()));
        st.settings_touched();
    }
}

/// The transform box's fields for document `id` (its position, size, scale and angle), and
/// a rectangle to fit it into; what is typed moves the box at once.
pub fn transform(ui: &mut egui::Ui, st: &mut AppState, id: DocId, salt: &str) {
    let aspect = st.prefs.bool("transform.aspect_locked");
    let (unit, reference) = (st.unit(), reference(st));
    let at = point_at(reference);
    let Some(d) = st.doc_mut(id) else { return };
    let Some(s) = d.transform.as_ref() else { return };
    let (canvas, ppi) = (d.doc().canvas.rect(), d.doc().resolution);
    // Counted from as it was before the box opened: a layer the box moves, from where it was.
    let (origin, [cx, cy]) = counted(d);
    let before = d.history.doc();
    let mut m = Measure { unit, reference, origin };
    let p = s.params_at(at);
    let mut q = Params { x: p.x - cx, y: p.y - cy, ..p };
    let how = Fields {
        keep: aspect.then(|| p.width / p.height),
        scale_of: Some(s.frame.width()),
        px_decimals: 1,
        sides: 0.01..=1e6,
        salt,
        doc: id,
    };
    let mut entered = Vec::new();
    let typed = fields(ui, &mut q, &mut m, before, ppi, &how, &mut entered);
    if typed {
        let moved = s.edited(&p, &Params { x: q.x + cx, y: q.y + cy, ..q }, at);
        d.set_box(moved, None);
    }
    // What was typed, as it was measured (as the fields showed it: a unit, point or origin
    // chosen below them counts from the next frame), for the layers to be placed so again.
    if let Some(s) = d.transform.as_mut() {
        for (number, text) in entered {
            let Ok(expr) = opal_core::expr::Expr::parse(&text) else { continue };
            let keep = aspect && matches!(number, BoxNumber::Width | BoxNumber::Height);
            s.given.push(crate::transform::Given { number, expr, unit, anchor: reference, origin, keep });
        }
    }
    // Kept only when chosen: one shown in its stead (a layer gone) is not the user's choice.
    if m.origin != origin {
        d.origin = m.origin;
    }
    let before = d.history.doc();
    let scope = Scope { doc: Some(before), ppi, unit: m.unit, origin: [cx, cy], own: Some(own(&q)) };
    let rect = Rect { canvas: canvas.to_f(), from: [cx, cy], origin, at, scope };
    let mut refused = None;
    // Its position is measured as the box's is: in use, the canvas marks what from.
    let fitting = ui.scope(|ui| fit_into(ui, &mut d.fit_rect, &rect, salt));
    engaged(ui, fitting.response.rect, id);
    if let Some(fit) = fitting.inner
        && let Err(why) = crate::api::place_box(d, &fit)
    {
        refused = Some(why);
    }
    // How the layers were placed, to place them so again.
    if let Some(placement) = d.box_placement().cloned()
        && placed_by(ui, &placement, d.history.doc(), salt)
        && let Err(why) = d.apply_placement(&placement)
    {
        refused = Some(why);
    }
    if let Some(why) = refused {
        st.notify(why);
    }
    set_reference(st, m.reference);
    if m.unit != st.unit() {
        st.set_unit(m.unit);
    }
}

/// The expressions `placement` gives, as `doc` names the layers in them, and a button to
/// work them out again. Returns whether it was pressed.
fn placed_by(ui: &mut egui::Ui, placement: &opal_core::document::Placement, doc: &Document, salt: &str) -> bool {
    let names = |id: LayerId| doc.layer(id).map(|l| l.name.clone());
    let mut again = false;
    ui.add_space(4.0);
    egui::CollapsingHeader::new("Placed by").id_salt(("placed-by", salt)).default_open(true).show(ui, |ui| {
        for p in &placement.numbers {
            let text = opal_core::expr::Expr::parse(&p.expr).map_or_else(|_| p.expr.clone(), |e| e.text(&names));
            let from = match p.from_layer {
                Some(id) => format!("“{}”", names(id).unwrap_or_else(|| format!("layer {}", id.0))),
                None => "the canvas".to_owned(),
            };
            let how = format!(
                "The box's {} from the {} of {from}; a bare number in {}.",
                POINTS[usize::from(p.anchor).min(8)].1.to_lowercase(),
                POINTS[usize::from(p.from_anchor).min(8)].1.to_lowercase(),
                p.unit
            );
            ui.label(format!("{} = {text}", p.number.name())).on_hover_text(how);
        }
        let tip = "Work these out again, as things are now, and put the box where they say.";
        again = ui.button(format!("{}  Re-apply", crate::icons::REAPPLY)).on_hover_text(tip).clicked();
    });
    again
}

/// `origin`, if it can be counted from in `doc` (its layer there and holding something);
/// else the canvas's top-left corner.
fn counted_from(origin: Origin, doc: &Document) -> Origin {
    if origin.locate(doc).is_some() { origin } else { Origin::default() }
}

/// What the rectangle to fit a box into is measured in and from: the canvas (its default),
/// the point positions count from (`from`, in the document), the box's point `at` that
/// positions give, and what is typed is worked out in (its unit and resolution those the
/// fields show).
struct Rect<'a> {
    canvas: opal_core::geom::FRect,
    from: [f64; 2],
    /// What `from` is the point of.
    origin: Origin,
    at: [f64; 2],
    scope: Scope<'a>,
}

/// A rectangle to fit the transform box into (`rect`: its top-left corner from the canvas's,
/// and its size; the canvas, whatever it is then, until one is typed), shown as `how` says,
/// with buttons that fit the box inside it or make it fill it (as it is turned, keeping its
/// proportions, centered on it), or make it exactly the rectangle, upright, as scripts' `fit`
/// does. What a button asks for, as a script's arguments would.
fn fit_into(ui: &mut egui::Ui, rect: &mut Option<[f64; 4]>, how: &Rect, salt: &str) -> Option<crate::api::BoxArgs> {
    use crate::api::{BoxArgs, Fit};
    let (canvas, at, scope) = ([how.canvas.width(), how.canvas.height()], how.at, how.scope);
    let field = |px: &mut f64, range, name: &'static str, ui: &mut egui::Ui| {
        lengths::length_field(px, scope, range, 1).remember(name).show(ui).changed()
    };
    // Kept from the canvas's corner; shown from the point positions count from.
    let shift = [how.canvas.x0 - how.from[0], how.canvas.y0 - how.from[1]];
    let [x0, y0, w0, h0] = rect.unwrap_or([0.0, 0.0, canvas[0], canvas[1]]);
    let (mut x, mut y, mut w, mut h) = (x0 + at[0] * w0 + shift[0], y0 + at[1] * h0 + shift[1], w0, h0);
    let (mut fit, mut canvas_again, mut edited) = (None, false, false);
    ui.add_space(4.0);
    egui::CollapsingHeader::new("Fit into a rectangle").id_salt(("fit-into", salt)).default_open(true).show(ui, |ui| {
        egui::Grid::new(("fit-rect", salt)).num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            ui.label("Position");
            ui.horizontal(|ui| {
                ui.label("x");
                edited |= field(&mut x, -FAR..=FAR, "fit.x", ui);
                ui.label("y");
                edited |= field(&mut y, -FAR..=FAR, "fit.y", ui);
            });
            ui.end_row();
            ui.label("Size");
            ui.horizontal(|ui| {
                edited |= field(&mut w, 0.01..=1e6, "fit.width", ui);
                ui.label("×");
                edited |= field(&mut h, 0.01..=1e6, "fit.height", ui);
            });
            ui.end_row();
        });
        ui.horizontal_wrapped(|ui| {
            let ways = [
                ("Fit inside", Fit::Inside, "As large as fits inside the rectangle, in its own proportions, centered."),
                ("Fill", Fit::Cover, "As small as covers the rectangle, in its own proportions, centered."),
                ("Stretch", Fit::Stretch, "Exactly the rectangle, upright, its proportions changed if need be."),
            ];
            for (name, way, tip) in ways {
                if ui.button(name).on_hover_text(tip).clicked() {
                    fit = Some(way);
                }
            }
            if ui.button("Canvas").on_hover_text("Make the rectangle the canvas again.").clicked() {
                canvas_again = true;
            }
        });
    });
    let typed = [x - shift[0] - at[0] * w, y - shift[1] - at[1] * h, w, h];
    if canvas_again {
        // The canvas, whatever it is when the box is fitted to it.
        *rect = None;
        (x, y, w, h) = (at[0] * canvas[0] + shift[0], at[1] * canvas[1] + shift[1], canvas[0], canvas[1]);
    } else if edited {
        *rect = Some(typed);
    }
    // Stretched, the box is exactly the rectangle typed, so upright; fitted, it keeps its turn.
    let angle = (fit == Some(Fit::Stretch)).then_some(0.0);
    let (from, origin) = (how.from, how.origin);
    fit.map(|fit| BoxArgs {
        x: Some(x),
        y: Some(y),
        width: Some(w),
        height: Some(h),
        angle,
        fit,
        at,
        from,
        origin,
        ..BoxArgs::default()
    })
}

/// The crop box's fields for document `id` (its position, size and angle); what is typed
/// moves the box at once. The box's proportions are kept as the tool's aspect setting says.
pub fn crop(ui: &mut egui::Ui, st: &mut AppState, id: DocId, salt: &str) {
    let settings = st.tool_settings(crate::tools::ToolId::Crop).clone();
    let (unit, reference) = (st.unit(), reference(st));
    let at = point_at(reference);
    let Some(d) = st.doc_mut(id) else { return };
    let (c, ppi) = (d.doc().canvas, d.doc().resolution);
    let b = *d.crop.get_or_insert_with(|| EditBox::of(&c));
    let (origin, from) = counted(d);
    let doc = d.history.doc();
    let mut m = Measure { unit, reference, origin };
    let mut p = b.numbers(from, at);
    let how = Fields {
        keep: crate::crop::aspect(&settings, f64::from(c.width) / f64::from(c.height)),
        scale_of: None,
        px_decimals: 0,
        sides: 1.0..=f64::from(crate::dialogs::MAX_SIDE),
        salt,
        doc: id,
    };
    if fields(ui, &mut p, &mut m, doc, ppi, &how, &mut Vec::new()) {
        d.crop = Some(EditBox::from_numbers(&p, from, at));
        d.revision += 1;
    }
    if m.origin != origin {
        d.origin = m.origin;
    }
    set_reference(st, m.reference);
    if m.unit != st.unit() {
        st.set_unit(m.unit);
    }
}

/// The fields of the box round the selection's last shape on document `id` (its position,
/// size and angle); what is typed reshapes it at once, as one pending edit, "Edit selection",
/// until something else is done.
pub fn selection(ui: &mut egui::Ui, st: &mut AppState, id: DocId, salt: &str) {
    let (unit, reference) = (st.unit(), reference(st));
    let at = point_at(reference);
    let Some(d) = st.doc_mut(id) else { return };
    let Some((shape, combine)) = crate::select_tool::editable(d) else { return };
    let ppi = d.doc().resolution;
    // Positions count from layers as history has them (no box moves them).
    let (origin, from) = counted(d);
    let doc = d.history.doc();
    let mut m = Measure { unit, reference, origin };
    let mut p = EditBox::of_shape(&shape).numbers(from, at);
    let how = Fields { keep: None, scale_of: None, px_decimals: 2, sides: 0.01..=FAR, salt, doc: id };
    if fields(ui, &mut p, &mut m, doc, ppi, &how, &mut Vec::new()) {
        let shape = EditBox::from_numbers(&p, from, at).shape(&shape);
        let before = d.pixel_selection().expect("one with a shape").before_last();
        crate::select_tool::reshape(d, &before, shape, combine, "Edit selection");
    }
    if m.origin != origin {
        d.origin = m.origin;
    }
    set_reference(st, m.reference);
    if m.unit != st.unit() {
        st.set_unit(m.unit);
    }
}

/// The numbers button by a box, which opens and closes its fields beside it (`open`, as
/// [`AppState::box_numbers`] holds it).
pub fn toggle(ui: &mut egui::Ui, open: &mut bool) {
    let tip = if *open {
        "Hide the exact position, size and angle"
    } else {
        "Type the box's exact position, size and angle, in any unit"
    };
    let b = egui::Button::new(crate::theme::icon(crate::icons::NUMBERS, 16.0)).selected(*open);
    if ui.add(b).on_hover_text(tip).clicked() {
        *open = !*open;
    }
}

/// Shows `show` in a panel beside what lies within `corners` on screen (a box, and its
/// toolbar), inside `view`: to its right if there is room, else to its left, else (a box
/// filling the view) in the view's top-right corner; never out of the view.
pub fn panel_by(
    ctx: &egui::Context,
    id: egui::Id,
    view: egui::Rect,
    corners: &[egui::Pos2],
    show: impl FnOnce(&mut egui::Ui),
) {
    // About how wide the fields are, to choose a side before they are laid out.
    const WIDE: f32 = 290.0;
    const GAP: f32 = 16.0;
    let around = egui::Rect::from_points(corners);
    let top = around.top().clamp(view.top() + 4.0, (view.bottom() - 40.0).max(view.top() + 4.0));
    let (pos, pivot) = if around.right() + GAP + WIDE <= view.right() {
        (egui::pos2(around.right() + GAP, top), egui::Align2::LEFT_TOP)
    } else if around.left() - GAP - WIDE >= view.left() {
        (egui::pos2(around.left() - GAP, top), egui::Align2::RIGHT_TOP)
    } else {
        (egui::pos2(view.right() - 4.0, view.top() + 4.0), egui::Align2::RIGHT_TOP)
    };
    egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(pos).pivot(pivot).constrain_to(view).show(ctx, |ui| {
        egui::Frame::popup(ui.style()).show(ui, show);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use opal_core::document::{IdGen, Position};
    use opal_core::geom::IRect;
    use opal_core::raster::RasterImage;
    use opal_core::tile::pixel_from_f32;

    #[test]
    fn positions_count_from_the_canvas_or_a_layer_the_box_does_not_move() {
        let mut ids = IdGen::default();
        let mut doc = Document::new(100, 100);
        let filled = |r: IRect| RasterImage::filled(&r, pixel_from_f32([1.0; 4]));
        let top = |index| Position { parent: None, index };
        let x = ids.layer();
        doc.insert(top(0), Layer::new_raster(x, ids.object(), "x", filled(IRect::new(0, 0, 10, 10)))).unwrap();
        let g = ids.layer();
        doc.insert(top(1), Layer::new_group(g, "g")).unwrap();
        let (a, b) = (ids.layer(), ids.layer());
        let inside = |index| Position { parent: Some(g), index };
        doc.insert(inside(0), Layer::new_raster(a, ids.object(), "a", filled(IRect::new(20, 30, 40, 50)))).unwrap();
        doc.insert(inside(1), Layer::new_raster(b, ids.object(), "b", filled(IRect::new(60, 0, 70, 5)))).unwrap();
        doc.insert(top(2), Layer::new_empty(ids.layer(), "empty")).unwrap();
        // As the Layers panel lists them, the top first; an empty layer is nothing to count from.
        let names = |bases: Vec<(Base, String)>| bases.into_iter().map(|(_, n)| n).collect::<Vec<_>>();
        assert_eq!(names(bases(&doc)), ["Canvas", "g", "   b", "   a", "x"]);
        // A layer's points are its bounds'.
        let center_of_a = Origin { base: Base::Layer(a), point: 4 };
        assert_eq!(center_of_a.locate(&doc), Some([30.0, 40.0]));
        let canvas_end = Origin { base: Base::Canvas, point: 8 };
        assert_eq!(canvas_end.locate(&doc), Some([100.0, 100.0]));
        // One not to count from any more (its layer gone) is the canvas's corner.
        let gone = Origin { base: Base::Layer(LayerId(999)), point: 2 };
        assert_eq!(counted_from(gone, &doc), Origin::default());
        assert_eq!(counted_from(center_of_a, &doc), center_of_a);
        let _ = b;
    }

    #[test]
    fn align_lands_on_whole_pixels_where_the_box_s_sides_are_whole() {
        let p = |width, height, angle| Params { x: 7.0, y: 9.0, width, height, angle, mirrored: false };
        let (center, corner) = (point_at(4), point_at(8));
        // An odd box centered on an even canvas's center: half a pixel up and left of it.
        assert_eq!(aligned(&p(51.0, 41.0, 0.0), center, [200.0, 150.0]), [-0.5, -0.5]);
        // Even, or by a corner on a whole point: exactly on it.
        assert_eq!(aligned(&p(50.0, 41.0, 0.0), center, [200.0, 150.0]), [0.0, -0.5]);
        assert_eq!(aligned(&p(51.0, 41.0, 0.0), corner, [400.0, 300.0]), [0.0, 0.0]);
        // A side not whole, or a turned box, is put exactly on it (on that axis).
        assert_eq!(aligned(&p(50.5, 41.0, 0.0), center, [200.0, 150.0]), [0.0, -0.5]);
        assert_eq!(aligned(&p(51.0, 41.0, 30.0), center, [200.0, 150.0]), [0.0, 0.0]);
        // A whole turn is upright; a point measured from that is not whole, to the nearest.
        assert_eq!(aligned(&p(51.0, 41.0, -360.0), center, [200.0, 150.0]), [-0.5, -0.5]);
        let [x, y] = aligned(&p(10.0, 10.0, 0.0), corner, [100.3, 100.8]);
        assert!((x + 0.3).abs() < 1e-9 && (y - 0.2).abs() < 1e-9, "{x}, {y}");
    }
}
