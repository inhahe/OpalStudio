//! Snapping (design.md, *Paste and transform*, Snapping): the lines a drag snaps to, and how
//! what it moves sticks to them.
//!
//! What snaps (a box's edges and center as it moves, a corner or an edge dragged, the corner
//! of a selection being drawn) is never pulled onto a line as it comes near one. Once it
//! reaches or crosses a line, between one pointer position and the next however far apart,
//! it stops on it, and stays there while the pointer goes on, until the pointer is the
//! snapping distance past the line (either way); then it follows the pointer again, exactly.
//! What begins a drag on a line stays on it the same way.
//!
//! A drag moves what snaps either by both coordinates, each sticking on its own
//! ([`free_point`], [`moved`]), or along one line (a move kept horizontal, vertical or
//! diagonal, a corner keeping a box's proportions, an edge, which only moves across itself):
//! then by one number, which sticks where that line crosses a snap line ([`along_line`]).

use crate::settings::Settings;
use opal_core::document::{Document, Layer, LayerId};
use opal_core::geom::FRect;
use std::sync::Arc;

/// Lines to snap to: x coordinates of vertical lines and y coordinates of horizontal ones.
#[derive(Clone, Debug, Default)]
pub struct SnapTargets {
    pub xs: Vec<f64>,
    pub ys: Vec<f64>,
}

impl SnapTargets {
    /// The lines that coordinate `axis` meets: for 0, the x of the vertical lines; for 1, the y
    /// of the horizontal ones.
    fn lines(&self, axis: usize) -> &[f64] {
        if axis == 0 { &self.xs } else { &self.ys }
    }

    /// Adds the edges and center of `b`.
    fn add(&mut self, b: &FRect) {
        let c = b.center();
        self.xs.extend([b.x0, c[0], b.x1]);
        self.ys.extend([b.y0, c[1], b.y1]);
    }
}

/// The snap lines what a drag moves is stuck to, to show.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Guides {
    pub xs: Vec<f64>,
    pub ys: Vec<f64>,
}

impl Guides {
    fn add(&mut self, axis: usize, line: f64) {
        let lines = if axis == 0 { &mut self.xs } else { &mut self.ys };
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
}

/// Whether drags snap, and how far past a line the pointer must go before what is stuck to
/// it lets go (document pixels).
#[derive(Clone, Copy, Debug)]
pub struct Snapping {
    /// The preference, which a key held during a drag turns the other way.
    pub on: bool,
    pub distance: f64,
}

impl Snapping {
    /// As the preferences say, on a view at `zoom` (the snapping distance is set on screen,
    /// in points: `ppp` pixels each).
    pub fn of(prefs: &Settings, ppp: f32, zoom: f32) -> Snapping {
        let points = prefs.f64("transform.snap_distance") as f32;
        Snapping { on: prefs.bool("transform.snapping"), distance: f64::from(points * ppp / zoom) }
    }

    /// The snapping distance a drag goes by with `flipped` held (the key that turns snapping
    /// off or on for a drag), or a negative one for no snapping.
    pub fn tol(self, flipped: bool) -> f64 {
        if self.on != flipped { self.distance } else { -1.0 }
    }
}

/// Whether a snap that makes a box's sides `snapped` long (document pixels), where the pointer
/// alone makes them `raw` and they were `start` as the drag began, squashes it: makes a side
/// shorter than the pointer has it, and shorter than the snapping distance `tol` (or, for a
/// side that began shorter than that, than it began). So a box is never snapped flat onto a
/// line through the corner held still, while one the pointer has made thin, or that was thin
/// already, still snaps. (`start` infinite: judged by `tol` alone.)
pub fn squashes(snapped: [f64; 2], raw: [f64; 2], start: [f64; 2], tol: f64) -> bool {
    (0..2).any(|i| snapped[i] < raw[i] && snapped[i] < tol.min(start[i]))
}

/// How far apart (document pixels) a point and a line may be and still count as one on the
/// other: a margin for rounding, not a setting.
const ON: f64 = 1e-6;

/// One number that a drag moves what snaps by (a coordinate, or how far along its line),
/// sticking at the values ("stops") where what it moves is on a snap line.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Stick {
    /// The value the pointer gave it last, unsnapped, once the drag has begun.
    last: Option<f64>,
    /// The stop it is held at, while it sticks.
    held: Option<f64>,
}

