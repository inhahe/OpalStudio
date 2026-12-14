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
use opal_core::geom::FRect;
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

/// What a box's position counts from, or what it is aligned with: the canvas; the box round
/// what is selected; or a layer, by the bounds of what it holds. (A vector path's node, a
/// text box's corner and a guide are to come as more.)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Base {
    #[default]
    Canvas,
    Selection,
    Layer(LayerId),
}

impl Base {
    /// Its rectangle in `doc`, in document pixels: the canvas's, the box round what is
    /// selected, or the bounds of what its layer holds; `None` if nothing is selected (or the
    /// selection reaches past every edge), or its layer is gone or holds nothing.
    pub fn rect(&self, doc: &Document) -> Option<FRect> {
        match self {
            Base::Canvas => Some(doc.canvas.rect().to_f()),
            Base::Selection => crate::arrange::selection_box(doc).ok(),
            Base::Layer(id) => doc.layer(*id)?.bounds(),
        }
    }
}

/// Point `i` of [`POINTS`] on rectangle `r`, in its coordinates.
fn point_on(r: &FRect, i: usize) -> [f64; 2] {
    let [u, v] = point_at(i);
    [r.x0 + u * r.width(), r.y0 + v * r.height()]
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
        Some(point_on(&self.base.rect(doc)?, self.point))
    }
}

/// What can be counted from or aligned with in `doc`: the canvas, the box round what is
/// selected (if `selection`, and something is), and the layers that hold something, as the
/// Layers panel lists them (the top first, those in a group after it, indented).
pub fn bases(doc: &Document, selection: bool) -> Vec<(Base, String)> {
    let mut out = vec![(Base::Canvas, "Canvas".to_owned())];
    if selection && Base::Selection.rect(doc).is_some() {
        out.push((Base::Selection, "Selection".to_owned()));
    }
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

/// What `base` is called in `doc`: "Canvas", "Selection", or its layer's name.
fn base_name(doc: &Document, base: Base) -> String {
    match base {
        Base::Canvas => "Canvas".to_owned(),
        Base::Selection => "Selection".to_owned(),
        Base::Layer(id) => doc.layer(id).map_or_else(|| "Canvas".to_owned(), |l| l.name.clone()),
    }
}

/// `base` as a sentence names it: "the canvas", "the selection", or its layer's name in
/// quotes.
fn called(doc: &Document, base: Base) -> String {
    match base {
        Base::Canvas => "the canvas".to_owned(),
        Base::Selection => "the selection".to_owned(),
        Base::Layer(_) => format!("“{}”", base_name(doc, base)),
    }
}

/// What the user did with a menu of what to count from or align with.
struct Menu {
    /// Its list is open (in a layer of its own).
    open: bool,
    /// Something was picked from it, even what it showed already (the canvas, shown in place
    /// of what cannot be counted from or aligned with, picked as the user's own choice).
    picked: bool,
}

/// A menu of what `doc` has to count from or align with ([`bases`]; the selection, if
/// `selection`), the one chosen `base`, read out as `label`.
fn base_menu(ui: &mut egui::Ui, base: &mut Base, doc: &Document, selection: bool, salt: &str, label: &str) -> Menu {
    let mut picked = false;
    let menu = egui::ComboBox::from_id_salt(("box-base", salt))
        .selected_text(base_name(doc, *base))
        .width(110.0)
        .show_ui(ui, |ui| {
            // Listed only while the menu is open: a walk of every layer's bounds.
            for (b, name) in bases(doc, selection) {
                picked |= ui.selectable_value(base, b, name).clicked();
            }
        });
    menu.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, label));
    Menu { open: menu.inner.is_some(), picked }
}

/// How a box's numbers are measured, which its fields can change: in what unit, by which of
/// the box's points (an index into [`POINTS`]), and from what; and what its Align grid puts
/// it against.
#[derive(Clone, Copy, PartialEq)]
pub struct Measure {
    pub unit: Unit,
    pub reference: usize,
    pub origin: Origin,
    pub align_to: Base,
    /// Whether what the position counts from, and what the Align grid aligns with, were
    /// picked from their menus: to be kept even when the same as shown (as the canvas is
    /// shown in place of what cannot be used), while one only shown in place of another is
    /// not the user's choice.
    pub picked: [bool; 2],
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
    /// The image whose box they are, whose canvas shows what they do while they are in use
    /// (see [`paint_marks`]).
    pub doc: DocId,
    /// The box's corners in the document, as it is (turned, or sheared, as it may be): what
    /// the Align grid puts in place.
    pub corners: [[f64; 2]; 4],
    /// The box's own point `POINTS[i]` in the document, as it is, where its name says (as a
    /// placement reads it back): what the Align grid enters its numbers from.
    pub point_of: &'a dyn Fn(usize) -> [f64; 2],
    /// Whether the box round what is selected can be counted from and aligned with: not for
    /// the box round the selection's own shape, which would move what it is aligned with.
    pub selection: bool,
    /// Whether the box places layers, which keep how they were placed (the transform box's
    /// placement: see `transform::placement_made`), so that aligning it enters its numbers.
    pub places: bool,
    /// The corners (in the document) of the box that numbers `q` (measured as the fields
    /// measure them) make once entered: what the caller does with them, so that a number typed
    /// and not yet entered outlines the box entering it makes (a sheared box stays sheared).
    pub made: &'a dyn Fn(&Params) -> [[f64; 2]; 4],
}

/// A number entered in a box's fields (typed, or by the Align grid), as text, and how it is
/// measured if not as the fields measure it: the box's point it gives, and from what.
pub struct Entered {
    pub number: BoxNumber,
    pub text: String,
    pub at: Option<(usize, Origin)>,
}

