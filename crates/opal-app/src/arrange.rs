//! Aligning and distributing the selected layers (design.md, *Layers UI*): Layer › Align,
//! the Move tool's settings, and scripts. Each layer goes by the bounds of what it shows (a
//! group by all inside it), and moves by whole pixels, as the Move tool moves it.

use crate::commands::Cmd;
use crate::doc::DocState;
use crate::state::AppState;
use opal_core::document::{Layer, LayerId};
use opal_core::geom::{Affine, FRect};
use opal_core::mask::Extent;

/// Which edges, or centers, Align lines up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Left,
    HorizontalCenter,
    Right,
    Top,
    VerticalCenter,
    Bottom,
}

/// What Distribute spaces evenly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spread {
    HorizontalCenters,
    VerticalCenters,
    /// The gaps between them, side to side.
    HorizontalGaps,
    /// The gaps between them, top to bottom.
    VerticalGaps,
}

/// What an Align or Distribute command does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrange {
    Align(Edge),
    Distribute(Spread),
}

/// What the layers are aligned to, or distributed across (the Move tool's *Align to*).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum To {
    /// The box round the selected layers (aligning one, the canvas); distributing, among
    /// themselves.
    Layers,
    Canvas,
    /// The box round what is selected.
    Selection,
    /// The active layer, which stays where it is; distributing, as `Layers`.
    Key,
    /// With the transform box open, what the box's own Align to says (the Move tool's setting
    /// is not shown then). Not named by scripts.
    Own,
}

impl To {
    /// Their names, in the setting and in scripts' calls.
    pub const NAMES: [&str; 4] = ["layers", "canvas", "selection", "key"];

    /// The one called `name` (one of [`NAMES`](Self::NAMES)).
    pub fn named(name: &str) -> Option<To> {
        [To::Layers, To::Canvas, To::Selection, To::Key]
            .into_iter()
            .zip(Self::NAMES)
            .find(|(_, n)| *n == name)
            .map(|(t, _)| t)
    }

    /// What the user has chosen to align to: the Move tool's *Align to* setting; with the
    /// transform box open, the box's own ([`To::Own`]).
    pub fn chosen(st: &AppState) -> To {
        if st.active().is_some_and(|d| d.transform.is_some()) {
            return To::Own;
        }
        To::named(&st.tool_settings(crate::tools::ToolId::Move).choice("move.align_to")).unwrap_or(To::Layers)
    }
}

impl Arrange {
    /// What command `cmd` does, if it aligns or distributes.
    pub fn of(cmd: Cmd) -> Option<Arrange> {
        use Arrange::*;
        Some(match cmd {
            Cmd::AlignLeft => Align(Edge::Left),
            Cmd::AlignHorizontalCenters => Align(Edge::HorizontalCenter),
            Cmd::AlignRight => Align(Edge::Right),
            Cmd::AlignTop => Align(Edge::Top),
            Cmd::AlignVerticalCenters => Align(Edge::VerticalCenter),
            Cmd::AlignBottom => Align(Edge::Bottom),
            Cmd::DistributeHorizontalCenters => Distribute(Spread::HorizontalCenters),
            Cmd::DistributeVerticalCenters => Distribute(Spread::VerticalCenters),
            Cmd::DistributeHorizontalSpace => Distribute(Spread::HorizontalGaps),
            Cmd::DistributeVerticalSpace => Distribute(Spread::VerticalGaps),
            _ => return None,
        })
    }

    /// The history state it makes.
    fn label(self) -> &'static str {
        match self {
            Arrange::Align(Edge::Left) => "Align left edges",
            Arrange::Align(Edge::HorizontalCenter) => "Align horizontal centers",
            Arrange::Align(Edge::Right) => "Align right edges",
            Arrange::Align(Edge::Top) => "Align top edges",
            Arrange::Align(Edge::VerticalCenter) => "Align vertical centers",
            Arrange::Align(Edge::Bottom) => "Align bottom edges",
            Arrange::Distribute(Spread::HorizontalCenters) => "Distribute horizontal centers",
            Arrange::Distribute(Spread::VerticalCenters) => "Distribute vertical centers",
            Arrange::Distribute(Spread::HorizontalGaps) => "Distribute horizontal space",
            Arrange::Distribute(Spread::VerticalGaps) => "Distribute vertical space",
        }
    }

    /// Whether it moves things side to side (else up and down).
    fn horizontal(self) -> bool {
        matches!(
            self,
            Arrange::Align(Edge::Left | Edge::HorizontalCenter | Edge::Right)
                | Arrange::Distribute(Spread::HorizontalCenters | Spread::HorizontalGaps)
        )
    }
}