impl Stick {
    /// The value, the pointer now giving it `raw`. `origin`: the value as the drag began
    /// (what begins on a stop stays on it); `stops`: the values at which what it moves is on
    /// a line; `unit`: how far (document pixels) what snaps moves as the value changes by 1;
    /// `tol`: the snapping distance (document pixels), negative for no snapping.
    fn follow(&mut self, raw: f64, origin: f64, stops: &[f64], unit: f64, tol: f64) -> f64 {
        if tol < 0.0 || unit.is_nan() || unit <= 0.0 {
            *self = Stick { last: Some(raw), held: None };
            return raw;
        }
        let eps = ON / unit;
        let at = |s: f64, v: f64| (s - v).abs() <= eps;
        let last = match self.last {
            Some(last) => last,
            None => {
                self.held = stops.iter().copied().find(|&s| at(s, origin));
                origin
            }
        };
        self.last = Some(raw);
        // (A stop that is one no longer, as a snap there would now flatten a box, lets go.)
        self.held = self.held.filter(|&h| stops.iter().any(|&s| at(s, h)));
        let from = match self.held {
            // Held while the pointer is within the snapping distance of the line, or stays where
            // it is (a frame drawn again with the pointer still, past a line crossed in a jump).
            Some(h) if raw == last || (raw - h).abs() * unit <= tol => return h,
            // The pointer is the snapping distance past it: it lets go, and goes on toward the
            // pointer from there.
            Some(h) => h,
            None => last,
        };
        // The first stop met on the way, not counting the one it leaves: one the pointer has
        // just crossed, or one it is not yet the snapping distance past (crossed while held).
        let way = if raw < from { -1.0 } else { 1.0 };
        let (lo, hi) = (last.min(raw) - eps, last.max(raw) + eps);
        self.held = stops
            .iter()
            .copied()
            .filter(|&s| (s - from) * way > eps && (raw - s) * way >= -eps)
            .filter(|&s| (lo..=hi).contains(&s) || (raw - s).abs() * unit <= tol)
            .min_by(|a, b| (a - from).abs().total_cmp(&(b - from).abs()));
        self.held.unwrap_or(raw)
    }
}

/// How what a drag moves moves: what its numbers mean.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Way {
    /// Not begun.
    #[default]
    Unbegun,
    /// By both coordinates.
    Free,
    /// Along a line in this direction.
    Along([f64; 2]),
}

/// How what a drag moves sticks to snap lines, kept with the drag from one pointer position
/// to the next.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sticky {
    /// For the two coordinates, each on its own; along a line, the first alone.
    sticks: [Stick; 2],
    way: Way,
}

impl Sticky {
    /// Goes `way`, the pointer now giving `raw`: the values to count from (`origin`, as the
    /// drag began; or, when the way has changed, as a shape is made square partway through,
    /// `raw`, starting afresh from where the pointer is).
    fn going(&mut self, way: Way, raw: [f64; 2], origin: [f64; 2]) -> [f64; 2] {
        if self.way == Way::Unbegun || self.way == way {
            self.way = way;
            return origin;
        }
        *self = Sticky { way, ..Sticky::default() };
        raw
    }
}

/// Where a point goes that the pointer puts at `raw` (document pixels; it was at `origin` as
/// the drag began), each coordinate sticking on its own to `targets`' lines, but not to those
/// `refused` (given the axis, 0 for x, and the line's coordinate); within `tol` (the snapping
/// distance, negative for none). With the lines it is stuck to.
pub fn free_point(
    sticky: &mut Sticky,
    raw: [f64; 2],
    origin: [f64; 2],
    targets: &SnapTargets,
    tol: f64,
    refused: impl Fn(usize, f64) -> bool,
) -> ([f64; 2], Guides) {
    let origin = sticky.going(Way::Free, raw, origin);
    let mut out = raw;
    let mut guides = Guides::default();
    for axis in 0..2 {
        let stops: Vec<f64> = targets.lines(axis).iter().copied().filter(|&t| !refused(axis, t)).collect();
        let stick = &mut sticky.sticks[axis];
        out[axis] = stick.follow(raw[axis], origin[axis], &stops, 1.0, tol);
        if stick.held.is_some() {
            guides.add(axis, out[axis]);
        }
    }
    (out, guides)
}

