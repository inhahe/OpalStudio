//! The AI Object tool (design.md, *AI Object*): a click on an object selects it, as SAM 2.1
//! finds it; more clicks, in it or (Alt) out of it, and a box dragged round it, refine it, the
//! selection following each, one history state each. The model runs on a thread of its own
//! ([`Finder`]), which looks at an image once (its encoder) and then answers what is pointed at
//! (its decoder), the latest asked for each image only.

use crate::doc::{DocId, DocState};
use crate::state::{AppState, MessageKind};
use eframe::egui::{self, Color32, Pos2, Response, Stroke};
use opal_ai::catalog::{Model, Task};
use opal_ai::object::{Point, Prompt};
use opal_ai::runtime::{Device, RunError};
use opal_core::document::Layer;
use opal_core::geom::IRect;
use opal_core::mask::{Combine, Mask};
use opal_core::selection::{MaskOf, Selection, Step};
use std::sync::{Arc, mpsc};

/// What is pointed at in an image with the tool: the object being selected.
#[derive(Clone, Debug)]
pub struct Pointing {
    /// What was selected before it began, which what is found combines with.
    pub base: Option<Arc<Selection>>,
    pub combine: Combine,
    /// The points clicked, in document pixels, each in the object or (Alt) not.
    pub points: Vec<([f64; 2], bool)>,
    /// The box dragged round it, its corners in document pixels, if one was.
    pub frame: Option<[f64; 4]>,
    /// Counts the changes to what is pointed at: what is found for an earlier count is not
    /// used.
    pub serial: u64,
    /// The count last asked about, and last answered, and when it was asked.
    pub asked: u64,
    pub answered: u64,
    pub asked_at: Option<std::time::Instant>,
    /// What is selected since it last changed it (`None` until it has, then what it made,
    /// nothing if that selected nothing): while that is still what is selected, a click
    /// refines it; once something else has changed the selection, a click begins anew.
    pub made: Option<Option<Arc<Selection>>>,
    /// The model offered for it, while the user is asked to download it, or it downloads.
    pub awaits: Option<&'static Model>,
}

impl Pointing {
    /// What is pointed at, beginning with `prompt` (a point or a box), combining as `combine`
    /// with what is selected in `d` now.
    fn begun(d: &DocState, combine: Combine, point: Option<[f64; 2]>, frame: Option<[f64; 4]>) -> Pointing {
        Pointing {
            base: d.pixel_selection().cloned(),
            combine,
            points: point.map(|p| (p, true)).into_iter().collect(),
            frame,
            serial: 1,
            asked: 0,
            answered: 0,
            asked_at: None,
            made: None,
            awaits: None,
        }
    }

    /// Whether it is still what `d` selects: its selection is what it made (or, before it has
    /// made any, what it began over).
    pub fn live(&self, d: &DocState) -> bool {
        let now = d.pixel_selection();
        let same = |a: Option<&Arc<Selection>>| match (a, now) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        };
        match &self.made {
            None => same(self.base.as_ref()),
            Some(made) => same(made.as_ref()),
        }
    }

    /// Whether what is pointed at now is still being looked for.
    pub fn finding(&self) -> bool {
        self.answered < self.asked
    }

    /// What it points at, as the model takes it: in `canvas` from 0 to 1.
    fn prompt(&self, canvas: &IRect) -> Prompt {
        let (w, h) = (canvas.width() as f64, canvas.height() as f64);
        let at = |[x, y]: [f64; 2]| [((x - canvas.x0 as f64) / w) as f32, ((y - canvas.y0 as f64) / h) as f32];
        Prompt {
            points: self.points.iter().map(|&(p, inside)| Point { at: at(p), inside }).collect(),
            frame: self.frame.map(|[x0, y0, x1, y1]| {
                let ([u0, v0], [u1, v1]) = (at([x0.min(x1), y0.min(y1)]), at([x0.max(x1), y0.max(y1)]));
                [u0, v0, u1, v1]
            }),
        }
    }
}

/// How what is found combines with what is selected, for a click or drag that begins an
/// object with `modifiers` held: Shift adds, Alt takes away, both keep what is in both; else
/// `chosen` (the tool's setting).
fn combine_for(modifiers: egui::Modifiers, chosen: Combine) -> Combine {
    match (modifiers.shift, modifiers.alt) {
        (true, true) => Combine::Intersect,
        (true, false) => Combine::Add,
        (false, true) => Combine::Subtract,
        (false, false) => chosen,
    }
}

