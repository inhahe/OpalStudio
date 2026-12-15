//! A turned box on the canvas that is dragged by its handles: the Crop tool's, and the one
//! round the selection's last shape (`select_tool`). Its geometry, its numbers (as the box's
//! fields give them), how a drag changes it, which part of it is under the pointer, and its
//! handles. The Crop tool's own (the box over a canvas, and the canvas a box makes) are in
//! `crop`.

use crate::snap::{self, Guides, SnapTargets, Sticky};
use eframe::egui::{self, Color32, CursorIcon, Pos2, Rect, Stroke, Vec2};
use opal_core::geom::{Affine, FRect};
use opal_core::mask::Shape;

/// A box: a rectangle `size` wide and tall around `center` (document pixels), turned by
/// `angle` radians (clockwise).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditBox {
    pub center: [f64; 2],
    pub size: [f64; 2],
    pub angle: f64,
}

/// What a drag on a box does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Move,
    /// Drawing a new box from where the drag began.
    New,
    Rotate,
    Corner(usize),
    Edge(usize),
}

/// A drag in progress: what is dragged, where it began (document pixels), and the box then.
#[derive(Clone, Copy, Debug)]
pub struct BoxDrag {
    pub part: Part,
    pub from: [f64; 2],
    pub start: EditBox,
}

/// How far (points) outside a corner a drag rotates the box instead of drawing a new one.
const ROTATE_ZONE: f32 = 36.0;
const GRAB: f32 = 8.0;

impl EditBox {
    /// The box a shape is drawn in: the rectangle's, or the ellipse's (the rectangle round it,
    /// turned with it).
    pub fn of_shape(s: &Shape) -> EditBox {
        EditBox { center: s.center, size: s.size, angle: s.angle.to_radians() }
    }

    /// `like` drawn in this box instead.
    pub fn shape(&self, like: &Shape) -> Shape {
        Shape { center: self.center, size: self.size, angle: self.angle.to_degrees(), ..*like }
    }

    /// The box, after a drag (of `part`) on the box `from`, with what moved on the pixels'
    /// edges, if it is upright (turned, it is left as it is). Moved whole, the box goes where
    /// its top-left corner is on a pixel's corner, its size kept as it is; else each side not
    /// where one of `from`'s was (a side dragged, wherever it went, past the one across or not,
    /// and a side Shift moved to keep the proportions) goes to the nearest, the others staying,
    /// a pixel apart at least.
    pub fn on_pixels(self, from: &EditBox, part: Part) -> EditBox {
        if self.angle != 0.0 {
            return self;
        }
        let sides = |b: &EditBox| {
            let [w, h] = b.size.map(|v| v / 2.0);
            [b.center[0] - w, b.center[1] - h, b.center[0] + w, b.center[1] + h]
        };
        let [x0, y0, x1, y1] = sides(&self);
        if part == Part::Move {
            let (dx, dy) = (x0.round() - x0, y0.round() - y0);
            return EditBox { center: [self.center[0] + dx, self.center[1] + dy], ..self };
        }
        let was = sides(from);
        // A side stays if it is where one of the same way's was (and the box was upright).
        let stays = |v: f64, a: f64, b: f64| from.angle == 0.0 && ((v - a).abs() < 1e-9 || (v - b).abs() < 1e-9);
        let put = |lo: f64, hi: f64, a: f64, b: f64| {
            let (keep_lo, keep_hi) = (stays(lo, a, b), stays(hi, a, b));
            let (mut lo2, mut hi2) = (if keep_lo { lo } else { lo.round() }, if keep_hi { hi } else { hi.round() });
            if hi2 - lo2 < 1.0 {
                if keep_hi { lo2 = hi2 - 1.0 } else { hi2 = lo2 + 1.0 }
            }
            (lo2, hi2)
        };
        let (x0, x1) = put(x0, x1, was[0], was[2]);
        let (y0, y1) = put(y0, y1, was[1], was[3]);
        EditBox { center: [(x0 + x1) / 2.0, (y0 + y1) / 2.0], size: [x1 - x0, y1 - y0], angle: 0.0 }
    }

    /// From the box's own frame (centered, unturned) into the document.
    fn frame(&self) -> Affine {
        Affine::rotate(self.angle).then(Affine::translate(self.center[0], self.center[1]))
    }