/// For a point that moves only along the line `from + s · along` (document pixels), where
/// `s` goes, the pointer giving it `raw` (`origin` as the drag began): sticking where that line
/// crosses `targets`' lines, but not at an `s` `refused`; within `tol` (the snapping distance,
/// measured along the line; negative for none). With the lines it is stuck to.
#[allow(clippy::too_many_arguments)]
pub fn along_line(
    sticky: &mut Sticky,
    from: [f64; 2],
    along: [f64; 2],
    raw: f64,
    origin: f64,
    targets: &SnapTargets,
    tol: f64,
    refused: impl Fn(f64) -> bool,
) -> (f64, Guides) {
    let origin = sticky.going(Way::Along(along), [raw, 0.0], [origin, 0.0])[0];
    let length = along[0].hypot(along[1]);
    // The axes the motion crosses lines of: not one it runs beside, which it never reaches
    // (a box turned a quarter goes along its axis but for rounding: no stop from that).
    let crosses = |axis: usize| along[axis].abs() > 1e-9 * length;
    let mut stops = Vec::new();
    for axis in (0..2).filter(|&a| crosses(a)) {
        stops.extend(targets.lines(axis).iter().map(|&t| (t - from[axis]) / along[axis]).filter(|&s| !refused(s)));
    }
    let stick = &mut sticky.sticks[0];
    let s = stick.follow(raw, origin, &stops, length, tol);
    let mut guides = Guides::default();
    if stick.held.is_some() {
        for axis in (0..2).filter(|&a| crosses(a)) {
            let v = from[axis] + s * along[axis];
            for &t in targets.lines(axis).iter().filter(|&&t| (t - v).abs() <= ON) {
                guides.add(axis, t);
            }
        }
    }
    (s, guides)
}

/// Where a move by `d` goes (unsnapped: what the pointer says), of what lay within `b` as the
/// drag began: its edges and center sticking to `targets`' lines, within `tol` (the snapping
/// distance, negative for none). Kept to a line (horizontal, vertical or diagonal), the move
/// is along `along`, that line's direction. With the lines they are stuck to.
pub fn moved(
    sticky: &mut Sticky,
    d: [f64; 2],
    along: Option<[f64; 2]>,
    b: &FRect,
    targets: &SnapTargets,
    tol: f64,
) -> ([f64; 2], Guides) {
    let edges = [[b.x0, (b.x0 + b.x1) * 0.5, b.x1], [b.y0, (b.y0 + b.y1) * 0.5, b.y1]];
    // The lines what moves is on, moved by `d`, of the axes `which`.
    let on = |d: [f64; 2], which: [bool; 2]| {
        let mut guides = Guides::default();
        for axis in (0..2).filter(|&a| which[a]) {
            for &t in targets.lines(axis) {
                if edges[axis].iter().any(|&e| (e + d[axis] - t).abs() <= ON) {
                    guides.add(axis, t);
                }
            }
        }
        guides
    };
    let crossings = |axis: usize, k: f64| -> Vec<f64> {
        let lines = targets.lines(axis);
        lines.iter().flat_map(|&t| edges[axis].iter().map(move |&e| (t - e) / k)).collect()
    };
    match along {
        None => {
            let origin = sticky.going(Way::Free, d, [0.0, 0.0]);
            let mut out = d;
            for axis in 0..2 {
                out[axis] = sticky.sticks[axis].follow(d[axis], origin[axis], &crossings(axis, 1.0), 1.0, tol);
            }
            let held = [0, 1].map(|a| sticky.sticks[a].held.is_some());
            (out, on(out, held))
        }
        Some(u) => {
            let square = u[0] * u[0] + u[1] * u[1];
            let (raw, length) = ((d[0] * u[0] + d[1] * u[1]) / square, square.sqrt());
            let origin = sticky.going(Way::Along(u), [raw, 0.0], [0.0, 0.0])[0];
            let stops: Vec<f64> = (0..2).filter(|&a| u[a] != 0.0).flat_map(|a| crossings(a, u[a])).collect();
            let m = sticky.sticks[0].follow(raw, origin, &stops, length, tol);
            let out = [m * u[0], m * u[1]];
            let held = sticky.sticks[0].held.is_some();
            (out, on(out, [held && u[0] != 0.0, held && u[1] != 0.0]))
        }
    }
}

