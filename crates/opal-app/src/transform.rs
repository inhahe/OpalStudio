//! The transform box: placing a paste, transforming layers, and transforming the selection.
//!
//! A session keeps the document being transformed as the document's pending edit, so the
//! whole session becomes one history state ("Paste", "Transform", "Transform selection") when
//! committed, and cancelling leaves the document as it was. Any other change to the document
//! commits the session first (see [`DocState::commit_pending`]).
//!
//! The box is a rectangle, `frame`, in its own coordinates, carried into the document by
//! `current`. For one object, the frame is the object's own frame and `current` its
//! transform; for several, the frame is their bounding box and starts untransformed. Every
//! object moves by the box's change since the session began.

use crate::clipboard::Pasted;
use crate::doc::{DocState, Pending};
use crate::image_ops::Drawing;
use crate::memory::Allowance;
use crate::snap::{self, Guides, SnapTargets, Snapping, Sticky};
use opal_core::document::{
    BoxNumber, Document, ImageObject, Layer, LayerContent, LayerId, Object, ObjectId, ObjectKind, PixelObject, Placed,
    Placement, Position,
};
use opal_core::geom::{Affine, FRect, IRect};
use opal_core::resample::{self, Sampling};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Paste,
    /// A paste of an image file (Place).
    Place,
    Transform,
    /// The selection itself (Transform Selection): it has no objects; the selection is carried
    /// by the box's change once it is applied.
    Selection,
}

impl Kind {
    /// The history state a session of this kind makes.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Paste => "Paste",
            Kind::Place => "Place",
            Kind::Transform => "Transform",
            Kind::Selection => "Transform selection",
        }
    }
}

/// Why the selection cannot be put in a box: it reaches past every edge (inverted, say).
pub const NO_BOX: &str =
    "The selection reaches past every edge of the image (it was inverted, say), so there is no box to put round it.";

/// Why the selected layers cannot be transformed: none holds anything (a layer cleared of all
/// it held, say).
pub const NOTHING_TO_TRANSFORM: &str = "The selected layers hold nothing to transform.";

/// Why Transform Again cannot be done: no box has been applied to layers in the image.
pub const NOTHING_DONE_YET: &str = "Transform layers first (Ctrl+T): this does the same again.";

/// An object the box moves.
#[derive(Clone, Debug)]
pub struct Target {
    pub layer: LayerId,
    pub object: ObjectId,
    /// Its transform when the session began.
    pub start: Affine,
    /// Whether it was a pixel object, turned into an image object for the session; it
    /// becomes pixels again if it ends where whole pixels can hold it exactly.
    pub was_pixels: bool,
    /// How it was drawn, for an image object, which keeps it unless the box's own drawing
    /// method is changed; `None` to draw it with the box's.
    pub own: Option<Sampling>,
}

/// Where a paste goes.
#[derive(Clone, Debug)]
pub struct PasteInto {
    /// The new layer the pasted image goes on, and where it sits.
    pub layer: LayerId,
    pub position: Position,
    pub name: String,
    /// The layer it can go into instead (baked into its pixels when committed), if there is
    /// a suitable one.
    pub active: Option<LayerId>,
    /// Whether it goes into `active` rather than onto the new layer.
    pub into_active: bool,
    /// For a file placed whose resolution is not the image's: its print size against its
    /// pixels, and which the box is at.
    pub print: Option<PrintSize>,
}

/// A placed file's print size against its pixels: the scale, across and down, that placing
/// it at each gives it (its print size: the image's resolution ÷ the file's, each way; then
/// either fitted to the canvas, if the preference fits large pastes, it is larger, and the
/// user placed it, not a script), and which the box is at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrintSize {
    pub print: [f64; 2],
    pub pixels: [f64; 2],
    /// Whether the box is at the print size (else at the file's pixels).
    pub on: bool,
}

/// How a paste's box begins: as a session of `kind` (a paste, or a file placed) on a layer
/// called `name`, and for a file placed, its print size against its pixels.
pub struct PasteAs {
    pub kind: Kind,
    pub name: String,
    pub print: Option<PrintSize>,
}

/// What a drag on the box does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    Move,
    Rotate,
    /// A corner, clockwise from the frame's top-left (0) to its bottom-left (3).
    Corner(usize),
    /// An edge: top (0), right (1), bottom (2), left (3).
    Edge(usize),
}

/// A drag in progress: what is dragged, where it began (document pixels), the box's
/// transform then, and how what it drags sticks to snap lines.
#[derive(Clone, Copy, Debug)]
pub struct Drag {
    pub handle: Handle,
    pub from: [f64; 2],
    pub start: Affine,
    pub sticky: Sticky,
}

impl Drag {
    pub fn new(handle: Handle, from: [f64; 2], start: Affine) -> Drag {
        Drag { handle, from, start, sticky: Sticky::default() }
    }
}

/// The pointer and keys during a drag, and the settings that shape it.
#[derive(Clone, Copy, Debug)]
pub struct DragInput {
    pub pointer: [f64; 2],
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub aspect_locked: bool,
    /// As the preferences have it, Alt turning it the other way.
    pub snapping: Snapping,
    /// Shift rotates in steps of this many radians.
    pub rotate_step: f64,
}

/// The box as numbers: where the frame's top-left corner is (document pixels), its size in
/// the document, its angle in degrees (clockwise), and whether it is mirrored.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub angle: f64,
    pub mirrored: bool,
}

pub struct Session {
    /// Tells sessions apart: no two sessions get the same one.
    pub serial: u64,
    pub kind: Kind,
    pub targets: Vec<Target>,
    pub frame: FRect,
    /// The box's transform when the session began, and now.
    pub start: Affine,
    pub current: Affine,
    pub sampling: Sampling,
    pub paste: Option<PasteInto>,
    /// The layers selected before, restored by cancelling (the active one last).
    pub was_selected: Vec<LayerId>,
    pub drag: Option<Drag>,
    pub guides: Guides,
    /// Whether the objects are drawn with draft sampling now (while a drag lasts).
    pub draft: bool,
    /// Whether the box's drawing method was changed (so the session changed something even
    /// if the box never moved).
    pub sampling_changed: bool,
    /// The box's numbers given as expressions (typed into its fields, or by a script), as
    /// they were given: kept with its layers if they still hold when it is applied.
    pub given: Vec<Given>,
    /// The layers it places, which keep how: a paste's or a placed file's new layer, or
    /// those selected to transform (a group as itself, not its layers).
    pub placed: Vec<LayerId>,
    /// Whether what it does, applied, becomes what Transform Again does again: a box on
    /// layers, not one placing them again by how they were placed (Re-apply Placement).
    pub repeatable: bool,
}

/// One of a box's numbers given as an expression, and how it was measured then.
#[derive(Clone, Debug)]
pub struct Given {
    pub number: BoxNumber,
    pub expr: opal_core::expr::Expr,
    /// What a bare number in it is in.
    pub unit: opal_core::units::Unit,
    /// The box's point the position gives (an index into
    /// [`box_fields::POINTS`](crate::box_fields::POINTS)), and what it counts from.
    pub anchor: usize,
    pub origin: crate::box_fields::Origin,
    /// For a side: whether the other one was kept in proportion with it.
    pub keep: bool,
}

/// The smallest scale a drag may leave along an axis, so the box never collapses.
const MIN_SCALE: f64 = 1e-4;