    /// The corners in the document, clockwise from the top-left.
    pub fn corners(&self) -> [[f64; 2]; 4] {
        let [w, h] = [self.size[0] * 0.5, self.size[1] * 0.5];
        let m = self.frame();
        [[-w, -h], [w, -h], [w, h], [-w, h]].map(|p| m.apply(p))
    }

    /// The box as numbers: its point `at` (see [`box_fields::POINTS`]), turned with it, from
    /// `origin` (the point positions count from, in the document), its size, and its angle
    /// in degrees.
    ///
    /// [`box_fields::POINTS`]: crate::box_fields::POINTS
    pub fn numbers(&self, origin: [f64; 2], at: [f64; 2]) -> crate::transform::Params {
        let [x, y] = self.frame().apply([(at[0] - 0.5) * self.size[0], (at[1] - 0.5) * self.size[1]]);
        crate::transform::Params {
            x: x - origin[0],
            y: y - origin[1],
            width: self.size[0],
            height: self.size[1],
            angle: self.angle.to_degrees(),
            mirrored: false,
        }
    }

    /// The box `p` describes, as [`numbers`](Self::numbers) gives it for the point `at`: so
    /// a size or angle typed scales and turns the box about that point.
    pub fn from_numbers(p: &crate::transform::Params, origin: [f64; 2], at: [f64; 2]) -> EditBox {
        let angle = p.angle.to_radians();
        // From the point to the center, turned with the box.
        let [dx, dy] = Affine::rotate(angle).apply([(0.5 - at[0]) * p.width, (0.5 - at[1]) * p.height]);
        let center = [p.x + origin[0] + dx, p.y + origin[1] + dy];
        EditBox { center, size: [p.width, p.height], angle }
    }

    /// The box after dragging `drag` to `p`, keeping width ÷ height at `aspect` if given. A
    /// corner or an edge moves as far as the pointer has, wherever near it it was grabbed.
    pub fn dragged(drag: &BoxDrag, p: [f64; 2], aspect: Option<f64>) -> EditBox {
        let s = drag.start;
        match drag.part {
            Part::Move => {
                let d = [p[0] - drag.from[0], p[1] - drag.from[1]];
                EditBox { center: [s.center[0] + d[0], s.center[1] + d[1]], ..s }
            }
            Part::Rotate => {
                let a0 = (drag.from[1] - s.center[1]).atan2(drag.from[0] - s.center[0]);
                let a1 = (p[1] - s.center[1]).atan2(p[0] - s.center[0]);
                EditBox { angle: s.angle + (a1 - a0), ..s }
            }
            Part::New => {
                let (a, b) = (drag.from, p);
                let mut w = (b[0] - a[0]).abs();
                let mut h = (b[1] - a[1]).abs();
                if let Some(r) = aspect {
                    (w, h) = fit_aspect(w, h, r);
                }
                let center = [a[0] + w * 0.5 * (b[0] - a[0]).signum(), a[1] + h * 0.5 * (b[1] - a[1]).signum()];
                EditBox { center, size: [w.max(1.0), h.max(1.0)], angle: 0.0 }
            }
            Part::Corner(_) | Part::Edge(_) => s.with_handle(drag.part, drag.handle_to(p), aspect),
        }
    }

    /// Where the handle `part` (a corner, or an edge's middle) is, in the document (the
    /// center, for any other part).
    pub fn handle(&self, part: Part) -> [f64; 2] {
        let c = self.corners();
        match part {
            Part::Corner(k) => c[k],
            Part::Edge(k) => [(c[k][0] + c[(k + 1) % 4][0]) * 0.5, (c[k][1] + c[(k + 1) % 4][1]) * 0.5],
            Part::Move | Part::New | Part::Rotate => self.center,
        }
    }