/// The lines things snap to: the canvas's edges and center; the edges and centers of the
/// visible layers other than `except` (the box round what each holds: its pixels, or an
/// image's frame as it is transformed); and those of `selection`, the box round what is
/// selected, if given.
pub fn snap_targets(doc: &Document, except: &[LayerId], selection: Option<FRect>) -> SnapTargets {
    // Layers that show: hidden groups hide everything inside them.
    fn walk(layers: &[Arc<Layer>], except: &[LayerId], t: &mut SnapTargets) {
        for l in layers {
            if !l.visible {
                continue;
            }
            match l.children() {
                Some(c) => walk(c, except, t),
                None => {
                    if !except.contains(&l.id)
                        && let Some(b) = l.bounds()
                    {
                        t.add(&b);
                    }
                }
            }
        }
    }
    let mut t = SnapTargets::default();
    t.add(&doc.canvas.rect().to_f());
    walk(&doc.layers, except, &mut t);
    if let Some(b) = selection {
        t.add(&b);
    }
    t
}

/// The box round what `doc` selects, to snap to, if there is one (not for a selection that
/// reaches past every edge).
pub fn selection_bounds(doc: &Document) -> Option<FRect> {
    crate::arrange::selection_box(doc).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stick fed the pointer's values `raw` in turn, from `origin`, with `stops`, a unit of
    /// one pixel and a snapping distance of 5: where it put the value each time.
    fn run(origin: f64, stops: &[f64], raw: &[f64]) -> Vec<f64> {
        let mut s = Stick::default();
        raw.iter().map(|&r| s.follow(r, origin, stops, 1.0, 5.0)).collect()
    }

    #[test]
    fn coming_to_a_line_does_not_jump_to_it() {
        // 100 → 98: two short of the line, it follows the pointer exactly.
        assert_eq!(run(90.0, &[100.0], &[95.0, 97.0, 98.0, 99.5]), [95.0, 97.0, 98.0, 99.5]);
    }

    #[test]
    fn reaching_or_crossing_a_line_sticks_until_the_snapping_distance_past_it() {
        // Reached exactly; then held while the pointer is within 5 past; then the pointer,
        // exactly (nothing gathered while held).
        assert_eq!(run(90.0, &[100.0], &[100.0, 103.0, 105.0, 105.5, 106.0]), [100.0, 100.0, 100.0, 105.5, 106.0]);
        // Crossed between two pointer positions: it stops on the line all the same.
        assert_eq!(run(90.0, &[100.0], &[98.0, 102.0, 104.0, 106.0]), [98.0, 100.0, 100.0, 106.0]);
        // Held while the pointer comes back over the line, within the distance the other way.
        assert_eq!(run(90.0, &[100.0], &[101.0, 97.0, 96.0, 94.0]), [100.0, 100.0, 100.0, 94.0]);
    }

    #[test]
    fn a_fast_jump_across_a_line_stops_on_it() {
        // 60 pixels in one step, 40 past the line: on it, while the pointer stays there (frames
        // drawn again meanwhile), until it moves again.
        assert_eq!(run(0.0, &[20.0], &[1.0, 61.0, 61.0, 61.0, 62.0]), [1.0, 20.0, 20.0, 20.0, 62.0]);
    }

    #[test]
    fn of_two_lines_crossed_at_once_the_first_holds_it() {
        assert_eq!(run(0.0, &[30.0, 20.0], &[50.0]), [20.0]);
        assert_eq!(run(50.0, &[30.0, 20.0], &[0.0]), [30.0], "going the other way");
        // Let go of the first, the second, which the pointer crossed while it was held and is
        // not yet 5 past, holds it next; one the pointer has gone 5 past by then does not.
        assert_eq!(run(0.0, &[20.0, 23.0], &[21.0, 24.0, 26.0, 29.0]), [20.0, 20.0, 23.0, 29.0]);
        assert_eq!(run(0.0, &[20.0, 21.0], &[20.0, 24.0, 27.0]), [20.0, 20.0, 27.0]);
    }

    #[test]
    fn going_back_over_a_line_just_left_sticks_again() {
        assert_eq!(
            run(90.0, &[100.0], &[101.0, 106.0, 108.0, 99.0, 98.0, 94.0]),
            [100.0, 106.0, 108.0, 100.0, 100.0, 94.0]
        );
    }

    #[test]
    fn what_begins_on_a_line_stays_until_the_snapping_distance_away() {
        assert_eq!(run(100.0, &[100.0], &[103.0, 97.0, 95.0, 94.0]), [100.0, 100.0, 100.0, 94.0]);
        // Begun off it, it follows: a drag starts where it starts.
        assert_eq!(run(100.5, &[100.0], &[101.0, 102.0]), [101.0, 102.0]);
    }

    #[test]
    fn with_no_snapping_it_follows_the_pointer_and_crossings_sticking_again_after() {
        let mut s = Stick::default();
        assert_eq!(s.follow(98.0, 90.0, &[100.0], 1.0, 5.0), 98.0);
        assert_eq!(s.follow(102.0, 90.0, &[100.0], 1.0, -1.0), 102.0, "Alt held: crossed, and not stuck");
        assert_eq!(s.follow(104.0, 90.0, &[100.0], 1.0, 5.0), 104.0, "not stuck once Alt is let go");
        assert_eq!(s.follow(99.0, 90.0, &[100.0], 1.0, 5.0), 100.0, "crossing back sticks");
    }

    #[test]
    fn the_key_held_turns_snapping_the_other_way_from_the_preference() {
        let on = Snapping { on: true, distance: 5.0 };
        let off = Snapping { on: false, ..on };
        let tol = [on.tol(false), on.tol(true), off.tol(false), off.tol(true)];
        assert_eq!(tol, [5.0, -1.0, -1.0, 5.0]);
    }

    #[test]
    fn a_snap_squashes_a_box_only_by_making_a_side_shorter_than_the_pointer_does() {
        let wide = [100.0, 50.0];
        // Onto a line beside the held corner: 2 long where the pointer has 6.
        assert!(squashes([2.0, 50.0], [6.0, 50.0], wide, 5.0));
        // Longer than the pointer has it, or no shorter than the snapping distance: not.
        assert!(!squashes([2.0, 50.0], [1.5, 50.0], wide, 5.0));
        assert!(!squashes([5.0, 50.0], [9.0, 50.0], wide, 5.0));
        // The pointer has made it 3 tall: a snap across leaves that as it is.
        assert!(!squashes([150.0, 3.0], [152.0, 3.0], wide, 5.0));
        // Begun 2 tall, it snaps while it stays as tall, though that is under the distance.
        assert!(!squashes([150.0, 3.0], [152.0, 3.04], [100.0, 2.0], 5.0));
        assert!(squashes([1.0, 0.5], [4.0, 2.0], [100.0, 2.0], 5.0));
    }

    #[test]
    fn a_motion_along_a_line_but_for_rounding_never_reaches_it() {
        // Down x = 200 (a box turned a quarter: across, a rounding's worth): the line x = 200
        // is no stop, wherever the point goes along it.
        let targets = SnapTargets { xs: vec![200.0], ys: vec![] };
        let mut sticky = Sticky::default();
        let along = [6.123e-17, 1.0];
        let (s, g) = along_line(&mut sticky, [200.0, 0.0], along, -5.0, 10.0, &targets, 5.0, |_| false);
        assert_eq!((s, g), (-5.0, Guides::default()));
    }

    #[test]
    fn the_distance_is_measured_by_how_far_what_snaps_moves() {
        // Each unit of the value moves it 10 pixels: let go 0.5 past, not 5.
        let mut s = Stick::default();
        let steps: Vec<f64> = [1.2, 2.3, 2.45, 2.6].iter().map(|&r| s.follow(r, 1.0, &[2.0], 10.0, 5.0)).collect();
        assert_eq!(steps, [1.2, 2.0, 2.0, 2.6]);
    }

    #[test]
    fn each_coordinate_sticks_on_its_own() {
        let targets = SnapTargets { xs: vec![100.0], ys: vec![50.0] };
        let mut sticky = Sticky::default();
        let none = |_: usize, _: f64| false;
        let (p, g) = free_point(&mut sticky, [102.0, 20.0], [90.0, 10.0], &targets, 5.0, none);
        assert_eq!((p, g.xs.as_slice(), g.ys.as_slice()), ([100.0, 20.0], &[100.0][..], &[][..]));
        // x held, y goes on with the pointer, and crosses its own line.
        let (p, _) = free_point(&mut sticky, [103.0, 40.0], [90.0, 10.0], &targets, 5.0, none);
        assert_eq!(p, [100.0, 40.0]);
        let (p, g) = free_point(&mut sticky, [104.0, 52.0], [90.0, 10.0], &targets, 5.0, none);
        assert_eq!((p, g), ([100.0, 50.0], Guides { xs: vec![100.0], ys: vec![50.0] }));
        let (p, g) = free_point(&mut sticky, [110.0, 53.0], [90.0, 10.0], &targets, 5.0, none);
        assert_eq!((p, g), ([110.0, 50.0], Guides { xs: vec![], ys: vec![50.0] }));
        // A line refused (one that would leave a box too thin, say) is no line.
        let mut sticky = Sticky::default();
        let (p, _) = free_point(&mut sticky, [102.0, 20.0], [90.0, 10.0], &targets, 5.0, |a, t| a == 0 && t == 100.0);
        assert_eq!(p, [102.0, 20.0]);
    }

    #[test]
    fn a_move_sticks_by_whichever_edge_or_its_center_meets_a_line_first() {
        let targets = SnapTargets { xs: vec![200.0, 85.0], ys: vec![] };
        // 0..100 across: its right edge meets 200 after a move of 100; its center 85, after 35.
        let b = FRect::new(0.0, 0.0, 100.0, 10.0);
        let mut sticky = Sticky::default();
        let (d, g) = moved(&mut sticky, [120.0, 3.0], None, &b, &targets, 5.0);
        assert_eq!((d, g.xs), ([35.0, 3.0], vec![85.0]));
        // Let go, then the right edge at 200 next.
        let (d, _) = moved(&mut sticky, [95.0, 3.0], None, &b, &targets, 5.0);
        assert_eq!(d, [95.0, 3.0]);
        let (d, g) = moved(&mut sticky, [101.0, 3.0], None, &b, &targets, 5.0);
        assert_eq!((d, g.xs), ([100.0, 3.0], vec![200.0]));
    }

    #[test]
    fn a_move_kept_diagonal_stops_where_its_line_crosses_a_snap_line() {
        let targets = SnapTargets { xs: vec![], ys: vec![130.0] };
        let b = FRect::new(0.0, 0.0, 100.0, 100.0);
        let mut sticky = Sticky::default();
        // Down and right: the bottom edge (100) reaches 130 after 30 each way, and stays,
        // both ways, while the move is within 5 pixels (along the diagonal) of there.
        let (d, g) = moved(&mut sticky, [40.0, 40.0], Some([1.0, 1.0]), &b, &targets, 5.0);
        assert_eq!((d, g.ys), ([30.0, 30.0], vec![130.0]));
        let (d, _) = moved(&mut sticky, [33.0, 33.0], Some([1.0, 1.0]), &b, &targets, 5.0);
        assert_eq!(d, [30.0, 30.0]);
        let (d, _) = moved(&mut sticky, [34.0, 34.0], Some([1.0, 1.0]), &b, &targets, 5.0);
        assert_eq!(d, [34.0, 34.0]);
        // Kept horizontal instead: a new line of motion starts afresh where the pointer is.
        let (d, g) = moved(&mut sticky, [50.0, 0.0], Some([1.0, 0.0]), &b, &targets, 5.0);
        assert_eq!((d, g), ([50.0, 0.0], Guides::default()));
    }

    #[test]
    fn along_a_line_the_point_stops_where_it_crosses_and_not_where_refused() {
        // From (0, 0) toward (100, 50): x = 60 is crossed at s = 0.6, y = 20 at 0.4.
        let targets = SnapTargets { xs: vec![60.0], ys: vec![20.0] };
        let mut sticky = Sticky::default();
        let (s, g) = along_line(&mut sticky, [0.0, 0.0], [100.0, 50.0], 0.7, 0.1, &targets, 5.0, |_| false);
        assert_eq!((s, g), (0.4, Guides { xs: vec![], ys: vec![20.0] }));
        // 0.05 past it is 5.6 pixels along the line: let go.
        let (s, _) = along_line(&mut sticky, [0.0, 0.0], [100.0, 50.0], 0.45, 0.1, &targets, 5.0, |_| false);
        assert_eq!(s, 0.45);
        let mut sticky = Sticky::default();
        let (s, _) = along_line(&mut sticky, [0.0, 0.0], [100.0, 50.0], 0.7, 0.1, &targets, 5.0, |s| s < 0.5);
        assert_eq!(s, 0.6, "the nearer crossing refused");
    }
}