/// A serial for a new session.
fn next_serial() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Session {
    /// The history state it makes, as its kind's.
    pub fn label(&self) -> &'static str {
        self.kind.label()
    }

    /// Whether the box is the selection's own (Transform Selection): it neither aligns with
    /// nor counts from the box round what is selected, which it moves.
    pub fn moves_the_selection(&self) -> bool {
        self.kind == Kind::Selection
    }

    /// What the box has done since the session began: the map carrying where things were
    /// then to where they are now.
    pub fn delta(&self) -> Affine {
        self.start.inverse().expect("a box always has a size (see `box_refused`)").then(self.current)
    }

    /// The box's corners in the document, clockwise from the frame's top-left.
    pub fn corners(&self) -> [[f64; 2]; 4] {
        self.frame.corners().map(|p| self.current.apply(p))
    }

    /// The box as numbers, its position that of its top-left corner.
    pub fn params(&self) -> Params {
        self.params_at([0.0, 0.0])
    }

    /// The box as numbers, its position that of the point `at` of it (see
    /// [`box_fields::POINTS`](crate::box_fields::POINTS)), turned with it.
    pub fn params_at(&self, at: [f64; 2]) -> Params {
        box_params(&self.current, &self.frame, at)
    }

    /// The point `at` of the box, in the frame's own coordinates (see [`frame_point`]).
    fn point(&self, at: [f64; 2]) -> [f64; 2] {
        frame_point(&self.current, &self.frame, at)
    }

    /// The box with the numbers changed from `before` (what [`params_at`](Self::params_at)
    /// said for the point `at`) to `after`, as changes to its transform: the size by scaling
    /// along the frame's own sides about that point, the angle by turning about it, then the
    /// point moved to the position. So whatever the transform holds besides (a shear, after a
    /// resize that stretched a turned image) stays.
    pub fn edited(&self, before: &Params, after: &Params, at: [f64; 2]) -> Affine {
        let pivot = self.point(at);
        let ratio = |a: f64, b: f64| if b > 0.0 { (a / b).max(MIN_SCALE) } else { 1.0 };
        let (kx, ky) = (ratio(after.width, before.width), ratio(after.height, before.height));
        let mut m = Affine::scale(kx, ky).about(pivot[0], pivot[1]).then(self.current);
        if after.angle != before.angle {
            let [x, y] = m.apply(pivot);
            m = m.then(Affine::rotate((after.angle - before.angle).to_radians()).about(x, y));
        }
        let [x, y] = m.apply(pivot);
        m.then(Affine::translate(after.x - x, after.y - y))
    }

    /// Where the box would be with the drag `drag` at `input`, what it drags sticking to
    /// `targets`' lines as `drag.sticky` says (which this keeps up to date), and the snap
    /// lines it is stuck to.
    pub fn dragged(&self, drag: &mut Drag, input: &DragInput, targets: &SnapTargets) -> (Affine, Guides) {
        let start = drag.start;
        let Some(inv) = start.inverse() else { return (start, Guides::default()) };
        let tol = input.snapping.tol(input.alt);
        let frame = self.frame;
        let corners = frame.corners();
        let center = frame.center();
        match drag.handle {
            Handle::Move => {
                let mut d = [input.pointer[0] - drag.from[0], input.pointer[1] - drag.from[1]];
                let along = input.shift.then(|| {
                    d = constrain(d);
                    line_of(d)
                });
                let (d, guides) = snap::moved(&mut drag.sticky, d, along, &start.bounds(&frame), targets, tol);
                let mut m = start.then(Affine::translate(d[0], d[1]));
                // A box on the pixel grid stays on it, so a paste at its own size stays crisp.
                if start.grid_map().is_some() {
                    m.e = m.e.round();
                    m.f = m.f.round();
                }
                (m, guides)
            }
            Handle::Rotate => {
                let c = start.apply(center);
                let a0 = (drag.from[1] - c[1]).atan2(drag.from[0] - c[0]);
                let a1 = (input.pointer[1] - c[1]).atan2(input.pointer[0] - c[0]);
                let mut turn = a1 - a0;
                if input.shift && input.rotate_step > 0.0 {
                    let now = start.b.atan2(start.a);
                    let target = ((now + turn) / input.rotate_step).round() * input.rotate_step;
                    turn = target - now;
                }
                (start.then(Affine::rotate(turn).about(c[0], c[1])), Guides::default())
            }
            Handle::Corner(k) | Handle::Edge(k) => {
                let corner = matches!(drag.handle, Handle::Corner(_));
                // The point dragged, in the frame's coordinates, and the one held still.
                let grabbed = if corner { corners[k] } else { midpoint(corners[k], corners[(k + 1) % 4]) };
                let held = if input.ctrl {
                    center
                } else if corner {
                    corners[(k + 2) % 4]
                } else {
                    midpoint(corners[(k + 2) % 4], corners[(k + 3) % 4])
                };
                // The dragged point moves as far as the pointer has (it was grabbed near, not
                // necessarily on, the pointer), and it is what snaps.
                let at = start.apply(grabbed);
                let to = [at[0] + input.pointer[0] - drag.from[0], at[1] + input.pointer[1] - drag.from[1]];
                let h = start.apply(held);
                let d0 = [grabbed[0] - held[0], grabbed[1] - held[1]];
                let ratio = |num: f64, den: f64| if den.abs() < 1e-12 { 1.0 } else { num / den };
                let locked = input.aspect_locked != input.shift;
                // No snap is made that would squash the box (`snap::squashes`: onto or near a
                // line through the held point). How far the dragged point lies from the held
                // one, along each of the box's sides that the drag scales (none along a side it
                // does not), in the document, with the scales `k`.
                let sides = |(kx, ky): (f64, f64)| {
                    let length = [start.a.hypot(start.b), start.c.hypot(start.d)];
                    [(kx * d0[0]).abs() * length[0], (ky * d0[1]).abs() * length[1]]
                };
                let squashes = |snapped, raw| snap::squashes(sides(snapped), sides(raw), sides((1.0, 1.0)), tol);
                let ((kx, ky), guides) = if corner && !locked {
                    // The dragged point goes wherever the pointer does: each coordinate sticks.
                    let scales = |q: [f64; 2]| {
                        let q = inv.apply(q);
                        (ratio(q[0] - held[0], d0[0]), ratio(q[1] - held[1], d0[1]))
                    };
                    let refused = |axis: usize, t: f64| {
                        let mut q = to;
                        q[axis] = t;
                        squashes(scales(q), scales(to))
                    };
                    let (q, guides) = snap::free_point(&mut drag.sticky, to, at, targets, tol, refused);
                    // Each snap alone leaves the box as it should, but the two together might
                    // not (on a turned box): then neither is made.
                    if squashes(scales(q), scales(to)) { (scales(to), Guides::default()) } else { (scales(q), guides) }
                } else {
                    // One scale moves the dragged point, along the line from the held point
                    // through it (an edge's midpoint and the one opposite share the frame's
                    // middle line, so an edge moves along it however the lock is set).
                    let p = inv.apply(to);
                    let d = [p[0] - held[0], p[1] - held[1]];
                    let s = if corner {
                        // The pointer projected onto the diagonal through the held point.
                        (d[0] * d0[0] + d[1] * d0[1]) / (d0[0] * d0[0] + d0[1] * d0[1]).max(1e-12)
                    } else if k % 2 == 0 {
                        ratio(d[1], d0[1])
                    } else {
                        ratio(d[0], d0[0])
                    };
                    let scales = |s: f64| match (corner || locked, k % 2) {
                        (true, _) => (s, s),
                        (false, 0) => (1.0, s),
                        (false, _) => (s, 1.0),
                    };
                    let along = [at[0] - h[0], at[1] - h[1]];
                    let refused = |stop: f64| squashes(scales(stop), scales(s));
                    let (s, guides) = snap::along_line(&mut drag.sticky, h, along, s, 1.0, targets, tol, refused);
                    (scales(s), guides)
                };
                let keep = |k: f64| if k.abs() < MIN_SCALE { MIN_SCALE.copysign(k) } else { k };
                // (Not the lines it would be on, when the smallest scale stops it short of them.)
                let short = keep(kx) != kx || keep(ky) != ky;
                let guides = if short { Guides::default() } else { guides };
                (Affine::scale(keep(kx), keep(ky)).about(held[0], held[1]).then(start), guides)
            }
        }
    }

    /// The transform that fits the box inside `rect` (the canvas, say: document pixels) or,
    /// with `fill`, makes it cover it: see [`fitted`].
    pub fn fitted(&self, rect: &FRect, fill: bool) -> Affine {
        fitted(self.current, &self.frame, rect, fill)
    }
}

/// The box round `frame` carried into the document by `m` (a session's, or an image
/// object's), as numbers: its position that of its point `at` (fractions of its width and
/// height from its top-left corner, turned with it), its size along its own sides, its
/// angle, and whether it is mirrored.
pub fn box_params(m: &Affine, frame: &FRect, at: [f64; 2]) -> Params {
    let sx = m.a.hypot(m.b);
    let sy = m.determinant() / sx;
    let [x, y] = m.apply(frame_point(m, frame, at));
    Params {
        x,
        y,
        width: sx * frame.width(),
        height: sy.abs() * frame.height(),
        angle: m.b.atan2(m.a).to_degrees(),
        mirrored: sy < 0.0,
    }
}

/// The point `at` of the box round `frame` carried by `m` (fractions of its width and height
/// from its top-left corner, as [`box_params`] describes the box: turned by its angle, then
/// mirrored along its height if it is), in the frame's own coordinates. A mirrored frame's
/// height runs the other way, so its points are where their names say they are.
fn frame_point(m: &Affine, frame: &FRect, at: [f64; 2]) -> [f64; 2] {
    let v = if m.determinant() < 0.0 { 1.0 - at[1] } else { at[1] };
    [frame.x0 + at[0] * frame.width(), frame.y0 + v * frame.height()]
}

/// The transform that fits the box `frame` carried by `m` inside `rect` (as it lies on the
/// canvas, turned as it is) or, with `fill`, makes it cover `rect`, centered on it, scaled
/// evenly from how it is (so its angle, proportions and any shear stay).
pub fn fitted(m: Affine, frame: &FRect, rect: &FRect, fill: bool) -> Affine {
    fitted_by(m, frame, rect, fill, f64::INFINITY)
}

/// [`fitted`], scaled by at most `most` from how it is (a box shrunk to fit inside `rect`
/// with `most` 1, but never enlarged: one inside it already is only centered on it).
pub fn fitted_by(m: Affine, frame: &FRect, rect: &FRect, fill: bool, most: f64) -> Affine {
    let Some(inv) = m.inverse() else { return m };
    let c = rect.center();
    let mid = m.apply(frame.center());
    let half = [rect.width() * 0.5, rect.height() * 0.5];
    let k = if fill {
        // Each corner of the rectangle, as an offset in the frame from its center, must lie
        // within half the frame.
        let hf = [frame.width() * 0.5, frame.height() * 0.5];
        let k = rect.corners().iter().fold(0.0f64, |k, &q| {
            let a = inv.apply([mid[0] + q[0] - c[0], mid[1] + q[1] - c[1]]);
            let o = inv.apply(mid);
            k.max(((a[0] - o[0]) / hf[0]).abs()).max(((a[1] - o[1]) / hf[1]).abs())
        });
        k.max(MIN_SCALE)
    } else {
        // Each corner of the box, as an offset from its center, must lie within half the
        // rectangle.
        frame.corners().iter().map(|&p| m.apply(p)).fold(f64::INFINITY, |k, p| {
            let d = [(p[0] - mid[0]).abs(), (p[1] - mid[1]).abs()];
            let kx = if d[0] > 0.0 { half[0] / d[0] } else { f64::INFINITY };
            let ky = if d[1] > 0.0 { half[1] / d[1] } else { f64::INFINITY };
            k.min(kx).min(ky)
        })
    };
    if !k.is_finite() {
        return m;
    }
    let k = k.min(most);
    m.then(Affine::translate(c[0] - mid[0], c[1] - mid[1])).then(Affine::scale(k, k).about(c[0], c[1]))
}

fn midpoint(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]
}

/// A movement kept horizontal, vertical or diagonal, whichever is nearest.
pub(crate) fn constrain([x, y]: [f64; 2]) -> [f64; 2] {
    let (ax, ay) = (x.abs(), y.abs());
    if ax > 2.0 * ay {
        [x, 0.0]
    } else if ay > 2.0 * ax {
        [0.0, y]
    } else {
        let m = (ax + ay) * 0.5;
        [m.copysign(x), m.copysign(y)]
    }
}

/// The direction of the line a move kept horizontal, vertical or diagonal (`d`, as
/// [`constrain`] keeps it) goes along: the same whichever way along it.
pub(crate) fn line_of(d: [f64; 2]) -> [f64; 2] {
    if d[1] == 0.0 {
        [1.0, 0.0]
    } else if d[0] == 0.0 {
        [0.0, 1.0]
    } else {
        [1.0, (d[0] * d[1]).signum()]
    }
}

/// The object `id` in layer `layer` of `doc`, for changing.
fn object_mut(doc: &mut Document, layer: LayerId, id: ObjectId) -> Option<&mut Object> {
    match &mut doc.layer_mut(layer)?.content {
        LayerContent::Objects(objects) => objects.iter_mut().find(|o| o.id == id),
        LayerContent::Group(_) => None,
    }
}

/// Turns the pixel objects of `layer` (and of the layers inside it) into image objects,
/// recording every object as a target.
fn take_targets(layer: &mut Layer, sampling: Sampling, out: &mut Vec<(Target, FRect)>) {
    let id = layer.id;
    match &mut layer.content {
        LayerContent::Objects(objects) => {
            for o in objects {
                let was_pixels = matches!(o.kind, ObjectKind::Pixels(_));
                let own = match &o.kind {
                    ObjectKind::Image(i) => Some(i.sampling),
                    ObjectKind::Pixels(_) => None,
                };
                if let ObjectKind::Pixels(p) = &o.kind {
                    let Some(frame) = p.image.content_bounds() else { continue };
                    o.kind = ObjectKind::Image(ImageObject {
                        image: p.image.clone(),
                        frame,
                        transform: Affine::translate(p.offset[0] as f64, p.offset[1] as f64),
                        sampling,
                    });
                }
                if let ObjectKind::Image(i) = &o.kind {
                    let target = Target { layer: id, object: o.id, start: i.transform, was_pixels, own };
                    out.push((target, i.frame.to_f()));
                }
            }
        }
        LayerContent::Group(children) => {
            for c in children {
                take_targets(Arc::make_mut(c), sampling, out);
            }
        }
    }
}