    /// The box with its handle `part` (a corner, or an edge's middle) at `q` (document pixels;
    /// an edge goes only across itself), keeping width ÷ height at `aspect` if given: the
    /// corner across from a corner stays, and the side across from an edge, a pixel apart at
    /// least. (Any other part leaves it as it is.)
    pub fn with_handle(&self, part: Part, q: [f64; 2], aspect: Option<f64>) -> EditBox {
        let s = *self;
        let Some(inv) = s.frame().inverse() else { return s };
        match part {
            Part::Move | Part::New | Part::Rotate => s,
            Part::Corner(k) | Part::Edge(k) => {
                // Work in the box's own frame, where it is centered and unturned.
                let [hw, hh] = [s.size[0] * 0.5, s.size[1] * 0.5];
                let local = [[-hw, -hh], [hw, -hh], [hw, hh], [-hw, hh]];
                let q = inv.apply(q);
                let (mut x0, mut y0, mut x1, mut y1) = (-hw, -hh, hw, hh);
                let corner = matches!(part, Part::Corner(_));
                if corner {
                    let held = local[(k + 2) % 4];
                    (x0, x1) = (held[0].min(q[0]), held[0].max(q[0]));
                    (y0, y1) = (held[1].min(q[1]), held[1].max(q[1]));
                    if let Some(r) = aspect {
                        let (w, h) = fit_aspect(x1 - x0, y1 - y0, r);
                        // Grow away from the held corner.
                        let (sx, sy) = ((q[0] - held[0]).signum(), (q[1] - held[1]).signum());
                        (x0, x1) = (held[0].min(held[0] + sx * w), held[0].max(held[0] + sx * w));
                        (y0, y1) = (held[1].min(held[1] + sy * h), held[1].max(held[1] + sy * h));
                    }
                } else {
                    match k {
                        0 => y0 = q[1].min(hh - 1.0),
                        1 => x1 = q[0].max(-hw + 1.0),
                        2 => y1 = q[1].max(-hh + 1.0),
                        _ => x0 = q[0].min(hw - 1.0),
                    }
                    if let Some(r) = aspect {
                        // The other side follows, about the middle.
                        if k % 2 == 0 {
                            let w = (y1 - y0) * r;
                            (x0, x1) = (-w * 0.5, w * 0.5);
                        } else {
                            let h = (x1 - x0) / r;
                            (y0, y1) = (-h * 0.5, h * 0.5);
                        }
                    }
                }
                let c = s.frame().apply([(x0 + x1) * 0.5, (y0 + y1) * 0.5]);
                EditBox { center: c, size: [(x1 - x0).max(1.0), (y1 - y0).max(1.0)], angle: s.angle }
            }
        }
    }
}

/// The largest `w′ × h′` with `w′ / h′ = r` that the drag covers: the side that is too
/// long for the ratio grows the other.
fn fit_aspect(w: f64, h: f64, r: f64) -> (f64, f64) {
    if w / r >= h { (w, w / r) } else { (h * r, h) }
}

impl BoxDrag {
    /// Where the handle dragged would be with the pointer at `p`: as far from where it was as
    /// the pointer is from where the drag began.
    fn handle_to(&self, p: [f64; 2]) -> [f64; 2] {
        let at = self.start.handle(self.part);
        [at[0] + p[0] - self.from[0], at[1] + p[1] - self.from[1]]
    }