/// A drag of the tool: a box round the object, from where it began.
#[derive(Clone, Copy, Debug)]
struct FrameDrag {
    from: [f64; 2],
    modifiers: egui::Modifiers,
}

/// The tool on image `d`'s canvas: a click points at an object (begins one, unless refining
/// the one pointed at: a point in it, or with Alt out of it; Shift begins another, added), a
/// drag draws a box round it. `chosen` is how a new one combines with what is selected unless
/// keys say otherwise.
pub fn canvas(
    ctx: &egui::Context,
    d: &mut DocState,
    response: &Response,
    to_doc: &dyn Fn(Pos2) -> [f64; 2],
    chosen: Combine,
) {
    let id = response.id.with("object-frame");
    let modifiers = ctx.input(|i| i.modifiers);
    // (Ctrl+click picks a layer, whatever the tool.)
    if modifiers.command {
        return;
    }
    let live = d.pointing.as_ref().is_some_and(|p| p.live(d));
    if response.clicked()
        && let Some(p) = response.interact_pointer_pos()
    {
        let at = to_doc(p);
        match d.pointing.as_mut().filter(|_| live && !modifiers.shift) {
            Some(pointing) => {
                pointing.points.push((at, !modifiers.alt));
                pointing.serial += 1;
            }
            None => d.pointing = Some(Pointing::begun(d, combine_for(modifiers, chosen), Some(at), None)),
        }
        d.revision += 1;
    }
    if response.drag_started_by(egui::PointerButton::Primary)
        && let Some(p) = ctx.input(|i| i.pointer.press_origin())
    {
        ctx.data_mut(|m| m.insert_temp(id, FrameDrag { from: to_doc(p), modifiers }));
    }
    if response.drag_stopped()
        && let Some(drag) = ctx.data(|m| m.get_temp::<FrameDrag>(id))
        && let Some(p) = response.interact_pointer_pos()
    {
        ctx.data_mut(|m| m.remove::<FrameDrag>(id));
        let [x, y] = to_doc(p);
        let frame = [drag.from[0], drag.from[1], x, y];
        match d.pointing.as_mut().filter(|_| live && !drag.modifiers.shift) {
            Some(pointing) => {
                pointing.frame = Some(frame);
                pointing.serial += 1;
            }
            None => d.pointing = Some(Pointing::begun(d, combine_for(drag.modifiers, chosen), None, Some(frame))),
        }
        d.revision += 1;
    }
}

/// The box being dragged on image `d`'s canvas with the tool, if one is: its corners.
pub fn dragged(ctx: &egui::Context, response: &Response, to_doc: &dyn Fn(Pos2) -> [f64; 2]) -> Option<[f64; 4]> {
    let drag = ctx.data(|m| m.get_temp::<FrameDrag>(response.id.with("object-frame")))?;
    let [x, y] = to_doc(ctx.input(|i| i.pointer.latest_pos())?);
    Some([drag.from[0], drag.from[1], x, y])
}

/// Draws what is pointed at in `d` (while it is live), and `dragging`, a box being dragged:
/// points in the object as dots of the accent colour, points out of it as white dots with a
/// bar, the box as a rectangle.
pub fn draw(
    ui: &egui::Ui,
    d: &DocState,
    dragging: Option<[f64; 4]>,
    accent: Color32,
    clip: egui::Rect,
    to_screen: &dyn Fn([f64; 2]) -> Pos2,
) {
    let painter = ui.painter().with_clip_rect(clip);
    let frame = |[x0, y0, x1, y1]: [f64; 4], stroke: Stroke| {
        let corners = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]].map(to_screen).to_vec();
        painter.add(egui::Shape::closed_line(
            corners.clone(),
            Stroke::new(stroke.width + 2.0, Color32::from_black_alpha(140)),
        ));
        painter.add(egui::Shape::closed_line(corners, stroke));
    };
    if let Some(p) = d.pointing.as_ref().filter(|p| p.live(d)) {
        if let Some(f) = p.frame {
            frame(f, Stroke::new(1.5, accent));
        }
        for &(at, inside) in &p.points {
            let c = to_screen(at);
            painter.circle_filled(c, 6.0, Color32::from_black_alpha(140));
            if inside {
                painter.circle_filled(c, 4.5, accent);
                painter.circle_stroke(c, 4.5, Stroke::new(1.0, Color32::WHITE));
            } else {
                painter.circle_filled(c, 4.5, Color32::WHITE);
                painter.line_segment(
                    [c - egui::vec2(2.5, 0.0), c + egui::vec2(2.5, 0.0)],
                    Stroke::new(1.5, Color32::BLACK),
                );
            }
        }
    }
    if let Some(f) = dragging {
        frame(f, Stroke::new(1.0, accent));
    }
}