/// Fields for the box `p` (its position that of its point `POINTS[m.reference]`, from
/// `m.origin`), in `m.unit` at `ppi`, and a menu of the units, as a two-column grid; then a
/// line saying what the position measures, which opened shows a grid of the box's points and
/// what the position counts from (a point of the canvas, of the box round what is selected,
/// or of a layer of `doc`: the image as it was before the box opened); then a grid that
/// aligns the box with one of those (`m.align_to`). Returns whether the user changed a number
/// (choosing another unit, point or origin changes none: the caller shows the box measured
/// so, in the pass this asks egui for at once), and whether they asked for the help on it all;
/// what was entered in the fields for the position, size and angle goes into `entered`
/// (aligning enters the x and y it gives, from what it aligned with where it can: see
/// [`align_entries`]).
///
/// While the pointer is on a point of the Align grid, the canvas shows where it would put
/// the box; while the pointer or the focus is on the position, or on how it is measured, it
/// shows what x and y measure (see [`paint_marks`]).
pub fn fields(
    ui: &mut egui::Ui,
    p: &mut Params,
    m: &mut Measure,
    doc: &Document,
    ppi: f64,
    how: &Fields,
    entered: &mut Vec<Entered>,
) -> Done {
    let before = *p;
    let mut help = false;
    // What is typed is worked out with positions from where `p`'s are (before another origin
    // is chosen), and the box as it is.
    let counted = m.origin.locate(doc).unwrap_or([0.0, 0.0]);
    let point = POINTS[m.reference].1.to_lowercase();
    // Short, to say on a line of its own in the tool settings what the position measures.
    let from_point = POINTS[m.origin.point].1.to_lowercase();
    let from = match m.origin.base {
        Base::Canvas => format!("canvas's {from_point}"),
        Base::Selection => format!("selection's {from_point}"),
        Base::Layer(_) => format!("{}'s {from_point}", called(doc, m.origin.base)),
    };
    let measured = *m;
    // How far each point of the Align grid moves the box, and whether it is there already.
    let onto = m.align_to.rect(doc).unwrap_or_else(|| doc.canvas.rect().to_f());
    let moves: [[f64; 2]; 9] = std::array::from_fn(|i| aligning(&how.corners, i, &onto));
    let holds = moves.map(|[dx, dy]| dx.abs() < 1e-6 && dy.abs() < 1e-6);
    // What, in the fields, shows what x and y measure while it is in use.
    let mut measuring = Vec::new();
    let mut measure_menu_open = false;
    // What is being typed in a field, not yet entered (with the scale's, in percent).
    let (mut typing, mut typing_scale) = (None, None);
    // The numbers first, how they are measured and the Align grid after them: in a short
    // panel, what shows without scrolling is what is typed in most. (The grids' labels as wide,
    // so that the columns line up.)
    egui::Grid::new(("box-numbers", how.salt)).num_columns(2).spacing([8.0, 6.0]).min_col_width(LABELS).show(
        ui,
        |ui| {
            let scope = Scope { doc: Some(doc), ppi, unit: m.unit, origin: counted, own: Some(own(&before)) };
            let mut field = |px: &mut f64, range, number: BoxNumber, ui: &mut egui::Ui| {
                let f = lengths::length_field(px, scope, range, how.px_decimals).remember(box_entries(number));
                let shown = f.show_entered(ui);
                entered.extend(shown.entered.map(|text| Entered { number, text, at: None }));
                typing = typing.or(shown.typing.map(|v| (number, v)));
                shown.response
            };
            ui.label("Position");
            let position = ui.horizontal(|ui| {
                ui.label("x");
                field(&mut p.x, -FAR..=FAR, BoxNumber::X, ui);
                ui.label("y");
                field(&mut p.y, -FAR..=FAR, BoxNumber::Y, ui);
            });
            measuring.push(position.response.rect);
            ui.end_row();
            ui.label("Size");
            ui.horizontal(|ui| {
                let w = field(&mut p.width, how.sides.clone(), BoxNumber::Width, ui);
                ui.label("×");
                let h = field(&mut p.height, how.sides.clone(), BoxNumber::Height, ui);
                if w.changed() {
                    *p = with_number(p, BoxNumber::Width, p.width, how);
                } else if h.changed() {
                    *p = with_number(p, BoxNumber::Height, p.height, how);
                }
            });
            ui.end_row();
            if let Some(own) = how.scale_of {
                ui.label("Scale");
                let mut pct = p.width / own * 100.0;
                let pick = NumberField::number(&mut pct, scope).speed(0.5).range(0.01..=1e6).suffix("%").decimals(0, 2);
                let shown = pick.remember("box.scale").show_entered(ui);
                typing_scale = shown.typing;
                if shown.response.changed() {
                    *p = scaled(p, pct, own);
                }
                ui.end_row();
            }
            ui.label("Angle");
            let angle = NumberField::angle(&mut p.angle, scope).speed(0.5).range(-360.0..=360.0).remember("box.angle");
            let shown = angle.show_entered(ui);
            shown.response.on_hover_text(format!("Clockwise, about the box's {point}."));
            entered.extend(shown.entered.map(|text| Entered { number: BoxNumber::Angle, text, at: None }));
            typing = typing.or(shown.typing.map(|v| (BoxNumber::Angle, v)));
            ui.end_row();
            ui.label("Units");
            lengths::unit_menu(ui, &mut m.unit, &format!("{}-unit", how.salt));
            ui.end_row();
        },
    );
    // While a number is typed, not yet entered: the box as it will be once it is, outlined on
    // the canvas, as the Align grid's buttons show where they would put it.
    if let Some(corners) = typed_box(&before, typing, typing_scale, how) {
        show_where(ui.ctx(), how.doc, corners);
    }
    // What the position measures, in words (a line of its own in the tool settings), opened to
    // choose otherwise.
    let says = format!("x, y: box's {point}, from {from}");
    // Its toggle, the line (which toggles it too), and a button to the help on it all.
    let mut section = egui::collapsing_header::CollapsingState::load_with_default_open(
        ui.ctx(),
        ui.make_persistent_id(("box-measure", how.salt)),
        false,
    );
    let header = ui.horizontal(|ui| {
        // The section's stop for Tab, read out as the line says, open or not.
        let toggle = section.show_toggle_button(ui, egui::collapsing_header::paint_default_icon);
        toggle.widget_info(|| egui::WidgetInfo::labeled(egui::Role::DisclosureTriangle, true, &says));
        let open = section.is_open();
        ui.ctx().accesskit_node_builder(toggle.id, |node| node.set_expanded(open));
        // Wrapped in the room the help button leaves, if it does not fit: in the tool settings
        // it would run past the pane's edge, taking the pane's scroll bar out of sight with it.
        // Only then: wrapped at the width it takes, it could wrap by a rounding, and the panel
        // by the box, as wide as what it holds, would narrow it again each frame.
        let room = ui.available_width() - HELP_W - ui.spacing().item_spacing.x;
        let font = egui::TextStyle::Body.resolve(ui.style());
        let fits = ui.painter().layout_no_wrap(says.clone(), font, egui::Color32::WHITE).size().x <= room + 0.5;
        let label = egui::Label::new(says).sense(egui::Sense::CLICK);
        // (Not a stop for Tab of its own: the toggle beside it is.)
        let line = ui.scope(|ui| {
            ui.set_max_width(room.max(80.0));
            ui.add(if fits { label.extend() } else { label.wrap() })
        });
        let line = line.inner.on_hover_text(
            "What x and y measure. Click to choose another point of the box, or another point to measure from \
             (which moves nothing: x and y change to match).",
        );
        if line.clicked() {
            section.toggle(ui);
        }
        help |= help_button(ui, "What x and y measure, and the rest of a box's numbers");
    });
    let line_w = header.response.rect.width();
    let body = section.show_body_indented(&header.response, ui, |ui| {
        let weak = ui.visuals().weak_text_color();
        // Wrapped as wide as the line it explains: at the width offered, it would make the
        // panel by the box as wide as the room its first layout is offered (see `panel_by`).
        ui.scope(|ui| {
            // (Never wider than the room there is: past a narrow pane's edge, it would take
            // the pane's scroll bar out of sight.)
            ui.set_max_width((line_w - ui.spacing().indent).min(ui.available_width()).max(1.0));
            ui.add(
                egui::Label::new(
                    egui::RichText::new(
                        "These choose what x and y measure, not where the box is: choosing them never moves it, \
                         and x and y change to match. On the canvas, x and y run from the amber cross to the ring.",
                    )
                    .small()
                    .color(weak),
                )
                .wrap(),
            );
        });
        egui::Grid::new(("box-measure-grid", how.salt)).num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            ui.label(BOX_POINT).on_hover_text(
                "The point of the box that x and y give the place of; a size or angle typed scales and turns the \
                 box about it. Choosing another moves nothing: x and y then give that point.",
            );
            reference_grid(ui, &mut m.reference, Some(BOX_POINT), how.salt);
            ui.end_row();
            ui.label(MEASURED_FROM).on_hover_text(
                "The point x and y count from: one of the canvas, of the box round what is selected, or of what \
                 a layer holds (its bounds). \
                 Choosing another moves nothing: x and y then count from it.",
            );
            // The menu beside its label, the grid of its points in a row of its own below (in
            // one row, the grid would stand taller than the label's row).
            let menu =
                base_menu(ui, &mut m.origin.base, doc, how.selection, &format!("{}-from", how.salt), MEASURED_FROM);
            (measure_menu_open, m.picked[0]) = (menu.open, m.picked[0] || menu.picked);
            ui.end_row();
            ui.label("");
            reference_grid(ui, &mut m.origin.point, Some(MEASURED_FROM), &format!("{}-from", how.salt));
            ui.end_row();
        });
    });
    measuring.push(header.response.rect);
    measuring.extend(body.map(|r| r.response.rect));
    egui::Grid::new(("box-align-to", how.salt)).num_columns(2).spacing([8.0, 6.0]).min_col_width(LABELS).show(
        ui,
        |ui| {
            ui.label(ALIGN_TO).on_hover_text(
                "Moves the box against the canvas, the box round what is selected, or what a layer holds: click \
                 where on it the box is to go.",
            );
            let menu = base_menu(ui, &mut m.align_to, doc, how.selection, &format!("{}-align", how.salt), ALIGN_TO);
            m.picked[1] |= menu.picked;
            ui.end_row();
            ui.label("");
            let keeps = how.places && matches!(m.align_to, Base::Layer(_));
            let picked = align_grid(ui, &holds, &called(doc, m.align_to), keeps, how.salt);
            if let Some(i) = picked.shown {
                let [dx, dy] = moves[i];
                show_where(ui.ctx(), how.doc, how.corners.map(|[x, y]| [x + dx, y + dy]));
            }
            if let Some(i) = picked.clicked {
                // One whose placing holds moves nothing (not even by what working it out again
                // comes to, a hair's breadth for a turned box), but is entered all the same: a
                // paste aligned with a layer it lies on already is aligned with it as much.
                let [dx, dy] = moves[i];
                if !holds[i] {
                    (p.x, p.y) = (before.x + dx, before.y + dy);
                    // The numbers above, and the box, were shown where it was: shown at once
                    // where it is.
                    ui.ctx().request_discard("a box aligned");
                }
                if how.places {
                    let [ox, oy] = (how.point_of)(i);
                    entered.extend(align_entries([ox + dx, oy + dy], m.align_to, i, &onto));
                }
            }
            ui.end_row();
        },
    );
    // The numbers above were shown measured as before: shown again at once, measured so now
    // (by the caller, which measures them).
    if *m != measured {
        ui.ctx().request_discard("a box's numbers are measured otherwise");
    }
    if measure_menu_open || measuring.into_iter().any(|r| engaged(ui, r)) {
        note_measuring(ui.ctx(), how.doc);
    }
    Done { typed: *p != before, help }
}