impl DocState {
    /// Starts placing `pasted` on a new layer at `position`, carried into the document by
    /// `place`, as `how` says. `into` is the layer it may go into instead.
    pub fn begin_paste(
        &mut self,
        pasted: &Pasted,
        place: Affine,
        sampling: Sampling,
        position: Position,
        into: Option<LayerId>,
        how: PasteAs,
    ) {
        let PasteAs { kind, name, print } = how;
        debug_assert!(kind != Kind::Transform, "a paste is placed, not transformed");
        // A paste waits for the edit under way (`AppState::waits_for`).
        if self.refused() {
            return;
        }
        self.commit_pending();
        let was_selected = self.selected_layers_active_last();
        let (layer_id, object) = (self.ids.layer(), self.ids.object());
        let frame = IRect::from_size(i64::from(pasted.width), i64::from(pasted.height));
        let image = ImageObject { image: Arc::new(pasted.image.clone()), frame, transform: place, sampling };
        let layer =
            Layer::with_objects(layer_id, name.clone(), vec![Object { id: object, kind: ObjectKind::Image(image) }]);
        let mut doc = self.history.doc().clone();
        if doc.insert(position, layer).is_err() {
            return;
        }
        let label = if kind == Kind::Place { "Place" } else { "Paste" };
        self.pending = Some(Pending::new(doc, label));
        self.transform = Some(Session {
            serial: next_serial(),
            kind,
            targets: vec![Target { layer: layer_id, object, start: place, was_pixels: false, own: None }],
            frame: frame.to_f(),
            start: place,
            current: place,
            sampling,
            paste: Some(PasteInto { layer: layer_id, position, name, active: into, into_active: false, print }),
            was_selected,
            drag: None,
            guides: Guides::default(),
            draft: false,
            sampling_changed: false,
            given: Vec::new(),
            placed: vec![layer_id],
            repeatable: false,
        });
        self.select_only(layer_id);
        self.revision += 1;
    }

    /// Starts transforming the selected layers. Pixel objects become image objects for the
    /// session, drawn with `sampling` (image objects keep their own). Returns whether there
    /// was anything to transform. What the box does, applied, is what Transform Again does
    /// again.
    pub fn begin_transform(&mut self, sampling: Sampling) -> bool {
        self.begin_transform_as(sampling, true)
    }

    /// [`begin_transform`](Self::begin_transform), the box `repeatable` (see
    /// [`Session::repeatable`]) or not.
    fn begin_transform_as(&mut self, sampling: Sampling, repeatable: bool) -> bool {
        if self.refused() {
            return false;
        }
        self.commit_pending();
        let doc = self.history.doc().clone();
        let layers = self.selected_layers();
        self.begin_transform_of(doc, &layers, sampling, repeatable)
    }

    /// Starts transforming `layers` of `doc`: the current state, or one worked out from it
    /// (with copies to transform, say) that applying the box makes the next state, and
    /// cancelling it gives up; as [`begin_transform_as`](Self::begin_transform_as) does
    /// otherwise.
    fn begin_transform_of(
        &mut self,
        mut doc: Document,
        layers: &[LayerId],
        sampling: Sampling,
        repeatable: bool,
    ) -> bool {
        let was_selected = self.selected_layers_active_last();
        let (mut found, mut placed) = (Vec::new(), Vec::new());
        for &id in layers {
            if let Some(l) = doc.layer_mut(id) {
                let had = found.len();
                take_targets(l, sampling, &mut found);
                if found.len() > had {
                    placed.push(id);
                }
            }
        }
        if found.is_empty() {
            return false;
        }
        let (frame, start) = match &found[..] {
            [(t, frame)] => (*frame, t.start),
            _ => {
                let b = found.iter().map(|(t, f)| t.start.bounds(f)).reduce(|a, b| a.union(&b)).expect("not empty");
                (b, Affine::IDENTITY)
            }
        };
        // The box shows the drawing method of its one image object; with several objects,
        // the default for pixels, which each image object keeps its own method over.
        let sampling = match &found[..] {
            [(t, _)] => t.own.unwrap_or(sampling),
            _ => sampling,
        };
        self.pending = Some(Pending::new(doc, "Transform"));
        self.transform = Some(Session {
            serial: next_serial(),
            kind: Kind::Transform,
            targets: found.into_iter().map(|(t, _)| t).collect(),
            frame,
            start,
            current: start,
            sampling,
            paste: None,
            was_selected,
            drag: None,
            guides: Guides::default(),
            draft: false,
            sampling_changed: false,
            given: Vec::new(),
            placed,
            repeatable,
        });
        self.revision += 1;
        true
    }

    /// Starts transforming the selection itself (Transform Selection): the box round what is
    /// selected moves, sizes and turns it as Rotate, Flip and Resize Image carry it
    /// ([`Selection::transformed`](opal_core::selection::Selection::transformed)), nothing else
    /// changing. Refused, saying why, with nothing selected, a selection reaching past every
    /// edge, which no box goes round, or an edit under way on the image.
    pub fn begin_selection_transform(&mut self) -> Result<(), String> {
        if let Some(b) = &self.busy {
            return Err(b.why());
        }
        self.commit_pending();
        let extent = self.pixel_selection().map(|s| s.mask().extent());
        let frame = match extent {
            Some(opal_core::mask::Extent::Within(b)) => b.to_f(),
            Some(opal_core::mask::Extent::Unbounded) => return Err(NO_BOX.into()),
            Some(opal_core::mask::Extent::Nothing) | None => return Err("Nothing is selected.".into()),
        };
        let was_selected = self.selected_layers_active_last();
        let doc = self.history.doc().clone();
        self.pending = Some(Pending::new(doc, Kind::Selection.label()));
        self.transform = Some(Session {
            serial: next_serial(),
            kind: Kind::Selection,
            targets: Vec::new(),
            frame,
            start: Affine::IDENTITY,
            current: Affine::IDENTITY,
            sampling: Sampling::default(),
            paste: None,
            was_selected,
            drag: None,
            guides: Guides::default(),
            draft: false,
            sampling_changed: false,
            given: Vec::new(),
            placed: Vec::new(),
            repeatable: false,
        });
        self.revision += 1;
        Ok(())
    }

