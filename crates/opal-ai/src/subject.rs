//! Select Subject: a BiRefNet model run on a picture, which says how likely each of its
//! pixels is to be the subject's.

use crate::runtime::RunError;
use ort::session::Session;
use ort::value::Tensor;

/// The side of the square BiRefNet looks at: a picture is scaled to it, and what it finds is
/// at that size.
pub const SIDE: u32 = 1024;

/// ImageNet's channel means and deviations, which BiRefNet's input is normalized by.
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STD: [f32; 3] = [0.229, 0.224, 0.225];

/// What BiRefNet found in a picture: how likely each pixel of a [`SIDE`] × [`SIDE`] square,
/// the picture stretched to it, is to be the subject's, from 0 to 1, row after row.
#[derive(Clone, Debug)]
pub struct Found {
    pub likely: Vec<f32>,
}

impl Found {
    /// How likely the point `(u, v)` of the picture is to be the subject's: `u` across it, `v`
    /// down, each from 0 at one edge to 1 at the other; read between the square's pixels.
    pub fn at(&self, u: f64, v: f64) -> f32 {
        let side = f64::from(SIDE);
        let read = |w: f64| {
            let p = (w * side - 0.5).clamp(0.0, side - 1.0);
            let i = (p.floor() as usize).min(SIDE as usize - 2);
            (i, (p - i as f64) as f32)
        };
        let ((x, fx), (y, fy)) = (read(u), read(v));
        let s = SIDE as usize;
        let l = |x: usize, y: usize| self.likely[y * s + x];
        let top = l(x, y) + (l(x + 1, y) - l(x, y)) * fx;
        let bottom = l(x, y + 1) + (l(x + 1, y + 1) - l(x, y + 1)) * fx;
        top + (bottom - top) * fy
    }
}

/// Runs BiRefNet (loaded as `session`) on `picture`, in sRGB, of any size: what it found.
/// `stop` is looked at as it runs (see [`runtime::stoppable`](crate::runtime::stoppable)).
pub fn find(
    session: &mut Session,
    picture: &image::RgbImage,
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<Found, RunError> {
    if picture.width() == 0 || picture.height() == 0 {
        return Err(RunError::Failed("there is no picture to look at".into()));
    }
    let square = image::imageops::resize(picture, SIDE, SIDE, image::imageops::FilterType::Triangle);
    let n = (SIDE * SIDE) as usize;
    let mut planes = vec![0f32; 3 * n];
    for (i, p) in square.pixels().enumerate() {
        for c in 0..3 {
            planes[c * n + i] = (f32::from(p[c]) / 255.0 - MEAN[c]) / STD[c];
        }
    }
    let shape = [1usize, 3, SIDE as usize, SIDE as usize];
    let input = Tensor::from_array((shape, planes))?;
    let likely = crate::runtime::stoppable(stop, |options| {
        let outputs = session.run_with_options(ort::inputs![input], options)?;
        // (BiRefNet's exports give one output: the finest of its maps.)
        let (_, logits) = outputs[outputs.len() - 1].try_extract_tensor::<f32>()?;
        Ok(logits.iter().map(|&v| 1.0 / (1.0 + (-v).exp())).collect::<Vec<f32>>())
    })?;
    if likely.len() != n {
        return Err(RunError::Failed(format!(
            "the model gave {} values, not the {n} of a {SIDE} × {SIDE} square",
            likely.len()
        )));
    }
    Ok(Found { likely })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in for BiRefNet, with its input and output, which finds white (see
    /// `tests/fixtures/make_fixture.py`).
    fn fixture() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/subject-fixture.onnx")
    }

    #[test]
    fn the_subject_is_found_where_the_model_says_on_either_device() {
        // A white square on black, in a picture not square.
        let picture = image::RgbImage::from_fn(400, 300, |x, y| {
            let inside = (100..300).contains(&x) && (50..250).contains(&y);
            image::Rgb(if inside { [255, 255, 255] } else { [0, 0, 0] })
        });
        for gpu in [false, true] {
            let mut loaded = crate::runtime::load(&fixture(), gpu).expect("the fixture loads");
            if !gpu {
                assert_eq!(loaded.device, crate::runtime::Device::Cpu);
            }
            let found = find(&mut loaded.session, &picture, &|| false).expect("it runs");
            let at = |x: f64, y: f64| found.at(x / 400.0, y / 300.0);
            assert!(
                at(200.0, 150.0) > 0.99 && at(20.0, 20.0) < 0.01,
                "{:?} on {:?}",
                (at(200.0, 150.0), at(20.0, 20.0)),
                loaded.device
            );
            // Halfway across the square's left edge, read between the pixels.
            let edge = at(100.0, 150.0);
            assert!(edge > 0.2 && edge < 0.8, "{edge}");
        }
    }

    #[test]
    fn a_run_asked_to_stop_is_ended_by_onnx_runtime_and_the_session_kept() {
        let picture = image::RgbImage::new(40, 30);
        let mut loaded = crate::runtime::load(&fixture(), false).expect("the fixture loads");
        // (The run told to end before it begins: it gets no further.)
        let stopped = find(&mut loaded.session, &picture, &|| true);
        assert!(matches!(stopped, Err(RunError::Stopped)), "{:?}", stopped.map(|_| ()));
        assert!(find(&mut loaded.session, &picture, &|| false).is_ok(), "the session was spoilt");
    }

    #[test]
    fn a_run_that_panics_panics_rather_than_waiting_for_its_watch() {
        let run = std::thread::spawn(|| {
            crate::runtime::stoppable(&|| false, |_| -> ort::Result<()> { panic!("in the run") })
        });
        let start = std::time::Instant::now();
        while !run.is_finished() && start.elapsed() < std::time::Duration::from_secs(10) {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(run.is_finished(), "the panic waited for the watch");
        assert!(run.join().is_err(), "the panic was swallowed");
    }

    #[test]
    fn found_is_read_between_its_pixels_and_held_at_its_edges() {
        let s = SIDE as usize;
        let likely: Vec<f32> = (0..s * s).map(|i| (i % s) as f32 / (s - 1) as f32).collect();
        let found = Found { likely };
        // Across, a ramp: read as it lies; past the first and last pixels' middles, held.
        assert!((found.at(0.5, 0.3) - 0.5).abs() < 1e-3);
        assert_eq!(found.at(0.0, 0.0), 0.0);
        assert_eq!(found.at(1.0, 1.0), 1.0);
    }
}