/// What the user did with a box's fields ([`fields`]).
pub struct Done {
    /// A number was changed.
    pub typed: bool,
    /// The help on a box's numbers was asked for.
    pub help: bool,
}

/// A small button for the help on a box's numbers, saying `tip` on hover. Returns whether it
/// was pressed.
fn help_button(ui: &mut egui::Ui, tip: &str) -> bool {
    // (Of a width known before it is laid out: the line before it wraps in what it leaves.)
    let r = ui.add_sized(egui::vec2(HELP_W, 0.0), egui::Button::new("?").small()).on_hover_text(tip);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, HELP_LABEL));
    r.clicked()
}

/// What the help buttons by a box's numbers are read out as.
pub const HELP_LABEL: &str = "Help on a box's numbers";

/// The most decimal places each box's lengths show in pixels, in its fields and on its marks:
/// the transform box's, the crop box's (which cuts whole pixels) and the selection's box's.
pub const TRANSFORM_PX_DECIMALS: usize = 1;
pub const CROP_PX_DECIMALS: usize = 0;
pub const SELECTION_PX_DECIMALS: usize = 2;

/// The width of a help button by a box's numbers, and of the close button atop them.
const HELP_W: f32 = 22.0;

/// The corners (in the document) of the box whose numbers are `p` as `typing` (a number of
/// it, and what is typed for it) or `scale` (a scale typed, in percent of `how.scale_of`)
/// would make it once entered: as the fields enter it ([`with_number`], [`scaled`]), then
/// the caller (`how.made`). `None` if nothing is typed, or it would change nothing.
fn typed_box(p: &Params, typing: Option<(BoxNumber, f64)>, scale: Option<f64>, how: &Fields) -> Option<[[f64; 2]; 4]> {
    let q = match (typing, scale, how.scale_of) {
        (Some((number, v)), ..) => with_number(p, number, v, how),
        (None, Some(pct), Some(own)) => scaled(p, pct, own),
        _ => return None,
    };
    (q != *p).then(|| (how.made)(&q))
}

/// The numbers `p` with `number` made `v`, as entering it does: a side keeps the other in
/// proportion if `how.keep` says, within `how.sides`.
fn with_number(p: &Params, number: BoxNumber, v: f64, how: &Fields) -> Params {
    let fit = |v: f64| v.clamp(*how.sides.start(), *how.sides.end());
    let mut q = *p;
    match number {
        BoxNumber::X => q.x = v,
        BoxNumber::Y => q.y = v,
        BoxNumber::Width => {
            q.width = v;
            if let Some(r) = how.keep {
                q.height = fit(v / r);
            }
        }
        BoxNumber::Height => {
            q.height = v;
            if let Some(r) = how.keep {
                q.width = fit(v * r);
            }
        }
        BoxNumber::Angle => q.angle = v,
    }
    q
}

/// The numbers `p` scaled to `pct` percent of `own`, the box's own width.
fn scaled(p: &Params, pct: f64, own: f64) -> Params {
    let k = pct / 100.0 * own / p.width;
    Params { width: p.width * k, height: p.height * k, ..*p }
}

/// What the grid of the box's points is called.
const BOX_POINT: &str = "Box point";
/// What the menu and grid of what the position counts from are called.
const MEASURED_FROM: &str = "Measured from";
/// What the menu of what the Align grid aligns the box with is called.
const ALIGN_TO: &str = "Align to";
/// How wide the fields' labels are at least, so that their two grids' columns line up.
const LABELS: f32 = 64.0;

/// What the user did with an Align grid: the point clicked, and the one whose placing is to
/// be shown (under the pointer, or else with the focus).
struct Picked {
    clicked: Option<usize>,
    shown: Option<usize>,
}

