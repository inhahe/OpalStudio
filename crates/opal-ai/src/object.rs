//! Selecting an object pointed at (the AI Object tool): SAM 2.1, whose image encoder runs once
//! for a picture ([`encode`]) and whose prompt decoder then answers each set of points and box
//! at interactive speed ([`decode`]).

use crate::runtime::RunError;
use ort::session::Session;
use ort::value::{Tensor, TensorRef};

/// The side of the square SAM looks at: a picture is stretched to it.
pub const SIDE: u32 = 1024;

/// The side of the square of a mask the decoder gives, laid over the picture.
pub const MASK_SIDE: usize = 256;

/// The encoder's outputs, by name, which the decoder takes by the same names.
const LEVELS: [&str; 3] = ["image_embeddings.0", "image_embeddings.1", "image_embeddings.2"];

/// What the encoder made of a picture, for the decoder: its features at three scales (each
/// output's shape and values).
pub struct Embedding {
    levels: Vec<(Vec<usize>, Vec<f32>)>,
}

/// A point pointed at: where, in the picture (`u` across, `v` down, each from 0 at one edge
/// to 1 at the other), and whether it is in the object or not.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub at: [f32; 2],
    pub inside: bool,
}

/// What is pointed at: points, and a box round the object (its corners `[u0, v0, u1, v1]`, as
/// a point's), one of them at least.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prompt {
    pub points: Vec<Point>,
    pub frame: Option<[f32; 4]>,
}

/// What the decoder found: how sure it is that each point of the picture is in the object (a
/// logit: above 0, in), at [`MASK_SIDE`] × [`MASK_SIDE`] over it, row after row; and how good
/// it thinks the mask is.
#[derive(Clone, Debug)]
pub struct Found {
    logits: Vec<f32>,
    pub score: f32,
}

impl Found {
    /// Found from `logits` ([`MASK_SIDE`] × [`MASK_SIDE`], row after row).
    pub fn of(logits: Vec<f32>, score: f32) -> Found {
        assert_eq!(logits.len(), MASK_SIDE * MASK_SIDE, "not a mask's");
        Found { logits, score }
    }

    /// The logit at the point `(u, v)` of the picture, read between the mask's.
    pub fn at(&self, u: f64, v: f64) -> f32 {
        crate::picture::between(&self.logits, MASK_SIDE, u, v)
    }

    /// How much of a pixel of the picture, its middle at `(u, v)` and `du` × `dv` in size, is
    /// in the object: where the edge (the logit's 0) crosses it, from the logit there and how
    /// fast it changes across the pixel, so that the edge is smooth however far the mask is
    /// stretched.
    pub fn coverage(&self, u: f64, v: f64, du: f64, dv: f64) -> f32 {
        let l = self.at(u, v);
        let across = self.at(u + du / 2.0, v) - self.at(u - du / 2.0, v);
        let down = self.at(u, v + dv / 2.0) - self.at(u, v - dv / 2.0);
        let change = across.hypot(down);
        if change < 1e-6 {
            return if l > 0.0 { 1.0 } else { 0.0 };
        }
        // The edge is `l / change` pixels from the middle, the pixel taken as one wide across it.
        (0.5 + l / change).clamp(0.0, 1.0)
    }

    /// The box round what is in the object (the mask's cells whose logit is above 0), its
    /// corners `[u0, v0, u1, v1]` in the picture from 0 to 1, at the cells' outer edges; `None`
    /// if nothing is.
    pub fn bounds(&self) -> Option<[f64; 4]> {
        let (mut x0, mut y0, mut x1, mut y1) = (MASK_SIDE, MASK_SIDE, 0, 0);
        for (i, _) in self.logits.iter().enumerate().filter(|(_, l)| **l > 0.0) {
            let (x, y) = (i % MASK_SIDE, i / MASK_SIDE);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
        }
        let side = MASK_SIDE as f64;
        (x1 > x0).then(|| [x0 as f64 / side, y0 as f64 / side, x1 as f64 / side, y1 as f64 / side])
    }

