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

impl Embedding {
    /// The memory it holds, in bytes.
    pub fn bytes(&self) -> u64 {
        self.levels.iter().map(|(_, v)| std::mem::size_of_val(v.as_slice()) as u64).sum()
    }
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

    /// The mask as levels from 0 to 255, [`MASK_SIDE`] × [`MASK_SIDE`], row after row (each
    /// its point's coverage): for showing it.
    pub fn levels(&self) -> Vec<u8> {
        let d = 1.0 / MASK_SIDE as f64;
        (0..MASK_SIDE * MASK_SIDE)
            .map(|i| {
                let (x, y) = ((i % MASK_SIDE) as f64, (i / MASK_SIDE) as f64);
                (self.coverage((x + 0.5) * d, (y + 0.5) * d, d, d) * 255.0).round() as u8
            })
            .collect()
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
/// what `prompt` points at: the best of the masks it gives (by its own score).
pub fn decode(session: &mut Session, embedding: &Embedding, prompt: &Prompt) -> Result<Found, RunError> {
    if prompt.points.is_empty() && prompt.frame.is_none() {
        return Err(RunError::Failed("nothing is pointed at".into()));
    }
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
            assert_eq!(embedding.bytes(), 4 * (32 * 256 * 256 + 64 * 128 * 128 + 256 * 64 * 64));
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
        assert_eq!(found.levels()[MASK_SIDE / 2 * MASK_SIDE..][..2], [0, 0]);
    }
}