impl Edge {
    /// How far across a box (along its axis) it lies: 0 its low side (left or top), ½ its
    /// center, 1 its high side.
    fn fraction(self) -> f64 {
        match self {
            Edge::Left | Edge::Top => 0.0,
            Edge::HorizontalCenter | Edge::VerticalCenter => 0.5,
            Edge::Right | Edge::Bottom => 1.0,
        }
    }
}

/// `r` along the axis `horizontal` names: its low and high sides.
fn span(r: &FRect, horizontal: bool) -> (f64, f64) {
    if horizontal { (r.x0, r.x1) } else { (r.y0, r.y1) }
}

fn center((lo, hi): (f64, f64)) -> f64 {
    (lo + hi) * 0.5
}

/// The point `at` of the way across `(lo, hi)` (see [`Edge::fraction`]).
fn point_at((lo, hi): (f64, f64), at: f64) -> f64 {
    lo + (hi - lo) * at
}

/// How far (whole pixels) to move each of `spans` (low and high sides along an axis) for its
/// point `at` of the way across (see [`Edge::fraction`]) to lie on `target`'s.
fn aligned(spans: &[(f64, f64)], at: f64, target: (f64, f64)) -> Vec<i64> {
    spans.iter().map(|&s| (point_at(target, at) - point_at(s, at)).round() as i64).collect()
}

/// How far (whole pixels) to move each of `spans` (two or more) to space evenly their
/// centers, or (`gaps`) the gaps between them, taken in the order of their centers: between
/// the outermost two, which stay; or `across` a span, the first's low side on its low one and
/// the last's high side on its high one.
fn distributed(spans: &[(f64, f64)], gaps: bool, across: Option<(f64, f64)>) -> Vec<i64> {
    assert!(spans.len() >= 2, "distributing fewer than two");
    let mut order: Vec<usize> = (0..spans.len()).collect();
    order.sort_by(|&a, &b| center(spans[a]).total_cmp(&center(spans[b])));
    let (first, last) = (spans[order[0]], spans[order[order.len() - 1]]);
    let steps = (spans.len() - 1) as f64;
    let width = |(lo, hi): (f64, f64)| hi - lo;
    let mut out = vec![0; spans.len()];
    if gaps {
        let (start, end) = across.unwrap_or((first.0, last.1));
        let gap = (end - start - spans.iter().map(|&s| width(s)).sum::<f64>()) / steps;
        let mut at = start;
        for &i in &order {
            out[i] = (at - spans[i].0).round() as i64;
            at += width(spans[i]) + gap;
        }
    } else {
        let (from, to) = match across {
            Some((lo, hi)) => (lo + width(first) * 0.5, hi - width(last) * 0.5),
            None => (center(first), center(last)),
        };
        for (k, &i) in order.iter().enumerate() {
            let c = from + (to - from) * k as f64 / steps;
            out[i] = (c - center(spans[i])).round() as i64;
        }
    }
    out
}

/// What the status bar says, and a command refuses with, when there is no selection to align
/// to.
const NOTHING_SELECTED: &str = "Nothing is selected to align to: select an area first.";

/// The box round what `doc` selects, or why there is none to align to. Worked out once for
/// each selection (a selection is never changed in place), as walking its mask can take a
/// while, and the boxes' fields and marks ask for it many times a frame.
pub(crate) fn selection_box(doc: &opal_core::document::Document) -> Result<FRect, String> {
    use opal_core::selection::Selection;
    use std::sync::{Arc, Weak};
    thread_local! {
        /// The last selection walked (by a weak reference: it keeps no mask alive), and its extent.
        static LAST: std::cell::RefCell<Option<(Weak<Selection>, Extent)>> = const { std::cell::RefCell::new(None) };
    }
    let selection = doc.selection.as_ref().ok_or(NOTHING_SELECTED)?;
    let known = LAST.with_borrow(|last| {
        last.as_ref().filter(|(w, _)| w.upgrade().is_some_and(|s| Arc::ptr_eq(&s, selection))).map(|(_, e)| *e)
    });
    let extent = known.unwrap_or_else(|| {
        let e = selection.mask().extent();
        LAST.with_borrow_mut(|last| *last = Some((Arc::downgrade(selection), e)));
        e
    });
    match extent {
        Extent::Within(r) => Ok(r.to_f()),
        Extent::Unbounded => {
            Err("The selection reaches past every edge: there is no box round it to align to.".to_owned())
        }
        Extent::Nothing => Err(NOTHING_SELECTED.to_owned()),
    }
}

