//! Select Subject: a BiRefNet model run on a picture, which says how likely each of its
//! pixels is to be the subject's.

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

/// Why a model found nothing.
#[derive(Debug)]
pub enum FindError {
    /// It was asked to stop.
    Stopped,
    /// It failed, as it says.
    Failed(String),
}

impl From<ort::Error> for FindError {
    fn from(e: ort::Error) -> FindError {
        FindError::Failed(e.to_string())
    }
}

/// Runs BiRefNet (loaded as `session`) on `picture`, in sRGB, of any size: what it found.
/// `stop` is looked at as it runs (ONNX Runtime told to end the run once it says so).
pub fn find(
    session: &mut Session,
    picture: &image::RgbImage,
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<Found, FindError> {
    if picture.width() == 0 || picture.height() == 0 {
        return Err(FindError::Failed("there is no picture to look at".into()));
    }
    if stop() {
        return Err(FindError::Stopped);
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
    let options = ort::session::RunOptions::new()?;
    let ran = std::sync::atomic::AtomicBool::new(false);
    // Asked to stop meanwhile, the run is told to end (a watch of its own, as `run` holds the
    // thread till it ends).
    let likely = std::thread::scope(|s| {
        s.spawn(|| {
            while !ran.load(std::sync::atomic::Ordering::Relaxed) {
                if stop() {
                    let _ = options.terminate();
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        });
        let found = (|| {
            let outputs = session.run_with_options(ort::inputs![input], &options)?;
            // (BiRefNet's exports give one output: the finest of its maps.)
            let (_, logits) = outputs[outputs.len() - 1].try_extract_tensor::<f32>()?;
            Ok::<_, ort::Error>(logits.iter().map(|&v| 1.0 / (1.0 + (-v).exp())).collect::<Vec<f32>>())
        })();
        ran.store(true, std::sync::atomic::Ordering::Relaxed);
        found
    });
    let likely = match likely {
        Err(_) if stop() => return Err(FindError::Stopped),
        other => other?,
    };
    if likely.len() != n {
        return Err(FindError::Failed(format!(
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
    fn a_run_asked_to_stop_stops() {
        let picture = image::RgbImage::new(40, 30);
        let mut loaded = crate::runtime::load(&fixture(), false).expect("the fixture loads");
        assert!(matches!(find(&mut loaded.session, &picture, &|| true), Err(FindError::Stopped)));
        assert!(find(&mut loaded.session, &picture, &|| false).is_ok(), "the session was spoilt");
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
