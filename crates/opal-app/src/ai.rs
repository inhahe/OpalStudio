//! The models as the editor uses them (design.md, *Models*, *Select Subject*): which one a
//! task runs, the offer to download one the user has not, the download (a thread of its own,
//! shown in the status bar), a model kept loaded once run, and Select Subject.

use crate::doc::DocId;
use crate::state::{AppState, MessageKind};
use opal_ai::catalog::{self, Model, Task};
use opal_ai::fetch::FetchError;
use opal_ai::runtime::{Device, Loaded};
use opal_ai::store::Store;
use opal_ai::subject::FindError;
use opal_core::mask::{Combine, Mask};
use opal_core::selection::{MaskOf, Step};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};

/// The longest side of the picture of an image a model is given: twice the side BiRefNet
/// looks at, so that its own scaling has detail to work from, and no more.
const PICTURE_SIDE: u32 = 2 * opal_ai::subject::SIDE;

/// What is done once a model downloaded is in place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Then {
    Nothing,
    /// Select Subject on this image, as the command does then (within what is selected, if
    /// anything is: it may have changed meanwhile).
    SelectSubject(DocId),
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
    /// runs it, which holds it while it runs: the interface thread only ever tries for it.
    loaded: Arc<Mutex<Kept>>,
    pub offer: Option<Offer>,
    pub download: Option<Download>,
    /// A model downloaded and what it was downloaded for, done once the image is free for it
    /// (not busy with an edit, no dialog open), or dropped if it has been closed.
    pending: Option<(&'static Model, Then)>,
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
            pending: None,
            #[cfg(test)]
            source: None,
        }
    }

    /// Lets go of the model loaded, unless `keep` says to keep it (given which it is, and
    /// whether on the graphics card if it can), or a run is using it (then it is looked at
    /// again later).
    fn unload_unless(&self, keep: impl FnOnce(&'static str, bool) -> bool) {
        if let Some(mut kept) = try_holding(&self.loaded)
            && let Some((id, gpu, _)) = &*kept
            && !keep(id, *gpu)
        {
            *kept = None;
        }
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

/// The model loaded, held (as it was left, if a run that held it panicked: a model loaded
/// is whole or not there).
fn holding(loaded: &Mutex<Kept>) -> MutexGuard<'_, Kept> {
    loaded.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// [`holding`], unless a run holds it now.
fn try_holding(loaded: &Mutex<Kept>) -> Option<MutexGuard<'_, Kept>> {
    match loaded.try_lock() {
        Ok(kept) => Some(kept),
        Err(std::sync::TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

/// What a model found, where it ran, and why not on the graphics card if it was asked for.
type Ran = (opal_ai::subject::Found, Device, Option<String>);

/// Runs `model` (at `path`, on the graphics card if `gpu`) on `picture`, loading it into
/// `loaded` if another is there. A run on the graphics card that fails is tried again on the
/// processor (a card short of memory, or reset), which is said, and the model kept loaded
/// there; one that fails on the processor lets go of it, so that the next run loads it anew.
fn run_model(
    loaded: &Mutex<Kept>,
    model: &'static Model,
    path: &std::path::Path,
    gpu: bool,
    picture: &image::RgbImage,
    stop: &(dyn Fn() -> bool + Sync),
) -> Result<Ran, String> {
    let mut kept = holding(loaded);
    let load = |gpu: bool| {
        opal_ai::runtime::load(path, gpu).map_err(|why| format!("{} could not be loaded: {why}", model.name))
    };
    if !matches!(&*kept, Some((id, g, _)) if *id == model.id && *g == gpu) {
        *kept = None;
        *kept = Some((model.id, gpu, load(gpu)?));
    }
    let (_, _, l) = kept.as_mut().expect("just loaded");
    let failed = match opal_ai::subject::find(&mut l.session, picture, stop) {
        Ok(found) => return Ok((found, l.device, l.no_gpu.take())),
        Err(FindError::Stopped) => return Err(crate::edits::CANCELLED.to_owned()),
        Err(FindError::Failed(why)) => why,
    };
    let on_gpu = l.device == Device::Gpu;
    *kept = None;
    if !on_gpu {
        return Err(format!("{} failed: {failed}", model.name));
    }
    let mut l = load(false)?;
    match opal_ai::subject::find(&mut l.session, picture, stop) {
        Ok(found) => {
            *kept = Some((model.id, gpu, l));
            Ok((found, Device::Cpu, Some(failed)))
        }
        Err(FindError::Stopped) => Err(crate::edits::CANCELLED.to_owned()),
        Err(FindError::Failed(why)) => Err(format!("{} failed: {why}", model.name)),
    }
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
    /// the selection's bounds alone). Offers the model first if it has not been downloaded, or
    /// runs once it is if it is being.
    pub(crate) fn select_subject(&mut self, combine: Combine) {
        let Some(d) = self.active() else { return };
        let (doc, model) = (d.id, self.model_for(Task::Subject));
        if let Some(download) = self.ai.download.as_mut().filter(|d| std::ptr::eq(d.model, model)) {
            download.then = Then::SelectSubject(doc);
            return self
                .notify(format!("{} is being downloaded: Select Subject runs once it is in place.", model.name));
        }
        if !self.ai.store.has(model) {
            self.ai.offer = Some(Offer { model, then: Then::SelectSubject(doc) });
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
            let (found, device, no_gpu) = run_model(&loaded, model, &path, gpu, &over_white(&small), &stop)?;
            let (w, h) = (rect.width() as f64, rect.height() as f64);
            let level_at =
                |x: i64, y: i64| found.at(((x - rect.x0) as f64 + 0.5) / w, ((y - rect.y0) as f64 + 0.5) / h);
            let mask = crate::memory::Admission::within(measure.now(), &stop, |b| {
                Mask::of_levels_within(&rect, &level_at, b)
            })?;
            if mask.is_none() {
                return Err(format!("{} found no subject to select.", model.name));
            }
            let made = opal_core::selection::with_maker(
                doc.selection.as_deref(),
                Step::Mask { mask: Arc::new(mask), combine, of: MaskOf::Subject },
            );
            // What is selected stays, rather than taken away with no word.
            if made.is_empty() {
                return Err("Nothing would be left selected.".to_owned());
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

    /// Looks after the models, each frame: the download under way, once it has ended (said,
    /// but stopped, which the user asked for), and what it was for, once the image is free for
    /// it; and lets go of a model loaded that the preferences no longer choose (the processor
    /// chosen frees the graphics card).
    pub(crate) fn poll_download(&mut self) {
        let (chosen, gpu) = (self.model_for(Task::Subject).id, self.prefs.choice("ai.device") == "gpu");
        self.ai.unload_unless(|id, g| id == chosen && g == gpu);
        if let Some(d) = &self.ai.download {
            let ended = match d.ended.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                // Its thread gone, saying nothing (it panicked).
                Err(mpsc::TryRecvError::Disconnected) => {
                    Some(Err(FetchError::Network("the download stopped unexpectedly".into())))
                }
            };
            if let Some(result) = ended {
                let Download { model, then, .. } = self.ai.download.take().expect("looked at");
                match result {
                    Ok(()) if then == Then::Nothing => self.notify(format!("{} is downloaded.", model.name)),
                    Ok(()) => self.ai.pending = Some((model, then)),
                    Err(FetchError::Stopped) => {}
                    Err(why) => {
                        self.message(MessageKind::Error, format!("Downloading {}", model.name), why.to_string())
                    }
                }
            }
        }
        self.run_pending();
    }

    /// What a model downloaded was for, once the image it was asked for on is free for it: not
    /// busy with an edit, and no dialog open. Dropped if the image has been closed, or the model
    /// deleted meanwhile.
    fn run_pending(&mut self) {
        let Some((model, Then::SelectSubject(doc))) = self.ai.pending else { return };
        let Some(d) = self.doc(doc).filter(|_| self.ai.store.has(model)) else {
            self.ai.pending = None;
            return;
        };
        let (busy, selected) = (d.busy.is_some(), d.pixel_selection().is_some());
        if busy || self.dialog_open() {
            return;
        }
        self.ai.pending = None;
        // As the command does, with what is selected now.
        self.run_subject(doc, model, if selected { Combine::Intersect } else { Combine::Replace });
    }

    /// Deletes `model` from the models folder, and what a download of it left (and lets go of
    /// it, if it is the one loaded).
    pub(crate) fn delete_model(&mut self, model: &'static Model) {
        if self.ai.download.as_ref().is_some_and(|d| std::ptr::eq(d.model, model)) {
            return self.message(MessageKind::Info, "AI models", "It is being downloaded: stop that first.");
        }
        self.ai.unload_unless(|id, _| id != model.id);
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
        assert!(matches!(offer.then, Then::SelectSubject(_)));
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

    /// Has `st` download its models from a server of the fixture on a local port.
    fn serve(st: &mut AppState) {
        use std::io::{BufRead, Write};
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
    }

    /// Looks after `st`'s download, as each frame does, until it has ended.
    fn until_downloaded(st: &mut AppState) {
        for _ in 0..2000 {
            st.poll_download();
            if st.ai.download.is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the download never ended");
    }

    #[test]
    fn a_model_downloaded_is_kept_then_used_and_one_deleted_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        serve(&mut st);
        let (doc, model) = (st.active().unwrap().id, st.model_for(Task::Subject));
        st.download_model(model, Then::SelectSubject(doc));
        until_downloaded(&mut st);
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

    #[test]
    fn select_subject_asked_for_while_its_model_downloads_runs_once_the_image_is_free() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        serve(&mut st);
        let (doc, model) = (st.active().unwrap().id, st.model_for(Task::Subject));
        // Downloaded from the preferences, then asked for: not offered again.
        st.download_model(model, Then::Nothing);
        st.select_subject(Combine::Replace);
        assert!(st.ai.offer.is_none(), "offered while being downloaded");
        // Selected meanwhile: what is selected when it runs is what it keeps within.
        let left = opal_core::mask::Shape::rectangle(&IRect::new(0, 0, 200, 300).to_f(), false);
        let s = opal_core::selection::Selection::new(Step::Shape { shape: left, combine: Combine::Replace });
        st.active_mut().unwrap().set_pixel_selection(Some(s), "Select");
        // Downloaded while an edit of the image is under way: it waits for it.
        let (go, wait) = mpsc::channel::<()>();
        let work =
            move |_: &mut opal_core::document::Document, _: &mut opal_core::document::IdGen, _: &opal_io::Progress| {
                let _ = wait.recv();
                Ok(())
            };
        st.edit_wait = std::time::Duration::ZERO;
        st.edit_later(doc, "Wait", crate::memory::Allowance::now(), work, |_, _, ()| {});
        assert!(st.active().unwrap().busy.is_some(), "the edit was done at once");
        until_downloaded(&mut st);
        st.poll_download();
        assert_eq!(st.active().unwrap().history.undo_label(), Some("Select"), "it ran while the image was busy");
        go.send(()).unwrap();
        st.finish_edits();
        st.poll_download();
        st.finish_edits();
        assert_eq!(st.active().unwrap().history.undo_label(), Some("Select subject"));
        assert_eq!([level(&st, 150, 150), level(&st, 250, 150), level(&st, 20, 150)], [FULL, 0, 0]);
        st.poll_download();
        assert_eq!(st.active().unwrap().history.undo_label(), Some("Select subject"), "it ran twice");
    }

    #[test]
    fn select_subject_finding_nothing_or_leaving_nothing_says_so_and_keeps_the_selection() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), true);
        let corner = |x: i64, y: i64| Step::Shape {
            shape: opal_core::mask::Shape::rectangle(&IRect::new(x, y, x + 50, y + 50).to_f(), false),
            combine: Combine::Add,
        };
        let said = |st: &mut AppState, selection: opal_core::selection::Selection| {
            st.active_mut().unwrap().set_pixel_selection(Some(selection), "Select");
            st.select_subject(Combine::Intersect);
            st.finish_edits();
            assert_eq!(st.active().unwrap().history.undo_label(), Some("Select"), "the selection changed");
            st.messages.pop_front().expect("nothing said").body
        };
        // Within black alone: nothing found.
        let black = opal_core::selection::with_maker(None, corner(0, 0));
        let why = said(&mut st, black.clone());
        assert!(why.contains("found no subject"), "{why}");
        // Within two black corners, either side of the subject: found, and nothing in both.
        let corners = opal_core::selection::with_maker(Some(&black), corner(350, 250));
        let why = said(&mut st, corners);
        assert!(why.contains("Nothing would be left selected"), "{why}");
    }
}
