//! The models as the editor uses them (design.md, *Models*, *Select Subject*): which one a
//! task runs, the offer to download one the user has not, the download (a thread of its own,
//! shown in the status bar), a model kept loaded once run, and Select Subject.

use crate::doc::DocId;
use crate::state::{AppState, MessageKind};
use opal_ai::catalog::{self, Model, Task};
use opal_ai::fetch::FetchError;
use opal_ai::runtime::{Device, Loaded};
use opal_ai::store::Store;
use opal_core::mask::{Combine, Mask};
use opal_core::selection::{MaskOf, Step};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};

/// The longest side of the picture of an image a model is given: twice the side BiRefNet
/// looks at, so that its own scaling has detail to work from, and no more.
const PICTURE_SIDE: u32 = 2 * opal_ai::subject::SIDE;

/// What is done once a model downloaded is in place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Then {
    Nothing,
    /// Select Subject, on this image, combining as said.
    SelectSubject(DocId, Combine),
}

/// A model the user is asked to download (a dialog says what it is, how large, and what its
/// license allows), and what is done once it is in place.
#[derive(Clone, Copy, Debug)]
pub struct Offer {
    pub model: &'static Model,
    pub then: Then,
}

/// A download under way: of which model, how much has come, a way to stop it, and how it
/// ends.
pub struct Download {
    pub model: &'static Model,
    pub done: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    ended: mpsc::Receiver<Result<(), FetchError>>,
    then: Then,
}

