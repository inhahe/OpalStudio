//! The models as the editor uses them (design.md, *Models*, *Select Subject*): which one a
//! task runs, the offer to download one the user has not, the download (a thread of its own,
//! shown in the status bar), a model kept loaded once run, and Select Subject.

use crate::doc::DocId;
use crate::state::{AppState, MessageKind, Target};
use opal_ai::catalog::{self, Hash, Model, Task};
use opal_ai::fetch::FetchError;
use opal_ai::runtime::{Device, Loaded, RunError};
use opal_ai::store::Store;
use opal_core::mask::{Combine, Mask};
use opal_core::selection::{MaskOf, Step};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};

/// The longest side of the picture of an image a model is given: twice the side BiRefNet
/// looks at, so that its own scaling has detail to work from, and no more.
pub(crate) const PICTURE_SIDE: u32 = 2 * opal_ai::subject::SIDE;

/// How near 0 or 1 the model must find a pixel's likelihood of being the subject's for it to
/// be taken as certain: nearer than an 8-bit picture shows, the model's uncertainty, not the
/// picture's. (Left as found, a background the model finds unlikely but not impossible would
/// be selected faintly everywhere: no tile of the mask empty, the selection's bounds the
/// whole rectangle looked at.)
const SURE: f32 = 1.0 / 256.0;

/// Likelihood `p` that a pixel is the subject's, taken as certain if it is nearer 0 or 1 than
/// [`SURE`].
fn sure(p: f32) -> f32 {
    if p < SURE {
        0.0
    } else if p > 1.0 - SURE {
        1.0
    } else {
        p
    }
}

/// What is done once a model downloaded is in place.
#[derive(Clone, Copy, Debug)]
pub enum Then {
    /// Select Subject on this image, as the command does then (within what is selected, if
    /// anything is: it may have changed meanwhile), once the image is free for it, as the user
    /// had it when it was asked for (see [`AppState::waits_for`]).
    SelectSubject(Target),
    /// Answers the API call this number answers: the model in place, or why it is not.
    Answer(u64),
}

/// A model the user is asked to download (a dialog says what it is, how large, and what its
/// license allows), and what is done once it is in place, if anything.
#[derive(Clone, Copy, Debug)]
pub struct Offer {
    pub model: &'static Model,
    pub then: Option<Then>,
}

/// A download under way: of which model, how much has come, a way to stop it, how it ends,
/// and what is done then.
pub struct Download {
    pub model: &'static Model,
    pub done: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
    ended: mpsc::Receiver<Result<(), FetchError>>,
    thens: Vec<Then>,
    /// Whether the user asked for it (rather than a script alone): then how it ends is told.
    users: bool,
    /// The token it was asked for with (a gated model's), to tell whether a token refused is
    /// the one kept still; wiped once it has ended.
    sent: Option<String>,
}

impl Download {
    /// How much of it has come (what downloads before left too), of how much, and that as a
    /// share from 0 to 1.
    pub fn progress(&self) -> (u64, u64, f32) {
        let (done, of) = (self.done.load(Ordering::Relaxed), self.model.bytes());
        (done, of, (done as f32 / of.max(1) as f32).clamp(0.0, 1.0))
    }