/// A 3 × 3 grid of buttons, each putting a box at its point of `onto` (as a sentence names
/// it: "the canvas"): drawn as a frame with a small box in that place, those whose placing
/// holds already (`holds`) drawn chosen, and read out as "Align: Top left". Like the grids of
/// points, it is one stop for Tab (a button whose placing holds, else the center's), and the
/// arrow keys move the focus within it; Enter or Space presses the button with the focus.
/// `keeps`: whether aligning is kept with the layers the box places (with a layer), which the
/// tooltip of a button whose placing holds says pressing it does.
fn align_grid(ui: &mut egui::Ui, holds: &[bool; 9], onto: &str, keeps: bool, salt: &str) -> Picked {
    let at_id = egui::Id::unique(("box-align-at", salt));
    let at = ui.data(|d| d.get_temp::<usize>(at_id)).unwrap_or_else(|| holds.iter().position(|&h| h).unwrap_or(4));
    let (mut ids, mut focused) = ([egui::Id::NULL; 9], None);
    let mut picked = Picked { clicked: None, shown: None };
    egui::Grid::new(("box-align", salt)).spacing([2.0, 2.0]).show(ui, |ui| {
        for row in 0..3 {
            for col in 0..3 {
                let i = row * 3 + col;
                let sense = if i == at { egui::Sense::click() } else { egui::Sense::CLICK };
                let (rect, r) = ui.allocate_exact_size(egui::vec2(26.0, 20.0), sense);
                let r = r.on_hover_ui(|ui| {
                    ui.label(align_tip(i, onto, holds[i], keeps));
                });
                r.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::Button, true, holds[i], format!("Align: {}", POINTS[i].1))
                });
                ids[i] = r.id;
                if ui.is_rect_visible(rect) {
                    let look = ui.style().interact_selectable(&r, holds[i]);
                    let painter = ui.painter();
                    painter.rect(rect, 3.0, look.weak_bg_fill, look.bg_stroke, egui::StrokeKind::Inside);
                    if r.has_focus() {
                        painter.rect_stroke(rect, 3.0, ui.visuals().selection.stroke, egui::StrokeKind::Outside);
                    }
                    // What it aligns with, and the box in its place there.
                    let frame = rect.shrink2(egui::vec2(5.0, 4.0));
                    let line = egui::Stroke::new(1.0, look.fg_stroke.color.gamma_multiply(0.6));
                    painter.rect_stroke(frame, 1.0, line, egui::StrokeKind::Inside);
                    let size = frame.size() * 0.45;
                    let corner = frame.min + (frame.size() - size) * egui::vec2(col as f32, row as f32) * 0.5;
                    painter.rect_filled(egui::Rect::from_min_size(corner, size), 1.0, look.fg_stroke.color);
                }
                if r.has_focus() {
                    focused = Some(i);
                    if r.gained_focus() {
                        // Another frame at once, which locks the arrows (below) before one comes.
                        ui.ctx().request_repaint();
                    }
                }
                if r.hovered() {
                    picked.shown = Some(i);
                }
                if r.clicked() {
                    picked.clicked = Some(i);
                }
            }
            ui.end_row();
        }
    });
    // Kept only while the grid has the focus: once it leaves, the stop is again the button
    // whose placing holds, else the center's.
    match focused {
        Some(f) => {
            picked.shown = picked.shown.or(Some(f));
            let at = arrows_in_grid(ui, &ids, f);
            ui.data_mut(|d| d.insert_temp(at_id, at));
        }
        None => ui.data_mut(|d| d.remove::<usize>(at_id)),
    }
    picked
}

/// What the Align grid's button `i` does, said on hover: putting the box against `onto` (as
/// a sentence names it), and whether it is there (`holds`), and if so, what pressing it does
/// all the same (`keeps`: aligns the layers it places with that layer, for Re-apply).
fn align_tip(i: usize, onto: &str, holds: bool, keeps: bool) -> String {
    let name = POINTS[i].1.to_lowercase();
    let tip = match i {
        4 => format!("Center the box on {onto}."),
        0 | 2 | 6 | 8 => format!("Put the box in the {name} corner of {onto}."),
        3 | 5 => format!("Put the box against the {name} side of {onto}, centered along it."),
        _ => format!("Put the box against the {name} of {onto}, centered along it."),
    };
    match (holds, keeps) {
        (true, true) => {
            format!("{tip} It is there; pressed, it stays aligned so: Re-apply Placement puts it back there.")
        }
        (true, false) => format!("{tip} (It is there.)"),
        (false, _) => tip,
    }
}

/// How far the Align grid's point `i` moves the box whose corners are `corners` (in the
/// document): so that the bounds round them, turned or not, put that point on `onto`'s (a
/// rectangle of the document): their corner in the corner, the middle of a side on the
/// middle of the side, the center on the center. A box whose sides run along the axes goes
/// on whole pixels along each axis it is a whole number of pixels across, rounding to the
/// nearest (ties toward the top left, as a paste is centered), so that a picture of odd size
/// centered stays sharp, turned a quarter or flipped as well, and a selection's edges whole.
pub(crate) fn aligning(corners: &[[f64; 2]; 4], i: usize, onto: &FRect) -> [f64; 2] {
    let lo = [0, 1].map(|k| corners.iter().map(|c| c[k]).fold(f64::INFINITY, f64::min));
    let hi = [0, 1].map(|k| corners.iter().map(|c| c[k]).fold(f64::NEG_INFINITY, f64::max));
    let side = [hi[0] - lo[0], hi[1] - lo[1]];
    let [u, v] = point_at(i);
    let t = point_on(onto, i);
    let mut by = [t[0] - (lo[0] + u * side[0]), t[1] - (lo[1] + v * side[1])];
    // Along the axes: each corner on one side or the other of the bounds, along each axis.
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let upright = corners.iter().all(|c| (0..2).all(|k| near(c[k], lo[k]) || near(c[k], hi[k])));
    for k in 0..2 {
        if upright && (side[k] - side[k].round()).abs() < 1e-6 {
            // From the whole side, not the bounds' difference, whose rounding (a quarter turn,
            // far from the origin) would tip a tie one way or the other from frame to frame.
            let start = t[k] - [u, v][k] * side[k].round();
            by[k] = (start - 0.5).ceil() - lo[k];
        }
    }
    by
}

/// What the Align grid's point `i` enters for the box it has put there (`own`, its own point
/// `i`, in the document), aligned with `onto` (what `with` is): its x and y from that point of
/// a layer, where the box's own point is there (an upright box, on whole pixels: as near as a
/// pixel), so that a placement keeps it aligned with that layer. Else nothing: aligned with
/// the canvas or the selection, which a placement does not keep, or by its bounds, which a
/// turned box's own point is not on, it would only take the place of a number entered
/// before, which a placement keeps while the box is still where it says, and drops once the
/// box has moved (`transform::placement_made`).
fn align_entries(own: [f64; 2], with: Base, i: usize, onto: &FRect) -> Vec<Entered> {
    let t = point_on(onto, i);
    let off = [own[0] - t[0], own[1] - t[1]];
    if !matches!(with, Base::Layer(_)) || off.iter().any(|o| o.abs() >= 1.0) {
        return Vec::new();
    }
    let typed = |v: f64| if v.abs() < 1e-9 { "0".to_owned() } else { format!("{v}px") };
    let at = Some((i, Origin { base: with, point: i }));
    vec![
        Entered { number: BoxNumber::X, text: typed(off[0]), at },
        Entered { number: BoxNumber::Y, text: typed(off[1]), at },
    ]
}