    /// Why the box cannot be put at `m`, if it cannot: it would have no size, or put an
    /// object past what an image file can hold (see `ImageObject::transform_ok`).
    pub fn box_refused(&self, m: &Affine) -> Option<&'static str> {
        let s = self.transform.as_ref()?;
        let (Some(inv), Some(_)) = (s.start.inverse(), m.inverse()) else {
            return Some("the box would have no size");
        };
        let delta = inv.then(*m);
        let ok = s.targets.iter().all(|t| ImageObject::transform_ok(&t.start.then(delta)));
        (!ok).then_some(
            "that would put it past what an image file can hold: give a smaller size, or a place nearer the canvas",
        )
    }

    /// Puts the box at `m`, drawing with `draft` sampling (while dragging) or the session's.
    /// Nothing happens if that is how it already is, or if it cannot go there (see
    /// [`box_refused`](Self::box_refused)): a drag or a typed number past that leaves the
    /// box where it was.
    pub fn set_box(&mut self, m: Affine, draft: Option<Sampling>) {
        if self.box_refused(&m).is_some() {
            return;
        }
        let Some(s) = self.transform.as_mut() else { return };
        if m == s.current && draft.is_some() == s.draft {
            return;
        }
        let delta = s.start.inverse().expect("checked by box_refused").then(m);
        s.current = m;
        s.draft = draft.is_some();
        let boxed = s.sampling;
        let targets = s.targets.clone();
        let Some(p) = self.pending.as_mut() else { return };
        for t in &targets {
            if let Some(Object { kind: ObjectKind::Image(i), .. }) = object_mut(&mut p.doc, t.layer, t.object) {
                i.transform = t.start.then(delta);
                i.sampling = draft.unwrap_or(t.own.unwrap_or(boxed));
            }
        }
        self.revision += 1;
    }

    /// Changes how the session's objects are drawn: all of them, their own methods included.
    pub fn set_box_sampling(&mut self, sampling: Sampling) {
        let Some(s) = self.transform.as_mut() else { return };
        s.sampling = sampling;
        s.sampling_changed = true;
        for t in &mut s.targets {
            t.own = None;
        }
        // Redrawn even though the box stays where it is.
        s.draft = true;
        let m = s.current;
        self.set_box(m, None);
    }

    /// For a paste, switches between placing it on its new layer and putting it into the
    /// active layer (where it is baked into the pixels when committed).
    pub fn toggle_paste_into_active(&mut self) {
        let Some(s) = self.transform.as_mut() else { return };
        let Some(paste) = s.paste.as_mut() else { return };
        let Some(dest) = paste.active else { return };
        let Some(p) = self.pending.as_mut() else { return };
        let t = &mut s.targets[0];
        let Some(object) = object_mut(&mut p.doc, t.layer, t.object).cloned() else { return };
        if paste.into_active {
            // Back onto its own layer.
            if let Some(Layer { content: LayerContent::Objects(objects), .. }) = p.doc.layer_mut(dest) {
                objects.retain(|o| o.id != object.id);
            }
            let layer = Layer::with_objects(paste.layer, paste.name.clone(), vec![object]);
            if p.doc.insert(paste.position, layer).is_err() {
                return;
            }
            t.layer = paste.layer;
        } else {
            let Some(Layer { content: LayerContent::Objects(objects), .. }) = p.doc.layer_mut(dest) else { return };
            objects.push(object);
            let _ = p.doc.remove(paste.layer);
            t.layer = dest;
        }
        paste.into_active = !paste.into_active;
        let active = t.layer;
        self.select_only(active);
        self.revision += 1;
    }

    /// For a placed file, switches the box between its print size and the file's pixels: to
    /// the size placing it so gives, scaled along its own sides about its center (so a size
    /// or turn given meanwhile stays, relative to it), on whole pixels where that is the
    /// file's own size, upright. Why not, if it cannot (a box with nothing to switch, or one
    /// the scaling would put past what an image file can hold).
    pub fn toggle_print_size(&mut self) -> Result<(), &'static str> {
        let Some(s) = self.transform.as_ref() else { return Err("there is no box") };
        let Some(print) = s.paste.as_ref().and_then(|p| p.print) else {
            return Err("it has no print size to switch to apart from its pixels");
        };
        let (from, to) = if print.on { (print.print, print.pixels) } else { (print.pixels, print.print) };
        let c = s.frame.center();
        let mut m = Affine::scale(to[0] / from[0], to[1] / from[1]).about(c[0], c[1]).then(s.current);
        // At its own pixels, upright: on whole pixels, so it stays crisp.
        let unit = |v: f64, want: f64| (v - want).abs() < 1e-9;
        if unit(m.a, 1.0) && unit(m.b, 0.0) && unit(m.c, 0.0) && unit(m.d, 1.0) {
            m = Affine::translate(m.e.round(), m.f.round());
        }
        if let Some(why) = self.box_refused(&m) {
            return Err(why);
        }
        self.set_box(m, None);
        let p = self.transform.as_mut().and_then(|s| s.paste.as_mut()).expect("checked above");
        p.print = Some(PrintSize { on: !print.on, ..print });
        Ok(())
    }

    /// The placement the layers the box is open on were placed by, if they were placed
    /// together by one (see [`Placement`]).
    pub fn box_placement(&self) -> Option<&Placement> {
        let s = self.transform.as_ref()?;
        let doc = self.history.doc();
        let (placement, layers) = placement_group(doc, *s.placed.first()?).ok()?;
        let same = layers.len() == s.placed.len() && layers.iter().all(|l| s.placed.contains(l));
        same.then_some(placement)
    }

    /// Gives the open box the numbers of `placement` again, worked out as things are now,
    /// each as it was measured. Why not, if it cannot (the box left as it was): one names a
    /// layer that is gone, or counts from one, or comes to what the box cannot take.
    pub fn apply_placement(&mut self, placement: &Placement) -> Result<(), String> {
        use crate::api::{BoxArgs, Typed};
        use crate::box_fields::{Base, Origin, point_at};
        let doc = self.history.doc().clone();
        let names = |id: LayerId| doc.layer(id).map(|l| l.name.clone());
        let mut given = Vec::new();
        for p in &placement.numbers {
            let expr = opal_core::expr::Expr::parse(&p.expr)
                .map_err(|e| format!("Its {} does not read: {e}", p.number.name()))?;
            let text = expr.text(&names);
            if expr.layers().iter().any(|&l| doc.layer(l).is_none()) {
                return Err(format!("Its {} names a layer that is no longer in the image: {text}.", p.number.name()));
            }
            let origin =
                Origin { base: p.from_layer.map_or(Base::Canvas, Base::Layer), point: usize::from(p.from_anchor) };
            let Some(from) = origin.locate(&doc) else {
                return Err(format!("Its {} counts from a layer that is gone, or holds nothing now.", p.number.name()));
            };
            let range = crate::api::box_range(p.number);
            let typed = vec![Typed { field: p.number, expr, text, unit: p.unit, range }];
            given.push((
                BoxArgs { at: point_at(usize::from(p.anchor)), from, origin, typed, ..BoxArgs::default() },
                p.keep,
            ));
        }
        let start = self.transform.as_ref().expect("a box is open").current;
        for (mut args, keep) in given {
            // A side given alone, the other not kept in proportion: the other as it is.
            let side = self.transform.as_ref().expect("a box is open").params_at(args.at);
            match args.typed[0].field {
                BoxNumber::Width if !keep => args.height = Some(side.height),
                BoxNumber::Height if !keep => args.width = Some(side.width),
                _ => {}
            }
            if let Err(why) = crate::api::place_box(self, &args) {
                self.set_box(start, None);
                return Err(why);
            }
        }
        Ok(())
    }

    /// Transform Again: what the last transform box applied to layers did
    /// ([`transform_again_map`](Self::transform_again_map)), done to the selected layers now
    /// through a box applied at once (drawn as `sampling` says, as a transform is), as one
    /// history state labeled `label`; with `copy`, to copies of them made in that same state,
    /// each just above its layer, which become the ones selected, so that done again, the next
    /// copies go on from them. Why not, if it cannot be (nothing changed, no copies left).
    /// Not while the image is busy with an edit (the caller refuses first, the status bar
    /// saying why).
    pub(crate) fn transform_again(&mut self, copy: bool, sampling: Sampling, label: &str) -> Result<(), String> {
        debug_assert!(self.busy.is_none(), "Transform Again asked of an image busy with an edit");
        self.commit_pending();
        let delta = self.transform_again_map().ok_or(NOTHING_DONE_YET)?;
        let mut doc = self.history.doc().clone();
        let mut layers = self.selected_layers();
        if copy {
            let mut ids = self.ids.clone();
            layers = crate::layer_ops::duplicate_in(&mut doc, &mut ids, &layers).map_err(|e| e.to_string())?;
            // (Given out whether or not the box is applied, as identifiers may be.)
            self.ids = ids;
        }
        if !self.begin_transform_of(doc, &layers, sampling, true) {
            return Err(NOTHING_TO_TRANSFORM.into());
        }
        if let Some(&last) = layers.last()
            && copy
        {
            self.select_layers(&layers, last);
        }
        let m = self.transform.as_ref().expect("begun").start.then(delta);
        if let Some(why) = self.box_refused(&m) {
            self.cancel_transform();
            return Err(why.into());
        }
        self.set_box(m, None);
        if let Some(p) = self.pending.as_mut() {
            p.label = label.to_owned();
        }
        self.commit_pending();
        Ok(())
    }

    /// Places `layer` (and the layers placed with it) again as the placement it was placed
    /// by says, worked out now, as one history state; drawn as `sampling` says, as a
    /// transform is. Why not, if it cannot (nothing changed).
    pub fn reapply_placement(&mut self, layer: LayerId, sampling: Sampling) -> Result<(), String> {
        self.commit_pending();
        let (placement, layers) = placement_group(self.history.doc(), layer)?;
        let placement = placement.clone();
        let selected = self.layer_selection_state();
        self.select_layers(&layers, layer);
        // A placement worked out again is not what Transform Again does again.
        let done = if self.begin_transform_as(sampling, false) {
            if let Some(p) = self.pending.as_mut() {
                p.label = "Re-apply Placement".into();
            }
            let applied = self.apply_placement(&placement);
            if applied.is_err() {
                self.cancel_transform();
            }
            applied
        } else {
            Err("The layers it placed hold nothing now.".into())
        };
        match done {
            Ok(()) => {
                self.commit_pending();
                Ok(())
            }
            Err(why) => {
                self.set_layer_selection_state(selected);
                Err(why)
            }
        }
    }

    /// Places every layer of the image placed by expressions so again, those placed
    /// together together, each after those it is placed relative to, as one history state;
    /// drawn as `sampling` says, as a transform is. Layers placed relative to one another
    /// in a loop, or one in a group the other places, are left as they are: placed again,
    /// each would move the other, so no order places them all as they say. Those placed
    /// relative to such a layer are placed by it as it is. So too are left those that
    /// cannot be placed again (see [`reapply_placement`](Self::reapply_placement)), or
    /// are locked. What was done, what was left and why, and what placing them said comes
    /// back. The selection is left as it was.
    pub fn reapply_all_placements(&mut self, sampling: Sampling) -> Reapplied {
        self.commit_pending();
        let doc = self.history.doc().clone();
        let mut out = Reapplied::default();
        // The sets of layers placed together, each once; those that cannot be placed again
        // are told once each.
        let (mut sets, mut broken): (Vec<Vec<LayerId>>, Vec<Vec<LayerId>>) = (Vec::new(), Vec::new());
        doc.for_each_layer(&mut |l, _| {
            let Some(p) = &l.placed else { return };
            match placement_group(&doc, l.id) {
                Ok((_, layers)) if !sets.contains(&layers) => sets.push(layers),
                Ok(_) => {}
                Err(why) if !broken.contains(&p.layers) => {
                    broken.push(p.layers.clone());
                    out.left.push((l.id, reason(&why)));
                }
                Err(_) => {}
            }
        });
        // What each set is placed relative to: the sets that the layers it names, or counts
        // from, move with; and the sets its own layers are in, or hold, which move it or
        // which it moves.
        let deps: Vec<Vec<usize>> = (0..sets.len())
            .map(|i| {
                let placement = doc.layer(sets[i][0]).and_then(|l| l.placed.as_ref()).expect("a set is placed");
                let named = placement_names(placement);
                (0..sets.len())
                    .filter(|&j| j != i)
                    .filter(|&j| {
                        named.iter().any(|&n| moves_with(&doc, n, &sets[j]))
                            || sets[i].iter().any(|&l| moves_with(&doc, l, &sets[j]))
                    })
                    .collect()
            })
            .collect();
        let selected = self.layer_selection_state();
        // The state it began from is kept, however many states it makes before joining them.
        let start = self.history.current();
        self.history.hold(start);
        let mut made = std::collections::HashSet::new();
        for component in components(&deps) {
            if let [i] = component[..] {
                let layer = sets[i][0];
                if let Some(l) =
                    sets[i].iter().filter_map(|&l| doc.layer(l)).find_map(|l| crate::commands::locked_for(&doc, l))
                {
                    let why =
                        if l.id == layer { "it is locked".to_owned() } else { format!("“{}” is locked", l.name) };
                    out.left.push((layer, why));
                    continue;
                }
                let before = self.history.current();
                match self.reapply_placement(layer, sampling) {
                    Ok(()) => {
                        out.done += 1;
                        if self.history.current() != before {
                            made.insert(self.history.current());
                        }
                    }
                    Err(why) => out.left.push((layer, reason(&why))),
                }
                // What placing it said (it stays an image, say), each thing once.
                if let Some(note) = self.notice.take()
                    && !out.notes.contains(&note)
                {
                    out.notes.push(note);
                }
            } else {
                // Each set of the loop is told, with the others it loops with.
                for &i in &component {
                    let others: Vec<String> = component
                        .iter()
                        .filter(|&&j| j != i)
                        .filter_map(|&j| doc.layer(sets[j][0]))
                        .map(|l| format!("“{}”", l.name))
                        .collect();
                    let why = format!(
                        "it and {} are placed relative to one another, or one holds the other: placed again, each \
                         would move the other; place one of them with the box again",
                        others.join(", ")
                    );
                    out.left.push((sets[i][0], why));
                }
            }
        }
        if !made.is_empty() {
            self.join_states(&made, "Re-apply All Placements");
        }
        self.history.release(start);
        self.set_layer_selection_state(selected);
        out
    }

    /// Makes `layers` (those in the image as shown, a pending edit's included) the selected
    /// ones, `active` the active one.
    pub(crate) fn select_layers(&mut self, layers: &[LayerId], active: LayerId) {
        let doc = self.doc();
        let kept: Vec<LayerId> = layers.iter().copied().filter(|&l| doc.layer(l).is_some()).collect();
        let Some(&first) = kept.first() else { return };
        self.select_only(first);
        for &l in &kept {
            if !self.is_selected(l) {
                self.toggle_selected(l);
            }
        }
        if self.doc().layer(active).is_some() {
            self.make_active(active);
        }
    }

    /// Ends the session, leaving the document as it was.
    pub fn cancel_transform(&mut self) {
        let Some(s) = self.transform.take() else { return };
        self.pending = None;
        self.revision += 1;
        if let Some(&active) = s.was_selected.last() {
            self.select_layers(&s.was_selected, active);
        }
    }

    /// Makes the session's result final in the pending document (called just before it is
    /// committed): the chosen sampling everywhere, pixel objects that end on the pixel grid
    /// back as pixels, and a paste into the active layer baked into it. A transform that
    /// changed nothing is dropped instead, leaving no history state.
    pub(crate) fn finish_transform(&mut self) {
        let Some(s) = self.transform.as_ref() else { return };
        if s.kind == Kind::Selection {
            return self.finish_selection_transform();
        }
        let before = self.history.doc();
        // How its layers were placed, to be placed so again.
        let placement = placement_made(s, before);
        let unchanged = s.kind == Kind::Transform && s.current == s.start && !s.sampling_changed;
        // Left where it was, but given a placement its layers have not: that is kept.
        let placed_anew = placement
            .as_ref()
            .is_some_and(|p| s.placed.iter().any(|&l| before.layer(l).and_then(|l| l.placed.as_ref()) != Some(p)));
        if unchanged && !placed_anew {
            return self.cancel_transform();
        }
        // What a box on layers did, for Transform Again, in the coordinates of now.
        let again = (s.kind == Kind::Transform && s.repeatable && s.current != s.start)
            .then(|| crate::doc::LastTransform { delta: s.delta(), carried: before.carried });
        // Placed by the box (moved, or new), its layers keep what it was given, or nothing;
        // only drawn another way where they are, they keep what they had. A paste drawn
        // into the active layer has no layer of its own to keep it.
        let into_active = s.paste.as_ref().is_some_and(|p| p.into_active && p.active.is_some());
        let replaces = !into_active && (s.current != s.start || s.kind != Kind::Transform || placement.is_some());
        let Some(s) = self.transform.take() else { return };
        if let Some(again) = again {
            self.last_transform = Some(again);
        }
        let Some(p) = self.pending.as_mut() else { return };
        // Pixel objects ending exactly on the grid are pixels again (see `image_ops::on_grid`):
        // moved, the same pixels; turned or flipped, copied exactly if there is memory for
        // it, else left images, which are drawn as exactly.
        let mut to = Drawing::new(p.doc.canvas.rect(), Allowance::now());
        let (mut turned, mut refused) = (0, Vec::new());
        for t in &s.targets {
            let Some(o) = object_mut(&mut p.doc, t.layer, t.object) else { continue };
            let ObjectKind::Image(i) = &mut o.kind else { continue };
            i.sampling = t.own.unwrap_or(s.sampling);
            if t.was_pixels
                && let Some(g) = i.transform.grid_map()
            {
                turned += 1;
                match crate::image_ops::on_grid(&i.image, &i.transform, &g, &i.sampling, &mut to) {
                    Ok(pixels) => o.kind = pixels,
                    Err(why) => refused.push(why),
                }
            }
        }
        if let Some(why) = refused.first() {
            let which =
                if turned == 1 { "The layer".to_string() } else { format!("{} of the {turned} layers", refused.len()) };
            self.notice = Some(format!("{which} stay images, drawn as exactly, not as pixels: {why}"));
        } else if to.clipped {
            self.notice = Some(crate::layer_ops::CLIPPED.into());
        }
        if replaces {
            for &layer in &s.placed {
                if let Some(l) = p.doc.layer_mut(layer) {
                    l.placed = placement.clone();
                }
            }
        }
        if let Some(paste) = &s.paste
            && paste.into_active
            && let Some(dest) = paste.active
        {
            match bake_into(&mut p.doc, dest, s.targets[0].object, to.memory()) {
                Ok(true) => self.notice = Some(crate::layer_ops::CLIPPED.into()),
                Ok(false) => {}
                Err(why) => {
                    self.notice =
                        Some(format!("The paste stays an image in the layer, not drawn into its pixels: {why}"))
                }
            }
        }
    }

    /// A Transform Selection box applied at once, as [`finish_transform`](Self::finish_transform)
    /// is: the selection carried in the pending document as far as the box moved it; if there
    /// is not memory enough for that, nothing changes, the status bar saying why. A box left
    /// where it was changes nothing. (`AppState::commit_box` works it out off the interface
    /// thread instead, as Enter and the box's Apply do.)
    fn finish_selection_transform(&mut self) {
        let Some(s) = self.transform.take() else { return };
        let before = self.pending.as_ref().and_then(|p| p.doc.selection.clone()).filter(|_| s.current != s.start);
        let made = before.map(|before| crate::select::carried(&before, &s.delta(), Allowance::now(), &|| false));
        match (made, self.pending.as_mut()) {
            (Some(Ok(made)), Some(p)) => p.doc.selection = made,
            (made, _) => {
                if let Some(Err(why)) = made {
                    self.notice = Some(why);
                }
                self.pending = None;
                self.revision += 1;
            }
        }
    }

    /// The selected layers with the active one last (to restore them).
    fn selected_layers_active_last(&self) -> Vec<LayerId> {
        let mut v: Vec<LayerId> =
            self.selected_layers().into_iter().filter(|&l| Some(l) != self.active_layer()).collect();
        v.extend(self.active_layer());
        v
    }
}