    /// What was found with its specks and pinholes taken away: each part of it, and each hole
    /// in it, of fewer than `cells` of the mask's cells (joined by a side or a corner, as SAM
    /// 2's own predictor joins them: `max_sprinkle_area`, `fill_hole_area`) made the other side
    /// of its edge; but never what `pointed` points at, however small: a part under a point in
    /// it, a hole under a point out of it, and the parts reaching into its box while none that
    /// does is of `cells` or more (a small object boxed; a speck in the box beside the object is
    /// taken away). Where the model is unsure (a flat area with faint traces in it), its logits
    /// hover round 0 in a fine grid of its own, which the edge would otherwise follow speck by
    /// speck.
    pub fn cleaned(mut self, cells: usize, pointed: &Prompt) -> Found {
        if cells > 1 {
            let mut kept_in = vec![false; MASK_SIDE * MASK_SIDE];
            let mut kept_out = vec![false; MASK_SIDE * MASK_SIDE];
            for p in &pointed.points {
                let kept = if p.inside { &mut kept_in } else { &mut kept_out };
                kept[cell_at(p.at)] = true;
            }
            if let Some([u0, v0, u1, v1]) = pointed.frame {
                let (a, b) = (cell_at([u0.min(u1), v0.min(v1)]), cell_at([u0.max(u1), v0.max(v1)]));
                let mut boxed = vec![false; MASK_SIDE * MASK_SIDE];
                for y in a / MASK_SIDE..=b / MASK_SIDE {
                    for x in a % MASK_SIDE..=b % MASK_SIDE {
                        boxed[y * MASK_SIDE + x] = true;
                    }
                }
                let mut large = false;
                let logits = &self.logits;
                each_group(
                    |c| logits[c] > 0.0,
                    |group| {
                        large |= group.len() >= cells && group.iter().any(|&c| boxed[c]);
                    },
                );
                if !large {
                    kept_in.iter_mut().zip(&boxed).for_each(|(k, &b)| *k |= b);
                }
            }
            flip_small(&mut self.logits, cells, true, &kept_in);
            flip_small(&mut self.logits, cells, false, &kept_out);
        }
        self
    }

    /// What was found for a box and points (`pointed`), `self`, where it agrees with `boxed`,
    /// what was found for the box alone, and where a point made it differ: each part where the
    /// two differ (cells joined by a side or a corner) is `boxed`'s, unless a point `self`
    /// agrees with is in it (a part a point added, or took away). Seen close up, an area the
    /// model is unsure of (dark bushes between a figure's jeans) can come out speckled for the
    /// box and points together where the box alone leaves it clean; and the specks, joined to
    /// the object by their corners, are not cleaned away. A point beside such a part, not in
    /// it, does not keep it: a point on the object near its edge would keep the specks that
    /// edge touches. (A part a point changed that touches the point only through the object
    /// both have, such as a stick's end past the hand holding it, goes back to the box's: a
    /// point on it brings it back.)
    fn agreeing(mut self, boxed: &Found, pointed: &Prompt) -> Found {
        let n = MASK_SIDE * MASK_SIDE;
        let differs: Vec<bool> = (0..n).map(|c| (self.logits[c] > 0.0) != (boxed.logits[c] > 0.0)).collect();
        // Each cell's part (`usize::MAX`: none, the two agreeing there).
        let mut part = vec![usize::MAX; n];
        let mut parts = Vec::new();
        each_group(
            |c| differs[c],
            |group| {
                for &c in group {
                    part[c] = parts.len();
                }
                parts.push(group.to_vec());
            },
        );
        let mut kept = vec![false; parts.len()];
        for p in &pointed.points {
            let c = cell_at(p.at);
            if (self.logits[c] > 0.0) == p.inside
                && let Some(k) = kept.get_mut(part[c])
            {
                *k = true;
            }
        }
        for (cells, _) in parts.iter().zip(&kept).filter(|(_, kept)| !**kept) {
            for &c in cells {
                self.logits[c] = boxed.logits[c];
            }
        }
        self
    }
}

/// The mask's cell (its index, row after row) at `(u, v)` in the picture.
fn cell_at([u, v]: [f32; 2]) -> usize {
    let side = MASK_SIDE as f32;
    let at = |w: f32| ((w * side).floor().max(0.0) as usize).min(MASK_SIDE - 1);
    at(v) * MASK_SIDE + at(u)
}