/// Whether the pointer or the focus is in `rect` of the fields of `ui`, as far as shown.
fn engaged(ui: &egui::Ui, rect: egui::Rect) -> bool {
    let ctx = ui.ctx();
    let shown = rect.intersect(ui.clip_rect());
    let focused = ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id));
    ui.rect_contains_pointer(shown) || focused.is_some_and(|r| shown.contains_rect(r.rect))
}

/// Notes that what the position of the box on document `doc` measures is in use this pass,
/// for [`paint_marks`].
fn note_measuring(ctx: &egui::Context, doc: DocId) {
    // (Read outside `data_mut`, which holds the context's lock.)
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(measuring_id(), (pass, doc)));
}

/// Notes, for [`paint_marks`], where the Align grid's point under the pointer would put the
/// box on document `doc` this pass: `corners`, in the document.
fn show_where(ctx: &egui::Context, doc: DocId, corners: [[f64; 2]; 4]) {
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(where_id(), (pass, doc, corners)));
}

/// The box outlined on document `doc` in the last pass ([`show_where`]: by a number typed, or
/// a point of the Align grid under the pointer), in the document; for tests.
#[cfg(test)]
pub fn outlined_last_pass(ctx: &egui::Context, doc: DocId) -> Option<[[f64; 2]; 4]> {
    let there: Option<(u64, DocId, [[f64; 2]; 4])> = ctx.data(|d| d.get_temp(where_id()));
    let last = ctx.cumulative_pass_nr().checked_sub(1)?;
    there.filter(|&(pass, d, _)| pass == last && d == doc).map(|(_, _, corners)| corners)
}

/// Where the pass in which what a box's position measures was last in use, and its image,
/// are kept.
fn measuring_id() -> egui::Id {
    egui::Id::unique("box-numbers-measuring")
}

/// Where the box the Align grid would make, its pass and its image, are kept.
fn where_id() -> egui::Id {
    egui::Id::unique("box-numbers-align-where")
}

/// Where the marks the canvases have queued this pass are kept.
fn marks_id() -> egui::Id {
    egui::Id::unique("box-numbers-marks")
}

/// A canvas with a box, as it was drawn, for [`paint_marks`] to show on it what the box's
/// fields do: queued while the canvas is drawn, painted once the panels whose fields it
/// answers to have been.
#[derive(Clone)]
struct Mark {
    doc: DocId,
    /// Where the canvas is painted, and its area on screen.
    layer: egui::LayerId,
    clip: egui::Rect,
    /// Turns document pixels into points on screen, as the canvas does.
    view: crate::doc::View,
    ppp: f32,
    /// In the document: the point the box's position counts from, and the box's point it
    /// gives.
    from: [f64; 2],
    point: [f64; 2],
    accent: egui::Color32,
    /// What x and y are told in on the lines between them, as the fields tell them: the
    /// unit, the image's resolution, and the places the box's lengths show in pixels.
    unit: Unit,
    ppi: f64,
    px_decimals: usize,
}

impl Mark {
    /// Document point `p`, on screen.
    fn screen(&self, p: [f64; 2]) -> egui::Pos2 {
        self.view.screen_rect.min + self.view.to_screen(egui::Vec2::new(p[0] as f32, p[1] as f32)) / self.ppp
    }
}

/// The point the boxes' positions on document `d` count from (shown in its stead, if that one
/// cannot be counted from, the canvas's top-left corner: the box round what is selected too,
/// unless `selection`), and where it is in the document as history has it (as the fields
/// count from it).
pub fn counted(d: &crate::doc::DocState, selection: bool) -> (Origin, [f64; 2]) {
    let doc = d.history.doc();
    let origin = counted_from(d.origin, doc, selection);
    (origin, origin.locate(doc).expect("counted_from gives one there"))
}

/// Queues, for [`paint_marks`], the box on document `d`'s canvas, painted by `painter` (whose
/// clip is the canvas's area): `point` is the box's point its position gives (in the
/// document), counted from what its fields count from (the selection's box too, if
/// `selection`: see [`counted`]), told in `unit` as its fields tell it (`px_decimals`: one
/// of the `*_PX_DECIMALS`).
pub fn mark(
    painter: &egui::Painter,
    d: &crate::doc::DocState,
    point: [f64; 2],
    accent: egui::Color32,
    selection: bool,
    unit: Unit,
    px_decimals: usize,
) {
    let (_, from) = counted(d, selection);
    let m = Mark {
        doc: d.id,
        layer: painter.layer_id(),
        clip: painter.clip_rect(),
        view: d.view,
        ppp: painter.ctx().pixels_per_point(),
        from,
        point,
        accent,
        unit,
        ppi: d.doc().resolution,
        px_decimals,
    };
    painter.ctx().data_mut(|data| data.get_temp_mut_or_default::<Vec<Mark>>(marks_id()).push(m));
}

/// The colour of what a box's position measures: apart from the accent the boxes and the
/// selection are drawn in, so that it is not taken for part of them.
pub(crate) const MEASURE_COLOR: egui::Color32 = egui::Color32::from_rgb(255, 176, 32);