/// How long the tool's finding takes before the tool settings say it is finding: on the
/// graphics card it answers a click sooner, and would only flash it.
const SHOWN_AFTER: std::time::Duration = std::time::Duration::from_millis(150);

/// The tool's part of the tool settings: whether it is finding an object (once that has taken
/// a moment), how to end one, and which model it runs.
pub fn panel(ui: &mut egui::Ui, st: &mut AppState) {
    let model = st.model_for(Task::Object);
    let weak = st.palette.weak_text;
    let pointing = st.active().and_then(|d| d.pointing.as_ref().filter(|p| p.live(d)));
    // (Asked, and not answered yet: since when.)
    let waited = pointing.filter(|p| p.finding()).and_then(|p| p.asked_at).map(|at| at.elapsed());
    ui.separator();
    match pointing {
        Some(_) if waited.is_some_and(|w| w >= SHOWN_AFTER) => {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Finding the object…");
            });
        }
        Some(_) => {
            if let Some(w) = waited {
                ui.ctx().request_repaint_after(SHOWN_AFTER - w);
            }
            ui.label(
                egui::RichText::new("Enter or Esc ends this object; Backspace takes its last point back.")
                    .small()
                    .color(weak),
            );
        }
        None => {
            ui.label(egui::RichText::new("Click on an object to select it.").small().color(weak));
        }
    }
    let kept = if st.ai.store.has(model) {
        String::new()
    } else {
        format!(", downloaded the first time it is used ({})", crate::ai::megabytes(model.bytes()))
    };
    ui.label(egui::RichText::new(format!("{}{kept}: Preferences › AI models.", model.name)).small().color(weak));
}

/// What the finder is asked: what image `doc` shows (its layers and canvas), what is pointed
/// at there, and how what is found combines with `base`; and, for a script's call, the number
/// its answer goes by.
struct Ask {
    doc: DocId,
    serial: u64,
    layers: Vec<Arc<Layer>>,
    canvas: IRect,
    prompt: Prompt,
    base: Option<Arc<Selection>>,
    combine: Combine,
    model: &'static Model,
    paths: [std::path::PathBuf; 2],
    gpu: bool,
    measure: crate::memory::Measure,
    answer: Option<u64>,
}

/// What the finder answers: the selection made for an ask (or why none was), where the model
/// ran, and why not on the graphics card if it was asked for.
pub struct Told {
    doc: DocId,
    serial: u64,
    made: Result<(Selection, Device, Option<String>), String>,
    answer: Option<u64>,
}

/// The AI Object tool's model, on a thread of its own: asked, it answers once it has found
/// what was pointed at (each image's latest ask; every script's).
pub struct Finder {
    asks: mpsc::Sender<Ask>,
    told: mpsc::Receiver<Told>,
}

/// The model the finder holds loaded: which, asked for on the card or not, its encoder and
/// decoder.
struct Sessions {
    id: &'static str,
    gpu: bool,
    encoder: opal_ai::runtime::Loaded,
    decoder: opal_ai::runtime::Loaded,
}

/// What the finder last looked at: an image's layers and canvas, and what the encoder made of
/// them (looked at again once they change).
struct Seen {
    doc: DocId,
    layers: Vec<Arc<Layer>>,
    canvas: IRect,
    embedding: opal_ai::object::Embedding,
}