/// The bounds of what `layer` shows: its objects', or, a group, its shown layers' (those
/// hidden inside it left out); `None` if it shows nothing.
fn shown_bounds(layer: &Layer) -> Option<FRect> {
    match layer.children() {
        Some(children) => {
            children.iter().filter(|c| c.visible).filter_map(|c| shown_bounds(c)).reduce(|a, b| a.union(&b))
        }
        None => layer.bounds(),
    }
}

/// How `how` moves the selected layers of `d` to `to`: each that shows something, and how far
/// (whole pixels); or why it cannot.
fn plan(d: &DocState, how: Arrange, to: To) -> Result<Vec<(LayerId, [i64; 2])>, String> {
    let doc = d.doc();
    let canvas = doc.canvas.rect().to_f();
    let selected = d.selected_layers();
    let mut items: Vec<(LayerId, FRect)> =
        selected.iter().filter_map(|&l| Some((l, shown_bounds(doc.layer(l)?)?))).collect();
    let horizontal = how.horizontal();
    let moves: Vec<i64> = match how {
        Arrange::Align(edge) => {
            let target = match to {
                // One selected: the canvas (counting those selected, not those showing
                // something, so that one beside an empty layer stays where it is).
                To::Layers if selected.len() < 2 => canvas,
                To::Layers => items
                    .iter()
                    .map(|i| i.1)
                    .reduce(|a, b| a.union(&b))
                    .ok_or("The selected layers show nothing to align.")?,
                To::Canvas => canvas,
                To::Selection => selection_box(doc)?,
                To::Own => unreachable!("only with the transform box open, which aligns the box"),
                To::Key => {
                    let key = d.active_layer().filter(|&k| items.iter().any(|i| i.0 == k)).ok_or(
                        "The active layer, which the others line up to, must be one of those selected, and show something.",
                    )?;
                    let at = items.iter().position(|i| i.0 == key).expect("among them");
                    items.remove(at).1
                }
            };
            if items.is_empty() {
                return Err(match to {
                    To::Key => "Select other layers besides the active one to line them up to it.".to_owned(),
                    _ => "The selected layers show nothing to align.".to_owned(),
                });
            }
            let spans: Vec<_> = items.iter().map(|i| span(&i.1, horizontal)).collect();
            aligned(&spans, edge.fraction(), span(&target, horizontal))
        }
        Arrange::Distribute(spread) => {
            let across = match to {
                To::Layers | To::Key | To::Own => None,
                To::Canvas => Some(span(&canvas, horizontal)),
                To::Selection => Some(span(&selection_box(doc)?, horizontal)),
            };
            let least = if across.is_some() { 2 } else { 3 };
            if items.len() < least {
                return Err(if across.is_some() {
                    "Select two layers or more that show something to distribute them.".to_owned()
                } else {
                    "Select three layers or more that show something to distribute them between the outermost two \
                     (or distribute them across the canvas or the selection: Align to, in the Move tool's settings)."
                        .to_owned()
                });
            }
            let gaps = matches!(spread, Spread::HorizontalGaps | Spread::VerticalGaps);
            let spans: Vec<_> = items.iter().map(|i| span(&i.1, horizontal)).collect();
            distributed(&spans, gaps, across)
        }
    };
    let along = |m: i64| if horizontal { [m, 0] } else { [0, m] };
    Ok(items.iter().zip(moves).map(|(i, m)| (i.0, along(m))).collect())
}