/// The placement layer `layer` of `doc` was placed by, and the layers placed with it (it
/// among them); or why it cannot be placed so again: it was not placed by expressions, or
/// one placed with it has gone or been placed again since (the box they made is no more).
pub fn placement_group(doc: &Document, layer: LayerId) -> Result<(&Placement, Vec<LayerId>), String> {
    let placement = doc.layer(layer).and_then(|l| l.placed.as_ref()).ok_or("It was not placed by expressions.")?;
    let together = placement.layers.iter().all(|&l| doc.layer(l).is_some_and(|x| x.placed.as_ref() == Some(placement)));
    if !together || !placement.layers.contains(&layer) {
        return Err("A layer placed with it has gone, or been placed again since: place it with the box again.".into());
    }
    // Naming what moves with it now (a layer since put into, or around, what it places),
    // placed again it would move again.
    if placement_names(placement).iter().any(|&n| moves_with(doc, n, &placement.layers)) {
        return Err(
            "It names, or counts from, a layer that moves with it now: placed again, it would move again. Place it \
             with the box again."
                .into(),
        );
    }
    Ok((placement, placement.layers.clone()))
}

/// The layers `placement`'s expressions name, and those its numbers count from.
fn placement_names(placement: &Placement) -> Vec<LayerId> {
    let mut named: Vec<LayerId> = placement.numbers.iter().filter_map(|p| p.from_layer).collect();
    for p in &placement.numbers {
        named.extend(opal_core::expr::Expr::parse(&p.expr).map(|e| e.layers()).unwrap_or_default());
    }
    named
}

/// `why`, as said after a layer's name in a list: begun in lower case, with no full stop.
fn reason(why: &str) -> String {
    let why = why.trim_end_matches('.');
    let mut c = why.chars();
    c.next().map_or_else(String::new, |f| f.to_lowercase().chain(c).collect())
}

/// What re-applying every placement in an image did (see
/// [`DocState::reapply_all_placements`]).
#[derive(Debug, Default)]
pub struct Reapplied {
    /// How many sets of layers placed together were placed so again.
    pub done: usize,
    /// Those that were not, each by one of its layers, and why.
    pub left: Vec<(LayerId, String)>,
    /// What placing them said (that some stay images, say), each once.
    pub notes: Vec<String>,
}

/// The strongly connected components of the graph whose node `i` has an edge to each of
/// `deps[i]` (Tarjan's, without recursion): each comes out after every one it has an edge
/// to, so in an order that puts what a node depends on first.
fn components(deps: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let n = deps.len();
    let (mut index, mut low, mut on) = (vec![usize::MAX; n], vec![0; n], vec![false; n]);
    let (mut stack, mut out, mut next) = (Vec::new(), Vec::new(), 0);
    for root in 0..n {
        if index[root] != usize::MAX {
            continue;
        }
        index[root] = next;
        low[root] = next;
        next += 1;
        stack.push(root);
        on[root] = true;
        // Each node being visited, with the next of its edges to follow.
        let mut call = vec![(root, 0)];
        while let Some(top) = call.last_mut() {
            let v = top.0;
            if top.1 < deps[v].len() {
                let w = deps[v][top.1];
                top.1 += 1;
                if index[w] == usize::MAX {
                    index[w] = next;
                    low[w] = next;
                    next += 1;
                    stack.push(w);
                    on[w] = true;
                    call.push((w, 0));
                } else if on[w] {
                    low[v] = low[v].min(index[w]);
                }
            } else {
                call.pop();
                if let Some(&(u, _)) = call.last() {
                    low[u] = low[u].min(low[v]);
                }
                if low[v] == index[v] {
                    let mut c = Vec::new();
                    while let Some(w) = stack.pop() {
                        on[w] = false;
                        c.push(w);
                        if w == v {
                            break;
                        }
                    }
                    out.push(c);
                }
            }
        }
    }
    out
}

/// Whether layer `l` of `doc` moves with a box placing `placed`: it is one of them, in one
/// (a group's), or holds one.
fn moves_with(doc: &Document, l: LayerId, placed: &[LayerId]) -> bool {
    placed.iter().any(|&p| p == l || within(doc, p, l) || within(doc, l, p))
}

/// Whether layer `inner` of `doc` is in group `outer`, at any depth.
fn within(doc: &Document, inner: LayerId, outer: LayerId) -> bool {
    let mut at = doc.position(inner);
    while let Some(Position { parent: Some(g), .. }) = at {
        if g == outer {
            return true;
        }
        at = doc.position(g);
    }
    false
}

/// The placement session `s`'s numbers given as expressions make for its layers, in image
/// `before` (as it was before the box opened, which is what they were worked out in): those
/// that depend on the image (name it, or are a position counted from a layer: a plain 0
/// from a layer's center, as aligning with it gives, is the layer's center wherever it has
/// gone) and not on the box itself, nor on a layer that moves with it (worked out again,
/// any of them would move it again), each still what the box has now (a drag since has not
/// moved it), and written in a form that reads back, its layers named by id; the last given
/// of each number. `None` if there are none. (A position counted from the canvas, plainly,
/// is not kept: centering a paste on the canvas is a one-off, and kept, it would put the
/// layer back however it had been moved since, at every Re-apply All Placements.)
fn placement_made(s: &Session, before: &Document) -> Option<Placement> {
    use opal_core::expr::{Scope, Want};
    let mut numbers: Vec<Placed> = Vec::new();
    for g in &s.given {
        numbers.retain(|q| q.number != g.number);
        let from_a_layer = matches!(g.number, BoxNumber::X | BoxNumber::Y)
            && matches!(g.origin.base, crate::box_fields::Base::Layer(_));
        if g.expr.names_box() || !(g.expr.names_image() || from_a_layer) {
            continue;
        }
        let (Ok(bound), Some(from)) = (g.expr.bind(before), g.origin.locate(before)) else { continue };
        let counts_from_box = match g.origin.base {
            crate::box_fields::Base::Layer(id) => moves_with(before, id, &s.placed),
            crate::box_fields::Base::Canvas => false,
            // What is selected is no part of the image to place by again (and a placement
            // names no selection to count from).
            crate::box_fields::Base::Selection => continue,
        };
        if counts_from_box || bound.layers().iter().any(|&l| moves_with(before, l, &s.placed)) {
            continue;
        }
        let scope = Scope { doc: Some(before), ppi: before.resolution, unit: g.unit, origin: from, own: None };
        let want = if g.number == BoxNumber::Angle { Want::Angle } else { Want::Length };
        let Ok(v) = bound.eval(&scope, want) else { continue };
        let p = s.params_at(crate::box_fields::point_at(g.anchor));
        let now = match g.number {
            BoxNumber::X => p.x - from[0],
            BoxNumber::Y => p.y - from[1],
            BoxNumber::Width => p.width,
            BoxNumber::Height => p.height,
            BoxNumber::Angle => p.angle,
        };
        // An angle is the same a whole turn on (the box's runs from -180 to 180).
        let off = if g.number == BoxNumber::Angle { (v - now + 180.0).rem_euclid(360.0) - 180.0 } else { v - now };
        if off.abs() > 1e-6 * v.abs().max(1.0) {
            continue;
        }
        let from_layer = match g.origin.base {
            crate::box_fields::Base::Layer(id) => Some(id),
            crate::box_fields::Base::Canvas => None,
            crate::box_fields::Base::Selection => unreachable!("passed over above"),
        };
        let expr = bound.text(&|_| None);
        if opal_core::expr::Expr::parse(&expr).is_err() {
            continue;
        }
        numbers.push(Placed {
            number: g.number,
            expr,
            unit: g.unit,
            anchor: g.anchor as u8,
            from_layer,
            from_anchor: g.origin.point as u8,
            keep: g.keep,
        });
    }
    (!numbers.is_empty()).then(|| Placement { layers: s.placed.clone(), numbers })
}