impl Finder {
    /// A finder, its thread begun; `repaint` is asked for a frame when it answers.
    fn start(repaint: egui::Context) -> Result<Finder, String> {
        let (asks, asked) = mpsc::channel::<Ask>();
        let (tell, told) = mpsc::channel();
        std::thread::Builder::new()
            .name("ai-object".into())
            .spawn(move || {
                let (mut sessions, mut seen) = (None, None);
                loop {
                    let first = match asked.recv_timeout(crate::ai::KEEP_LOADED) {
                        Ok(ask) => ask,
                        // Idle a while, it lets go of the model and what it saw.
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            (sessions, seen) = (None, None);
                            match asked.recv() {
                                Ok(ask) => ask,
                                Err(_) => return,
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    };
                    let mut asks = vec![first];
                    asks.extend(asked.try_iter());
                    // Of the tool's, each image's latest only; every script's.
                    let latest = |i: usize, a: &Ask| {
                        a.answer.is_some() || !asks[i + 1..].iter().any(|b| b.answer.is_none() && b.doc == a.doc)
                    };
                    let kept: Vec<usize> = (0..asks.len()).filter(|&i| latest(i, &asks[i])).collect();
                    for i in kept {
                        let ask = &asks[i];
                        let made = find(&mut sessions, &mut seen, ask);
                        if tell.send(Told { doc: ask.doc, serial: ask.serial, made, answer: ask.answer }).is_err() {
                            return;
                        }
                        repaint.request_repaint();
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Finder { asks, told })
    }
}

/// Whether `a` and `b` are the same layers (an image's, as they were and as they are).
fn same_layers(a: &[Arc<Layer>], b: &[Arc<Layer>]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Arc::ptr_eq(a, b))
}

/// The selection `ask` makes: what it points at found (the model loaded into `sessions`, and
/// the image encoded into `seen`, if they are not), made a mask over the canvas, combined with
/// its base. A run on the graphics card that fails is tried again on the processor.
fn find(
    sessions: &mut Option<Sessions>,
    seen: &mut Option<Seen>,
    ask: &Ask,
) -> Result<(Selection, Device, Option<String>), String> {
    let name = ask.model.name;
    let load = |gpu: bool| {
        let one = |p: &std::path::Path| {
            opal_ai::runtime::load(p, gpu).map_err(|why| format!("{name} could not be loaded: {why}"))
        };
        Ok::<_, String>(Sessions {
            id: ask.model.id,
            gpu: ask.gpu,
            encoder: one(&ask.paths[0])?,
            decoder: one(&ask.paths[1])?,
        })
    };
    if !sessions.as_ref().is_some_and(|s| s.id == ask.model.id && s.gpu == ask.gpu) {
        (*sessions, *seen) = (None, None);
        *sessions = Some(load(ask.gpu)?);
    }
    let found = match look(sessions.as_mut().expect("loaded"), seen, ask) {
        Ok(found) => found,
        Err(RunError::Stopped) => return Err(crate::edits::CANCELLED.to_owned()),
        Err(RunError::Failed(why))
            if sessions
                .as_ref()
                .is_some_and(|s| s.encoder.device == Device::Gpu || s.decoder.device == Device::Gpu) =>
        {
            (*sessions, *seen) = (None, None);
            let mut on_cpu = load(false)?;
            on_cpu.encoder.no_gpu = Some(why);
            let s = sessions.insert(on_cpu);
            look(s, seen, ask).map_err(|e| format!("{name} failed: {e:?}"))?
        }
        Err(RunError::Failed(why)) => {
            (*sessions, *seen) = (None, None);
            return Err(format!("{name} failed: {why}"));
        }
    };
    let s = sessions.as_ref().expect("loaded");
    let (device, no_gpu) = (s.decoder.device, s.encoder.no_gpu.clone().or_else(|| s.decoder.no_gpu.clone()));
    let rect = ask.canvas;
    let (w, h) = (rect.width() as f64, rect.height() as f64);
    let cover = |x: i64, y: i64| {
        found.coverage(((x - rect.x0) as f64 + 0.5) / w, ((y - rect.y0) as f64 + 0.5) / h, 1.0 / w, 1.0 / h)
    };
    let stop = || false;
    let mask =
        crate::memory::Admission::within(ask.measure.now(), &stop, |b| Mask::of_levels_within(&rect, &cover, b))?;
    let step = Step::Mask { mask: Arc::new(mask), combine: ask.combine, of: MaskOf::Object };
    let made = crate::memory::Admission::within(ask.measure.now(), &stop, |b| {
        opal_core::selection::with_maker_within(ask.base.as_deref(), step, b)
    })?;
    Ok((made, device, no_gpu))
}

/// What `ask` points at, found: the image encoded first, unless `seen` is of it as it is.
fn look(s: &mut Sessions, seen: &mut Option<Seen>, ask: &Ask) -> Result<opal_ai::object::Found, RunError> {
    let fresh = seen
        .as_ref()
        .is_some_and(|v| v.doc == ask.doc && v.canvas == ask.canvas && same_layers(&v.layers, &ask.layers));
    if !fresh {
        *seen = None;
        let small = opal_core::composite::downscaled(&ask.layers, &ask.canvas, crate::ai::PICTURE_SIDE, &|| false)
            .ok_or_else(|| RunError::Failed("there is nothing of the canvas to look at".into()))?;
        let embedding = opal_ai::object::encode(&mut s.encoder.session, &crate::ai::over_white(&small), &|| false)?;
        *seen = Some(Seen { doc: ask.doc, layers: ask.layers.clone(), canvas: ask.canvas, embedding });
    }
    opal_ai::object::decode(&mut s.decoder.session, &seen.as_ref().expect("encoded").embedding, &ask.prompt)
}

impl AppState {
    /// Looks after the AI Object tool, between frames: what the finder found used (once its
    /// image is free for it, not while `pointer_held`), and what each image points at now
    /// asked for (the model offered first, if it has not been downloaded).
    pub(crate) fn poll_objects(&mut self, pointer_held: bool) {
        let mut told: Vec<Told> = std::mem::take(&mut self.ai.object_told);
        if let Some(f) = &self.ai.finder {
            told.extend(f.told.try_iter());
        }
        for t in told {
            self.found(t, pointer_held);
        }
        let asking: Vec<DocId> = self
            .docs
            .iter()
            .filter(|d| d.pointing.as_ref().is_some_and(|p| p.serial > p.asked))
            .map(|d| d.id)
            .collect();
        for doc in asking {
            self.ask_object(doc);
        }
    }

    /// Asks the finder for what image `doc` points at now, or offers the model first.
    fn ask_object(&mut self, doc: DocId) {
        let model = self.model_for(Task::Object);
        let (has, offered) = (self.ai.store.has(model), self.ai.offer.is_some());
        let downloading = self.ai.download.as_ref().is_some_and(|d| std::ptr::eq(d.model, model));
        let Some(d) = self.doc_mut(doc) else { return };
        let Some(p) = d.pointing.as_mut() else { return };
        if !has {
            let awaited = p.awaits.is_some_and(|m| std::ptr::eq(m, model));
            if !awaited {
                p.awaits = Some(model);
                if !downloading {
                    self.ai.offer = Some(crate::ai::Offer { model, then: None });
                }
            } else if !offered && !downloading {
                // Declined, or its download stopped or failed: given up.
                d.pointing = None;
                d.revision += 1;
            }
            return;
        }
        p.awaits = None;
        let gpu = self.prefs.choice("ai.device") == "gpu";
        // (Small beside an image's own; checked all the same, before anything is loaded.)
        let need = if gpu { model.memory.card } else { model.memory.processor };
        if let Err(why) = crate::memory::Allowance::now().take(opal_io::memory::Need::at_once(need)) {
            if let Some(d) = self.doc_mut(doc) {
                d.pointing = None;
            }
            return self.message(MessageKind::Error, "AI Object", why);
        }
        let paths = [self.ai.store.path(&model.files[0]), self.ai.store.path(&model.files[2])];
        let d = self.doc_mut(doc).expect("found above");
        let (canvas, layers) = (d.doc().canvas.rect(), d.doc().layers.clone());
        let p = d.pointing.as_mut().expect("found above");
        let ask = Ask {
            doc,
            serial: p.serial,
            layers,
            canvas,
            prompt: p.prompt(&canvas),
            base: p.base.clone(),
            combine: p.combine,
            model,
            paths,
            gpu,
            measure: crate::memory::Measure::here(),
            answer: None,
        };
        (p.asked, p.asked_at) = (p.serial, Some(std::time::Instant::now()));
        if let Err(why) = self.send_ask(ask) {
            if let Some(d) = self.doc_mut(doc) {
                d.pointing = None;
            }
            self.message(MessageKind::Error, "AI Object", why);
        }
    }

    /// Sends `ask` to the finder, begun if it has not been.
    fn send_ask(&mut self, ask: Ask) -> Result<(), String> {
        if self.ai.finder.is_none() {
            self.ai.finder =
                Some(Finder::start(self.repaint.clone()).map_err(|e| format!("It could not be begun: {e}."))?);
        }
        let finder = self.ai.finder.as_ref().expect("begun");
        // (Its thread gone, it is begun again.)
        if let Err(mpsc::SendError(ask)) = finder.asks.send(ask) {
            self.ai.finder = None;
            return self.send_ask(ask);
        }
        Ok(())
    }

    /// Uses what the finder told: for a script's call, its answer; for the tool, the selection
    /// it made, if it is still for what is pointed at, and what is selected has not changed
    /// since (else dropped); kept for later while its image is busy or the pointer held.
    fn found(&mut self, told: Told, pointer_held: bool) {
        let Some(d) = self.doc(told.doc) else {
            if let Some(n) = told.answer {
                self.answered.push((n, Err("The image was closed before the object was found.".into())));
            }
            return;
        };
        if d.busy.is_some() || (pointer_held && told.answer.is_none()) {
            self.ai.object_told.push(told);
            return;
        }
        if let Some(n) = told.answer {
            let made = told.made.map(|(made, ..)| {
                let d = self.doc_mut(told.doc).expect("found above");
                d.set_pixel_selection(Some(made), "Select object");
                crate::api::selection_json(d)
            });
            self.answered.push((n, made));
            return;
        }
        let d = self.doc_mut(told.doc).expect("found above");
        let Some(p) = d.pointing.as_ref().filter(|p| p.serial == told.serial) else { return };
        if !p.live(d) {
            d.pointing = None;
            return;
        }
        match told.made {
            Ok((made, device, no_gpu)) => {
                d.set_pixel_selection(Some(made), "Select object");
                let now = d.pixel_selection().cloned();
                let p = d.pointing.as_mut().expect("found above");
                (p.made, p.answered) = (Some(now), told.serial);
                d.revision += 1;
                if let (Device::Cpu, Some(why)) = (device, no_gpu)
                    && self.ai.told_no_gpu.as_ref() != Some(&why)
                {
                    self.notify(format!("AI Object ran on the processor: the graphics card could not run it ({why})."));
                    self.ai.told_no_gpu = Some(why);
                }
            }
            Err(why) => {
                d.pointing = None;
                d.revision += 1;
                if why != crate::edits::CANCELLED {
                    self.message(MessageKind::Error, "AI Object", why);
                }
            }
        }
    }

    /// Selects what `points` (in it), `outside` (out of it) and `frame` (a box round it, its
    /// corners) point at in image `doc` (document pixels), combined with what is selected as
    /// `combine` says: answered as call `n` once it is found (`select_object`).
    pub(crate) fn select_object(
        &mut self,
        doc: DocId,
        points: Vec<([f64; 2], bool)>,
        frame: Option<[f64; 4]>,
        combine: Combine,
        n: u64,
    ) -> Result<(), String> {
        let model = self.model_for(Task::Object);
        let gpu = self.prefs.choice("ai.device") == "gpu";
        let paths = [self.ai.store.path(&model.files[0]), self.ai.store.path(&model.files[2])];
        let d = self.doc(doc).expect("checked by the caller");
        let canvas = d.doc().canvas.rect();
        let pointing = Pointing { points, frame, ..Pointing::begun(d, combine, None, None) };
        let ask = Ask {
            doc,
            serial: 0,
            layers: d.doc().layers.clone(),
            canvas,
            prompt: pointing.prompt(&canvas),
            base: pointing.base,
            combine,
            model,
            paths,
            gpu,
            measure: crate::memory::Measure::here(),
            answer: Some(n),
        };
        self.send_ask(ask)
    }
}

impl DocState {
    /// Ends what is pointed at with the tool, the selection kept (Enter, Esc); or, `back`,
    /// takes its last point (or else its box) back, and once nothing is left puts back what was
    /// selected before it began, if what it selected is still selected (Backspace). Whether
    /// anything was pointed at.
    pub fn end_pointing(&mut self, back: bool) -> bool {
        let Some(live) = self.pointing.as_ref().map(|p| p.live(self)) else { return false };
        let p = self.pointing.as_mut().expect("looked at");
        self.revision += 1;
        if !back {
            self.pointing = None;
            return true;
        }
        if p.points.pop().is_none() {
            p.frame = None;
        }
        p.serial += 1;
        if p.points.is_empty() && p.frame.is_none() {
            let base = p.base.clone();
            self.pointing = None;
            if live {
                self.set_pixel_selection(base.map(|b| (*b).clone()), "Select object");
            }
        }
        true
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::ai::tests::{editor, level};
    use opal_core::mask::FULL;

    /// Puts stand-ins for SAM 2.1 (opal-ai's test fixtures) where `st`'s AI Object model's
    /// files go: the encoder's and decoder's graphs, and the decoder's weights under the name
    /// its graph gives them (the catalog's weights' files are only there to be found).
    pub(crate) fn keep_fixtures(st: &AppState) {
        let model = st.model_for(Task::Object);
        let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../opal-ai/tests/fixtures");
        st.ai.store.make(model).unwrap();
        let copy = |from: &str, to: std::path::PathBuf| std::fs::copy(fixtures.join(from), to).unwrap();
        copy("object-encoder.onnx", st.ai.store.path(&model.files[0]));
        std::fs::write(st.ai.store.path(&model.files[1]), b"").unwrap();
        copy("object-decoder.onnx", st.ai.store.path(&model.files[2]));
        std::fs::write(st.ai.store.path(&model.files[3]), b"").unwrap();
        let beside = st.ai.store.path(&model.files[2]).with_file_name("object-decoder.onnx_data");
        copy("object-decoder.onnx_data", beside);
    }

    /// Looks after the tool, as between frames, until what image `doc` points at is found.
    fn until_found(st: &mut AppState, doc: DocId) {
        for _ in 0..4000 {
            st.poll_objects(false);
            let done = st.doc(doc).unwrap().pointing.as_ref().is_none_or(|p| p.asked == p.serial && !p.finding());
            if done && st.ai.object_told.is_empty() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("never found");
    }

    /// Points at `at` in the active image, as a click with the tool does, `modifiers` held.
    fn click(st: &mut AppState, at: [f64; 2], modifiers: egui::Modifiers) {
        let d = st.active_mut().unwrap();
        let live = d.pointing.as_ref().is_some_and(|p| p.live(d));
        match d.pointing.as_mut().filter(|_| live && !modifiers.shift) {
            Some(p) => {
                p.points.push((at, !modifiers.alt));
                p.serial += 1;
            }
            None => d.pointing = Some(Pointing::begun(d, combine_for(modifiers, Combine::Replace), Some(at), None)),
        }
    }

    fn steps(st: &AppState) -> Vec<(MaskOf, Combine)> {
        let s = st.active().unwrap().pixel_selection().map(|s| s.steps().to_vec()).unwrap_or_default();
        s.iter()
            .map(|s| match s {
                Step::Mask { of, combine, .. } => (*of, *combine),
                Step::Shape { combine, .. } => (MaskOf::Saved, *combine),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn a_click_selects_the_object_found_and_more_points_refine_it_till_it_ends() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        keep_fixtures(&st);
        let doc = st.active().unwrap().id;
        click(&mut st, [200.0, 150.0], egui::Modifiers::NONE);
        until_found(&mut st, doc);
        assert_eq!(steps(&st), [(MaskOf::Object, Combine::Replace)]);
        assert_eq!([level(&st, 200, 150), level(&st, 20, 20), level(&st, 380, 280)], [FULL, 0, 0]);
        assert_eq!(st.active().unwrap().history.undo_label(), Some("Select object"));
        // A point more, and one out of it: the same object refined, not another.
        click(&mut st, [150.0, 100.0], egui::Modifiers::NONE);
        until_found(&mut st, doc);
        click(&mut st, [20.0, 20.0], egui::Modifiers::ALT);
        until_found(&mut st, doc);
        assert_eq!(steps(&st), [(MaskOf::Object, Combine::Replace)]);
        let p = st.active().unwrap().pointing.as_ref().unwrap();
        assert_eq!(p.points.iter().map(|&(_, inside)| inside).collect::<Vec<_>>(), [true, true, false]);
        // Shift begins another, added.
        click(&mut st, [250.0, 200.0], egui::Modifiers::SHIFT);
        until_found(&mut st, doc);
        assert_eq!(steps(&st), [(MaskOf::Object, Combine::Replace), (MaskOf::Object, Combine::Add)]);
        // Its points taken back, one by one: once none is left, what was selected before it.
        let d = st.active_mut().unwrap();
        assert!(d.end_pointing(true));
        assert!(d.pointing.is_none(), "a point left");
        assert_eq!(steps(&st), [(MaskOf::Object, Combine::Replace)]);
        // Ended: what it selected stays, and the next click begins anew.
        click(&mut st, [200.0, 150.0], egui::Modifiers::ALT);
        until_found(&mut st, doc);
        assert_eq!(steps(&st), [(MaskOf::Object, Combine::Replace), (MaskOf::Object, Combine::Subtract)]);
        assert_eq!(level(&st, 200, 150), 0, "Alt as it began did not take the object away");
        assert!(st.active_mut().unwrap().end_pointing(false));
        assert!(st.active().unwrap().pointing.is_none());
    }

    #[test]
    fn what_is_found_after_the_selection_changed_is_dropped_and_waits_while_the_image_is_busy() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        keep_fixtures(&st);
        let doc = st.active().unwrap().id;
        click(&mut st, [200.0, 150.0], egui::Modifiers::NONE);
        st.poll_objects(false);
        // Selected otherwise meanwhile: the user's selection stays.
        let corner = opal_core::mask::Shape::rectangle(&IRect::new(0, 0, 50, 50).to_f(), false);
        let s = Selection::new(Step::Shape { shape: corner, combine: Combine::Replace });
        st.active_mut().unwrap().set_pixel_selection(Some(s), "Select");
        until_found(&mut st, doc);
        assert_eq!(st.active().unwrap().history.undo_label(), Some("Select"));
        assert!(st.active().unwrap().pointing.is_none(), "still pointing");
        // Found while the pointer is held: used once it is let go.
        click(&mut st, [200.0, 150.0], egui::Modifiers::NONE);
        for _ in 0..4000 {
            st.poll_objects(true);
            if !st.ai.object_told.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(st.active().unwrap().history.undo_label(), Some("Select"), "used under the user's hand");
        st.poll_objects(false);
        assert_eq!(st.active().unwrap().history.undo_label(), Some("Select object"));
    }

    #[test]
    fn its_model_is_offered_first_and_pointing_ends_if_declined() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        click(&mut st, [200.0, 150.0], egui::Modifiers::NONE);
        st.poll_objects(false);
        let offer = st.ai.offer.expect("not offered");
        assert_eq!(offer.model.id, "sam2.1-base-plus");
        assert!(offer.then.is_none());
        st.poll_objects(false);
        assert!(st.active().unwrap().pointing.is_some(), "given up while offered");
        st.ai.offer = None;
        st.poll_objects(false);
        assert!(st.active().unwrap().pointing.is_none(), "still pointing, declined");
        // Downloaded meanwhile (by hand, here): what is pointed at is found then.
        click(&mut st, [200.0, 150.0], egui::Modifiers::NONE);
        st.poll_objects(false);
        assert!(st.ai.offer.take().is_some());
        keep_fixtures(&st);
        let doc = st.active().unwrap().id;
        until_found(&mut st, doc);
        assert_eq!(steps(&st), [(MaskOf::Object, Combine::Replace)]);
    }

    #[test]
    fn a_script_selects_an_object_by_points_and_a_box() {
        use crate::api::Reply;
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        let ctx = egui::Context::default();
        let call = |st: &mut AppState, args: serde_json::Value| {
            st.call("select_object", &serde_json::from_value(args).unwrap(), &ctx)
        };
        let Reply::Now(Err(why)) = call(&mut st, serde_json::json!({ "points": [[200, 150]] })) else {
            panic!("not refused without its model")
        };
        assert!(why.contains("is not downloaded") && why.contains("download_model"), "{why}");
        keep_fixtures(&st);
        let Reply::Now(Err(why)) = call(&mut st, serde_json::json!({})) else {
            panic!("nothing pointed at, not refused")
        };
        assert!(why.contains("Give points"), "{why}");
        let args = serde_json::json!({ "points": [[200, 150]], "outside": [[20, 20]], "box": [[90, 40], [310, 260]] });
        let Reply::Later(n) = call(&mut st, args) else { panic!("not answered later") };
        for _ in 0..4000 {
            st.poll_objects(false);
            if st.answered.iter().any(|(m, _)| *m == n) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let (_, answer) = st.answered.iter().find(|(m, _)| *m == n).expect("never answered");
        let answer = answer.as_ref().expect("refused");
        assert_eq!(answer["steps"][0]["of"], "object", "{answer}");
        assert_eq!(level(&st, 200, 150), FULL);
    }
}