/// A model loaded: which, whether on the graphics card if it can, and it.
type Kept = Option<(&'static str, bool, Loaded)>;

/// The models as the editor holds them.
pub struct Ai {
    pub store: Store,
    /// The model last run, kept loaded (loading one takes seconds), shared with the work that
    /// runs it.
    loaded: Arc<Mutex<Kept>>,
    pub offer: Option<Offer>,
    pub download: Option<Download>,
    /// Where a download comes from instead of the catalog's address, its size and its hash:
    /// for tests.
    #[cfg(test)]
    pub source: Option<(String, u64, String)>,
}

impl Ai {
    /// The models kept in `dir`.
    pub fn new(dir: std::path::PathBuf) -> Ai {
        Ai {
            store: Store::new(dir),
            loaded: Arc::default(),
            offer: None,
            download: None,
            #[cfg(test)]
            source: None,
        }
    }

    /// Lets go of a loaded model (one deleted, or another chosen).
    pub fn unload(&self) {
        *self.loaded.lock().expect("not poisoned") = None;
    }
}

/// The models folder: in the user's local application data, beside the editor's own, or
/// where `OPAL_STUDIO_MODELS` says.
pub fn models_dir() -> std::path::PathBuf {
    if let Some(dir) = std::env::var_os("OPAL_STUDIO_MODELS") {
        return dir.into();
    }
    directories::ProjectDirs::from("", "", "Opal Studio")
        .map(|d| d.data_local_dir().join("models"))
        .unwrap_or_else(|| std::env::temp_dir().join("Opal Studio models"))
}

/// `bytes` in megabytes, as the editor tells a model's size ("490 MB").
pub fn megabytes(bytes: u64) -> String {
    format!("{} MB", (bytes as f64 / 1e6).round())
}

impl AppState {
    /// The model `task` runs: the one chosen in the preferences, else its default.
    pub fn model_for(&self, task: Task) -> &'static Model {
        let key = match task {
            Task::Subject => "ai.subject_model",
        };
        catalog::model(&self.prefs.choice(key)).filter(|m| m.task == task).unwrap_or(catalog::default_for(task))
    }

    /// Select Subject on the active image: the subject its model finds selected, combined with
    /// what is selected as `combine` says (where it keeps only what is in both, found within
    /// the selection's bounds alone). Offers the model first if it has not been downloaded.
    pub(crate) fn select_subject(&mut self, combine: Combine) {
        let Some(d) = self.active() else { return };
        let (doc, model) = (d.id, self.model_for(Task::Subject));
        if !self.ai.store.has(model) {
            self.ai.offer = Some(Offer { model, then: Then::SelectSubject(doc, combine) });
            return;
        }
        self.run_subject(doc, model, combine);
    }

    /// Select Subject on image `doc` with `model`, which is downloaded (see
    /// [`select_subject`](Self::select_subject)).
    fn run_subject(&mut self, doc: DocId, model: &'static Model, combine: Combine) {
        let Some(d) = self.doc(doc) else { return };
        let canvas = d.doc().canvas.rect();
        // Where it looks: within what is selected, if only what is in both is kept.
        let rect = match (combine, d.pixel_selection().map(|s| s.mask().extent())) {
            (Combine::Intersect, Some(opal_core::mask::Extent::Within(r))) => r.intersect(&canvas),
            _ => canvas,
        };
        if rect.is_empty() {
            return self.message(MessageKind::Info, "Select Subject", "There is nothing of the canvas to look at.");
        }
        let (path, gpu, loaded) =
            (self.ai.store.path(model), self.prefs.choice("ai.device") == "gpu", self.ai.loaded.clone());
        let measure = crate::memory::Measure::here();
        let work = move |doc: &mut opal_core::document::Document,
                         _: &mut opal_core::document::IdGen,
                         progress: &opal_io::Progress| {
            let stop = || progress.is_cancelled();
            let small = opal_core::composite::downscaled(&doc.layers, &rect, PICTURE_SIDE, &stop)
                .ok_or_else(|| crate::edits::CANCELLED.to_owned())?;
            let picture = over_white(&small);
            let (found, device, no_gpu) = {
                let mut kept = loaded.lock().expect("not poisoned");
                if !matches!(&*kept, Some((id, g, _)) if *id == model.id && *g == gpu) {
                    *kept = None;
                    let l = opal_ai::runtime::load(&path, gpu)
                        .map_err(|why| format!("{} could not be loaded: {why}", model.name))?;
                    *kept = Some((model.id, gpu, l));
                }
                let (_, _, l) = kept.as_mut().expect("just loaded");
                let found = opal_ai::subject::find(&mut l.session, &picture)
                    .map_err(|why| format!("{} failed: {why}", model.name))?;
                (found, l.device, l.no_gpu.take())
            };
            if stop() {
                return Err(crate::edits::CANCELLED.to_owned());
            }
            let (w, h) = (rect.width() as f64, rect.height() as f64);
            let level_at =
                |x: i64, y: i64| found.at(((x - rect.x0) as f64 + 0.5) / w, ((y - rect.y0) as f64 + 0.5) / h);
            let mask = crate::memory::Admission::within(measure.now(), &stop, |b| {
                Mask::of_levels_within(&rect, &level_at, b)
            })?;
            let made = opal_core::selection::with_maker(
                doc.selection.as_deref(),
                Step::Mask { mask: Arc::new(mask), combine, of: MaskOf::Subject },
            );
            if made.is_empty() {
                return Err(format!("{} found no subject to select.", model.name));
            }
            doc.selection = Some(Arc::new(made));
            Ok((device, no_gpu))
        };
        let then = move |st: &mut AppState, _: DocId, (device, no_gpu): (Device, Option<String>)| {
            // The graphics card asked for and not used: said once, when it was found out.
            if let (Device::Cpu, Some(why)) = (device, no_gpu) {
                st.notify(format!("Select Subject ran on the processor: the graphics card could not run it ({why})."));
            }
        };
        self.edit_later(doc, "Select subject", crate::memory::Allowance::now(), work, then);
    }

    /// Downloads `model`, then does `then` with it. One download at a time: another under way,
    /// this one waits for the user to ask again.
    pub(crate) fn download_model(&mut self, model: &'static Model, then: Then) {
        if self.ai.download.is_some() {
            return self.message(
                MessageKind::Info,
                "Download",
                "Another model is being downloaded: wait for it, or stop it.",
            );
        }
        if let Err(why) = self.ai.store.make() {
            return self.message(
                MessageKind::Error,
                "Download",
                format!("The models folder could not be made: {why}."),
            );
        }
        #[cfg(test)]
        let (url, bytes, sha256) =
            self.ai.source.clone().unwrap_or((model.url.into(), model.bytes, model.sha256.into()));
        #[cfg(not(test))]
        let (url, bytes, sha256) = (model.url.to_owned(), model.bytes, model.sha256.to_owned());
        let (done, stop, (tell, ended)) =
            (Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)), mpsc::channel());
        let (to, came, stopping, repaint) =
            (self.ai.store.path(model), done.clone(), stop.clone(), self.repaint.clone());
        std::thread::Builder::new()
            .name("download".into())
            .spawn(move || {
                let mut told = std::time::Instant::now();
                let mut progress = |d: u64, _| {
                    came.store(d, Ordering::Relaxed);
                    // (The status bar shows it: ten times a second is enough.)
                    if told.elapsed() > std::time::Duration::from_millis(100) {
                        told = std::time::Instant::now();
                        repaint.request_repaint();
                    }
                };
                let result = opal_ai::fetch::fetch(&url, &to, bytes, &sha256, &mut progress, &stopping);
                let _ = tell.send(result);
                repaint.request_repaint();
            })
            .expect("starting a thread");
        self.ai.download = Some(Download { model, done, stop, ended, then });
    }

    /// Stops the download under way; what came is kept, for the next to go on from.
    pub(crate) fn stop_download(&mut self) {
        if let Some(d) = &self.ai.download {
            d.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Looks at the download under way: once it has ended, says how (but stopped, which the
    /// user asked for), and does what was to be done once the model is in place.
    pub(crate) fn poll_download(&mut self) {
        let Some(d) = &self.ai.download else { return };
        let Ok(result) = d.ended.try_recv() else { return };
        let Download { model, then, .. } = self.ai.download.take().expect("looked at");
        match result {
            Ok(()) => match then {
                Then::SelectSubject(doc, combine) if self.doc(doc).is_some() => self.run_subject(doc, model, combine),
                _ => self.notify(format!("{} is downloaded.", model.name)),
            },
            Err(FetchError::Stopped) => {}
            Err(why) => self.message(MessageKind::Error, format!("Downloading {}", model.name), why.to_string()),
        }
    }

    /// Deletes `model` from the models folder (and lets go of it, if it is the one loaded).
    pub(crate) fn delete_model(&mut self, model: &'static Model) {
        if self.ai.download.as_ref().is_some_and(|d| std::ptr::eq(d.model, model)) {
            return self.message(MessageKind::Info, "AI models", "It is being downloaded: stop that first.");
        }
        self.ai.unload();
        match self.ai.store.delete(model) {
            Ok(freed) => self.notify(format!("{} deleted: {} freed.", model.name, megabytes(freed))),
            Err(why) => {
                self.message(MessageKind::Error, "AI models", format!("{} could not be deleted: {why}.", model.name))
            }
        }
    }
}

/// `small` (premultiplied, linear) over white, in sRGB: the picture a model is given, as
/// what is transparent shows on a white page.
fn over_white(small: &opal_core::composite::Downscaled) -> image::RgbImage {
    let enc = |v: f32| (opal_color::srgb_encode(f64::from(v.clamp(0.0, 1.0))) * 255.0).round() as u8;
    image::RgbImage::from_fn(small.width, small.height, |x, y| {
        let p = small.pixels[(y * small.width + x) as usize];
        let white = 1.0 - p[3];
        image::Rgb([enc(p[0] + white), enc(p[1] + white), enc(p[2] + white)])
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{Background, NewImage};
    use opal_core::document::{Layer, Position};
    use opal_core::geom::IRect;
    use opal_core::mask::FULL;
    use opal_core::raster::RasterImage;
    use opal_core::tile::pixel_from_f32;

    /// A stand-in for BiRefNet, which finds white (opal-ai's test fixture).
    fn fixture() -> Vec<u8> {
        std::fs::read(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../opal-ai/tests/fixtures/subject-fixture.onnx"),
        )
        .expect("the fixture")
    }

    /// An editor whose models are kept in `dir` (Select Subject's, the fixture, if `kept`),
    /// with a 400 × 300 image open: black, a white rectangle from (100, 50) to (300, 250).
    fn editor(dir: &std::path::Path, kept: bool) -> AppState {
        let mut st = AppState::new();
        st.ai = Ai::new(dir.to_path_buf());
        if kept {
            st.ai.store.make().unwrap();
            std::fs::write(st.ai.store.path(st.model_for(Task::Subject)), fixture()).unwrap();
        }
        st.create_image(&NewImage { width: 400, height: 300, background: Background::White, resolution: 72.0 });
        let px: Vec<_> = (0..400 * 300)
            .map(|i| {
                let (x, y) = (i % 400, i / 400);
                let white = (100..300).contains(&x) && (50..250).contains(&y);
                pixel_from_f32(if white { [1.0; 4] } else { [0.0, 0.0, 0.0, 1.0] })
            })
            .collect();
        let d = st.active_mut().unwrap();
        let _ = d.apply("Add", |doc, made| {
            let layer =
                Layer::new_raster(made.layer(), made.object(), "Picture", RasterImage::from_pixels(400, 300, &px));
            doc.insert(Position { parent: None, index: 1 }, layer).map_err(|_| ())
        });
        st
    }

    fn level(st: &AppState, x: i64, y: i64) -> u16 {
        st.active().unwrap().pixel_selection().map_or(0, |s| s.mask().level_at(x, y))
    }

    #[test]
    fn select_subject_selects_what_the_model_finds_within_what_is_selected_if_asked() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), true);
        st.select_subject(Combine::Replace);
        st.finish_edits();
        let s = st.active().unwrap().pixel_selection().expect("selected");
        assert!(matches!(s.steps(), [Step::Mask { of: MaskOf::Subject, combine: Combine::Replace, .. }]));
        assert_eq!([level(&st, 200, 150), level(&st, 20, 20), level(&st, 380, 280)], [FULL, 0, 0]);
        assert_eq!(st.active().unwrap().history.undo_label(), Some("Select subject"));
        // Within a selection over the rectangle's left half and what is left of it: only what
        // is in both.
        let left = opal_core::mask::Shape::rectangle(&IRect::new(0, 0, 200, 300).to_f(), false);
        let s = opal_core::selection::Selection::new(Step::Shape { shape: left, combine: Combine::Replace });
        st.active_mut().unwrap().set_pixel_selection(Some(s), "Select");
        st.select_subject(Combine::Intersect);
        st.finish_edits();
        assert_eq!([level(&st, 150, 150), level(&st, 250, 150), level(&st, 20, 150)], [FULL, 0, 0]);
    }

    #[test]
    fn a_model_not_downloaded_is_offered_and_refused_to_a_script() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        st.select_subject(Combine::Replace);
        let offer = st.ai.offer.expect("offered");
        assert_eq!(offer.model.id, "birefnet-general");
        assert!(matches!(offer.then, Then::SelectSubject(_, Combine::Replace)));
        assert!(st.active().unwrap().pixel_selection().is_none(), "selected without the model");
        assert!(st.dialog_open(), "the offer is not a dialog");
        st.ai.offer = None;
        let args = serde_json::from_value(serde_json::json!({})).unwrap();
        let crate::api::Reply::Now(Err(why)) = st.call("select_subject", &args, &eframe::egui::Context::default())
        else {
            panic!("not refused at once")
        };
        assert!(why.contains("is not downloaded") && why.contains("490 MB"), "{why}");
        assert!(st.ai.offer.is_none() && st.ai.download.is_none(), "a call offered or downloaded it");
    }

    #[test]
    fn a_model_downloaded_is_kept_then_used_and_one_deleted_is_gone() {
        use std::io::{BufRead, Write};
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        // A server of the model on a local port.
        let body = fixture();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model.onnx", listener.local_addr().unwrap());
        let served = body.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = std::io::BufReader::new(&stream);
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 2 {
                    line.clear();
                }
                let mut out = &stream;
                let _ = write!(out, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", served.len());
                let _ = out.write_all(&served);
            }
        });
        let sha: String = {
            use sha2::Digest;
            sha2::Sha256::digest(&body).iter().map(|b| format!("{b:02x}")).collect()
        };
        st.ai.source = Some((url, body.len() as u64, sha));
        let (doc, model) = (st.active().unwrap().id, st.model_for(Task::Subject));
        st.download_model(model, Then::SelectSubject(doc, Combine::Replace));
        for _ in 0..2000 {
            st.poll_download();
            if st.ai.download.is_none() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(st.ai.download.is_none(), "the download never ended");
        assert!(st.ai.store.has(model));
        // Then what it was downloaded for.
        st.finish_edits();
        assert_eq!(level(&st, 200, 150), FULL);
        // Deleted: gone, and offered again.
        st.delete_model(model);
        assert!(!st.ai.store.has(model));
        st.select_subject(Combine::Replace);
        assert!(st.ai.offer.is_some());
    }
}