/// Paints, over the canvases that queued a box this pass, what its fields do while they are
/// in use. Where a point of the Align grid under the pointer would put the box: its outline
/// there, filled faintly. What x and y measure, while the position or how it is measured is
/// in use: a cross on the point measured from, a ring round the box's point (round, not
/// over, the handle that may be there), and between them a line along x and then y, each
/// named. Called once the panels have been drawn, which the canvases may be drawn before.
pub fn paint_marks(ctx: &egui::Context) {
    use egui::{Align2, Color32, FontId, Shape, Stroke};
    let pass = ctx.cumulative_pass_nr();
    let marks = ctx.data_mut(|d| std::mem::take(d.get_temp_mut_or_default::<Vec<Mark>>(marks_id())));
    let measuring: Option<(u64, DocId)> = ctx.data(|d| d.get_temp(measuring_id()));
    let there: Option<(u64, DocId, [[f64; 2]; 4])> = ctx.data(|d| d.get_temp(where_id()));
    let halo = |width| Stroke::new(width, Color32::from_black_alpha(120));
    for m in marks {
        let painter = ctx.layer_painter(m.layer).with_clip_rect(m.clip);
        if let Some((_, _, corners)) = there.filter(|&(p, d, _)| p == pass && d == m.doc) {
            let outline: Vec<egui::Pos2> = corners.iter().map(|&c| m.screen(c)).collect();
            painter.add(Shape::convex_polygon(outline.clone(), m.accent.gamma_multiply(0.18), Stroke::NONE));
            painter.add(Shape::closed_line(outline.clone(), halo(3.5)));
            painter.add(Shape::closed_line(outline, Stroke::new(1.5, m.accent)));
        }
        if measuring != Some((pass, m.doc)) {
            continue;
        }
        let (a, corner, b) = (m.screen(m.from), m.screen([m.point[0], m.from[1]]), m.screen(m.point));
        // Only what is in view is drawn: a box far off at a close zoom is millions of points away.
        let view = m.clip.expand(8.0);
        let line = Stroke::new(1.5, MEASURE_COLOR);
        // Each leg named with what it measures, as the fields tell it: a measure, not a
        // change to come.
        let told = |v: f64| crate::number_field::show_length(v, m.unit, m.ppi, m.px_decimals);
        let names = [format!("x = {}", told(m.point[0] - m.from[0])), format!("y = {}", told(m.point[1] - m.from[1]))];
        let [x_name, y_name] = names;
        let legs = [(x_name, a, corner), (y_name, corner, b)].map(|(name, p, q)| (name, clipped(p, q, view)));
        for (_, leg) in &legs {
            for stroke in [halo(3.5), line] {
                if let Some((from, to)) = *leg {
                    painter.line_segment([from, to], stroke);
                }
            }
        }
        // Each leg named, beside the middle of what shows of it (where that is long enough to
        // name).
        for (name, leg) in legs {
            if let Some((p, q)) = leg.filter(|(p, q)| p.distance(*q) > 24.0) {
                let mid = p.lerp(q, 0.5);
                let label = painter.layout_no_wrap(name, FontId::proportional(13.0), Color32::BLACK);
                let at = Align2::CENTER_CENTER.anchor_size(mid + egui::vec2(9.0, -9.0), label.size());
                painter.rect_filled(at.expand(2.0), 3.0, MEASURE_COLOR);
                painter.galley(at.min, label, Color32::BLACK);
            }
        }
        // The cross along the image's axes, as the lines run (the view may be turned): its
        // directions taken far apart, so that they hold at the farthest zoom.
        const FAR: f64 = 1e4;
        const ARM: f32 = 7.0;
        let axis = |to: [f64; 2]| (m.screen(to) - a).normalized() * ARM;
        let (x, y) = (axis([m.from[0] + FAR, m.from[1]]), axis([m.from[0], m.from[1] + FAR]));
        for stroke in [halo(4.5), Stroke::new(2.0, MEASURE_COLOR)] {
            painter.line_segment([a - x, a + x], stroke);
            painter.line_segment([a - y, a + y], stroke);
        }
        // Wider than a handle's corners (a handle is 8 points square).
        const RING: f32 = 8.0;
        painter.circle_stroke(b, RING, halo(4.0));
        painter.circle_stroke(b, RING, Stroke::new(2.0, MEASURE_COLOR));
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
    if focused {
        *chosen = arrows_in_grid(ui, &ids, *chosen);
    }
}

/// The arrow keys of a 3 × 3 grid of buttons (`ids`, row by row) that is one stop for Tab,
/// button `at`, which has the focus: each arrow pressed since the last frame moves the focus
/// on to the next button that way. The arrows are the grid's meanwhile (from the frame after
/// it got the focus): at its edges, where they move nothing, egui would move the focus out
/// of it by them. Returns the button with the focus now.
fn arrows_in_grid(ui: &egui::Ui, ids: &[egui::Id; 9], at: usize) -> usize {
    let arrows = egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
    ui.memory_mut(|m| m.set_focus_lock_filter(ids[at], arrows));
    // Each arrow pressed since the last frame, in turn.
    let next = ui.input_mut(|input| {
        let mut to = at;
        input.events.retain(|e| {
            let egui::Event::Key { key, pressed: true, modifiers, .. } = e else { return true };
            let (row, col) = (to / 3, to % 3);
            let step = match key {
                egui::Key::ArrowLeft if modifiers.is_none() => (col > 0).then(|| to - 1),
                egui::Key::ArrowRight if modifiers.is_none() => (col < 2).then(|| to + 1),
                egui::Key::ArrowUp if modifiers.is_none() => (row > 0).then(|| to - 3),
                egui::Key::ArrowDown if modifiers.is_none() => (row < 2).then(|| to + 3),
                _ => return true,
            };
            to = step.unwrap_or(to);
            false
        });
        to
    });
    if next != at {
        ui.memory_mut(|m| m.request_focus(ids[next]));
        // Another frame at once, in which the button with the focus locks the arrows.
        ui.ctx().request_repaint();
    }
    next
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
    let own_selection = s.moves_the_selection();
    let (origin, [cx, cy]) = counted(d, !own_selection);
    let before = d.history.doc();
    let align_to = aligned_with(d.align_to, before, !own_selection);
    let mut m = Measure { unit, reference, origin, align_to, picked: [false; 2] };
    let p = s.params_at(at);
    let mut q = Params { x: p.x - cx, y: p.y - cy, ..p };
    // What numbers entered do (keeping a shear), and the box it makes.
    let entering = |q: &Params| s.edited(&p, &Params { x: q.x + cx, y: q.y + cy, ..*q }, at);
    let how = Fields {
        keep: aspect.then(|| p.width / p.height),
        scale_of: Some(s.frame.width()),
        px_decimals: TRANSFORM_PX_DECIMALS,
        sides: 0.01..=1e6,
        salt,
        doc: id,
        corners: s.corners(),
        point_of: &|i| {
            let q = s.params_at(point_at(i));
            [q.x, q.y]
        },
        selection: !s.moves_the_selection(),
        places: true,
        made: &|q| {
            let m = entering(q);
            s.frame.corners().map(|c| m.apply(c))
        },
    };
    let mut entered = Vec::new();
    let done = fields(ui, &mut q, &mut m, before, ppi, &how, &mut entered);
    if done.typed {
        let moved = entering(&q);
        d.set_box(moved, None);
    }
    // What was typed, as it was measured (as the fields showed it: a unit, point or origin
    // chosen below them counts from the next frame), for the layers to be placed so again.
    if let Some(s) = d.transform.as_mut() {
        for Entered { number, text, at } in entered {
            let Ok(expr) = opal_core::expr::Expr::parse(&text) else { continue };
            let keep = aspect && matches!(number, BoxNumber::Width | BoxNumber::Height);
            let (anchor, origin) = at.unwrap_or((reference, origin));
            s.given.push(crate::transform::Given { number, expr, unit, anchor, origin, keep });
        }
    }
    keep_chosen(d, &m, origin, align_to);
    let before = d.history.doc();
    let scope = Scope { doc: Some(before), ppi, unit: m.unit, origin: [cx, cy], own: Some(own(&q)) };
    let rect = Rect { canvas: canvas.to_f(), from: [cx, cy], origin, at, scope };
    let mut refused = None;
    // Its position is measured as the box's is: in use, the canvas marks what from.
    let fitting = ui.scope(|ui| fit_into(ui, &mut d.fit_rect, &rect, salt));
    if engaged(ui, fitting.response.rect) {
        note_measuring(ui.ctx(), id);
    }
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
    finish(st, &m, &done);
}

/// Keeps on image `d` what of `m` the user chose there: what the position counts from and
/// what the Align grid aligns with, when changed from `origin` and `align_to` (as they were
/// shown) or picked from their menus. One only shown in the stead of another (a layer gone)
/// is not the user's choice.
fn keep_chosen(d: &mut crate::doc::DocState, m: &Measure, origin: Origin, align_to: Base) {
    if m.origin != origin || m.picked[0] {
        d.origin = m.origin;
    }
    if m.align_to != align_to || m.picked[1] {
        d.align_to = m.align_to;
    }
}

/// Keeps what of `m` belongs to every image (the box's point and the unit), and opens the
/// help on a box's numbers if `done` says it was asked for.
fn finish(st: &mut AppState, m: &Measure, done: &Done) {
    set_reference(st, m.reference);
    if m.unit != st.unit() {
        st.set_unit(m.unit);
    }
    if done.help {
        st.help = Some(crate::state::HelpTopic::BoxNumbers);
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
            let from_point = POINTS[usize::from(p.from_anchor).min(8)].1.to_lowercase();
            let how = format!(
                "The box's {} from the {from_point} of {from}; a bare number in {}.",
                POINTS[usize::from(p.anchor).min(8)].1.to_lowercase(),
                p.unit
            );
            // A position from a layer says which: it follows that layer (a plain 0 from it
            // most of all, which would read as no place at all).
            let label = match (p.number, p.from_layer) {
                (BoxNumber::X | BoxNumber::Y, Some(_)) => {
                    format!("{} = {text}, from the {from_point} of {from}", p.number.name())
                }
                _ => format!("{} = {text}", p.number.name()),
            };
            ui.label(label).on_hover_text(how);
        }
        let tip = "Work these out again, as things are now, and put the box where they say.";
        again = ui.button(format!("{}  Re-apply", crate::icons::REAPPLY)).on_hover_text(tip).clicked();
    });
    again
}