/// Calls `f` with each group of a mask's cells ([`MASK_SIDE`] square, row after row) that are
/// `of` it, joined by a side or a corner.
fn each_group(of: impl Fn(usize) -> bool, mut f: impl FnMut(&[usize])) {
    let side = MASK_SIDE;
    let mut seen = vec![false; side * side];
    let mut group = Vec::new();
    for start in 0..side * side {
        if seen[start] || !of(start) {
            continue;
        }
        group.clear();
        group.push(start);
        seen[start] = true;
        let mut i = 0;
        while i < group.len() {
            let c = group[i];
            i += 1;
            let (x, y) = (c % side, c / side);
            for (dx, dy) in [(-1, -1), (0, -1), (1, -1), (-1, 0), (1, 0), (-1, 1), (0, 1), (1, 1)] {
                let (bx, by) = (x as isize + dx, y as isize + dy);
                if bx < 0 || by < 0 || bx >= side as isize || by >= side as isize {
                    continue;
                }
                let b = by as usize * side + bx as usize;
                if !seen[b] && of(b) {
                    seen[b] = true;
                    group.push(b);
                }
            }
        }
        f(&group);
    }
}

/// Makes each group of cells of `logits` (see [`each_group`]) that are in the object
/// (`inside`; else out of it), fewer than `cells` of them and none of them `kept`, the other
/// side of the edge, a logit's worth past it.
fn flip_small(logits: &mut [f32], cells: usize, inside: bool, kept: &[bool]) {
    let mut flipped = Vec::new();
    each_group(
        |c| (logits[c] > 0.0) == inside,
        |group| {
            if group.len() < cells && !group.iter().any(|&c| kept[c]) {
                flipped.extend_from_slice(group);
            }
        },
    );
    for c in flipped {
        let l = logits[c].abs().max(1.0);
        logits[c] = if inside { -l } else { l };
    }
}