    /// Whether it has been asked to stop: it ends once the piece of the file it waits for
    /// comes, or the server is given up on (`fetch::STALL`).
    pub fn stopping(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// A download the user watches in a window of its own (begun from a model's offer): which
/// model's, when it began, and how much of it was there then (what a download before left,
/// which this one goes on from).
pub(crate) struct Watch {
    pub model: &'static Model,
    pub began: std::time::Instant,
    pub from: u64,
}

/// A model loaded: which, whether asked for on the graphics card, its sessions (its graphs,
/// in the order its task runs them), and when it last ran.
pub(crate) struct Kept {
    id: &'static str,
    gpu: bool,
    sessions: Vec<Loaded>,
    used: std::time::Instant,
}

impl Kept {
    /// Where it runs: on the card, if all of it does.
    fn device(&self) -> Device {
        if self.sessions.iter().all(|s| s.device == Device::Gpu) { Device::Gpu } else { Device::Cpu }
    }

    /// Why the card does not run it (or part of it), if it was asked to.
    fn no_gpu(&self) -> Option<String> {
        self.sessions.iter().find_map(|s| s.no_gpu.clone())
    }
}

/// What a run of a model gave, where it ran, and why not on the graphics card if it was asked.
pub(crate) type Ran<R> = (R, Device, Option<String>);

/// Runs `run` on `model`'s sessions in `kept`, loading them first (its graphs `graphs`, on the
/// graphics card if `gpu` and it takes them) unless they are there as asked, once the memory
/// free (as `measure` says) holds what the model takes there; `run` is told whether they were
/// just loaded (what it kept of runs before is then not of them). A run on the card that
/// fails is tried once more on the processor (a card short of memory, or reset; its memory
/// checked first), the model kept loaded there with the reason; one that fails on the
/// processor lets go of it, so that the next run loads it anew.
pub(crate) fn run_kept<R>(
    kept: &mut Option<Kept>,
    model: &'static Model,
    graphs: &[std::path::PathBuf],
    gpu: bool,
    measure: crate::memory::Measure,
    mut run: impl FnMut(&mut [Loaded], bool) -> Result<R, RunError>,
) -> Result<Ran<R>, String> {
    let load = |on_card: bool| {
        measure.check(if on_card { model.memory.card } else { model.memory.processor })?;
        let one = |g: &std::path::PathBuf| {
            opal_ai::runtime::load(g, on_card).map_err(|why| format!("{} could not be loaded: {why}", model.name))
        };
        let sessions = graphs.iter().map(one).collect::<Result<Vec<_>, _>>()?;
        let k = Kept { id: model.id, gpu, sessions, used: std::time::Instant::now() };
        // The card did not take it: the processor takes more than was checked.
        if on_card && k.device() == Device::Cpu {
            measure.check(model.memory.processor.saturating_sub(model.bytes()))?;
        }
        Ok::<_, String>(k)
    };
    let fresh = !kept.as_ref().is_some_and(|k| k.id == model.id && k.gpu == gpu);
    if fresh {
        *kept = None;
        *kept = Some(load(gpu)?);
    }
    let k = kept.as_mut().expect("loaded");
    k.used = std::time::Instant::now();
    let failed = match run(&mut k.sessions, fresh) {
        Ok(r) => return Ok((r, k.device(), k.no_gpu())),
        Err(RunError::Stopped) => return Err(crate::edits::CANCELLED.to_owned()),
        Err(RunError::Failed(why)) => why,
    };
    let on_card = k.sessions.iter().any(|s| s.device == Device::Gpu);
    *kept = None;
    if !on_card {
        return Err(format!("{} failed: {failed}", model.name));
    }
    let mut on_cpu = load(false)?;
    on_cpu.sessions[0].no_gpu = Some(failed);
    let k = kept.insert(on_cpu);
    match run(&mut k.sessions, true) {
        Ok(r) => Ok((r, Device::Cpu, k.no_gpu())),
        Err(RunError::Stopped) => Err(crate::edits::CANCELLED.to_owned()),
        Err(RunError::Failed(why)) => {
            *kept = None;
            Err(format!("{} failed: {why}", model.name))
        }
    }
}

/// How long whether a token is kept, once looked at, is taken as known (see [`Ai::token_kept`]).
const TOKEN_LOOKED: std::time::Duration = std::time::Duration::from_secs(2);

/// How long a model loaded is kept once it has run, unless it runs again: loading one takes
/// seconds, but it holds memory (on the graphics card, DirectML's buffers are charged to the
/// editor's memory too, 11 to 12 GB of it for BiRefNet).
pub(crate) const KEEP_LOADED: std::time::Duration = std::time::Duration::from_secs(180);

/// The models as the editor holds them.
pub struct Ai {
    pub store: Store,
    /// The model last run, kept loaded for a while (see [`KEEP_LOADED`]), shared with the work
    /// that runs it, which holds it while it runs: the interface thread only ever tries for it.
    loaded: Arc<Mutex<Option<Kept>>>,
    pub offer: Option<Offer>,
    pub download: Option<Download>,
    /// The download watched in a window of its own, if one is.
    pub(crate) watching: Option<Watch>,
    /// Select Subject asked for on images while its model downloaded, now in place: each run
    /// once its image is free for it, or dropped if the image has been closed or the model
    /// deleted meanwhile (see `run_pending`).
    pub(crate) pending: Vec<(&'static Model, Target)>,
    /// A model deleted while a run held it: let go of once no run does.
    dropped: Option<&'static str>,
    /// Why the graphics card could not run a model, once said.
    pub(crate) told_no_gpu: Option<String>,
    /// The AI Object tool's model, on a thread of its own, once it has been asked anything.
    pub(crate) finder: Option<crate::object_tool::Finder>,
    /// What it found that waits to be used (its image busy, or the pointer held).
    pub(crate) object_told: Vec<crate::object_tool::Told>,
    /// Whether a Hugging Face token of the user's is kept (see `secret`), or why that could not
    /// be read, and when it was looked at (see [`Ai::token_kept`]).
    token_looked: Option<(Result<bool, String>, std::time::Instant)>,
    /// The token as it is being pasted, till it is kept; and why it was not, if it was not.
    pub(crate) token_typed: String,
    pub(crate) token_refused: Option<String>,
    /// Where a download's files come from instead of the catalog's addresses, their sizes and
    /// their hashes: for tests.
    #[cfg(test)]
    pub source: Option<Vec<(String, u64, Hash)>>,
}

impl Ai {
    /// The models kept in `dir`.
    pub fn new(dir: std::path::PathBuf) -> Ai {
        Ai {
            store: Store::new(dir),
            loaded: Arc::default(),
            offer: None,
            download: None,
            watching: None,
            pending: Vec::new(),
            dropped: None,
            told_no_gpu: None,
            finder: None,
            object_told: Vec::new(),
            token_looked: None,
            token_typed: String::new(),
            token_refused: None,
            #[cfg(test)]
            source: None,
        }
    }

    /// Whether a Hugging Face token of the user's is kept, or why that could not be read: as
    /// last looked at, unless that was a while ago ([`TOKEN_LOOKED`]), since it may be kept or
    /// forgotten elsewhere (in Credential Manager, or by another editor).
    pub(crate) fn token_kept(&mut self) -> Result<bool, String> {
        if let Some((kept, at)) = &self.token_looked
            && at.elapsed() < TOKEN_LOOKED
        {
            return kept.clone();
        }
        let kept = crate::secret::is_kept();
        self.token_looked = Some((kept.clone(), std::time::Instant::now()));
        kept
    }

    /// Says a token is kept now, or not: as just kept, read or forgotten.
    pub(crate) fn token_now(&mut self, kept: bool) {
        self.token_looked = Some((Ok(kept), std::time::Instant::now()));
    }

    /// In tests, as if whether a token is kept (`kept`) had been looked at `at`.
    #[cfg(test)]
    pub(crate) fn token_looked_at(&mut self, kept: bool, at: std::time::Instant) {
        self.token_looked = Some((Ok(kept), at));
    }

    /// Lets go of the model loaded, unless `keep` says to keep it; but not while a run is
    /// using it. Whether it was looked at (no run using it).
    fn unload_unless(&self, keep: impl FnOnce(&Kept) -> bool) -> bool {
        let Some(mut kept) = try_holding(&self.loaded) else { return false };
        if kept.as_ref().is_some_and(|k| !keep(k)) {
            *kept = None;
        }
        true
    }

    /// Whether the AI Object tool's model is finding something, or what it found waits to be
    /// used.
    pub(crate) fn finding(&self) -> bool {
        self.finder.as_ref().is_some_and(crate::object_tool::Finder::busy) || !self.object_told.is_empty()
    }

    /// Where `model` runs, if it is loaded now as asked for (`gpu`); not known while a run
    /// holds it (then `None`).
    fn loaded_on(&self, model: &Model, gpu: bool) -> Option<Device> {
        let kept = try_holding(&self.loaded)?;
        kept.as_ref().filter(|k| k.id == model.id && k.gpu == gpu).map(Kept::device)
    }
}

/// Whether the preferences ask for models to run on the graphics card, where it can be: on
/// Windows (DirectML) only, as yet.
pub(crate) fn on_card(prefs: &crate::settings::Settings) -> bool {
    cfg!(windows) && prefs.choice("ai.device") == "gpu"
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
fn holding(loaded: &Mutex<Option<Kept>>) -> MutexGuard<'_, Option<Kept>> {
    loaded.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// [`holding`], unless a run holds it now.
fn try_holding(loaded: &Mutex<Option<Kept>>) -> Option<MutexGuard<'_, Option<Kept>>> {
    match loaded.try_lock() {
        Ok(kept) => Some(kept),
        Err(std::sync::TryLockError::Poisoned(e)) => Some(e.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => None,
    }
}

impl AppState {
    /// Says why `what` ran on the processor, if it did though the graphics card was asked for
    /// (`no_gpu`): once for each reason.
    pub(crate) fn tell_ran_on_processor(&mut self, what: &str, device: Device, no_gpu: Option<String>) {
        if let (Device::Cpu, Some(why)) = (device, no_gpu)
            && self.ai.told_no_gpu.as_ref() != Some(&why)
        {
            self.notify(format!("{what} ran on the processor: the graphics card could not run it ({why})."));
            self.ai.told_no_gpu = Some(why);
        }
    }

    /// The model `task` runs: the one chosen in the preferences, else its default.
    pub fn model_for(&self, task: Task) -> &'static Model {
        let key = match task {
            Task::Subject => "ai.subject_model",
            Task::Object => "ai.object_model",
        };
        catalog::model(&self.prefs.choice(key)).filter(|m| m.task == task).unwrap_or(catalog::default_for(task))
    }

    /// Select Subject on the active image: the subject its model finds selected, combined with
    /// what is selected as `combine` says (where it keeps only what is in both, found within
    /// the selection's bounds alone). Offers the model first if it has not been downloaded, or
    /// runs once it is if it is being.
    /// How Select Subject combines on image `doc` when not told otherwise, as its button
    /// has it: within what is selected, keeping what is in both, if anything is; else in its
    /// place.
    pub(crate) fn subject_combine(&self, doc: DocId) -> Combine {
        let selected = self.doc(doc).is_some_and(|d| d.pixel_selection().is_some());
        if selected { Combine::Intersect } else { Combine::Replace }
    }

    pub(crate) fn select_subject(&mut self, combine: Combine) {
        let Some(d) = self.active() else { return };
        let (doc, model) = (d.id, self.model_for(Task::Subject));
        let then = Then::SelectSubject(self.target_now(Some(doc)));
        if self.ai.download.as_ref().is_some_and(|d| std::ptr::eq(d.model, model) && !d.stopping()) {
            self.download_model(model, Some(then));
            return self
                .notify(format!("{} is being downloaded: Select Subject runs once it is in place.", model.name));
        }
        if !self.ai.store.has(model) {
            self.ai.offer = Some(Offer { model, then: Some(then) });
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
        let (path, gpu, loaded) = (self.ai.store.path(&model.files[0]), on_card(&self.prefs), self.ai.loaded.clone());
        // What loading and running the model takes: refused before anything is done if there is
        // not that much free. Checked, not set aside: once the model has it, the system counts
        // it, and the mask made after would count it twice.
        let measure = crate::memory::Measure::here();
        if let Err(why) = measure.check(run_needs(model, gpu, self.ai.loaded_on(model, gpu))) {
            return self.message(MessageKind::Error, "Select Subject", why);
        }
        let work = move |doc: &mut opal_core::document::Document,
                         _: &mut opal_core::document::IdGen,
                         progress: &opal_io::Progress| {
            let stop = || progress.is_cancelled();
            let small = opal_core::composite::downscaled(&doc.layers, &rect, PICTURE_SIDE, &stop)
                .ok_or_else(|| crate::edits::CANCELLED.to_owned())?;
            let picture = over_white(&small);
            let (found, device, no_gpu) =
                run_kept(&mut holding(&loaded), model, std::slice::from_ref(&path), gpu, measure, |s, _| {
                    opal_ai::subject::find(&mut s[0].session, model.output, &picture, &stop)
                })?;
            let (w, h) = (rect.width() as f64, rect.height() as f64);
            let level_at =
                |x: i64, y: i64| sure(found.at(((x - rect.x0) as f64 + 0.5) / w, ((y - rect.y0) as f64 + 0.5) / h));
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
            st.tell_ran_on_processor("Select Subject", device, no_gpu);
        };
        self.edit_later(doc, "Select subject", crate::memory::Allowance::now(), work, then);
    }

    /// Downloads `model`, then does `then`, if anything. One download at a time: another
    /// model's under way (or one stopped, still ending), this one waits for the user to ask
    /// again; the same model's, `then` is done once it ends too.
    pub(crate) fn download_model(&mut self, model: &'static Model, then: Option<Then>) {
        if let Some(d) = self.ai.download.as_mut() {
            if std::ptr::eq(d.model, model) && !d.stopping() {
                d.users |= !matches!(then, Some(Then::Answer(_)));
                // Select Subject asked for on an image again: done once, as asked last.
                if let Some(Then::SelectSubject(t)) = then {
                    d.thens.retain(|old| !matches!(old, Then::SelectSubject(o) if o.id == t.id));
                }
                d.thens.extend(then);
                return;
            }
            let why = if d.stopping() {
                "The download stopped is still ending: try again in a moment."
            } else {
                "Another model is being downloaded: wait for it, or stop it."
            };
            return self.message(MessageKind::Info, "Download", why);
        }
        let token = match self.download_token(model) {
            Ok(token) => token,
            Err(why) => return self.message(MessageKind::Error, format!("Downloading {}", model.name), why),
        };
        if let Err(why) = self.ai.store.make(model) {
            return self.message(
                MessageKind::Error,
                "Download",
                format!("The models folder could not be made: {why}."),
            );
        }
        // Each file: where it comes from, its size and hash, and where it goes.
        let files: Vec<(String, u64, Hash, std::path::PathBuf)> =
            model.files.iter().map(|f| (f.url.to_owned(), f.bytes, f.hash, self.ai.store.path(f))).collect();
        #[cfg(test)]
        let files = match &self.ai.source {
            Some(source) => {
                files.into_iter().zip(source).map(|((.., to), (u, b, h))| (u.clone(), *b, *h, to)).collect()
            }
            None => files,
        };
        let (done, stop, (tell, ended)) =
            (Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)), mpsc::channel());
        let (came, stopping, repaint) = (done.clone(), stop.clone(), self.repaint.clone());
        let sent = token.clone();
        let started = std::thread::Builder::new().name("download".into()).spawn(move || {
            let mut token = token;
            let mut told = std::time::Instant::now();
            // (The files before the one coming, done.)
            let mut before = 0;
            let mut progress = |before: u64, d: u64| {
                came.store(before + d, Ordering::Relaxed);
                // (The status bar shows it: ten times a second is enough.)
                if told.elapsed() > std::time::Duration::from_millis(100) {
                    told = std::time::Instant::now();
                    repaint.request_repaint();
                }
            };
            let mut result = Ok(());
            for (url, bytes, hash, to) in &files {
                // (One there already came whole, and was checked, before.)
                if !to.is_file() {
                    let token = token.as_deref();
                    result = opal_ai::fetch::fetch(
                        url,
                        token,
                        to,
                        *bytes,
                        *hash,
                        &mut |d, _| progress(before, d),
                        &stopping,
                    );
                    if result.is_err() {
                        break;
                    }
                }
                before += bytes;
            }
            zeroize::Zeroize::zeroize(&mut token);
            let _ = tell.send(result);
            repaint.request_repaint();
        });
        if let Err(why) = started {
            return self.message(MessageKind::Error, "Download", format!("It could not be begun: {why}."));
        }
        let users = !matches!(then, Some(Then::Answer(_)));
        let thens = then.into_iter().collect();
        self.ai.download = Some(Download { model, done, stop, ended, thens, users, sent });
    }

    /// The token `model` is downloaded with: none, unless it is gated; then the user's Hugging
    /// Face token, read from where it is kept (once: what is read is what is sent). Or why it
    /// cannot be downloaded now: gated, and no token kept, or it could not be read.
    fn download_token(&mut self, model: &Model) -> Result<Option<String>, String> {
        let Some(page) = model.gated else { return Ok(None) };
        let token = crate::secret::token();
        if let Ok(t) = &token {
            self.ai.token_now(t.is_some());
        }
        match token {
            Ok(Some(t)) => Ok(Some(t)),
            Ok(None) => Err(format!(
                "{} is downloaded with your Hugging Face account: accept its terms at {page}, make a token \
                 of the Read type at {TOKENS_PAGE}, and keep it in Preferences › AI models.",
                model.name
            )),
            Err(why) => Err(format!("Your Hugging Face token could not be read: {why}.")),
        }
    }

    /// Stops the download under way; what came is kept, for the next to go on from.
    pub(crate) fn stop_download(&mut self) {
        if let Some(d) = &self.ai.download {
            d.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Looks after the models, between frames: lets go of a model loaded that the preferences
    /// no longer choose (the processor chosen frees the graphics card), that was deleted, or
    /// that has not run for a while ([`KEEP_LOADED`]); ends the download under way once it has
    /// (said, unless stopped, as the user asked; what it was for done); and runs Select Subject
    /// asked for meanwhile once its image is free for it (not while `pointer_held`).
    pub(crate) fn poll_models(&mut self, pointer_held: bool) {
        let (chosen, gpu, dropped) = (self.model_for(Task::Subject).id, on_card(&self.prefs), self.ai.dropped);
        let keep = |k: &Kept| k.id == chosen && k.gpu == gpu && Some(k.id) != dropped && k.used.elapsed() < KEEP_LOADED;
        if self.ai.unload_unless(keep) {
            self.ai.dropped = None;
        }
        // (Nothing else may ask for a frame when it is due.)
        if let Some(left) =
            try_holding(&self.ai.loaded).and_then(|k| k.as_ref().map(|k| KEEP_LOADED.saturating_sub(k.used.elapsed())))
        {
            self.repaint.request_repaint_after(left);
        }
        let object = (self.model_for(Task::Object).id, gpu);
        if let Some(f) = self.ai.finder.as_mut().filter(|f| f.holds.is_some_and(|h| h != object)) {
            f.let_go();
        }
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
                let Download { model, thens, users, sent, .. } = self.ai.download.take().expect("looked at");
                self.downloaded(model, thens, users, result, sent);
            }
        }
        if !pointer_held {
            self.run_pending();
        }
    }

    /// What is done once `model`'s download, asked for with the token `sent` (if any), has
    /// ended with `result`: `thens`, and the user told if they asked for it (`users`, rather
    /// than a script alone).
    fn downloaded(
        &mut self,
        model: &'static Model,
        thens: Vec<Then>,
        users: bool,
        result: Result<(), FetchError>,
        mut sent: Option<String>,
    ) {
        // A token Hugging Face itself does not accept is of no use: forgotten, if it is the one
        // kept still (another may have been kept meanwhile), so that another can be kept; and
        // the user told so, whoever asked.
        let refused = matches!(result, Err(FetchError::NotAllowed { status: 401, by_host_asked: true, .. }));
        let forgot = (model.gated.is_some() && refused)
            .then(|| {
                let mut kept = crate::secret::token();
                let same = matches!((&kept, &sent), (Ok(Some(k)), Some(s)) if k == s);
                if let Ok(Some(k)) = kept.as_mut() {
                    zeroize::Zeroize::zeroize(k);
                }
                same.then(crate::secret::forget)
            })
            .flatten();
        zeroize::Zeroize::zeroize(&mut sent);
        if forgot.as_ref().is_some_and(Result::is_ok) {
            self.ai.token_now(false);
            if !users {
                self.notify("Hugging Face did not accept your token, so it is forgotten (Preferences › AI models).");
            }
        }
        let said = result.as_ref().err().map(|why| download_failed(model, why, forgot.as_ref()));
        for then in thens.iter().copied() {
            match (then, &said) {
                (Then::Answer(n), None) => self.answered.push((n, Ok(model_json(self, model)))),
                (Then::Answer(n), Some(why)) => self.answered.push((n, Err(why.clone()))),
                (Then::SelectSubject(target), None) => {
                    if let Some(until) = self.waits_for(&target) {
                        self.notify(format!("{} is downloaded: Select Subject runs when {until}.", model.name));
                    }
                    self.ai.pending.push((model, target));
                }
                (Then::SelectSubject(_), Some(_)) => {}
            }
        }
        match result {
            Ok(()) if users && self.ai.pending.iter().all(|(m, _)| !std::ptr::eq(*m, model)) => {
                self.notify(format!("{} is downloaded.", model.name))
            }
            Err(why) if users && !matches!(why, FetchError::Stopped) => {
                self.message(MessageKind::Error, format!("Downloading {}", model.name), said.unwrap_or_default())
            }
            _ => {}
        }
    }

    /// Select Subject asked for while its model downloaded, on each image now free for it
    /// (see [`AppState::waits_for`]), with what is selected there now, as the command does;
    /// dropped if the image has been closed, or the model deleted meanwhile.
    fn run_pending(&mut self) {
        let mut i = 0;
        while let Some(&(model, target)) = self.ai.pending.get(i) {
            let open = target.id.filter(|&d| self.doc(d).is_some() && self.ai.store.has(model));
            let Some(doc) = open else {
                self.ai.pending.remove(i);
                continue;
            };
            if self.waits_for(&target).is_some() {
                i += 1;
                continue;
            }
            self.ai.pending.remove(i);
            self.run_subject(doc, model, self.subject_combine(doc));
        }
    }

    /// Deletes `model` from the models folder, and what a download of it left (and lets go of
    /// it if it is the one loaded, once no run holds it).
    pub(crate) fn delete_model(&mut self, model: &'static Model) {
        if self.ai.download.as_ref().is_some_and(|d| std::ptr::eq(d.model, model)) {
            return self.message(MessageKind::Info, "AI models", "It is being downloaded: stop that first.");
        }
        if !self.ai.unload_unless(|k| k.id != model.id) {
            self.ai.dropped = Some(model.id);
        }
        if let Some(f) = self.ai.finder.as_mut().filter(|f| f.holds.is_some_and(|(id, _)| id == model.id)) {
            f.let_go();
        }
        match self.ai.store.delete(model) {
            Ok(freed) => self.notify(format!("{} deleted: {} freed.", model.name, megabytes(freed))),
            Err(why) => {
                self.message(MessageKind::Error, "AI models", format!("{} could not be deleted: {why}.", model.name))
            }
        }
    }
}

/// Where the user makes a Hugging Face token.
pub(crate) const TOKENS_PAGE: &str = "https://huggingface.co/settings/tokens";

/// What the user is told of why `model`'s download ended as `why`: for a gated model refused
/// by Hugging Face, what to do about it (in its own words too, if it gave any); the token not
/// accepted, whether it was `forgot`ten, or why not (`None`: it was not the one kept still).
fn download_failed(model: &Model, why: &FetchError, forgot: Option<&Result<(), String>>) -> String {
    let FetchError::NotAllowed { status, said, by_host_asked: true } = why else { return why.to_string() };
    let Some(page) = model.gated else { return why.to_string() };
    let words = said.as_ref().map_or(String::new(), |s| format!(" (Hugging Face says: {s})"));
    match (status, forgot) {
        (401, Some(Ok(()))) => format!(
            "Hugging Face did not accept your token{words}, so it is forgotten: make another of the Read type \
             at {TOKENS_PAGE} and keep it in Preferences › AI models."
        ),
        (401, Some(Err(e))) => format!(
            "Hugging Face did not accept your token{words}, and it could not be forgotten ({e}): forget it in \
             Preferences › AI models, then make another of the Read type at {TOKENS_PAGE} and keep it there."
        ),
        (401, None) => format!(
            "Hugging Face did not accept the token {} was asked for with{words}; another is kept now: \
             download it again.",
            model.name
        ),
        // (A 403 is an account not let in, or a fine-grained token not allowed to read gated
        // repositories: Hugging Face's words, if any, say which.)
        _ => format!(
            "Hugging Face would not give {} to your account{words}: accept its terms at {page}, signed in as \
             the account your token is of. A fine-grained token needs read access to the public gated \
             repositories you can access, too (its permissions, at {TOKENS_PAGE}). Then download it again.",
            model.name
        ),
    }
}

/// The memory a run of `model` takes beyond what is held already: what its run takes where it
/// runs (on the graphics card when `gpu` unless it is loaded on the processor, that not known
/// till it is loaded), less what loading it holds if it is loaded (`on`); and the picture.
fn run_needs(model: &Model, gpu: bool, on: Option<Device>) -> u64 {
    let card = on.map_or(gpu, |d| d == Device::Gpu);
    let run = if card { model.memory.card } else { model.memory.processor };
    let held = if on.is_some() { model.bytes() } else { 0 };
    // (Linear RGBA, in f32.)
    let picture = u64::from(PICTURE_SIDE).pow(2) * 16;
    run.saturating_sub(held) + picture
}

/// `model` as the API's `models` query tells it: its id, name, task, what it is good at, its
/// size, license (and whether it allows commercial use) and source, where the user is let in to
/// it if it is gated, and whether it is downloaded (or how much of it a download left, or how
/// much has come of one under way), and whether its task runs it.
pub(crate) fn model_json(st: &AppState, model: &'static Model) -> serde_json::Value {
    let downloading = st.ai.download.as_ref().filter(|d| std::ptr::eq(d.model, model));
    serde_json::json!({
        "model": model.id,
        "name": model.name,
        "task": model.task.name(),
        "about": model.about,
        "bytes": model.bytes(),
        "license": {
            "name": model.license.name,
            "allows": model.license.allows,
            "url": model.license.url,
            "commercial": model.license.commercial,
        },
        "source": model.source,
        "gated": model.gated,
        "downloaded": st.ai.store.has(model),
        "begun": st.ai.store.begun(model),
        "downloading": downloading.map(|d| d.done.load(Ordering::Relaxed)),
        "chosen": std::ptr::eq(st.model_for(model.task), model),
    })
}

/// `small` (premultiplied, linear) over white, in sRGB: the picture a model is given, as
/// what is transparent shows on a white page.
pub(crate) fn over_white(small: &opal_core::composite::Downscaled) -> image::RgbImage {
    let enc = |v: f32| (opal_color::srgb_encode(f64::from(v.clamp(0.0, 1.0))) * 255.0).round() as u8;
    image::RgbImage::from_fn(small.width, small.height, |x, y| {
        let p = small.pixels[(y * small.width + x) as usize];
        let white = 1.0 - p[3];
        image::Rgb([enc(p[0] + white), enc(p[1] + white), enc(p[2] + white)])
    })
}

#[cfg(test)]
pub(crate) mod tests {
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
    pub(crate) fn editor(dir: &std::path::Path, kept: bool) -> AppState {
        editor_of(dir, kept, 400, 300, &|x, y| (100..300).contains(&x) && (50..250).contains(&y))
    }

    /// An editor whose models are kept in `dir` (Select Subject's stand-in there if `kept`), with
    /// an image `width` × `height` holding a layer black but where `white` says (for each
    /// pixel's column and row).
    pub(crate) fn editor_of(
        dir: &std::path::Path,
        kept: bool,
        width: u32,
        height: u32,
        white: &dyn Fn(u32, u32) -> bool,
    ) -> AppState {
        let mut st = AppState::new();
        st.ai = Ai::new(dir.to_path_buf());
        if kept {
            let model = st.model_for(Task::Subject);
            st.ai.store.make(model).unwrap();
            std::fs::write(st.ai.store.path(&model.files[0]), fixture()).unwrap();
        }
        st.create_image(&NewImage { width, height, background: Background::White, resolution: 72.0 });
        let px: Vec<_> = (0..width * height)
            .map(|i| pixel_from_f32(if white(i % width, i / width) { [1.0; 4] } else { [0.0, 0.0, 0.0, 1.0] }))
            .collect();
        let d = st.active_mut().unwrap();
        let _ = d.apply("Add", |doc, made| {
            let image = RasterImage::from_pixels(width, height, &px);
            let layer = Layer::new_raster(made.layer(), made.object(), "Picture", image);
            doc.insert(Position { parent: None, index: 1 }, layer).map_err(|_| ())
        });
        st
    }

    pub(crate) fn level(st: &AppState, x: i64, y: i64) -> u16 {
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
    fn a_script_s_select_subject_looks_within_what_is_selected_as_the_button_does() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), true);
        let ctx = eframe::egui::Context::default();
        let call = |st: &mut AppState, name: &str, given: serde_json::Value| {
            let given = serde_json::from_value(given).unwrap();
            let reply = st.call(name, &given, &ctx);
            st.finish_edits();
            assert!(!matches!(reply, crate::api::Reply::Now(Err(_))), "{name}: {reply:?}");
        };
        // A rectangle over the left half of the white one: the subject only within it.
        call(&mut st, "select_rectangle", serde_json::json!({ "width": 200, "height": 300 }));
        call(&mut st, "select_subject", serde_json::json!({}));
        assert_eq!([level(&st, 150, 150), level(&st, 250, 150), level(&st, 20, 150)], [FULL, 0, 0]);
        let s = st.active().unwrap().pixel_selection().unwrap();
        assert!(matches!(s.steps().last(), Some(Step::Mask { of: MaskOf::Subject, combine: Combine::Intersect, .. })));
        // Nothing selected: over the whole picture.
        call(&mut st, "deselect", serde_json::json!({}));
        call(&mut st, "select_subject", serde_json::json!({}));
        assert_eq!([level(&st, 150, 150), level(&st, 250, 150), level(&st, 20, 150)], [FULL, FULL, 0]);
        // Asked to, in its place, whatever is selected.
        call(&mut st, "select_rectangle", serde_json::json!({ "width": 200, "height": 300 }));
        call(&mut st, "select_subject", serde_json::json!({ "combine": "replace" }));
        assert_eq!(level(&st, 250, 150), FULL);
    }