    /// [`EditBox::dragged`], what is dragged sticking to `targets`' lines as `sticky` says
    /// (which this keeps up to date), within `tol` (the snapping distance, negative for none):
    /// a box moved, by its edges and center (the rectangle's round it, when it is turned); a
    /// corner or an edge, itself. No snap is made that squashes the box (`snap::squashes`).
    /// With the lines it is stuck to. (A turn does not snap, nor a new box.)
    pub fn snapped(
        &self,
        p: [f64; 2],
        aspect: Option<f64>,
        sticky: &mut Sticky,
        targets: &SnapTargets,
        tol: f64,
    ) -> (EditBox, Guides) {
        let (s, part) = (self.start, self.part);
        let turn = Affine::rotate(s.angle);
        let [hw, hh] = [s.size[0] * 0.5, s.size[1] * 0.5];
        let Some(inv) = s.frame().inverse() else { return (s, Guides::default()) };
        match part {
            Part::Move => {
                let d = [p[0] - self.from[0], p[1] - self.from[1]];
                let (d, guides) = snap::moved(sticky, d, None, &FRect::bounding(&s.corners()), targets, tol);
                (EditBox::dragged(self, [self.from[0] + d[0], self.from[1] + d[1]], aspect), guides)
            }
            Part::Corner(_) | Part::Edge(_) => {
                // The handle where the pointer alone puts it, and the box so; no snap is made
                // that squashes it (`snap::squashes`).
                let to = self.handle_to(p);
                let raw = s.with_handle(part, to, aspect);
                let squashes = |q: [f64; 2]| snap::squashes(s.with_handle(part, q, aspect).size, raw.size, s.size, tol);
                let (q, guides) = match part {
                    Part::Corner(k) => match aspect {
                        None => {
                            let refused = |axis: usize, t: f64| {
                                let mut q = to;
                                q[axis] = t;
                                squashes(q)
                            };
                            let (q, guides) = snap::free_point(sticky, to, s.handle(part), targets, tol, refused);
                            // Each snap alone leaves the box as it should, but the two together
                            // might not (on a turned box): then neither is made.
                            if squashes(q) { (to, Guides::default()) } else { (q, guides) }
                        }
                        Some(r) => {
                            // Keeping the ratio, the corner moves along the line from the one held
                            // through where it keeps it, on the pointer's side of the held corner,
                            // by how tall the box is.
                            let held = [[hw, hh], [-hw, hh], [-hw, -hh], [hw, -hh]][k];
                            let q = inv.apply(to);
                            let way = [0, 1].map(|a| if q[a] < held[a] { -1.0 } else { 1.0 });
                            let tall = ((q[0] - held[0]).abs() / r).max((q[1] - held[1]).abs());
                            let from = s.frame().apply(held);
                            let along = turn.apply([way[0] * r, way[1]]);
                            let at = |h: f64| [from[0] + h * along[0], from[1] + h * along[1]];
                            let refused = |h: f64| squashes(at(h));
                            let (h, guides) =
                                snap::along_line(sticky, from, along, tall, s.size[1], targets, tol, refused);
                            (at(h), guides)
                        }
                    },
                    Part::Edge(k) => {
                        // An edge goes across itself: its middle along the line through the
                        // box's center, from where it is in the box's own frame.
                        let axis = if k % 2 == 0 { 1 } else { 0 };
                        let begun = [-hh, hw, hh, -hw][k];
                        let along = turn.apply(if axis == 0 { [1.0, 0.0] } else { [0.0, 1.0] });
                        let at = |v: f64| [s.center[0] + v * along[0], s.center[1] + v * along[1]];
                        let refused = |v: f64| squashes(at(v));
                        let v = inv.apply(to)[axis];
                        let (v, guides) = snap::along_line(sticky, s.center, along, v, begun, targets, tol, refused);
                        (at(v), guides)
                    }
                    Part::Move | Part::New | Part::Rotate => (to, Guides::default()),
                };
                (s.with_handle(part, q, aspect), guides)
            }
            Part::Rotate | Part::New => (EditBox::dragged(self, p, aspect), Guides::default()),
        }
    }
}

/// The box on screen, in points.
pub struct OnScreen {
    pub corners: [Pos2; 4],
}

impl OnScreen {
    pub fn edge(&self, k: usize) -> Pos2 {
        self.corners[k].lerp(self.corners[(k + 1) % 4], 0.5)
    }

    /// What a drag from `p` does.
    pub fn part_at(&self, p: Pos2) -> Part {
        if let Some(k) = (0..4).find(|&k| p.distance(self.corners[k]) <= GRAB) {
            return Part::Corner(k);
        }
        if let Some(k) = (0..4).find(|&k| p.distance(self.edge(k)) <= GRAB) {
            return Part::Edge(k);
        }
        let side = |a: Pos2, b: Pos2| (b - a).x * (p - a).y - (b - a).y * (p - a).x;
        let s: Vec<f32> = (0..4).map(|k| side(self.corners[k], self.corners[(k + 1) % 4])).collect();
        if s.iter().all(|&v| v >= 0.0) || s.iter().all(|&v| v <= 0.0) {
            return Part::Move;
        }
        if self.corners.iter().any(|c| p.distance(*c) <= ROTATE_ZONE) { Part::Rotate } else { Part::New }
    }
}