/// Runs SAM's image encoder (loaded as `session`) on `picture`, in sRGB, of any size: what the
/// decoder is given for it. `stop` is looked at as it runs (see
/// [`runtime::stoppable`](crate::runtime::stoppable)).
pub fn encode(
    session: &mut Session,
    picture: &image::RgbImage,
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<Embedding, RunError> {
    if picture.width() == 0 || picture.height() == 0 {
        return Err(RunError::Failed("there is no picture to look at".into()));
    }
    let input = crate::picture::input(picture, SIDE)?;
    let levels = crate::runtime::stoppable(stop, |options| {
        let outputs = session.run_with_options(ort::inputs!["pixel_values" => input], options)?;
        LEVELS
            .iter()
            .map(|name| {
                let (shape, values) = outputs[*name].try_extract_tensor::<f32>()?;
                Ok((shape.iter().map(|&d| d as usize).collect(), values.to_vec()))
            })
            .collect::<ort::Result<Vec<_>>>()
    })?;
    Ok(Embedding { levels })
}

/// Runs SAM's prompt decoder (loaded as `session`) on what [`encode`] made of a picture, with
/// what `prompt` points at: the best of the masks it gives (by its own score). Given a box and
/// points, the box alone is decoded too, and the answer kept only where the two agree or a
/// point made them differ ([`Found::agreeing`]).
pub fn decode(session: &mut Session, embedding: &Embedding, prompt: &Prompt) -> Result<Found, RunError> {
    if prompt.points.is_empty() && prompt.frame.is_none() {
        return Err(RunError::Failed("nothing is pointed at".into()));
    }
    let found = decode_once(session, embedding, prompt)?;
    if prompt.frame.is_none() || prompt.points.is_empty() {
        return Ok(found);
    }
    let boxed = decode_once(session, embedding, &Prompt { points: Vec::new(), frame: prompt.frame })?;
    Ok(found.agreeing(&boxed, prompt))
}

/// The best of the masks the decoder gives for `prompt` (see [`decode`]).
fn decode_once(session: &mut Session, embedding: &Embedding, prompt: &Prompt) -> Result<Found, RunError> {
    // In the square's pixels, as the model takes them.
    let side = SIDE as f32;
    let n = prompt.points.len();
    let points: Vec<f32> = prompt.points.iter().flat_map(|p| [p.at[0] * side, p.at[1] * side]).collect();
    let labels: Vec<i64> = prompt.points.iter().map(|p| i64::from(p.inside)).collect();
    let frame: Vec<f32> = prompt.frame.map_or(Vec::new(), |f| f.iter().map(|c| c * side).collect());
    let boxes = frame.len() / 4;
    let mut inputs = ort::inputs![
        "input_points" => Tensor::from_array(([1usize, 1, n, 2], points))?,
        "input_labels" => Tensor::from_array(([1usize, 1, n], labels))?,
        "input_boxes" => Tensor::from_array(([1usize, boxes, 4], frame))?,
    ];
    for (name, (shape, values)) in LEVELS.iter().zip(&embedding.levels) {
        inputs.push(((*name).into(), TensorRef::from_array_view((shape.clone(), values.as_slice()))?.into()));
    }
    let outputs = session.run(inputs)?;
    let (_, scores) = outputs["iou_scores"].try_extract_tensor::<f32>()?;
    let (shape, masks) = outputs["pred_masks"].try_extract_tensor::<f32>()?;
    let each = MASK_SIDE * MASK_SIDE;
    if masks.len() != scores.len() * each || shape.iter().rev().take(2).any(|&d| d as usize != MASK_SIDE) {
        return Err(RunError::Failed(format!("the model gave masks of {shape:?}, not {MASK_SIDE} square")));
    }
    let best = (0..scores.len()).max_by(|&a, &b| scores[a].total_cmp(&scores[b])).expect("a mask at least");
    Ok(Found::of(masks[best * each..(best + 1) * each].to_vec(), scores[best]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stand-ins for SAM 2.1's encoder and decoder, with their inputs and outputs: the decoder
    /// finds what is brighter than mid grey, whatever is pointed at, the second of its three
    /// masks the best (see `tests/fixtures/make_object_fixture.py`).
    fn fixtures() -> (std::path::PathBuf, std::path::PathBuf) {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
        (dir.join("object-encoder.onnx"), dir.join("object-decoder.onnx"))
    }

    #[test]
    fn specks_and_pinholes_smaller_than_asked_are_taken_away() {
        let side = MASK_SIDE;
        // A square in (cells 50 to 150), a pinhole of 2 × 2 in it, a speck of 3 × 3 out of it,
        // another of 2 × 2 just beside it, and a hole of 20 × 20.
        let logits: Vec<f32> = (0..side * side)
            .map(|i| {
                let (x, y) = (i % side, i / side);
                let square = (50..150).contains(&x) && (50..150).contains(&y);
                let pinhole = (60..62).contains(&x) && (60..62).contains(&y);
                let hole = (100..120).contains(&x) && (100..120).contains(&y);
                let speck = (200..203).contains(&x) && (200..203).contains(&y);
                let beside = (152..154).contains(&x) && (152..154).contains(&y);
                if (square && !pinhole && !hole) || speck || beside { 3.0 } else { -0.2 }
            })
            .collect();
        let at = |f: &Found, x: usize, y: usize| f.logits[y * side + x];
        let nothing = Prompt::default();
        let found = Found::of(logits.clone(), 0.9).cleaned(64, &nothing);
        assert!(at(&found, 60, 60) > 0.0, "the pinhole left");
        assert!(at(&found, 201, 201) <= 0.0, "the speck left");
        assert!(at(&found, 110, 110) <= 0.0, "a hole larger than asked filled");
        assert!(at(&found, 70, 70) > 0.0 && at(&found, 10, 10) <= 0.0);
        // The box round it, the speck gone; round the speck too before.
        let s = side as f64;
        assert_eq!(found.bounds(), Some([50.0 / s, 50.0 / s, 150.0 / s, 150.0 / s]));
        assert_eq!(Found::of(logits.clone(), 0.9).bounds(), Some([50.0 / s, 50.0 / s, 203.0 / s, 203.0 / s]));
        assert_eq!(Found::of(vec![-1.0; side * side], 0.9).bounds(), None);
        // Nothing asked: as found.
        assert_eq!(Found::of(logits.clone(), 0.9).cleaned(0, &nothing).logits, logits);
        // A speck pointed at (a small object clicked), or in the box, is what is wanted: kept.
        let on = |x: usize, y: usize| [(x as f32 + 0.5) / side as f32, (y as f32 + 0.5) / side as f32];
        let clicked = Prompt { points: vec![Point { at: on(201, 201), inside: true }], frame: None };
        assert!(
            at(&Found::of(logits.clone(), 0.9).cleaned(64, &clicked), 201, 201) > 0.0,
            "the object clicked cleaned away"
        );
        let [u0, v0] = on(195, 195);
        let [u1, v1] = on(210, 210);
        let boxed = Prompt { points: Vec::new(), frame: Some([u0, v0, u1, v1]) };
        assert!(
            at(&Found::of(logits.clone(), 0.9).cleaned(64, &boxed), 201, 201) > 0.0,
            "the object boxed cleaned away"
        );
        // A box round the square: the speck beside it in the box is not what is pointed at.
        let [u0, v0] = on(45, 45);
        let [u1, v1] = on(158, 158);
        let round = Prompt { points: Vec::new(), frame: Some([u0, v0, u1, v1]) };
        let boxed = Found::of(logits.clone(), 0.9).cleaned(64, &round);
        assert!(at(&boxed, 152, 152) <= 0.0 && at(&boxed, 70, 70) > 0.0, "the speck beside the object boxed kept");
        // A pinhole pointed out of: kept.
        let out = Prompt { points: vec![Point { at: on(60, 60), inside: false }], frame: None };
        assert!(at(&Found::of(logits.clone(), 0.9).cleaned(64, &out), 60, 60) <= 0.0, "the hole pointed out of filled");
    }

    #[test]
    fn a_box_and_points_keep_what_the_box_alone_does_not_only_where_a_point_made_it() {
        let side = MASK_SIDE;
        let on = |x: usize, y: usize| [(x as f32 + 0.5) / side as f32, (y as f32 + 0.5) / side as f32];
        let mask = |inside: &dyn Fn(usize, usize) -> bool, level: f32| -> Vec<f32> {
            (0..side * side).map(|i| if inside(i % side, i / side) { level } else { -4.0 }).collect()
        };
        let square = |x: usize, y: usize| (50..150).contains(&x) && (50..150).contains(&y);
        // The box alone: a square, and a bump on its left a point in the object is on.
        let bump = |x: usize, y: usize| (40..50).contains(&x) && (100..110).contains(&y);
        let boxed = Found::of(mask(&|x, y| square(x, y) || bump(x, y), 4.0), 0.9);
        // The box and points: the square without the bump; specks below its corner, joined to
        // it and each other by corners alone (as an unsure area close up comes out); an arm a
        // point in the object added; and a notch a point out of it took away.
        let speck = |x: usize, y: usize| {
            (x, y) == (150, 150) || (x, y) == (151, 151) || (152..154).contains(&x) && (152..154).contains(&y)
        };
        let arm = |x: usize, y: usize| (150..170).contains(&x) && (90..96).contains(&y);
        // (And a speck of a cell beside the square's edge, a point in the square beside it.)
        let beside = |x: usize, y: usize| (x, y) == (150, 120);
        let notch = |x: usize, y: usize| (50..60).contains(&x) && (50..60).contains(&y);
        let found = |x, y| (square(x, y) && !notch(x, y)) || speck(x, y) || arm(x, y) || beside(x, y);
        let both = Found::of(mask(&found, 5.0), 0.95);
        let pointed = Prompt {
            points: vec![
                Point { at: on(100, 100), inside: true },
                Point { at: on(165, 93), inside: true },
                Point { at: on(52, 52), inside: false },
                Point { at: on(45, 105), inside: true },
                Point { at: on(149, 120), inside: true },
            ],
            frame: Some([0.1, 0.1, 0.7, 0.7]),
        };
        let at = |f: &Found, x: usize, y: usize| f.logits[y * side + x];
        // Cleaning keeps the specks: joined by corners, they are part of the object.
        assert!(at(&both.clone().cleaned(64, &pointed), 153, 153) > 0.0);
        let agreed = both.agreeing(&boxed, &pointed);
        assert!(at(&agreed, 150, 150) <= 0.0 && at(&agreed, 153, 153) <= 0.0, "the specks kept");
        assert!(at(&agreed, 160, 93) > 0.0, "what a point added taken away");
        assert!(at(&agreed, 150, 120) <= 0.0, "a speck kept by a point beside it");
        assert!(at(&agreed, 55, 55) <= 0.0, "what a point took away put back");
        // Where the point's answer disagrees with the point itself, the box's is taken.
        assert!(at(&agreed, 45, 105) > 0.0, "the box's answer under a point not kept");
        // Where the two agree, the answer is the box and points' own.
        assert_eq!((at(&agreed, 100, 100), at(&agreed, 10, 10), agreed.score), (5.0, -4.0, 0.95));
    }

    #[test]
    fn a_thin_part_joined_by_its_corners_is_part_of_the_object() {
        let side = MASK_SIDE;
        // A square, and a staircase off its corner, its steps touching only at their corners.
        let logits: Vec<f32> = (0..side * side)
            .map(|i| {
                let (x, y) = (i % side, i / side);
                let square = (50..100).contains(&x) && (50..100).contains(&y);
                let stair = (100..120).contains(&x) && y == x;
                if square || stair { 3.0 } else { -3.0 }
            })
            .collect();
        let found = Found::of(logits, 0.9).cleaned(64, &Prompt::default());
        assert!(found.logits[110 * side + 110] > 0.0, "the thin part taken for specks");
    }

    #[test]
    fn the_object_pointed_at_is_found_by_points_or_a_box_on_either_device() {
        // A white rectangle on black, in a picture not square.
        let picture = image::RgbImage::from_fn(400, 300, |x, y| {
            let inside = (100..300).contains(&x) && (50..250).contains(&y);
            image::Rgb(if inside { [255, 255, 255] } else { [0, 0, 0] })
        });
        let (encoder, decoder) = fixtures();
        for gpu in [false, true] {
            let mut encoder = crate::runtime::load(&encoder, gpu).expect("the encoder loads");
            let mut decoder = crate::runtime::load(&decoder, gpu).expect("the decoder loads, its weights beside it");
            // (Where one runs, the other does: the card, if it takes the one, takes the other.)
            assert_eq!(encoder.device, decoder.device, "{:?}", decoder.no_gpu);
            let embedding = encode(&mut encoder.session, &picture, &|| false).expect("it encodes");
            let sizes: Vec<usize> = embedding.levels.iter().map(|(_, v)| v.len()).collect();
            assert_eq!(sizes, [32 * 256 * 256, 64 * 128 * 128, 256 * 64 * 64]);
            let point = Point { at: [0.5, 0.5], inside: true };
            for prompt in [
                Prompt { points: vec![point], frame: None },
                Prompt { points: vec![point, Point { at: [0.1, 0.1], inside: false }], frame: None },
                Prompt { points: Vec::new(), frame: Some([0.2, 0.1, 0.8, 0.9]) },
                Prompt { points: vec![point], frame: Some([0.2, 0.1, 0.8, 0.9]) },
            ] {
                let found = decode(&mut decoder.session, &embedding, &prompt).expect("it decodes");
                assert_eq!(found.score, 0.9, "not the best mask, of {prompt:?}");
                let at = |x: f64, y: f64| found.at(x / 400.0, y / 300.0);
                assert!(at(200.0, 150.0) > 5.0 && at(20.0, 20.0) < -5.0, "{prompt:?} on {:?}", decoder.device);
            }
            assert!(decode(&mut decoder.session, &embedding, &Prompt::default()).is_err(), "nothing pointed at");
        }
    }

    #[test]
    fn a_pixel_is_covered_as_far_as_the_edge_crosses_it() {
        // A logit rising across the mask, its 0 half way: a vertical edge at u = 0.5.
        let logits = (0..MASK_SIDE * MASK_SIDE).map(|i| (i % MASK_SIDE) as f32 - 127.5).collect();
        let found = Found::of(logits, 1.0);
        // A pixel of a picture four times the mask's width, by where it is from the edge.
        let du = 1.0 / (4.0 * MASK_SIDE as f64);
        let cover = |pixels_right_of_edge: f64| found.coverage(0.5 + pixels_right_of_edge * du, 0.5, du, du);
        assert!((cover(0.0) - 0.5).abs() < 1e-3);
        assert!((cover(0.25) - 0.75).abs() < 1e-3);
        assert_eq!([cover(-1.0), cover(1.0)], [0.0, 1.0]);
        // Flat: all in, or all out.
        let flat = Found::of(vec![3.0; MASK_SIDE * MASK_SIDE], 1.0);
        assert_eq!(flat.coverage(0.3, 0.3, du, du), 1.0);
    }
}