/// Why `how` cannot act on `d` to `to` at all now, whatever its layers would do: an edit under
/// way; nothing selected to align to; with the transform box open, Distribute (Align moves
/// the box); no layer selected.
fn unavailable(d: &DocState, how: Arrange, to: To) -> Result<(), String> {
    if let Some(b) = &d.busy {
        return Err(b.why());
    }
    if to == To::Selection && d.pixel_selection().is_none() {
        return Err(NOTHING_SELECTED.to_owned());
    }
    if d.transform.is_some() {
        return match how {
            Arrange::Distribute(_) => Err("Apply or cancel the box first.".to_owned()),
            Arrange::Align(_) => Ok(()),
        };
    }
    if to == To::Own {
        return Err("There is no box open to align.".to_owned());
    }
    if d.selected_layers().is_empty() {
        return Err("Select the layers to arrange in the Layers panel first.".to_owned());
    }
    Ok(())
}

/// [`plan`], refused if a layer it would move is locked (or in a locked group): one it leaves
/// where it is, the active layer aligned to, say, may be.
fn checked(d: &DocState, how: Arrange, to: To) -> Result<Vec<(LayerId, [i64; 2])>, String> {
    let moves = plan(d, how, to)?;
    let doc = d.doc();
    let locked = moves
        .iter()
        .filter(|(_, m)| *m != [0, 0])
        .find_map(|(id, _)| crate::commands::locked_for(doc, doc.layer(*id)?));
    match locked {
        Some(l) => Err(format!("\"{}\" is locked, so it cannot be moved. Unlock it first.", l.name)),
        None => Ok(moves),
    }
}

/// Why `how` cannot act on the active image to `to` now, if it cannot: none open, an edit
/// under way, no layer selected, one to move locked, too few that show something, or nothing
/// selected to align to; with the transform box open, Distribute (Align moves the box). (What
/// it would do to the selection's box is left for when it runs: the box round a selection
/// costs a pass over it, and this is asked every frame.)
pub fn refused(st: &AppState, how: Arrange, to: To) -> Result<(), String> {
    let d = st.active().ok_or("Open or create an image first.")?;
    unavailable(d, how, to)?;
    if d.transform.is_some() || to == To::Selection {
        return Ok(());
    }
    checked(d, how, to).map(|_| ())
}

/// What the status bar says when nothing would move.
const ALREADY: &str = "Nothing moved: they are lined up so already.";