/// Where a box's toolbar goes, on screen: under the box (`corners`, and below them anything
/// else of it in `also`), centred on it, inside `view`, as wide as it was drawn last (the area
/// `bar`; `guess` until it has been). In a view too short for it, at its top.
pub fn toolbar_at(
    ctx: &egui::Context,
    view: Rect,
    corners: &[Pos2; 4],
    also: &[Pos2],
    bar: egui::Id,
    guess: f32,
) -> Pos2 {
    let lowest = corners.iter().chain(also).fold(f32::NEG_INFINITY, |m, p| m.max(p.y));
    let middle = corners.iter().map(|p| p.x).sum::<f32>() / 4.0;
    let width = ctx.memory(|m| m.area_rect(bar)).map_or(guess, |r| r.width());
    let x = (middle - width * 0.5).clamp(view.left() + 4.0, (view.right() - width - 4.0).max(view.left() + 4.0));
    let y = (lowest + 12.0).clamp(view.top() + 4.0, (view.bottom() - 40.0).max(view.top() + 4.0));
    Pos2::new(x, y)
}

/// The pointer for dragging `part` of a box.
pub fn cursor(part: Part) -> CursorIcon {
    match part {
        Part::Move => CursorIcon::Move,
        Part::New => CursorIcon::Crosshair,
        Part::Rotate => CursorIcon::Alias,
        Part::Corner(k) if k % 2 == 0 => CursorIcon::ResizeNwSe,
        Part::Corner(_) => CursorIcon::ResizeNeSw,
        Part::Edge(k) if k % 2 == 0 => CursorIcon::ResizeVertical,
        Part::Edge(_) => CursorIcon::ResizeHorizontal,
    }
}