    #[test]
    fn a_model_not_downloaded_is_offered_and_refused_to_a_script() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        st.select_subject(Combine::Replace);
        let offer = st.ai.offer.expect("offered");
        assert_eq!(offer.model.id, "birefnet-general");
        assert!(matches!(offer.then, Some(Then::SelectSubject(_))));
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

    /// Has `st` download its models from `url` (the fixture, from a server on a local port, if
    /// `None`).
    pub(crate) fn serve(st: &mut AppState, url: Option<String>) {
        use std::io::{BufRead, Write};
        let body = fixture();
        let sha: String = {
            use sha2::Digest;
            sha2::Sha256::digest(&body).iter().map(|b| format!("{b:02x}")).collect()
        };
        let url = url.unwrap_or_else(|| {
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
                    let _ =
                        write!(out, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", served.len());
                    let _ = out.write_all(&served);
                }
            });
            url
        });
        st.ai.source = Some(vec![(url, body.len() as u64, Hash::Sha256(Box::leak(sha.into_boxed_str())))]);
    }

    /// Has `st` download each of a model's `files` as `body`, from a server on a local port,
    /// told to expect another hash: so that each download fails, thrown away.
    pub(crate) fn serve_bytes(st: &mut AppState, body: Vec<u8>, files: usize) {
        use std::io::{BufRead, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model.onnx", listener.local_addr().unwrap());
        let len = body.len() as u64;
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = std::io::BufReader::new(&stream);
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 2 {
                    line.clear();
                }
                let mut out = &stream;
                let _ = write!(out, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                let _ = out.write_all(&body);
            }
        });
        st.ai.source = Some(vec![(url, len, Hash::Sha256(Box::leak("0".repeat(64).into_boxed_str()))); files]);
    }

    /// Has `st` download a gated model's file as the fixture, from a server on a local port that
    /// gives it to whoever asks with the token `hf_let_in` (401 without a token or with
    /// `hf_revoked`, 403 with another), checked by its LFS pointer.
    fn serve_gated(st: &mut AppState) {
        use std::io::{BufRead, Write};
        let body = fixture();
        let sha: String = {
            use sha2::Digest;
            sha2::Sha256::digest(&body).iter().map(|b| format!("{b:02x}")).collect()
        };
        let pointer = opal_ai::fetch::lfs_pointer_id(&sha, body.len() as u64);
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model.onnx", listener.local_addr().unwrap());
        let len = body.len() as u64;
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut reader = std::io::BufReader::new(&stream);
                let (mut line, mut token) = (String::new(), None);
                while reader.read_line(&mut line).unwrap_or(0) > 2 {
                    if let Some(t) = line.to_ascii_lowercase().strip_prefix("authorization: bearer ") {
                        token = Some(t.trim().to_owned());
                    }
                    line.clear();
                }
                let mut out = &stream;
                let status = match token.as_deref() {
                    None | Some("hf_revoked") => "401 Unauthorized\r\nX-Error-Message: Invalid credentials",
                    Some("hf_let_in") => {
                        let _ = write!(
                            out,
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = out.write_all(&body);
                        continue;
                    }
                    Some(_) => "403 Forbidden",
                };
                let _ = write!(out, "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        });
        st.ai.source = Some(vec![(url, len, Hash::LfsPointer(Box::leak(pointer.into_boxed_str())))]);
    }

    /// Looks after `st`'s download, as between frames, until it has ended.
    pub(crate) fn until_downloaded(st: &mut AppState) {
        for _ in 0..2000 {
            st.poll_models(false);
            if st.ai.download.is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the download never ended");
    }

    /// Makes image `doc` busy with an edit until what this returns is sent to.
    fn busy(st: &mut AppState, doc: DocId) -> mpsc::Sender<()> {
        let (go, wait) = mpsc::channel::<()>();
        let work =
            move |_: &mut opal_core::document::Document, _: &mut opal_core::document::IdGen, _: &opal_io::Progress| {
                let _ = wait.recv();
                Ok(())
            };
        st.edit_wait = std::time::Duration::ZERO;
        st.edit_later(doc, "Wait", crate::memory::Allowance::now(), work, |_, _, ()| {});
        assert!(st.doc(doc).unwrap().busy.is_some(), "the edit was done at once");
        go
    }

    fn label(st: &AppState, doc: DocId) -> Option<&str> {
        st.doc(doc).unwrap().history.undo_label()
    }

    /// Waits until the edit under way on image `doc` has ended, applying it.
    fn finish(st: &mut AppState, doc: DocId) {
        for _ in 0..6000 {
            st.poll_edits();
            if st.doc(doc).unwrap().busy.is_none() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the edit never ended");
    }

    #[test]
    fn a_model_downloaded_is_kept_then_used_and_one_deleted_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        serve(&mut st, None);
        let (doc, model) = (st.active().unwrap().id, st.model_for(Task::Subject));
        st.download_model(model, Some(Then::SelectSubject(st.target_now(Some(doc)))));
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
        serve(&mut st, None);
        let (doc, model) = (st.active().unwrap().id, st.model_for(Task::Subject));
        // Downloaded from the preferences, then asked for: not offered again.
        st.download_model(model, None);
        st.select_subject(Combine::Replace);
        assert!(st.ai.offer.is_none(), "offered while being downloaded");
        // Selected meanwhile: what is selected when it runs is what it keeps within.
        let left = opal_core::mask::Shape::rectangle(&IRect::new(0, 0, 200, 300).to_f(), false);
        let s = opal_core::selection::Selection::new(Step::Shape { shape: left, combine: Combine::Replace });
        st.active_mut().unwrap().set_pixel_selection(Some(s), "Select");
        // Downloaded while an edit of the image is under way: it waits for it.
        let go = busy(&mut st, doc);
        until_downloaded(&mut st);
        st.poll_models(false);
        assert_eq!(label(&st, doc), Some("Select"), "it ran while the image was busy");
        go.send(()).unwrap();
        st.finish_edits();
        // Nor while the user holds the pointer down (a stroke under way).
        st.poll_models(true);
        st.finish_edits();
        assert_eq!(label(&st, doc), Some("Select"), "it ran under the user's hand");
        st.poll_models(false);
        st.finish_edits();
        assert_eq!(label(&st, doc), Some("Select subject"));
        assert_eq!([level(&st, 150, 150), level(&st, 250, 150), level(&st, 20, 150)], [FULL, 0, 0]);
        st.poll_models(false);
        assert_eq!(label(&st, doc), Some("Select subject"), "it ran twice");
    }

    #[test]
    fn select_subject_waiting_on_one_image_is_not_lost_to_another_asked_for_later() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), true);
        let model = st.model_for(Task::Subject);
        let first = st.active().unwrap().id;
        st.create_image(&NewImage { width: 40, height: 30, background: Background::White, resolution: 72.0 });
        let second = st.active().unwrap().id;
        // The first's download ends while the first is busy; the second's after.
        let go = busy(&mut st, first);
        st.downloaded(model, vec![Then::SelectSubject(st.target_now(Some(first)))], true, Ok(()), None);
        st.poll_models(false);
        st.downloaded(model, vec![Then::SelectSubject(st.target_now(Some(second)))], true, Ok(()), None);
        st.poll_models(false);
        finish(&mut st, second);
        assert_eq!(label(&st, second), Some("Select subject"));
        go.send(()).unwrap();
        st.finish_edits();
        st.poll_models(false);
        st.finish_edits();
        assert_eq!(label(&st, first), Some("Select subject"), "the first was dropped");
    }

    #[test]
    fn a_download_stopping_is_not_waited_on_nor_begun_again_till_it_has_ended() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        // A server that never answers: the download waits for it.
        let quiet = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        serve(&mut st, Some(format!("http://{}/model.onnx", quiet.local_addr().unwrap())));
        let model = st.model_for(Task::Subject);
        st.download_model(model, None);
        st.stop_download();
        st.poll_models(false);
        assert!(st.ai.download.as_ref().is_some_and(|d| d.stopping()), "{:?}", st.ai.download.is_some());
        // Select Subject offers it again rather than waiting on it, and that is refused until
        // the download stopped has ended.
        st.select_subject(Combine::Replace);
        let offer = st.ai.offer.take().expect("not offered");
        st.download_model(offer.model, offer.then);
        let said = st.messages.pop_front().expect("not refused").body;
        assert!(said.contains("still ending"), "{said}");
        assert!(st.ai.download.as_ref().is_some_and(|d| d.thens.is_empty()), "waited on");
    }

    #[test]
    fn a_model_deleted_while_it_runs_is_let_go_of_after_and_one_idle_a_while() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), true);
        let model = st.model_for(Task::Subject);
        st.select_subject(Combine::Replace);
        st.finish_edits();
        let loaded = st.ai.loaded.clone();
        assert!(holding(&loaded).is_some(), "not kept loaded");
        // Deleted while a run holds it: let go of once none does.
        let run = holding(&loaded);
        st.delete_model(model);
        st.poll_models(false);
        drop(run);
        assert!(holding(&loaded).is_some(), "let go of under a run");
        st.poll_models(false);
        assert!(holding(&loaded).is_none(), "kept though deleted");
        // Not run for a while: let go of.
        std::fs::write(st.ai.store.path(&model.files[0]), fixture()).unwrap();
        st.select_subject(Combine::Replace);
        st.finish_edits();
        st.poll_models(false);
        assert!(holding(&loaded).is_some(), "let go of at once");
        let long_ago = std::time::Instant::now().checked_sub(KEEP_LOADED * 2).expect("the clock goes back so far");
        holding(&loaded).as_mut().unwrap().used = long_ago;
        st.poll_models(false);
        assert!(holding(&loaded).is_none(), "kept though idle");
    }

    #[test]
    fn why_the_graphics_card_was_not_used_is_said_once_though_the_first_run_failed() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), true);
        let model = st.model_for(Task::Subject);
        assert_eq!(st.prefs.choice("ai.device"), "gpu");
        // Loaded on the processor, the card having refused it.
        let mut on_cpu = opal_ai::runtime::load(&st.ai.store.path(&model.files[0]), false).unwrap();
        on_cpu.no_gpu = Some("no card".into());
        *holding(&st.ai.loaded) = Some(Kept {
            id: model.id,
            gpu: on_card(&st.prefs),
            sessions: vec![on_cpu],
            used: std::time::Instant::now(),
        });
        // A first run that finds nothing.
        let corner = opal_core::mask::Shape::rectangle(&IRect::new(0, 0, 50, 50).to_f(), false);
        let s = opal_core::selection::Selection::new(Step::Shape { shape: corner, combine: Combine::Replace });
        st.active_mut().unwrap().set_pixel_selection(Some(s), "Select");
        st.select_subject(Combine::Intersect);
        st.finish_edits();
        assert!(st.messages.pop_front().is_some_and(|m| m.body.contains("found no subject")));
        // Then one that does: said; and not again.
        st.active_mut().unwrap().set_pixel_selection(None, "Deselect");
        st.select_subject(Combine::Replace);
        st.finish_edits();
        let said = st.notice.take().map(|(n, _)| n).unwrap_or_default();
        assert!(said.contains("no card"), "{said:?}");
        st.select_subject(Combine::Replace);
        st.finish_edits();
        assert!(st.notice.is_none(), "said again: {:?}", st.notice);
    }

    #[test]
    fn select_subject_without_the_memory_its_model_takes_is_refused_before_it_runs() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), true);
        let model = st.model_for(Task::Subject);
        {
            let _short = crate::memory::testing::pretend_free(Some(model.memory.card / 2));
            st.select_subject(Combine::Replace);
        }
        st.finish_edits();
        let said = st.messages.pop_front().expect("not refused").body;
        assert!(said.contains("would need"), "{said}");
        assert!(st.active().unwrap().pixel_selection().is_none() && holding(&st.ai.loaded).is_none(), "it ran");
    }

    #[test]
    fn a_likelihood_near_enough_0_or_1_is_taken_as_certain() {
        assert_eq!([sure(0.001), sure(0.5), sure(0.999)], [0.0, 0.5, 1.0]);
        assert_eq!([sure(0.01), sure(0.99)], [0.01, 0.99]);
    }

    #[test]
    fn a_gated_model_is_downloaded_with_the_user_s_token_and_refused_without_one() {
        use crate::api::Reply;
        let _token = crate::secret::lock();
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        let rmbg = catalog::model("rmbg-2.0").expect("in the catalog");
        let page = rmbg.gated.expect("gated");
        let ctx = eframe::egui::Context::default();
        let args = serde_json::from_value(serde_json::json!({ "model": "rmbg-2.0" })).unwrap();
        // No token: refused at once, saying what to do.
        crate::secret::pretend(None);
        let Reply::Now(Err(why)) = st.call("download_model", &args, &ctx) else { panic!("not refused") };
        assert!(why.contains(page) && why.contains(TOKENS_PAGE) && why.contains("Preferences › AI models"), "{why}");
        st.download_model(rmbg, None);
        assert!(st.ai.download.is_none(), "begun without a token");
        assert!(st.messages.pop_back().is_some_and(|m| m.body.contains(page)), "not told why");
        // A token the server will not let in: told to accept the model's terms.
        serve_gated(&mut st);
        crate::secret::pretend(Some("hf_not_let_in"));
        st.download_model(rmbg, None);
        until_downloaded(&mut st);
        let told = st.messages.pop_back().expect("told").body;
        assert!(told.contains("would not give") && told.contains(page), "{told}");
        assert_eq!(crate::secret::token(), Ok(Some("hf_not_let_in".into())), "a token accepted was forgotten");
        // One not accepted: forgotten, so that another can be kept.
        crate::secret::pretend(Some("hf_revoked"));
        st.download_model(rmbg, None);
        until_downloaded(&mut st);
        let told = st.messages.pop_back().expect("told").body;
        assert!(
            told.contains("did not accept your token (Hugging Face says: Invalid credentials), so it is forgotten"),
            "{told}"
        );
        assert_eq!(crate::secret::token(), Ok(None));
        assert_eq!(st.ai.token_kept(), Ok(false));
        // Another kept while the download asked with one not accepted: that one stays.
        crate::secret::pretend(Some("hf_revoked"));
        st.download_model(rmbg, None);
        crate::secret::pretend(Some("hf_another"));
        until_downloaded(&mut st);
        let told = st.messages.pop_back().expect("told").body;
        assert!(told.contains("another is kept now"), "{told}");
        assert_eq!(crate::secret::token(), Ok(Some("hf_another".into())));
        // A script's download: the user told the token is forgotten all the same.
        crate::secret::pretend(Some("hf_revoked"));
        let Reply::Later(_) = st.call("download_model", &args, &ctx) else { panic!("not answered later") };
        until_downloaded(&mut st);
        assert!(st.notice.as_ref().is_some_and(|(n, _)| n.contains("forgotten")), "{:?}", st.notice);
        assert_eq!(crate::secret::token(), Ok(None));
        // Kept elsewhere meanwhile: known here once a while has passed since it was looked at.
        crate::secret::pretend(Some("hf_let_in"));
        st.ai.token_looked_at(false, std::time::Instant::now() + std::time::Duration::from_secs(3600));
        assert_eq!(st.ai.token_kept(), Ok(false), "looked at again at once");
        let long_ago = std::time::Instant::now().checked_sub(TOKEN_LOOKED * 2).expect("the computer has run a while");
        st.ai.token_looked_at(false, long_ago);
        assert_eq!(st.ai.token_kept(), Ok(true), "not looked at again");
        // Let in: downloaded, checked by its pointer.
        crate::secret::pretend(Some("hf_let_in"));
        let Reply::Later(n) = st.call("download_model", &args, &ctx) else { panic!("not answered later") };
        until_downloaded(&mut st);
        let at = st.answered.iter().position(|(m, _)| *m == n).expect("not answered");
        let answer = st.answered.remove(at).1.expect("refused");
        assert_eq!(answer["downloaded"], true);
        assert_eq!(answer["gated"], page);
        assert_eq!(answer["license"]["commercial"], false);
        assert!(st.ai.store.has(rmbg));
        crate::secret::pretend(None);
    }

    #[test]
    fn a_script_downloads_a_model_it_asks_for_and_deletes_it() {
        use crate::api::Reply;
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        serve(&mut st, None);
        let ctx = eframe::egui::Context::default();
        let call = |st: &mut AppState, name: &str, args: serde_json::Value| {
            st.call(name, &serde_json::from_value(args).unwrap(), &ctx)
        };
        let models = match call(&mut st, "models", serde_json::json!({})) {
            Reply::Now(Ok(m)) => m,
            other => panic!("{:?}", matches!(other, Reply::Later(_))),
        };
        assert_eq!(models[0]["model"], "birefnet-general");
        assert_eq!(models[0]["downloaded"], false);
        assert_eq!(models[0]["license"]["name"], "MIT");
        let Reply::Later(n) = call(&mut st, "download_model", serde_json::json!({ "model": "birefnet-general" }))
        else {
            panic!("not answered later")
        };
        until_downloaded(&mut st);
        let at = st.answered.iter().position(|(m, _)| *m == n).expect("not answered");
        let answer = st.answered.remove(at).1.expect("refused");
        assert_eq!(answer["downloaded"], true);
        assert!(st.messages.is_empty() && st.notice.is_none(), "a script's download told the user");
        // There: answered at once; and deleted.
        assert!(matches!(call(&mut st, "download_model", serde_json::json!({})), Reply::Now(Ok(_))));
        let Reply::Now(Ok(deleted)) = call(&mut st, "delete_model", serde_json::json!({})) else {
            panic!("not deleted")
        };
        assert_eq!(deleted["downloaded"], false);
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

    #[test]
    fn select_subject_asked_again_while_downloading_runs_once_and_the_user_s_download_is_told_though_a_script_asked_too()
     {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        serve(&mut st, None);
        let model = st.model_for(Task::Subject);
        // Begun from the preferences; a script asks for it too.
        st.download_model(model, None);
        let args = serde_json::from_value(serde_json::json!({})).unwrap();
        let crate::api::Reply::Later(n) = st.call("download_model", &args, &eframe::egui::Context::default()) else {
            panic!("not answered later")
        };
        until_downloaded(&mut st);
        assert!(st.answered.iter().any(|(m, a)| *m == n && a.is_ok()), "the script not answered");
        let said = st.notice.take().map(|(n, _)| n).unwrap_or_default();
        assert!(said.contains("is downloaded"), "the user not told: {said:?}");
        // Asked twice on an image while it downloads: run once.
        st.delete_model(model);
        let states = st.active().unwrap().history.nodes().count();
        st.download_model(model, None);
        st.select_subject(Combine::Replace);
        st.select_subject(Combine::Replace);
        let asked =
            st.ai.download.as_ref().unwrap().thens.iter().filter(|t| matches!(t, Then::SelectSubject(_))).count();
        assert_eq!(asked, 1, "asked twice");
        until_downloaded(&mut st);
        st.finish_edits();
        st.poll_models(false);
        st.finish_edits();
        assert_eq!(st.active().unwrap().history.nodes().count(), states + 1, "run twice");
    }
}