impl AppState {
    /// Aligns or distributes, as `how` says, the selected layers of the active image to `to`,
    /// as one history state. With the transform box open, aligns the box instead, along the
    /// one axis, as its own Align grid does (`box_fields::aligning`: by the bounds round it,
    /// on whole pixels where they are whole), with what its own Align to says, or the canvas
    /// or the selection if `to` names one (as a script's call may). Refused as [`refused`]
    /// says. When nothing would move, the status bar says so.
    pub(crate) fn arrange(&mut self, how: Arrange, to: To) -> Result<(), String> {
        use crate::box_fields::Base;
        let d = self.active_mut().ok_or("Open or create an image first.")?;
        unavailable(d, how, to)?;
        if let (Some(s), Arrange::Align(edge)) = (&d.transform, how) {
            // Positions and bounds as the box's fields have them: the image before it opened.
            let before = d.history.doc();
            let chosen = match to {
                To::Canvas => Base::Canvas,
                To::Selection => Base::Selection,
                To::Own | To::Layers | To::Key => d.align_to,
            };
            let onto = crate::box_fields::aligned_with(chosen, before, !s.moves_the_selection());
            if to == To::Selection && onto != Base::Selection {
                return Err(NOTHING_SELECTED.to_owned());
            }
            let rect = onto.rect(before).expect("aligned_with gives one there");
            // Its point of the Align grid: the left side's middle, say, for the left edges.
            let i = match edge {
                Edge::Left => 3,
                Edge::HorizontalCenter | Edge::VerticalCenter => 4,
                Edge::Right => 5,
                Edge::Top => 1,
                Edge::Bottom => 7,
            };
            let [dx, dy] = crate::box_fields::aligning(&s.corners(), i, &rect);
            let horizontal = how.horizontal();
            let m = if horizontal { dx } else { dy };
            if m.abs() < 1e-9 {
                self.notify(ALREADY);
            } else {
                let by = if horizontal { Affine::translate(m, 0.0) } else { Affine::translate(0.0, m) };
                let moved = s.current.then(by);
                d.set_box(moved, None);
            }
            return Ok(());
        }
        let moves = checked(d, how, to)?;
        if moves.iter().all(|(_, m)| *m == [0, 0]) {
            self.notify(ALREADY);
            return Ok(());
        }
        let _ = d.apply(how.label(), |doc, _| {
            for &(id, m) in &moves {
                if m != [0, 0]
                    && let Some(l) = doc.layer_mut(id)
                {
                    crate::move_tool::shift(l, m);
                }
            }
            Ok::<(), ()>(())
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_line_up_by_an_edge_or_center_in_whole_pixels() {
        let spans = [(10.0, 30.0), (50.0, 60.0), (5.0, 105.0)];
        assert_eq!(aligned(&spans, 0.0, (0.0, 200.0)), vec![-10, -50, -5]);
        assert_eq!(aligned(&spans, 1.0, (0.0, 200.0)), vec![170, 140, 95]);
        // Centers: half a pixel rounds away from nothing.
        assert_eq!(aligned(&spans, 0.5, (0.0, 101.0)), vec![31, -5, -5]);
    }

    #[test]
    fn spans_spread_evenly_among_themselves_or_across_a_span() {
        // Centers at 10, 30 and 100 (in another order): the outer two stay, the middle one to 55.
        let spans = [(90.0, 110.0), (0.0, 20.0), (25.0, 35.0)];
        assert_eq!(distributed(&spans, false, None), vec![0, 0, 25]);
        // Gaps: 0..20, 25..35 and 90..110 leave 60 between them, 30 each: the middle one at 50..60.
        assert_eq!(distributed(&spans, true, None), vec![0, 0, 25]);
        // Across 0..200: the first's left side at 0, the last's right one at 200, the gaps even
        // ((200 - 50) / 2 = 75): 0..20, 95..105, 180..200.
        assert_eq!(distributed(&spans, true, Some((0.0, 200.0))), vec![90, 0, 70]);
        // Centers across it: from 10 (half the first's width in) to 190, the middle at 100.
        assert_eq!(distributed(&spans, false, Some((0.0, 200.0))), vec![90, 0, 70]);
        // Two across: one at each end.
        assert_eq!(distributed(&[(40.0, 50.0), (60.0, 80.0)], true, Some((0.0, 100.0))), vec![-40, 20]);
    }

    use crate::state::{Background, NewImage};
    use opal_core::document::{Document, IdGen, Layer, Position};
    use opal_core::geom::IRect;
    use opal_core::raster::RasterImage;

    /// An image 400 × 300 with a layer filled over each of `rects`, all selected, the first
    /// active; and their ids.
    fn image_with(rects: &[IRect]) -> (AppState, Vec<LayerId>) {
        let mut st = AppState::new();
        st.create_image(&NewImage { width: 400, height: 300, background: Background::Transparent, resolution: 72.0 });
        let red = opal_core::tile::pixel_from_f32([1.0, 0.0, 0.0, 1.0]);
        let mut ids = Vec::new();
        let d = st.active_mut().unwrap();
        d.apply("Layers", |doc: &mut Document, made: &mut IdGen| {
            for (i, r) in rects.iter().enumerate() {
                let id = made.layer();
                let layer = Layer::new_raster(id, made.object(), format!("L{i}"), RasterImage::filled(r, red));
                doc.insert(Position { parent: None, index: doc.layers.len() }, layer)?;
                ids.push(id);
            }
            Ok::<(), opal_core::document::TreeError>(())
        })
        .unwrap();
        d.select_only(ids[0]);
        for &id in &ids[1..] {
            d.toggle_selected(id);
        }
        d.make_active(ids[0]);
        (st, ids)
    }

    /// Where layer `id` of the active image shows: its bounds' left and top sides.
    fn at(st: &AppState, id: LayerId) -> [f64; 2] {
        let b = st.active().unwrap().doc().layer(id).unwrap().bounds().unwrap();
        [b.x0, b.y0]
    }

    #[test]
    fn layers_line_up_with_each_other_the_canvas_the_selection_or_the_active_one() {
        let rects = [IRect::new(10, 10, 50, 30), IRect::new(100, 60, 120, 100), IRect::new(200, 20, 260, 40)];
        let left = Arrange::Align(Edge::Left);
        // With each other: on the leftmost's left edge, as one history state.
        let (mut st, ids) = image_with(&rects);
        st.arrange(left, To::Layers).unwrap();
        assert_eq!(ids.iter().map(|&l| at(&st, l)[0]).collect::<Vec<_>>(), vec![10.0, 10.0, 10.0]);
        assert_eq!(st.active().unwrap().history.undo_label(), Some("Align left edges"));
        // Again: nothing moves, and the status bar says so.
        st.notice = None;
        st.arrange(left, To::Layers).unwrap();
        assert_eq!(st.notice.as_ref().map(|n| n.0.as_str()), Some(ALREADY));
        // Their bottoms on the canvas's; their vertical centers on the selection's.
        let (mut st, ids) = image_with(&rects);
        st.arrange(Arrange::Align(Edge::Bottom), To::Canvas).unwrap();
        assert!(ids.iter().all(|&l| st.active().unwrap().doc().layer(l).unwrap().bounds().unwrap().y1 == 300.0));
        let d = st.active_mut().unwrap();
        let shape = opal_core::mask::Shape::rectangle(&IRect::new(0, 100, 400, 200).to_f(), false);
        let step = opal_core::selection::Step::Shape { shape, combine: opal_core::mask::Combine::Replace };
        d.set_pixel_selection(Some(opal_core::selection::Selection::new(step)), "Select");
        st.arrange(Arrange::Align(Edge::VerticalCenter), To::Selection).unwrap();
        let centers: Vec<f64> = ids
            .iter()
            .map(|&l| {
                let b = st.active().unwrap().doc().layer(l).unwrap().bounds().unwrap();
                (b.y0 + b.y1) / 2.0
            })
            .collect();
        assert_eq!(centers, vec![150.0, 150.0, 150.0]);
        // To the active one (the middle), which stays: the others' right edges on its.
        let (mut st, ids) = image_with(&rects);
        st.active_mut().unwrap().make_active(ids[1]);
        st.arrange(Arrange::Align(Edge::Right), To::Key).unwrap();
        let rights: Vec<f64> =
            ids.iter().map(|&l| st.active().unwrap().doc().layer(l).unwrap().bounds().unwrap().x1).collect();
        assert_eq!(rights, vec![120.0, 120.0, 120.0]);
        assert_eq!(at(&st, ids[1]), [100.0, 60.0], "the active layer moved");
        // One layer alone: to the active one, nothing; to the canvas, else.
        let (mut st, ids) = image_with(&rects[1..2]);
        let why = refused(&st, Arrange::Align(Edge::Left), To::Key).unwrap_err();
        assert!(why.contains("besides the active one"), "{why}");
        st.arrange(Arrange::Align(Edge::HorizontalCenter), To::Layers).unwrap();
        assert_eq!(at(&st, ids[0])[0], 190.0);
    }

    #[test]
    fn layers_spread_among_themselves_or_across_the_canvas_and_say_why_not() {
        let rects = [IRect::new(0, 0, 20, 10), IRect::new(25, 0, 35, 10), IRect::new(90, 0, 110, 10)];
        let (mut st, ids) = image_with(&rects);
        st.arrange(Arrange::Distribute(Spread::HorizontalGaps), To::Layers).unwrap();
        assert_eq!(ids.iter().map(|&l| at(&st, l)[0]).collect::<Vec<_>>(), vec![0.0, 50.0, 90.0]);
        let (mut st, ids) = image_with(&rects);
        st.arrange(Arrange::Distribute(Spread::HorizontalCenters), To::Canvas).unwrap();
        // Centers from 10 to 390, the middle at 200.
        assert_eq!(ids.iter().map(|&l| at(&st, l)[0]).collect::<Vec<_>>(), vec![0.0, 195.0, 380.0]);
        // Two among themselves: too few; across the canvas, enough.
        let (st, _) = image_with(&rects[..2]);
        let spread = Arrange::Distribute(Spread::VerticalCenters);
        assert!(refused(&st, spread, To::Layers).unwrap_err().contains("three layers or more"));
        assert_eq!(refused(&st, spread, To::Canvas), Ok(()));
        // Nothing selected to align to; a layer locked; the box open, for Distribute.
        assert!(refused(&st, spread, To::Selection).unwrap_err().contains("Nothing is selected"));
        let (mut st, ids) = image_with(&rects);
        st.active_mut()
            .unwrap()
            .apply("Lock", |doc, _| {
                doc.layer_mut(ids[2]).unwrap().locked = true;
                Ok::<(), ()>(())
            })
            .unwrap();
        assert!(refused(&st, spread, To::Canvas).unwrap_err().contains("\"L2\" is locked"));
    }

    #[test]
    fn with_the_box_open_align_moves_the_box() {
        let (mut st, _) = image_with(&[IRect::new(10, 10, 50, 30)]);
        let d = st.active_mut().unwrap();
        assert!(d.begin_transform(opal_core::resample::Sampling::default()));
        // Put between pixels (as a scaled paste may be), then aligned: on the edge exactly.
        let s = d.transform.as_ref().unwrap();
        let m = s.current.then(Affine::translate(0.4, 0.0));
        d.set_box(m, None);
        st.arrange(Arrange::Align(Edge::Left), To::Layers).unwrap();
        let sides = |st: &AppState| {
            let s = st.active().unwrap().transform.as_ref().unwrap();
            let xs = s.frame.corners().map(|p| s.current.apply(p)[0]);
            (xs.iter().copied().fold(f64::MAX, f64::min), xs.iter().copied().fold(f64::MIN, f64::max))
        };
        assert_eq!(sides(&st).0, 0.0);
        st.arrange(Arrange::Align(Edge::Right), To::Layers).unwrap();
        assert_eq!(sides(&st).1, 400.0);
        assert!(refused(&st, Arrange::Distribute(Spread::HorizontalGaps), To::Canvas).unwrap_err().contains("box"));
    }

    /// With the box open, Align's commands go by the box's own Align to (what the user chose
    /// goes to it), as its Align grid does: on whole pixels, a box of odd size centered.
    #[test]
    fn with_the_box_open_align_goes_by_the_box_s_own_align_to_on_whole_pixels() {
        use crate::box_fields::Base;
        // 41 × 21 at (10, 10), transformed; another layer, (150, 120)-(260, 260), not.
        let (mut st, ids) = image_with(&[IRect::new(10, 10, 51, 31), IRect::new(150, 120, 260, 260)]);
        let d = st.active_mut().unwrap();
        d.select_only(ids[0]);
        assert!(d.begin_transform(opal_core::resample::Sampling::default()));
        assert_eq!(To::chosen(&st), To::Own, "the Move tool's Align to chosen with the box open");
        let bounds = |st: &AppState| {
            let s = st.active().unwrap().transform.as_ref().unwrap();
            let c = s.corners();
            let lo = [0, 1].map(|k| c.iter().map(|p| p[k]).fold(f64::MAX, f64::min));
            let hi = [0, 1].map(|k| c.iter().map(|p| p[k]).fold(f64::MIN, f64::max));
            [lo[0], lo[1], hi[0], hi[1]]
        };
        // Centered across the canvas: 179.5 rounded toward the left.
        st.arrange(Arrange::Align(Edge::HorizontalCenter), To::Own).unwrap();
        assert_eq!(bounds(&st)[0], 179.0, "not on whole pixels");
        // Its own Align to the other layer: its top edge on that layer's.
        st.active_mut().unwrap().align_to = Base::Layer(ids[1]);
        st.arrange(Arrange::Align(Edge::Top), To::Own).unwrap();
        assert_eq!(bounds(&st)[1], 120.0, "not by the box's own Align to");
        // Named by a script, the canvas all the same.
        st.arrange(Arrange::Align(Edge::Bottom), To::Canvas).unwrap();
        assert_eq!(bounds(&st)[3], 300.0, "not to the canvas a script named");
    }

    #[test]
    fn a_locked_layer_left_where_it_is_is_no_bar_and_bounds_are_what_shows() {
        let rects = [IRect::new(10, 10, 50, 30), IRect::new(100, 60, 120, 100), IRect::new(200, 20, 260, 40)];
        let (mut st, ids) = image_with(&rects);
        let lock = |st: &mut AppState, id: LayerId| {
            st.active_mut()
                .unwrap()
                .apply("Lock", |doc, _| {
                    doc.layer_mut(id).unwrap().locked = true;
                    Ok::<(), ()>(())
                })
                .unwrap();
        };
        // The active layer aligned to, locked: it does not move, so the others do.
        lock(&mut st, ids[0]);
        assert_eq!(refused(&st, Arrange::Align(Edge::Top), To::Key), Ok(()));
        st.arrange(Arrange::Align(Edge::Top), To::Key).unwrap();
        assert_eq!((at(&st, ids[1])[1], at(&st, ids[2])[1]), (10.0, 10.0));
        // Aligned to the canvas instead, it would move: refused.
        let why = refused(&st, Arrange::Align(Edge::Bottom), To::Canvas).unwrap_err();
        assert!(why.contains("\"L0\" is locked"), "{why}");
        // A layer beside an empty one: the box round them is its own, so nothing moves.
        let (mut st, ids) = image_with(&rects[..1]);
        let empty = {
            let d = st.active_mut().unwrap();
            let mut made = None;
            d.apply("Empty", |doc: &mut Document, ids: &mut IdGen| {
                let id = ids.layer();
                made = Some(id);
                doc.insert(Position { parent: None, index: doc.layers.len() }, Layer::new_empty(id, "E"))
            })
            .unwrap();
            made.unwrap()
        };
        let d = st.active_mut().unwrap();
        d.select_only(ids[0]);
        d.toggle_selected(empty);
        st.notice = None;
        st.arrange(Arrange::Align(Edge::Left), To::Layers).unwrap();
        assert_eq!((at(&st, ids[0])[0], st.notice.as_ref().map(|n| n.0.as_str())), (10.0, Some(ALREADY)));
        // A group goes by what it shows: a hidden layer in it, however large, counts for nothing.
        let (mut st, ids) = image_with(&rects[..2]);
        let red = opal_core::tile::pixel_from_f32([1.0, 0.0, 0.0, 1.0]);
        let group = {
            let d = st.active_mut().unwrap();
            let mut made = None;
            d.apply("Group", |doc: &mut Document, made_ids: &mut IdGen| {
                let g = made_ids.layer();
                doc.insert(Position { parent: None, index: doc.layers.len() }, Layer::new_group(g, "G"))?;
                let mut hidden = Layer::new_raster(
                    made_ids.layer(),
                    made_ids.object(),
                    "H",
                    RasterImage::filled(&IRect::new(0, 0, 400, 300), red),
                );
                hidden.visible = false;
                doc.insert(Position { parent: Some(g), index: 0 }, hidden)?;
                let shown = Layer::new_raster(
                    made_ids.layer(),
                    made_ids.object(),
                    "S",
                    RasterImage::filled(&IRect::new(300, 200, 320, 210), red),
                );
                doc.insert(Position { parent: Some(g), index: 1 }, shown)?;
                made = Some(g);
                Ok::<(), opal_core::document::TreeError>(())
            })
            .unwrap();
            made.unwrap()
        };
        let d = st.active_mut().unwrap();
        d.select_only(ids[0]);
        d.toggle_selected(group);
        st.arrange(Arrange::Align(Edge::Left), To::Layers).unwrap();
        // Lined up on L0's left edge (10), the group by its shown layer's (300): moved by -290.
        let shown_left = st.active().unwrap().doc().layer(group).unwrap().children().unwrap()[1].bounds().unwrap().x0;
        assert_eq!((at(&st, ids[0])[0], shown_left), (10.0, 10.0));
    }

    #[test]
    fn the_align_commands_are_those_of_the_align_group_and_its_setting_names_them_all() {
        let align =
            crate::commands::RIBBON.iter().flat_map(|t| t.groups).find(|g| g.name == "Align").expect("an Align group");
        for cmd in Cmd::ALL {
            assert_eq!(Arrange::of(cmd).is_some(), align.cmds.contains(&cmd), "{cmd:?}");
        }
        let def = crate::tools::MOVE_SETTINGS.iter().find(|d| d.key == "move.align_to").expect("the setting");
        let crate::settings::Kind::Choice(options) = def.kind else { panic!("a choice") };
        assert!(options.iter().all(|(key, _)| To::named(key).is_some()));
        assert_eq!(options.len(), To::NAMES.len());
    }

    #[test]
    fn names_of_what_they_align_to_go_both_ways() {
        for name in To::NAMES {
            assert_eq!(To::NAMES[To::named(name).map(|t| t as usize).unwrap()], name);
        }
        assert_eq!(To::named("nothing"), None);
    }
}