/// Draws the handles of the box `screen` (its corners, and its sides' middles), outlined in
/// `accent`.
pub fn draw_handles(painter: &egui::Painter, screen: &OnScreen, accent: Color32) {
    for k in 0..4 {
        for p in [screen.corners[k], screen.edge(k)] {
            let r = Rect::from_center_size(p, Vec2::splat(8.0));
            painter.rect_filled(r, 1.0, Color32::WHITE);
            painter.rect_stroke(r, 1.0, Stroke::new(1.0, accent), egui::StrokeKind::Outside);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: [f64; 2], b: [f64; 2]) -> bool {
        (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6
    }

    #[test]
    fn corners_hold_the_opposite_corner_and_keep_a_ratio() {
        let b = EditBox { center: [50.0, 50.0], size: [100.0, 100.0], angle: 0.0 };
        let drag = BoxDrag { part: Part::Corner(2), from: [100.0, 100.0], start: b };
        let n = EditBox::dragged(&drag, [80.0, 60.0], None);
        assert!(close(n.corners()[0], [0.0, 0.0]) && close(n.corners()[2], [80.0, 60.0]));
        let n = EditBox::dragged(&drag, [80.0, 60.0], Some(2.0));
        assert!((n.size[0] / n.size[1] - 2.0).abs() < 1e-9, "{n:?}");
        assert!(close(n.corners()[0], [0.0, 0.0]));
    }

    #[test]
    fn a_corner_or_side_dragged_sticks_to_a_line_it_crosses() {
        use crate::snap::{SnapTargets, Sticky};
        // 0..100 across, 0..50 down; a line at x = 150.
        let b = EditBox { center: [50.0, 25.0], size: [100.0, 50.0], angle: 0.0 };
        let targets = SnapTargets { xs: vec![150.0], ys: vec![] };
        // Keeping its proportions, the bottom-right corner runs along the diagonal from the
        // top-left one: 4 short of the line it goes where the pointer puts it; past it, it
        // stops where the diagonal crosses it.
        let corner = BoxDrag { part: Part::Corner(2), from: [100.0, 50.0], start: b };
        let mut sticky = Sticky::default();
        let (n, g) = corner.snapped([146.0, 73.0], Some(2.0), &mut sticky, &targets, 5.0);
        assert!(close(n.corners()[2], [146.0, 73.0]) && g.xs.is_empty(), "{n:?}");
        let (n, g) = corner.snapped([153.0, 76.5], Some(2.0), &mut sticky, &targets, 5.0);
        assert!(close(n.corners()[2], [150.0, 75.0]) && g.xs == [150.0], "{n:?}");
        // Its right side moves across only, wherever the pointer goes up or down.
        let side = BoxDrag { part: Part::Edge(1), from: [100.0, 25.0], start: b };
        let mut sticky = Sticky::default();
        let (n, _) = side.snapped([147.0, 40.0], None, &mut sticky, &targets, 5.0);
        assert!((n.corners()[2][0] - 147.0).abs() < 1e-9, "{n:?}");
        let (n, g) = side.snapped([152.0, 40.0], None, &mut sticky, &targets, 5.0);
        assert!((n.corners()[2][0] - 150.0).abs() < 1e-9 && g.xs == [150.0], "{n:?}");
        // Its bottom-right corner dragged up till it is 3 tall: it still stops at x = 150, as
        // that leaves the height as the pointer has it; but not, dragged past the left side to
        // 3 beyond it, on a line 2 inside it, which would make it narrower than that.
        let mut sticky = Sticky::default();
        let corner = BoxDrag { part: Part::Corner(2), from: [100.0, 50.0], start: b };
        let (n, _) = corner.snapped([147.0, 3.0], None, &mut sticky, &targets, 5.0);
        assert!(close(n.corners()[2], [147.0, 3.0]), "{n:?}");
        let (n, g) = corner.snapped([152.0, 3.0], None, &mut sticky, &targets, 5.0);
        assert!(close(n.corners()[2], [150.0, 3.0]) && g.xs == [150.0], "{n:?}");
        let beside = SnapTargets { xs: vec![2.0], ys: vec![] };
        let mut sticky = Sticky::default();
        let (n, _) = corner.snapped([-3.0, 40.0], None, &mut sticky, &beside, 5.0);
        assert!(close(n.corners()[0], [-3.0, 0.0]), "{n:?}");
    }

    #[test]
    fn a_handle_grabbed_beside_it_moves_as_far_as_the_pointer_without_jumping() {
        let b = EditBox { center: [50.0, 50.0], size: [100.0, 100.0], angle: 0.3 };
        let same = |n: EditBox| n.corners().iter().zip(b.corners()).all(|(&p, q)| close(p, q));
        // Grabbed 3 pixels inside the bottom-right corner, and 2 off the right side's middle.
        let inside = [b.corners()[2][0] - 3.0, b.corners()[2][1] - 3.0];
        let corner = BoxDrag { part: Part::Corner(2), from: inside, start: b };
        assert!(same(EditBox::dragged(&corner, inside, None)), "the corner jumped to the pointer");
        let moved = EditBox::dragged(&corner, [inside[0] + 10.0, inside[1] + 5.0], None);
        let c = b.corners()[2];
        assert!(close(moved.corners()[2], [c[0] + 10.0, c[1] + 5.0]), "{moved:?}");
        let side = b.handle(Part::Edge(1));
        let beside = [side[0] + 2.0, side[1]];
        let edge = BoxDrag { part: Part::Edge(1), from: beside, start: b };
        assert!(same(EditBox::dragged(&edge, beside, None)), "the side jumped to the pointer");
    }

    #[test]
    fn a_box_s_numbers_are_its_turned_top_left_corner_size_and_angle() {
        let b = EditBox { center: [50.0, 40.0], size: [60.0, 20.0], angle: std::f64::consts::FRAC_PI_6 };
        let origin = [10.0, -5.0];
        let p = b.numbers(origin, [0.0, 0.0]);
        let [x, y] = b.corners()[0];
        assert!(close([p.x, p.y], [x - 10.0, y + 5.0]), "{p:?}");
        assert!((p.angle - 30.0).abs() < 1e-9 && p.width == 60.0 && p.height == 20.0);
        let back = EditBox::from_numbers(&p, origin, [0.0, 0.0]);
        assert!(close(back.center, b.center) && (back.angle - b.angle).abs() < 1e-12, "{back:?}");
        // Typing a new angle turns it about that corner, which stays where it was.
        let turned = EditBox::from_numbers(&crate::transform::Params { angle: -45.0, ..p }, origin, [0.0, 0.0]);
        assert!(close(turned.corners()[0], b.corners()[0]), "{turned:?}");
        // At its center: the center is given, and a size typed keeps it where it is.
        let p = b.numbers(origin, [0.5, 0.5]);
        assert!(close([p.x, p.y], [40.0, 45.0]), "{p:?}");
        let wider = EditBox::from_numbers(&crate::transform::Params { width: 90.0, ..p }, origin, [0.5, 0.5]);
        assert!(close(wider.center, b.center) && wider.size == [90.0, 20.0], "{wider:?}");
    }

    #[test]
    fn a_toolbar_in_a_view_too_short_for_it_goes_at_its_top() {
        let ctx = egui::Context::default();
        let view = Rect::from_min_size(Pos2::new(0.0, 100.0), Vec2::new(400.0, 20.0));
        let corners = [Pos2::new(10.0, 105.0), Pos2::new(50.0, 105.0), Pos2::new(50.0, 115.0), Pos2::new(10.0, 115.0)];
        let at = toolbar_at(&ctx, view, &corners, &[], egui::Id::unique("bar"), 100.0);
        assert_eq!(at, Pos2::new(4.0, 104.0));
    }

    #[test]
    fn an_upright_box_is_put_on_the_pixels_edges_and_a_shape_drawn_in_it() {
        let sides = |b: EditBox| {
            let [w, h] = b.size.map(|v| v / 2.0);
            [b.center[0] - w, b.center[1] - h, b.center[0] + w, b.center[1] + h]
        };
        let of = |[x0, y0, x1, y1]: [f64; 4]| EditBox {
            center: [(x0 + x1) / 2.0, (y0 + y1) / 2.0],
            size: [x1 - x0, y1 - y0],
            angle: 0.0,
        };
        // 39.75..60.25 across, 36.25..45.25 down.
        let from = of([39.75, 36.25, 60.25, 45.25]);
        // Its bottom-right corner dragged to (60.4, 44.6): that corner on the nearest, the
        // top-left held where it was.
        let dragged = of([39.75, 36.25, 60.4, 44.6]);
        assert_eq!(sides(dragged.on_pixels(&from, Part::Corner(2))), [39.75, 36.25, 60.0, 45.0]);
        // Dragged past the top-left corner, to (30.3, 20.7): the sides dragged, now the left and
        // top, on the nearest, the held ones (now the right and bottom) where they were.
        let past = of([30.3, 20.7, 39.75, 36.25]);
        assert_eq!(sides(past.on_pixels(&from, Part::Corner(2))), [30.0, 21.0, 39.75, 36.25]);
        // Its top dragged with Shift, the sides across moved to keep its proportions: they go
        // to the nearest too; the bottom stays.
        let shifted = of([34.4, 30.4, 65.6, 45.25]);
        assert_eq!(sides(shifted.on_pixels(&from, Part::Edge(0))), [34.0, 30.0, 66.0, 45.25]);
        // Moved: its corner on a pixel's corner, its size kept as it is.
        let moved = of([39.6, 36.1, 60.1, 45.1]).on_pixels(&from, Part::Move);
        assert_eq!((sides(moved), moved.size), ([40.0, 36.0, 60.5, 45.0], from.size));
        // Turned back upright from a turned box: every side to the nearest, a pixel apart.
        let turned = EditBox { angle: 0.2, ..from };
        let narrow = of([5.6, 5.0, 6.6, 9.0]).on_pixels(&turned, Part::Rotate);
        assert_eq!(sides(narrow), [6.0, 5.0, 7.0, 9.0]);
        let small = of([5.0, 5.0, 5.2, 5.2]).on_pixels(&from, Part::Corner(2));
        assert!(small.size[0] >= 1.0 && small.size[1] >= 1.0, "less than a pixel: {small:?}");
        assert_eq!(turned.on_pixels(&from, Part::Corner(2)), turned, "a turned box was moved");
        // A shape drawn in its box and back is the same shape, its kind and edge kept.
        let s = Shape {
            kind: opal_core::mask::ShapeKind::Ellipse,
            center: [3.0, 4.0],
            size: [10.0, 6.0],
            angle: 30.0,
            smooth: false,
        };
        let back = EditBox::of_shape(&s).shape(&s);
        assert!((back.angle - 30.0).abs() < 1e-12 && back.center == s.center && back.size == s.size, "{back:?}");
        assert_eq!((back.kind, back.smooth), (s.kind, s.smooth));
    }
}