/// `base`, if it can be aligned with in `doc` (its layer there and holding something;
/// something selected, and `selection` allowing it); else the canvas.
pub(crate) fn aligned_with(base: Base, doc: &Document, selection: bool) -> Base {
    let allowed = selection || base != Base::Selection;
    if allowed && base.rect(doc).is_some() { base } else { Base::Canvas }
}

/// `origin`, if it can be counted from in `doc` (its layer there and holding something;
/// something selected, and `selection` allowing it); else the canvas's top-left corner.
fn counted_from(origin: Origin, doc: &Document, selection: bool) -> Origin {
    let allowed = selection || origin.base != Base::Selection;
    if allowed && origin.locate(doc).is_some() { origin } else { Origin::default() }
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
    let (b, _) = d.crop_box();
    let (origin, from) = counted(d, true);
    let doc = d.history.doc();
    let align_to = aligned_with(d.align_to, doc, true);
    let mut m = Measure { unit, reference, origin, align_to, picked: [false; 2] };
    let mut p = b.numbers(from, at);
    let entering = |q: &Params| EditBox::from_numbers(q, from, at);
    let how = Fields {
        keep: crate::crop::aspect(&settings, f64::from(c.width) / f64::from(c.height)),
        scale_of: None,
        px_decimals: CROP_PX_DECIMALS,
        sides: 1.0..=f64::from(crate::dialogs::MAX_SIDE),
        salt,
        doc: id,
        corners: b.corners(),
        point_of: &|i| {
            let q = b.numbers([0.0, 0.0], point_at(i));
            [q.x, q.y]
        },
        selection: true,
        places: false,
        made: &|q| entering(q).corners(),
    };
    let done = fields(ui, &mut p, &mut m, doc, ppi, &how, &mut Vec::new());
    if done.typed {
        d.hold_crop(entering(&p));
    }
    keep_chosen(d, &m, origin, align_to);
    finish(st, &m, &done);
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
    let (origin, from) = counted(d, false);
    let doc = d.history.doc();
    let align_to = aligned_with(d.align_to, doc, false);
    let mut m = Measure { unit, reference, origin, align_to, picked: [false; 2] };
    let shown = EditBox::of_shape(&shape);
    let mut p = shown.numbers(from, at);
    let entering = |q: &Params| EditBox::from_numbers(q, from, at);
    let how = Fields {
        keep: None,
        scale_of: None,
        px_decimals: SELECTION_PX_DECIMALS,
        sides: 0.01..=FAR,
        salt,
        doc: id,
        corners: shown.corners(),
        point_of: &|i| {
            let q = shown.numbers([0.0, 0.0], point_at(i));
            [q.x, q.y]
        },
        selection: false,
        places: false,
        made: &|q| entering(q).corners(),
    };
    let done = fields(ui, &mut p, &mut m, doc, ppi, &how, &mut Vec::new());
    if done.typed {
        let shape = entering(&p).shape(&shape);
        let before = d.pixel_selection().expect("one with a shape").before_last();
        crate::select_tool::reshape(d, &before, shape, combine, "Edit selection");
    }
    keep_chosen(d, &m, origin, align_to);
    finish(st, &m, &done);
}

/// The numbers button by a box, which opens and closes its fields beside it (`open`, as
/// [`AppState::box_numbers`] holds it).
pub fn toggle(ui: &mut egui::Ui, open: &mut bool) {
    let tip = if *open {
        "Hide the numbers. The box stays as it is."
    } else {
        "Type the box's exact position, size and angle, in any unit"
    };
    let b = egui::Button::new(crate::theme::icon(crate::icons::NUMBERS, 16.0)).selected(*open);
    if ui.add(b).on_hover_text(tip).clicked() {
        *open = !*open;
    }
}

/// What was asked of the panel of a box's numbers ([`panel_by`]).
pub struct PanelAsked {
    /// To close it, the box kept as it is.
    pub close: bool,
    /// For the help on a box's numbers.
    pub help: bool,
}