/// Draws image object `object` of layer `dest` into the layer's pixels: into its topmost
/// pixel object if it has one there, else as a new pixel object.
/// Returns whether part of it, reaching too far past the canvas, was left out (see
/// `layer_ops::drawable`), or, leaving it as it is, why it cannot be drawn: more than
/// `memory` (what the rest of the work left) allows.
fn bake_into(doc: &mut Document, dest: LayerId, object: ObjectId, memory: &mut Allowance) -> Result<bool, String> {
    let canvas = doc.canvas.rect();
    let Some(Layer { content: LayerContent::Objects(objects), .. }) = doc.layer_mut(dest) else { return Ok(false) };
    let Some(at) = objects.iter().position(|o| o.id == object) else { return Ok(false) };
    let ObjectKind::Image(i) = &objects[at].kind else { return Ok(false) };
    let drawable = crate::layer_ops::drawable(&i.image, &i.transform, &i.sampling, &canvas, memory)?;
    let ObjectKind::Image(i) = objects.remove(at).kind else { unreachable!("an image object, just seen") };
    // An image that shows nothing goes, leaving nothing.
    let Some((area, clipped)) = drawable else { return Ok(false) };
    match objects.last_mut() {
        Some(Object { kind: ObjectKind::Pixels(p), .. }) => {
            let local = i.transform.then(Affine::translate(-p.offset[0] as f64, -p.offset[1] as f64));
            let area = area.translate(-p.offset[0], -p.offset[1]);
            let drawn = resample::render_image(&i.image, &local, &i.sampling, Some(&area));
            Arc::make_mut(&mut p.image).draw_over(&drawn);
        }
        _ => {
            let drawn = resample::render_image(&i.image, &i.transform, &i.sampling, Some(&area));
            objects.push(Object {
                id: object,
                kind: ObjectKind::Pixels(PixelObject { image: Arc::new(drawn), offset: [0, 0] }),
            });
        }
    }
    Ok(clipped)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(frame: FRect, current: Affine) -> Session {
        Session {
            serial: next_serial(),
            kind: Kind::Transform,
            targets: Vec::new(),
            frame,
            start: current,
            current,
            sampling: Sampling::default(),
            paste: None,
            was_selected: Vec::new(),
            drag: None,
            guides: Guides::default(),
            draft: false,
            sampling_changed: false,
            given: Vec::new(),
            placed: Vec::new(),
            repeatable: true,
        }
    }

    fn input(pointer: [f64; 2]) -> DragInput {
        DragInput {
            pointer,
            shift: false,
            ctrl: false,
            alt: false,
            aspect_locked: true,
            snapping: Snapping { on: false, distance: 5.0 },
            rotate_step: 15f64.to_radians(),
        }
    }

    fn close(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6
    }

    #[test]
    fn a_layer_turned_back_on_the_grid_is_pixels_again_if_the_copy_fits() {
        // Flipped across the canvas: a copy, exactly.
        let flip = |s: &mut DocState| {
            assert!(s.begin_transform(Sampling::default()));
            let m = s.transform.as_ref().unwrap().current.then(Affine::scale(-1.0, 1.0).about(25.0, 25.0));
            s.set_box(m, None);
            s.commit_pending();
        };
        let only = |s: &DocState| s.doc().layers[0].objects()[0].kind.clone();
        let mut s = doc_state();
        flip(&mut s);
        let ObjectKind::Pixels(p) = only(&s) else { panic!("not pixels again") };
        assert_eq!(p.image.pixel(46, 3), opal_core::tile::pixel_from_f32([1.0; 4]), "not flipped across x = 25");
        assert!(s.notice.is_none());
        // With no memory free, it stays an image, drawn as exactly, and says so.
        let mut s = doc_state();
        let _none = crate::memory::testing::pretend_free(Some(0));
        flip(&mut s);
        assert!(matches!(only(&s), ObjectKind::Image(_)), "drawn into pixels all the same");
        let notice = s.notice.clone().unwrap_or_default();
        assert!(notice.starts_with("The layer stay") && notice.contains("memory"), "{notice}");
    }

    #[test]
    fn a_paste_showing_nothing_goes_when_drawn_into_the_layer() {
        use opal_core::document::IdGen;
        use opal_core::raster::RasterImage;
        let mut ids = IdGen::default();
        let mut doc = Document::new(100, 100);
        let image = ImageObject {
            image: Arc::new(RasterImage::new()),
            frame: IRect::from_size(10, 10),
            transform: Affine::scale(2.0, 2.0),
            sampling: Sampling::default(),
        };
        let (layer, object) = (ids.layer(), ids.object());
        let pasted = Object { id: object, kind: ObjectKind::Image(image) };
        doc.insert(Position { parent: None, index: 0 }, Layer::with_objects(layer, "l", vec![pasted])).unwrap();
        assert_eq!(bake_into(&mut doc, layer, object, &mut Allowance::memory(None)), Ok(false));
        assert!(doc.layer(layer).unwrap().objects().is_empty(), "an empty image object stayed");
    }

    #[test]
    fn a_paste_too_large_to_draw_into_the_layer_stays_an_image() {
        use opal_core::document::IdGen;
        use opal_core::raster::RasterImage;
        let mut ids = IdGen::default();
        let mut doc = Document::new(300_000, 300_000);
        let mut img = RasterImage::new();
        img.set_pixel(0, 0, opal_core::tile::pixel_from_f32([1.0; 4]));
        img.set_pixel(255, 255, opal_core::tile::pixel_from_f32([1.0; 4]));
        // Enlarged to cover most of the canvas: some 650 GB drawn.
        let image = ImageObject {
            image: Arc::new(img),
            frame: IRect::from_size(256, 256),
            transform: Affine::scale(1100.0, 1100.0),
            sampling: Sampling::default(),
        };
        let (layer, object) = (ids.layer(), ids.object());
        let pasted = Object { id: object, kind: ObjectKind::Image(image) };
        doc.insert(Position { parent: None, index: 0 }, Layer::with_objects(layer, "l", vec![pasted])).unwrap();
        let why = bake_into(&mut doc, layer, object, &mut Allowance::memory(Some(16_000_000_000))).unwrap_err();
        assert!(why.contains("memory"), "{why}");
        let objects = doc.layer(layer).unwrap().objects();
        assert!(matches!(objects, [Object { kind: ObjectKind::Image(_), .. }]), "the paste was not kept as it was");
    }

    #[test]
    fn transforming_several_objects_keeps_each_image_s_own_drawing_method() {
        use crate::doc::DocId;
        use opal_core::document::IdGen;
        use opal_core::raster::RasterImage;
        use opal_core::resample::Method;
        use opal_core::tile::pixel_from_f32;
        let mut ids = IdGen::default();
        let mut img = RasterImage::new();
        img.set_pixel(1, 1, pixel_from_f32([1.0; 4]));
        let nearest = Sampling { method: Method::Nearest, anti_ringing: false };
        let art = ImageObject {
            image: Arc::new(img.clone()),
            frame: IRect::from_size(4, 4),
            transform: Affine::IDENTITY,
            sampling: nearest,
        };
        let mut doc = Document::new(50, 50);
        let (a, b) = (ids.layer(), ids.layer());
        doc.insert(Position { parent: None, index: 0 }, Layer::new_raster(a, ids.object(), "photo", img)).unwrap();
        let art_layer = Layer::with_objects(b, "art", vec![Object { id: ids.object(), kind: ObjectKind::Image(art) }]);
        doc.insert(Position { parent: None, index: 1 }, art_layer).unwrap();
        let mut s = DocState::new(DocId(1), "t".into(), doc, ids, "New");
        s.select_only(a);
        s.toggle_selected(b);
        assert!(s.begin_transform(Sampling::default()));
        let m = s.transform.as_ref().unwrap().current.then(Affine::translate(3.0, 0.0));
        s.set_box(m, None);
        s.commit_pending();
        let ObjectKind::Image(i) = &s.doc().layer(b).unwrap().objects()[0].kind else { panic!() };
        assert_eq!(i.sampling, nearest);
    }

    fn doc_state() -> DocState {
        use opal_core::document::IdGen;
        use opal_core::raster::RasterImage;
        use opal_core::tile::pixel_from_f32;
        let mut ids = IdGen::default();
        let mut img = RasterImage::new();
        img.set_pixel(3, 3, pixel_from_f32([1.0; 4]));
        let mut doc = Document::new(50, 50);
        doc.insert(Position { parent: None, index: 0 }, Layer::new_raster(ids.layer(), ids.object(), "l", img))
            .unwrap();
        DocState::new(crate::doc::DocId(1), "t".into(), doc, ids, "New")
    }

    #[test]
    fn a_transform_that_changed_nothing_leaves_no_history_state() {
        let mut s = doc_state();
        let states = s.history.nodes().count();
        assert!(s.begin_transform(Sampling::default()));
        s.commit_pending();
        assert_eq!(s.history.nodes().count(), states);
        assert!(!s.is_dirty());
        assert!(s.transform.is_none());
    }

    #[test]
    fn a_box_on_what_is_selected_moved_is_a_change_to_save_where_a_file_keeps_it() {
        use opal_core::mask::{Combine, Shape};
        use opal_core::selection::{Selection, Step};
        let mut s = doc_state();
        let a = Shape::rectangle(&opal_core::geom::IRect::new(10, 10, 30, 20).to_f(), true);
        s.set_pixel_selection(Some(Selection::new(Step::Shape { shape: a, combine: Combine::Replace })), "Select");
        s.path = Some("kept.opal".into());
        s.saved_at = Some(s.history.current());
        s.begin_selection_transform().unwrap();
        assert!(!s.is_dirty(), "a box opened is a change to save");
        // Moved: what is selected changes once it is applied, as a save applies it.
        let start = s.transform.as_ref().unwrap().current;
        let moved = start.then(Affine::translate(5.0, 0.0));
        s.set_box(moved, None);
        assert!(s.is_dirty(), "the box on what is selected moved is no change to save");
        s.set_box(start, None);
        assert!(!s.is_dirty(), "the box back where it began is a change to save");
        // An image without a file has no selection to lose.
        s.set_box(moved, None);
        s.path = None;
        assert!(!s.is_dirty());
    }

    #[test]
    fn the_box_stays_within_what_a_file_can_hold() {
        let mut s = doc_state();
        assert!(s.begin_transform(Sampling::default()));
        let before = s.transform.as_ref().unwrap().current;
        // Moved two trillion pixels away: past what a saved file may hold.
        s.set_box(before.then(Affine::translate(2e12, 0.0)), None);
        assert_eq!(s.transform.as_ref().unwrap().current, before);
    }

    #[test]
    fn layers_in_hidden_groups_are_not_snapped_to() {
        let mut doc = Document::new(100, 100);
        let mut ids = opal_core::document::IdGen::default();
        let g = ids.layer();
        let mut group = Layer::new_group(g, "g");
        group.visible = false;
        doc.insert(Position { parent: None, index: 0 }, group).unwrap();
        let mut img = opal_core::raster::RasterImage::new();
        img.set_pixel(37, 37, opal_core::tile::pixel_from_f32([1.0; 4]));
        doc.insert(Position { parent: Some(g), index: 0 }, Layer::new_raster(ids.layer(), ids.object(), "x", img))
            .unwrap();
        let t = snap::snap_targets(&doc, &[], None);
        assert!(!t.xs.contains(&37.0), "{:?}", t.xs);
    }

    #[test]
    fn a_mirrored_box_s_points_are_where_their_names_say() {
        // Flipped upside down: the frame's top-left corner is at the bottom.
        let s = session(FRect::new(0.0, 0.0, 100.0, 50.0), Affine::scale(1.0, -1.0));
        let p = s.params_at([0.0, 0.0]);
        assert!(p.mirrored && close([p.x, p.y], [0.0, -50.0]), "{p:?}");
        let bottom = s.params_at([0.5, 1.0]);
        assert!(close([bottom.x, bottom.y], [50.0, 0.0]), "{bottom:?}");
        // Taller from its top-left corner, which stays: it grows down.
        let m = s.edited(&p, &Params { height: 100.0, ..p }, [0.0, 0.0]);
        let ys = [m.apply([0.0, 0.0])[1], m.apply([0.0, 50.0])[1]];
        assert!(close([ys[0].min(ys[1]), ys[0].max(ys[1])], [-50.0, 50.0]), "{ys:?}");
    }

    #[test]
    fn a_turned_box_is_fitted_as_it_lies_into_a_rectangle() {
        // 100 × 50 turned a quarter: 50 wide and 100 tall, so 3 times larger inside 400 × 300.
        let s = session(FRect::new(0.0, 0.0, 100.0, 50.0), Affine::rotate(std::f64::consts::FRAC_PI_2));
        let m = s.fitted(&FRect::new(0.0, 0.0, 400.0, 300.0), false);
        let corners = FRect::new(0.0, 0.0, 100.0, 50.0).corners().map(|p| m.apply(p));
        let xs = corners.map(|c| c[0]);
        let ys = corners.map(|c| c[1]);
        let span = |v: [f64; 4]| {
            [v.iter().copied().fold(f64::INFINITY, f64::min), v.iter().copied().fold(f64::NEG_INFINITY, f64::max)]
        };
        assert!(close(span(xs), [125.0, 275.0]) && close(span(ys), [0.0, 300.0]), "{corners:?}");
    }

    #[test]
    fn editing_a_number_keeps_a_shear() {
        // A turned image stretched one way afterwards: its frame is sheared in the document.
        let m = Affine::rotate(0.4).then(Affine::scale(0.5, 1.0));
        let s = session(FRect::new(0.0, 0.0, 100.0, 50.0), m);
        let p = s.params();
        let wider = s.edited(&p, &Params { width: p.width * 2.0, ..p }, [0.0, 0.0]);
        // Only the frame's top edge doubles: the left edge stays as it was.
        let left = |m: Affine| {
            [m.apply([0.0, 50.0])[0] - m.apply([0.0, 0.0])[0], m.apply([0.0, 50.0])[1] - m.apply([0.0, 0.0])[1]]
        };
        assert!(close(left(wider), left(m)), "the shear was lost");
        let top = |m: Affine| m.apply([100.0, 0.0])[0] - m.apply([0.0, 0.0])[0];
        assert!((top(wider) - 2.0 * top(m)).abs() < 1e-9);
    }

    /// Where the box goes as `drag` follows the pointer through `inputs`, after each.
    fn through(s: &Session, drag: &mut Drag, inputs: &[DragInput], targets: &SnapTargets) -> Vec<(Affine, Guides)> {
        inputs.iter().map(|i| s.dragged(drag, i, targets)).collect()
    }

    #[test]
    fn a_corner_grabbed_off_center_moves_with_the_pointer_without_jumping() {
        let s = session(FRect::new(0.0, 0.0, 100.0, 100.0), Affine::IDENTITY);
        // Grabbed 5 pixels inside the corner, then not moved.
        let mut drag = Drag::new(Handle::Corner(2), [95.0, 95.0], s.current);
        let (m, _) = s.dragged(&mut drag, &input([95.0, 95.0]), &SnapTargets::default());
        assert!(close(m.apply([100.0, 100.0]), [100.0, 100.0]), "the corner jumped to the pointer");
    }

    #[test]
    fn a_corner_drag_scales_about_the_opposite_corner_keeping_the_aspect() {
        let s = session(FRect::new(0.0, 0.0, 100.0, 50.0), Affine::translate(10.0, 10.0));
        let drag = Drag::new(Handle::Corner(2), [110.0, 60.0], s.current);
        let (m, _) = s.dragged(&mut { drag }, &input([210.0, 70.0]), &SnapTargets::default());
        let mut s2 = session(s.frame, m);
        s2.current = m;
        let c = s2.corners();
        assert!(close(c[0], [10.0, 10.0]), "the opposite corner stays: {:?}", c[0]);
        let p = s2.params();
        assert!((p.width / p.height - 2.0).abs() < 1e-9, "aspect kept: {p:?}");
        // Shift frees it: the corner follows the pointer.
        let shifted = DragInput { shift: true, ..input([210.0, 70.0]) };
        let (m, _) = s.dragged(&mut { drag }, &shifted, &SnapTargets::default());
        assert!(close(m.apply([100.0, 50.0]), [210.0, 70.0]));
    }

    #[test]
    fn an_edge_drag_with_the_lock_open_scales_one_side() {
        let s = session(FRect::new(0.0, 0.0, 100.0, 50.0), Affine::IDENTITY);
        let mut drag = Drag::new(Handle::Edge(1), [100.0, 25.0], s.current);
        let free = DragInput { aspect_locked: false, ..input([150.0, 40.0]) };
        let (m, _) = s.dragged(&mut drag, &free, &SnapTargets::default());
        assert!(close(m.apply([100.0, 50.0]), [150.0, 50.0]), "only the width changes");
        assert!(close(m.apply([0.0, 0.0]), [0.0, 0.0]), "the left edge stays");
    }

    #[test]
    fn ctrl_scales_about_the_center() {
        let s = session(FRect::new(0.0, 0.0, 100.0, 100.0), Affine::IDENTITY);
        let mut drag = Drag::new(Handle::Corner(2), [100.0, 100.0], s.current);
        let (m, _) = s.dragged(&mut drag, &DragInput { ctrl: true, ..input([150.0, 150.0]) }, &SnapTargets::default());
        assert!(close(m.apply([50.0, 50.0]), [50.0, 50.0]));
        assert!(close(m.apply([100.0, 100.0]), [150.0, 150.0]));
    }

    #[test]
    fn a_moved_box_sticks_to_a_line_it_crosses_not_one_it_comes_near() {
        // 0..100 across, moved by its middle; the snapping distance is 5.
        let s = session(FRect::new(0.0, 0.0, 100.0, 100.0), Affine::IDENTITY);
        let targets = SnapTargets { xs: vec![500.0], ys: vec![] };
        let on = |x: f64| DragInput { snapping: Snapping { on: true, distance: 5.0 }, ..input([x, 50.0]) };
        let mut drag = Drag::new(Handle::Move, [50.0, 50.0], s.current);
        let moves = through(&s, &mut drag, &[on(447.0), on(452.0), on(455.0), on(456.0)], &targets);
        let e: Vec<f64> = moves.iter().map(|(m, _)| m.e).collect();
        // Its right edge 3 short of the line: no jump. Crossed, on it, until the pointer is
        // more than 5 past; then with the pointer exactly.
        assert_eq!(e, [397.0, 400.0, 400.0, 406.0]);
        let guides: Vec<Vec<f64>> = moves.into_iter().map(|(_, g)| g.xs).collect();
        assert_eq!(guides, [vec![], vec![500.0], vec![500.0], vec![]], "the line is shown while stuck to it");
        // Alt turns snapping off for the drag.
        let mut drag = Drag::new(Handle::Move, [50.0, 50.0], s.current);
        let (m, _) = s.dragged(&mut drag, &DragInput { alt: true, ..on(452.0) }, &targets);
        assert_eq!(m.e, 402.0);

        let mut drag = Drag::new(Handle::Rotate, [150.0, 50.0], s.current);
        let (m, _) = s.dragged(&mut drag, &DragInput { shift: true, ..input([140.0, 90.0]) }, &targets);
        let angle = m.b.atan2(m.a).to_degrees();
        assert!((angle - 30.0).abs() < 1e-9, "steps of 15°: {angle}");
    }

    #[test]
    fn a_box_made_thin_or_thin_from_the_start_still_snaps() {
        let s = session(FRect::new(0.0, 0.0, 100.0, 50.0), Affine::IDENTITY);
        let targets = SnapTargets { xs: vec![150.0], ys: vec![] };
        let snapping = Snapping { on: true, distance: 5.0 };
        // Dragged 3 tall, under the snapping distance: its corner still stops at x = 150, as
        // that leaves the height as the pointer has it.
        let free = |p: [f64; 2]| DragInput { aspect_locked: false, snapping, ..input(p) };
        let mut corner = Drag::new(Handle::Corner(2), [100.0, 50.0], s.current);
        let moves = through(&s, &mut corner, &[free([147.0, 3.0]), free([152.0, 3.0])], &targets);
        assert!(close(moves[1].0.apply([100.0, 50.0]), [150.0, 3.0]), "{:?}", moves[1].0.apply([100.0, 50.0]));
        // A box 2 tall from the start, the aspect kept: it stops there too, growing.
        let thin = session(FRect::new(0.0, 0.0, 100.0, 2.0), Affine::IDENTITY);
        let kept = |p: [f64; 2]| DragInput { snapping, ..input(p) };
        let mut corner = Drag::new(Handle::Corner(2), [100.0, 2.0], thin.current);
        let moves = through(&thin, &mut corner, &[kept([140.0, 2.8]), kept([152.0, 3.04])], &targets);
        assert!(close(moves[1].0.apply([100.0, 2.0]), [150.0, 3.0]), "{:?}", moves[1].0.apply([100.0, 2.0]));
    }

    #[test]
    fn no_line_is_shown_that_the_smallest_scale_stops_the_corner_short_of() {
        // A million pixels long, its corner pulled back past x = 50: a twenty-thousandth of the
        // way out, which the smallest scale keeps it from.
        let s = session(FRect::new(0.0, 0.0, 1e6, 10.0), Affine::IDENTITY);
        let on = |p: [f64; 2]| DragInput { snapping: Snapping { on: true, distance: 5.0 }, ..input(p) };
        let mut corner = Drag::new(Handle::Corner(2), [1e6, 10.0], s.current);
        let (m, g) = s.dragged(&mut corner, &on([20.0, 2e-4]), &SnapTargets { xs: vec![50.0], ys: vec![] });
        assert!(m.apply([1e6, 10.0])[0] > 50.0, "{:?}", m.apply([1e6, 10.0]));
        assert_eq!(g, Guides::default());
    }

    #[test]
    fn a_box_that_begins_on_a_line_stays_until_the_pointer_is_the_snapping_distance_away() {
        // Its left edge on the canvas's, and its top: each holds on its own.
        let s = session(FRect::new(0.0, 0.0, 100.0, 100.0), Affine::IDENTITY);
        let targets = SnapTargets { xs: vec![0.0], ys: vec![0.0] };
        let on = |p: [f64; 2]| DragInput { snapping: Snapping { on: true, distance: 5.0 }, ..input(p) };
        let mut drag = Drag::new(Handle::Move, [50.0, 50.0], s.current);
        let moves = through(&s, &mut drag, &[on([53.0, 52.0]), on([46.0, 56.0]), on([44.0, 57.0])], &targets);
        let at: Vec<[f64; 2]> = moves.iter().map(|(m, _)| [m.e, m.f]).collect();
        assert_eq!(at, [[0.0, 0.0], [0.0, 6.0], [-6.0, 7.0]]);
    }

    #[test]
    fn a_scaled_corner_or_edge_sticks_where_its_line_of_motion_crosses_a_line() {
        let s = session(FRect::new(0.0, 0.0, 100.0, 50.0), Affine::IDENTITY);
        let targets = SnapTargets { xs: vec![500.0], ys: vec![27.0, 242.0] };
        let on = |p: [f64; 2]| DragInput { snapping: Snapping { on: true, distance: 5.0 }, ..input(p) };
        // The aspect kept: the corner moves along the diagonal. Near a line, it goes where the
        // pointer puts it; it stops where it crosses one, and stays until the pointer is 5
        // past along the diagonal; then it stops on the next.
        let mut corner = Drag::new(Handle::Corner(2), [100.0, 50.0], s.current);
        let steps = [on([480.0, 240.0]), on([490.0, 245.0]), on([495.0, 247.5]), on([503.0, 251.5])];
        let moves = through(&s, &mut corner, &steps, &targets);
        let at: Vec<[f64; 2]> = moves.iter().map(|(m, _)| m.apply([100.0, 50.0])).collect();
        let wanted = [[480.0, 240.0], [484.0, 242.0], [495.0, 247.5], [500.0, 250.0]];
        assert!(at.iter().zip(wanted).all(|(&a, b)| close(a, b)), "{at:?}");
        let guides: Vec<_> = moves.iter().map(|(_, g)| (g.xs.clone(), g.ys.clone())).collect();
        assert_eq!(guides[1], (vec![], vec![242.0]));
        assert_eq!(guides[3], (vec![500.0], vec![]));
        assert!(close(moves[1].0.apply([0.0, 0.0]), [0.0, 0.0]), "the opposite corner moved");
        // A wide box's corner, crossing a line across it, lets go 5 pixels past along the
        // diagonal, though the line is a tenth of that away across it.
        let wide = session(FRect::new(0.0, 0.0, 1000.0, 10.0), Affine::IDENTITY);
        let mut far = Drag::new(Handle::Corner(2), [1000.0, 10.0], wide.current);
        let line = SnapTargets { xs: vec![], ys: vec![23.0] };
        let steps = [on([2290.0, 22.9]), on([2302.0, 23.02]), on([2304.0, 23.04]), on([2306.0, 23.06])];
        let at: Vec<[f64; 2]> =
            through(&wide, &mut far, &steps, &line).iter().map(|(m, _)| m.apply([1000.0, 10.0])).collect();
        let wanted = [[2290.0, 22.9], [2300.0, 23.0], [2300.0, 23.0], [2306.0, 23.06]];
        assert!(at.iter().zip(wanted).all(|(&a, b)| close(a, b)), "{at:?}");

        // Shrunk toward the held corner, which lies on lines of its own, and past it, or past a
        // line just beside it: not flattened onto them.
        let at_origin = SnapTargets { xs: vec![0.0, 500.0], ys: vec![0.0, 500.0] };
        for aspect_locked in [true, false] {
            let mut near = Drag::new(Handle::Corner(2), [100.0, 50.0], s.current);
            let steps =
                [DragInput { aspect_locked, ..on([4.0, 2.0]) }, DragInput { aspect_locked, ..on([-4.0, -2.0]) }];
            for ((m, g), wanted) in
                through(&s, &mut near, &steps, &at_origin).into_iter().zip([[4.0, 2.0], [-4.0, -2.0]])
            {
                let c = m.apply([100.0, 50.0]);
                assert!(close(c, wanted), "locked {aspect_locked}: {c:?}");
                assert_eq!((g.xs, g.ys), (vec![], vec![]));
            }
        }
        // A free corner dragged past the held one, across a line just beside it, as it crosses a
        // line the other way that leaves the box wide enough: that one holds it, the other not.
        let off = session(s.frame, Affine::translate(100.6, 0.0));
        let mut near_off = Drag::new(Handle::Corner(2), [200.6, 50.0], off.current);
        let free = |p: [f64; 2]| DragInput { aspect_locked: false, ..on(p) };
        let moves = through(
            &off,
            &mut near_off,
            &[free([103.6, 45.0]), free([90.0, 38.0])],
            &SnapTargets { xs: vec![100.0], ys: vec![40.0] },
        );
        let corner: Vec<[f64; 2]> = moves.iter().map(|(m, _)| m.apply([100.0, 50.0])).collect();
        assert!(close(corner[0], [103.6, 45.0]) && close(corner[1], [90.0, 40.0]), "{corner:?}");
        assert_eq!((moves[1].1.xs.clone(), moves[1].1.ys.clone()), (vec![], vec![40.0]));
        // Turned, the dragged corner sticks to the held corner's line all the same: that does
        // not flatten it.
        let turned = session(s.frame, Affine::rotate(30f64.to_radians()));
        let start = turned.current;
        let corner = start.apply([100.0, 50.0]);
        let mut free_corner = Drag::new(Handle::Corner(2), corner, start);
        let (m, g) = turned.dragged(&mut free_corner, &free([-3.0, corner[1]]), &at_origin);
        assert!(m.apply([100.0, 50.0])[0].abs() < 1e-6, "{:?}", m.apply([100.0, 50.0]));
        assert_eq!(g.xs, vec![0.0]);

        // An edge moves one way only: it sticks that way, and shows no line it does not touch.
        for aspect_locked in [false, true] {
            let mut edge = Drag::new(Handle::Edge(1), [100.0, 25.0], s.current);
            let steps =
                [DragInput { aspect_locked, ..on([497.0, 26.0]) }, DragInput { aspect_locked, ..on([503.0, 26.0]) }];
            let moves = through(&s, &mut edge, &steps, &targets);
            let x: Vec<f64> = moves.iter().map(|(m, _)| m.apply([100.0, 25.0])[0]).collect();
            assert!((x[0] - 497.0).abs() < 1e-6 && (x[1] - 500.0).abs() < 1e-6, "locked {aspect_locked}: {x:?}");
            assert_eq!((moves[1].1.xs.clone(), moves[1].1.ys.clone()), (vec![500.0], vec![]), "locked {aspect_locked}");
        }

        // Turned, the edge moves at a slant: crossing the line in one jump, it stops on it.
        let turned = session(s.frame, Affine::rotate(30f64.to_radians()));
        let start = turned.current;
        let mut edge = Drag::new(Handle::Edge(1), start.apply([100.0, 25.0]), start);
        let free = DragInput { aspect_locked: false, ..on(start.apply([600.0, 25.0])) };
        let (m, g) = turned.dragged(&mut edge, &free, &SnapTargets { xs: vec![500.0], ys: vec![] });
        assert!((m.apply([100.0, 25.0])[0] - 500.0).abs() < 1e-6, "{:?}", m.apply([100.0, 25.0]));
        assert_eq!(g.xs, vec![500.0]);
    }

    #[test]
    fn params_round_trip_and_fit_keeps_inside_the_canvas() {
        let s = session(FRect::new(0.0, 0.0, 300.0, 100.0), Affine::IDENTITY);
        let p = Params { x: 20.0, y: 30.0, width: 150.0, height: 75.0, angle: 30.0, mirrored: false };
        let mut s2 = session(s.frame, s.edited(&s.params(), &p, [0.0, 0.0]));
        let q = s2.params();
        for (a, b) in [(p.x, q.x), (p.y, q.y), (p.width, q.width), (p.height, q.height), (p.angle, q.angle)] {
            assert!((a - b).abs() < 1e-9, "{p:?} vs {q:?}");
        }
        let canvas = IRect::from_size(400, 400);
        s2.current = s2.fitted(&canvas.to_f(), false);
        let b = FRect::bounding(&s2.corners());
        assert!(b.x0 >= -1e-6 && b.y0 >= -1e-6 && b.x1 <= 400.0 + 1e-6 && b.y1 <= 400.0 + 1e-6, "{b:?}");
        assert!((b.x1 - b.x0 - 400.0).abs() < 1e-6 || (b.y1 - b.y0 - 400.0).abs() < 1e-6, "it touches two sides");
        s2.current = s2.fitted(&canvas.to_f(), true);
        let inv = s2.current.inverse().unwrap();
        for p in canvas.to_f().corners() {
            let q = inv.apply(p);
            assert!(
                q[0] >= -1e-6 && q[0] <= 300.0 + 1e-6 && q[1] >= -1e-6 && q[1] <= 100.0 + 1e-6,
                "fill covers the canvas"
            );
        }
    }
}