/// Shows `show` in a panel beside what lies within `corners` on screen (a box, and its
/// toolbar), inside `view`: to its right if there is room, else to its left, else (a box
/// filling the view) in the view's top-right corner; never out of the view. Atop it, `title`
/// (what the box is), and buttons for the help and to close it, which say that the box is
/// kept as it is (as the numbers button under the box, which opened it, closes it too).
pub fn panel_by(
    ctx: &egui::Context,
    id: egui::Id,
    view: egui::Rect,
    corners: &[egui::Pos2],
    title: &str,
    show: impl FnOnce(&mut egui::Ui),
) -> PanelAsked {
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
    // The buttons atop the fields end over their right edge, as they were last laid out. Laid
    // out right to left in all the room there is, the row (or a separator) would take the 600
    // points an area's first layout offers, and the area keeps the size it took. (Left to
    // right after a gap, so that Tab reaches them in the order they are read.)
    let wide_id = id.with("fields-wide");
    let wide: f32 = ctx.data(|d| d.get_temp(wide_id)).unwrap_or(0.0);
    let mut asked = PanelAsked { close: false, help: false };
    egui::Area::new(id).order(egui::Order::Foreground).fixed_pos(pos).pivot(pivot).constrain_to(view).show(ctx, |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            let left = ui.cursor().left();
            let header = ui.horizontal(|ui| {
                ui.label(egui::RichText::new(title).strong());
                let buttons = 2.0 * HELP_W + ui.spacing().item_spacing.x;
                ui.add_space((left + wide - ui.cursor().left() - buttons).max(0.0));
                asked.help = help_button(ui, "What a box's numbers do, and how");
                let close = egui::Button::new(crate::theme::icon(crate::icons::CLOSE, 14.0)).small();
                let close = ui.add_sized(egui::vec2(HELP_W, 0.0), close);
                let close = close.on_hover_text("Close the numbers. The box stays as it is.");
                close.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, CLOSE_LABEL));
                asked.close = close.clicked();
            });
            let (line, _) = ui.allocate_exact_size(egui::vec2(0.0, 6.0), egui::Sense::hover());
            let fields = ui.scope(show).response.rect.width();
            let across = left..=left + fields.max(header.response.rect.width());
            ui.painter().hline(across, line.center().y, ui.visuals().widgets.noninteractive.bg_stroke);
            if (fields - wide).abs() > 0.5 {
                ctx.data_mut(|d| d.insert_temp(wide_id, fields));
                ctx.request_repaint();
            }
        });
    });
    asked
}

/// What the button closing the numbers by a box is read out as.
pub const CLOSE_LABEL: &str = "Close the numbers";

/// Does what was asked of the panel of a box's numbers: closes it (the box kept), or opens
/// the help on them.
pub fn answer(st: &mut AppState, asked: PanelAsked) {
    if asked.close {
        st.box_numbers = false;
    }
    if asked.help {
        st.help = Some(crate::state::HelpTopic::BoxNumbers);
    }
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
        assert_eq!(names(bases(&doc, true)), ["Canvas", "g", "   b", "   a", "x"]);
        // A layer's points are its bounds'.
        let center_of_a = Origin { base: Base::Layer(a), point: 4 };
        assert_eq!(center_of_a.locate(&doc), Some([30.0, 40.0]));
        let canvas_end = Origin { base: Base::Canvas, point: 8 };
        assert_eq!(canvas_end.locate(&doc), Some([100.0, 100.0]));
        // One not to count from any more (its layer gone) is the canvas's corner.
        let gone = Origin { base: Base::Layer(LayerId(999)), point: 2 };
        assert_eq!(counted_from(gone, &doc, true), Origin::default());
        assert_eq!(counted_from(center_of_a, &doc, true), center_of_a);
        let _ = b;
    }

    /// Aligning enters x and y only where a placement can keep them: from the point of a layer
    /// aligned with, the box's own point on it (as near as a pixel). Aligned with the canvas
    /// or the selection, or a turned box's own point off it, nothing: what was entered before
    /// is left for the placement to keep while it holds.
    #[test]
    fn aligning_enters_x_and_y_only_from_a_layer_aligned_with() {
        let onto = FRect { x0: 100.0, y0: 50.0, x1: 200.0, y1: 150.0 };
        let center = [150.0, 100.0];
        let layer = Base::Layer(LayerId(7));
        let entered = |own, with| {
            align_entries(own, with, 4, &onto).into_iter().map(|e| (e.number, e.text, e.at)).collect::<Vec<_>>()
        };
        let at = Some((4, Origin { base: layer, point: 4 }));
        assert_eq!(entered(center, layer), [(BoxNumber::X, "0".to_owned(), at), (BoxNumber::Y, "0".to_owned(), at)]);
        // Half a pixel off, on whole pixels: from the layer's center all the same.
        assert_eq!(entered([149.5, 100.0], layer)[0].1, "-0.5px");
        assert!(entered(center, Base::Canvas).is_empty(), "entered aligned with the canvas");
        assert!(entered(center, Base::Selection).is_empty(), "entered aligned with the selection");
        assert!(entered([150.0, 112.0], layer).is_empty(), "entered with the box's own point off the layer's");
    }

    #[test]
    fn align_puts_the_box_s_bounds_against_the_point_on_whole_pixels_where_they_are_whole() {
        let canvas = FRect { x0: 0.0, y0: 0.0, x1: 400.0, y1: 300.0 };
        // An upright box, its corners clockwise from the top left.
        let upright = |x: f64, y: f64, w: f64, h: f64| [[x, y], [x + w, y], [x + w, y + h], [x, y + h]];
        let b = upright(10.0, 20.0, 51.0, 41.0);
        // Centered, an odd box goes half a pixel up and left of the center, on whole pixels;
        // in a corner, exactly there.
        assert_eq!(aligning(&b, 4, &canvas), [164.0, 109.0]);
        assert_eq!(aligning(&b, 8, &canvas), [339.0, 239.0]);
        // Flipped (its corners named the other way round): by its bounds, the same.
        assert_eq!(aligning(&[b[1], b[0], b[3], b[2]], 4, &canvas), [164.0, 109.0]);
        // Turned a quarter, 41 across and 51 down from (15, 15): on whole pixels, as upright.
        let quarter = [[56.0, 15.0], [56.0, 66.0], [15.0, 66.0], [15.0, 15.0]];
        assert_eq!(aligning(&quarter, 4, &canvas), [164.0, 109.0]);
        assert_eq!(aligning(&quarter, 0, &canvas), [-15.0, -15.0]);
        // Turned otherwise: its bounds exactly against the point, whole or not.
        let diamond = [[55.5, 7.5], [105.5, 57.5], [55.5, 107.5], [5.5, 57.5]];
        assert_eq!(aligning(&diamond, 0, &canvas), [-5.5, -7.5]);
        // A side not a whole number of pixels: exactly centered along it.
        assert_eq!(aligning(&upright(0.0, 0.0, 50.5, 41.0), 4, &canvas), [174.75, 129.0]);
        // Against what is not on whole pixels (a layer's bounds, a transformed image's):
        // centered to the nearest whole pixel.
        let fractional = FRect { x0: 100.3, y0: 50.8, x1: 200.3, y1: 150.8 };
        assert_eq!(aligning(&upright(0.0, 0.0, 51.0, 41.0), 4, &fractional), [125.0, 80.0]);
        // Turned a quarter, its corners as a turn works them out (not quite whole, at this
        // place enough to tip a tie worked out from their bounds' difference): its bounds land
        // on whole pixels all the same, ties toward the top left.
        let turn = opal_core::geom::Affine::rotate(std::f64::consts::FRAC_PI_2).about(1024.5, 27.5);
        let far = upright(999.0, 7.0, 51.0, 41.0).map(|p| turn.apply(p));
        let [dx, dy] = aligning(&far, 4, &canvas);
        let lo = [0, 1].map(|k| far.iter().map(|c| c[k]).fold(f64::INFINITY, f64::min));
        assert!(
            (lo[0] + dx - 179.0).abs() < 1e-6 && (lo[1] + dy - 124.0).abs() < 1e-6,
            "{:?}",
            [lo[0] + dx, lo[1] + dy]
        );
    }
}
