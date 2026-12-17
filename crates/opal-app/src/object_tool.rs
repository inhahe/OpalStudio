//! The AI Object tool (design.md, *AI Object*): a click on an object selects it, as SAM 2.1
//! finds it; more clicks, in it or (Alt) out of it, and a box dragged round it, refine it, the
//! selection following each, one history state each. The model runs on a thread of its own
//! ([`Finder`]), which looks at an image once (its encoder) and then answers what is pointed at
//! (its decoder), the latest asked for each image only.

use crate::doc::{DocId, DocState};
use crate::state::{AppState, MessageKind, Target};
use eframe::egui::{self, Color32, Pos2, Response, Stroke};
use opal_ai::catalog::{Model, Task};
use opal_ai::object::{Point, Prompt};
use opal_ai::runtime::{Device, RunError};
use opal_core::document::Layer;
use opal_core::geom::IRect;
use opal_core::history::NodeId;
use opal_core::mask::{Combine, Mask};
use opal_core::selection::{MaskOf, Selection, Step};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak, mpsc};

/// A number for a change to what is pointed at, in any image, of its own: what is found for
/// one is never taken for another's (an object begun anew, its first ask still out).
fn next_serial() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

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
    /// How many points there were when the box was dragged: Backspace takes back what was
    /// pointed with in the order it came, the box among the points.
    pub frame_after: usize,
    /// The number of the last change to what is pointed at ([`next_serial`]): what is found
    /// for an earlier one is not used.
    pub serial: u64,
    /// The number last asked about, and last answered, and when it was asked.
    pub asked: u64,
    pub answered: u64,
    pub asked_at: Option<std::time::Instant>,
    /// What is selected since it last changed it (`None` until it has, then what it made,
    /// nothing if that selected nothing): while that is still what is selected, a click
    /// refines it; once something else has changed the selection, it ends.
    pub made: Option<Option<Arc<Selection>>>,
    /// The model offered for it, while the user is asked to download it, or it downloads.
    pub awaits: Option<&'static Model>,
    /// Another object begun (Shift) before what is pointed at now was found: begun once it
    /// is, so that it combines with what this one selected (with the modifiers held, and the
    /// tool's Combine, then).
    pub next: Vec<(Pointed, egui::Modifiers, Combine)>,
}

impl Pointing {
    /// What is pointed at, beginning with `pointed`, combining as `combine` with what is
    /// selected in `d` now.
    fn begun(d: &DocState, combine: Combine, pointed: Pointed) -> Pointing {
        let mut p = Pointing {
            base: d.pixel_selection().cloned(),
            combine,
            points: Vec::new(),
            frame: None,
            frame_after: 0,
            serial: next_serial(),
            asked: 0,
            answered: 0,
            asked_at: None,
            made: None,
            awaits: None,
            next: Vec::new(),
        };
        p.add(pointed);
        p
    }

    /// Adds `pointed` to what is pointed at: a point, or the box (in place of any before).
    fn add(&mut self, pointed: Pointed) {
        match pointed {
            Pointed::At(at, inside) => self.points.push((at, inside)),
            Pointed::Frame(f) => (self.frame, self.frame_after) = (Some(f), self.points.len()),
        }
        self.serial = next_serial();
    }

    /// Whether a point in the object lies outside the box: the model looks for the object
    /// inside the box alone, and the two at odds make it guess.
    fn at_odds(&self) -> bool {
        let Some([x0, y0, x1, y1]) = self.frame else { return false };
        let (xs, ys) = (x0.min(x1)..=x0.max(x1), y0.min(y1)..=y0.max(y1));
        self.points.iter().any(|&([x, y], inside)| inside && !(xs.contains(&x) && ys.contains(&y)))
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
}

/// What `points` (each in the object or not) and `frame` (a box round it, its corners) point
/// at, in document pixels, as the model takes it: in `picture` (the rectangle of the canvas it
/// looks at) from 0 to 1.
fn prompt(points: &[([f64; 2], bool)], frame: Option<[f64; 4]>, picture: &IRect) -> Prompt {
    let (w, h) = (picture.width() as f64, picture.height() as f64);
    let at = |[x, y]: [f64; 2]| [((x - picture.x0 as f64) / w) as f32, ((y - picture.y0 as f64) / h) as f32];
    Prompt {
        points: points.iter().map(|&(p, inside)| Point { at: at(p), inside }).collect(),
        frame: frame.map(|[x0, y0, x1, y1]| {
            let ([u0, v0], [u1, v1]) = (at([x0.min(x1), y0.min(y1)]), at([x0.max(x1), y0.max(y1)]));
            [u0, v0, u1, v1]
        }),
    }
}

/// What a click or a drag of the tool points with: a point (in the object, or not), or a box
/// round it (its corners), in document pixels.
#[derive(Clone, Copy, Debug)]
pub enum Pointed {
    At([f64; 2], bool),
    Frame([f64; 4]),
}

/// Points with `pointed` in `d`, `modifiers` held as the click or drag began: refines the
/// object pointed at while it is live (Alt makes a point one out of it; a box takes the place of
/// its box), unless Shift begins another (once that one has been found, if it is still being
/// looked for); else begins one, combining with what is selected as the keys say (Shift adds,
/// Alt takes away, both keep what is in both) or else as `chosen` (the tool's setting) does,
/// its first point in it whatever the keys.
///
/// A point off the canvas is not taken, and a box is cut to it (one with nothing of it left is
/// not taken). Once another object waits to begin, what follows is for that one.
pub fn point(d: &mut DocState, pointed: Pointed, modifiers: egui::Modifiers, chosen: Combine) {
    let Some(pointed) = on_canvas(pointed, &d.doc().canvas.rect()) else { return };
    // (Told once, as a point and the box come to be at odds; not again at each click after.)
    let at_odds_before = d.pointing.as_ref().is_some_and(|p| p.live(d) && p.at_odds());
    let live = d.pointing.as_ref().is_some_and(|p| p.live(d));
    let waits = |p: &Pointing| !p.next.is_empty() || (modifiers.shift && p.answered < p.serial);
    if let Some(p) = d.pointing.as_mut().filter(|p| live && waits(p)) {
        p.next.push((pointed, modifiers, chosen));
        return;
    }
    match d.pointing.as_mut().filter(|_| live && !modifiers.shift) {
        Some(p) => p.add(match pointed {
            Pointed::At(at, _) => Pointed::At(at, !modifiers.alt),
            frame => frame,
        }),
        None => {
            let combine = match (modifiers.shift, modifiers.alt) {
                (true, true) => Combine::Intersect,
                (true, false) => Combine::Add,
                (false, true) => Combine::Subtract,
                (false, false) => chosen,
            };
            let first = match pointed {
                Pointed::At(at, _) => Pointed::At(at, true),
                frame => frame,
            };
            d.pointing = Some(Pointing::begun(d, combine, first));
        }
    }
    d.revision += 1;
    if !at_odds_before && d.pointing.as_ref().is_some_and(Pointing::at_odds) {
        d.notice = Some(AT_ODDS.to_owned());
    }
}

/// What is said when a point in the object lies outside the box.
const AT_ODDS: &str = "A point is outside the box: the model looks for the object inside the box alone, and \
     guesses. Backspace takes back what you pointed with last (the box too).";

/// Below how sure of what it found the model must be for the user to be told it is unsure.
const UNSURE: f32 = 0.5;

/// What the user is told of what the model found, `sure` of it (its own score, 0 to 1): that
/// it is unsure, if it is.
fn doubt(sure: f32) -> Option<String> {
    (sure < UNSURE).then(|| {
        format!(
            "The model is not sure this is what you mean ({:.0}% sure): points that disagree, or a box that does \
             not hold them, confuse it. Backspace takes back what you pointed with last.",
            sure * 100.0
        )
    })
}

/// How many of a mask's cells (`opal_ai::object::MASK_SIDE` square) `percent` of the picture
/// is: the specks and pinholes taken away are smaller (the tool's *Clean up*).
pub(crate) fn clean_cells(percent: f64) -> usize {
    let cells = (opal_ai::object::MASK_SIDE * opal_ai::object::MASK_SIDE) as f64;
    (percent.clamp(0.0, 100.0) / 100.0 * cells).round() as usize
}

/// `pointed` as far as it is on `canvas`: a point on it, or a box cut to it (at least a pixel
/// either way); else nothing.
pub(crate) fn on_canvas(pointed: Pointed, canvas: &IRect) -> Option<Pointed> {
    let (x0, y0, x1, y1) = (canvas.x0 as f64, canvas.y0 as f64, canvas.x1 as f64, canvas.y1 as f64);
    match pointed {
        Pointed::At([x, y], _) => ((x0..x1).contains(&x) && (y0..y1).contains(&y)).then_some(pointed),
        Pointed::Frame([a, b, c, d]) => {
            let (l, r) = (a.min(c).max(x0), a.max(c).min(x1));
            let (t, bottom) = (b.min(d).max(y0), b.max(d).min(y1));
            (r - l >= 1.0 && bottom - t >= 1.0).then_some(Pointed::Frame([l, t, r, bottom]))
        }
    }
}

/// How far the pointer must go from where it was pressed for a drag to draw a box rather than
/// be taken for a click (a hand's shake, past what egui still counts as a click; or a press held
/// long), in points: no box round an object is drawn that small.
const LEAST_BOX: f32 = 12.0;

/// A drag of the tool: a box round the object, from where it began (in the image, and on the
/// screen), and the keys held then.
#[derive(Clone, Copy, Debug)]
struct FrameDrag {
    from: [f64; 2],
    at: Pos2,
    modifiers: egui::Modifiers,
}

/// Where the tool keeps the box being dragged on the canvas `response` is of.
fn frame_id(response: &Response) -> egui::Id {
    response.id.with("object-frame")
}

/// The tool on image `d`'s canvas: a click points at an object, a drag draws a box round it
/// (see [`point`]: one shorter than [`LEAST_BOX`] is a click where it began), which Esc gives
/// up; `chosen` is how a new one combines with what is selected unless keys say otherwise.
/// Ctrl+click picks a layer instead, whatever the tool.
pub fn canvas(
    ctx: &egui::Context,
    d: &mut DocState,
    response: &Response,
    to_doc: &dyn Fn(Pos2) -> [f64; 2],
    chosen: Combine,
) {
    let id = frame_id(response);
    let modifiers = ctx.input(|i| i.modifiers);
    if response.drag_stopped_by(egui::PointerButton::Primary)
        && let Some(drag) = ctx.data(|m| m.get_temp::<FrameDrag>(id))
        && let Some(p) = response.interact_pointer_pos()
    {
        let [x, y] = to_doc(p);
        let pointed = if p.distance(drag.at) < LEAST_BOX {
            Pointed::At(drag.from, true)
        } else {
            Pointed::Frame([drag.from[0], drag.from[1], x, y])
        };
        point(d, pointed, drag.modifiers, chosen);
    }
    // Let go of however it ended (here, or while the tool was not in use), or once Esc gives it
    // up (which nothing else then takes: see `OpalApp::editing_keys`).
    let dragging = ctx.data(|m| m.get_temp::<FrameDrag>(id)).is_some();
    let escaped = dragging && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    if escaped || !ctx.input(|i| i.pointer.primary_down()) {
        give_up(ctx, response);
    }
    if modifiers.command {
        return;
    }
    if response.clicked()
        && let Some(p) = response.interact_pointer_pos()
    {
        point(d, Pointed::At(to_doc(p), true), modifiers, chosen);
    }
    if response.drag_started_by(egui::PointerButton::Primary)
        && let Some(p) = ctx.input(|i| i.pointer.press_origin())
    {
        ctx.data_mut(|m| m.insert_temp(id, FrameDrag { from: to_doc(p), at: p, modifiers }));
    }
}

/// Gives up a box being dragged with the tool on the canvas `response` is of, if one is: the
/// drag ended while something else had the canvas (Space, a box opened, the image busy).
pub fn give_up(ctx: &egui::Context, response: &Response) {
    ctx.data_mut(|m| m.remove::<FrameDrag>(frame_id(response)));
}

/// The box being dragged on image `d`'s canvas with the tool, if one is: its corners.
pub fn dragged(ctx: &egui::Context, response: &Response, to_doc: &dyn Fn(Pos2) -> [f64; 2]) -> Option<[f64; 4]> {
    let drag = ctx.data(|m| m.get_temp::<FrameDrag>(frame_id(response)))?;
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
            let hint = "Enter or Esc ends this object; Backspace takes its last point back.";
            ui.label(egui::RichText::new(hint).small().color(weak));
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

/// A script's call that an ask answers: its number, the groups it is in (a script run, a
/// step), which the history state it makes joins, and the image's history state when it was
/// made (another since, the user's change stays and the call is refused).
#[derive(Clone, Debug)]
struct Call {
    n: u64,
    groups: Vec<u64>,
    from: NodeId,
}

/// What the finder is asked: what image `doc` shows (its layers and canvas), what is pointed
/// at there (points, each in the object or not, and a box round it, in document pixels), and
/// how what is found combines with `base`; the image as the user had it then, which what is
/// found waits for (see `AppState::waits_for`); and, for a script's call, the call.
struct Ask {
    doc: DocId,
    serial: u64,
    target: Target,
    layers: Vec<Arc<Layer>>,
    canvas: IRect,
    points: Vec<([f64; 2], bool)>,
    frame: Option<[f64; 4]>,
    base: Option<Arc<Selection>>,
    combine: Combine,
    model: &'static Model,
    paths: [std::path::PathBuf; 2],
    gpu: bool,
    measure: crate::memory::Measure,
    call: Option<Call>,
    /// The specks and pinholes taken away: those of fewer cells of the mask (not what is
    /// pointed at).
    clean: usize,
}

/// What the finder is sent: an ask, or to let go of the model and what it saw.
enum Message {
    Find(Box<Ask>),
    LetGo,
}

/// What the finder answers: the selection made for an ask (or why none was), where the model
/// ran, and why not on the graphics card if it was asked for; and what of the image it was
/// found in (its layers, held weakly, and canvas).
pub struct Told {
    doc: DocId,
    serial: u64,
    target: Target,
    made: Result<(Selection, Device, Option<String>, f32), String>,
    call: Option<Call>,
    layers: Vec<Weak<Layer>>,
    canvas: IRect,
}

/// The AI Object tool's model, on a thread of its own: asked, it answers once it has found
/// what was pointed at (each image's latest ask; every script's).
pub struct Finder {
    asks: mpsc::Sender<Message>,
    told: mpsc::Receiver<Told>,
    /// The model it was last asked to run, and whether on the graphics card if it can: what it
    /// may hold loaded (what it is told to let go of).
    pub holds: Option<(&'static str, bool)>,
    /// How many asks it has not answered yet.
    out: usize,
}

/// What the finder has looked at: an image's layers (weakly, so as not to keep a closed
/// image's pixels: compared by where they are, which their being held weakly keeps theirs)
/// and canvas, the rectangle of the canvas it looked at, and what the encoder made of that
/// (looked at again once they change).
struct Seen {
    doc: DocId,
    layers: Vec<Weak<Layer>>,
    canvas: IRect,
    rect: IRect,
    embedding: opal_ai::object::Embedding,
}

impl Seen {
    /// Whether it is of `ask`'s image as it is (its layers and canvas).
    fn of(&self, ask: &Ask) -> bool {
        self.doc == ask.doc && self.canvas == ask.canvas && same_layers(&self.layers, &ask.layers)
    }
}

/// How many pictures the finder keeps what the encoder made of (`Seen`, 16 MB each): the
/// canvas, where an object pointed at with points alone is first found, and the squares round
/// two objects, where they are found again.
const SEEN_KEPT: usize = 3;

impl Finder {
    /// A finder, its thread begun; `repaint` is asked for a frame when it answers.
    fn start(repaint: egui::Context) -> Result<Finder, String> {
        let (asks, asked) = mpsc::channel::<Message>();
        let (tell, told) = mpsc::channel();
        std::thread::Builder::new()
            .name("ai-object".into())
            .spawn(move || {
                let (mut kept, mut seen): (Option<crate::ai::Kept>, Vec<Seen>) = (None, Vec::new());
                loop {
                    let first = match asked.recv_timeout(crate::ai::KEEP_LOADED) {
                        Ok(m) => m,
                        // Idle a while, it lets go of the model and what it saw.
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            (kept, seen) = (None, Vec::new());
                            match asked.recv() {
                                Ok(m) => m,
                                Err(_) => return,
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    };
                    let mut asks = Vec::new();
                    for m in std::iter::once(first).chain(asked.try_iter()) {
                        match m {
                            Message::Find(ask) => asks.push(ask),
                            Message::LetGo => (kept, seen) = (None, Vec::new()),
                        }
                    }
                    // Of the tool's, each image's latest only; every script's.
                    let latest = |i: usize, a: &Ask| {
                        a.call.is_some() || !asks[i + 1..].iter().any(|b| b.call.is_none() && b.doc == a.doc)
                    };
                    let answered: Vec<usize> = (0..asks.len()).filter(|&i| latest(i, &asks[i])).collect();
                    for i in answered {
                        let ask = &asks[i];
                        // A panic is an answer too (a script waits for one), the model let go of.
                        let found =
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| find(&mut kept, &mut seen, ask)));
                        let made = found.unwrap_or_else(|panic| {
                            (kept, seen) = (None, Vec::new());
                            Err(format!("This went wrong: {}.", crate::background::panic_message(&*panic)))
                        });
                        let told = Told {
                            doc: ask.doc,
                            serial: ask.serial,
                            target: ask.target,
                            made,
                            call: ask.call.clone(),
                            layers: ask.layers.iter().map(Arc::downgrade).collect(),
                            canvas: ask.canvas,
                        };
                        if tell.send(told).is_err() {
                            return;
                        }
                        repaint.request_repaint();
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Finder { asks, told, holds: None, out: 0 })
    }

    /// Whether it has been asked anything it has not answered yet.
    pub fn busy(&self) -> bool {
        self.out > 0
    }

    /// Has it let go of the model it holds loaded, and what it saw (once it has answered what
    /// it was asked before).
    pub fn let_go(&mut self) {
        if self.holds.take().is_some() {
            let _ = self.asks.send(Message::LetGo);
        }
    }
}

/// The selection `ask` makes: what it points at found (the model loaded into `kept`, and the
/// picture encoded into `seen`, if they are not: see `ai::run_kept`, which checks the memory a
/// model takes before loading it, and tries a run the card failed again on the processor), its
/// specks and pinholes taken away, made a mask over the rectangle of the canvas it was found in
/// ([`look`]), combined with its base; and how sure the model is of it.
fn find(
    kept: &mut Option<crate::ai::Kept>,
    seen: &mut Vec<Seen>,
    ask: &Ask,
) -> Result<(Selection, Device, Option<String>, f32), String> {
    let ((found, rect), device, no_gpu) =
        crate::ai::run_kept(kept, ask.model, &ask.paths, ask.gpu, ask.measure, |s, fresh| {
            // (Just loaded: what the encoder made before is not of these sessions.)
            if fresh {
                seen.clear();
            }
            look(s, seen, ask)
        })?;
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
    Ok((made, device, no_gpu, found.score))
}

/// Whether `seen` is of `layers` (an image's as they are).
fn same_layers(seen: &[Weak<Layer>], layers: &[Arc<Layer>]) -> bool {
    seen.len() == layers.len() && seen.iter().zip(layers).all(|(w, a)| std::ptr::eq(w.as_ptr(), Arc::as_ptr(a)))
}

/// How much of what surrounds what is pointed at the model is shown with it, on each side: a
/// share of the longer side of what it looks round (the box and points, and the object as far
/// as it is known).
const MARGIN: f64 = 0.25;

/// The least side, in pixels, of the square of the canvas the model is shown round what is
/// pointed at: its mask has `opal_ai::object::MASK_SIDE` cells across, so a smaller square
/// would show nothing more of the object's edge, only less of what surrounds it.
const LEAST_SIDE: f64 = opal_ai::object::MASK_SIDE as f64;

/// How much smaller than the canvas's longer side that square must be for the model to be
/// shown it rather than the whole canvas: else it would see the object little larger.
const WORTH: f64 = 2.0 / 3.0;

/// The rectangle of `canvas` the model is shown to find an object in `region` (what is
/// pointed at, and the object as far as it is known: its corners, in document pixels): a
/// square round it, with [`MARGIN`] on each side and at least [`LEAST_SIDE`] across, so that a
/// small object in a large picture is seen at the model's full resolution with some of what
/// surrounds it (and not stretched, the model's picture being square), moved to lie on the
/// canvas and cut to it where the canvas is narrower; the whole canvas if that square would
/// not be smaller than it by [`WORTH`].
fn picture_for(region: [f64; 4], canvas: &IRect) -> IRect {
    let [x0, y0, x1, y1] = region;
    let side = ((x1 - x0).max(y1 - y0) * (1.0 + 2.0 * MARGIN)).max(LEAST_SIDE).ceil();
    if side > canvas.width().max(canvas.height()) as f64 * WORTH {
        return *canvas;
    }
    // Centered on the region along one axis, from `c0` to `c1` of the canvas.
    let along = |lo: f64, hi: f64, c0: i64, c1: i64| {
        let len = (side as i64).min(c1 - c0);
        let start = ((lo + hi - len as f64) / 2.0).round() as i64;
        let start = start.clamp(c0, c1 - len);
        (start, start + len)
    };
    let ((ax, bx), (ay, by)) = (along(x0, x1, canvas.x0, canvas.x1), along(y0, y1, canvas.y0, canvas.y1));
    IRect::new(ax, ay, bx, by)
}

/// The corners of the box round `points` and `frame` (document pixels), and round `also`.
fn round_all(points: &[([f64; 2], bool)], frame: Option<[f64; 4]>, also: Option<[f64; 4]>) -> [f64; 4] {
    let corners = points
        .iter()
        .map(|&(p, _)| [p[0], p[1], p[0], p[1]])
        .chain(frame.map(|[a, b, c, d]| [a.min(c), b.min(d), a.max(c), b.max(d)]))
        .chain(also);
    corners.fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |[a, b, c, d], [e, f, g, h]| {
        [a.min(e), b.min(f), c.max(g), d.max(h)]
    })
}

/// What `ask` points at, found by its model's sessions `s` (its encoder and decoder), its
/// specks and pinholes taken away, and the rectangle of the canvas it was found in: a square
/// round the box and points ([`picture_for`]); with points alone, which say nothing of how far
/// the object goes, round them and the object as the model finds it over the whole canvas
/// first, the box round that given to the model with the points. Each picture is encoded once, unless `seen` holds it as the image is; and a square
/// looked at before that still holds what is wanted is looked at again rather than another,
/// so that the tool's clicks refining an object need no encoding.
fn look(
    s: &mut [opal_ai::runtime::Loaded],
    seen: &mut Vec<Seen>,
    ask: &Ask,
) -> Result<(opal_ai::object::Found, IRect), RunError> {
    let canvas = ask.canvas;
    // With points alone, the object as far as the whole canvas shows it.
    let (mut whole, mut known) = (None, None);
    if ask.frame.is_none() {
        let found = found_in(s, seen, ask, canvas, None)?;
        let (w, h) = (canvas.width() as f64, canvas.height() as f64);
        known = found.bounds().map(|[u0, v0, u1, v1]| {
            let (x, y) = (canvas.x0 as f64, canvas.y0 as f64);
            [x + u0 * w, y + v0 * h, x + u1 * w, y + v1 * h]
        });
        whole = Some(found);
    }
    let region = round_all(&ask.points, ask.frame, known);
    let wanted = picture_for(region, &canvas);
    let picture = if wanted == canvas { canvas } else { kept_square(seen, ask, region, wanted).unwrap_or(wanted) };
    // Looked at closely, points alone are taken among more that surrounds them (a figure's
    // shirt and trousers, the bushes behind): the box round the object found over the canvas
    // (a cell of that mask wider each way, its edge being that coarse) keeps the model to it.
    // Round the points in it too (on a thin part the canvas showed too coarsely to find), and
    // within the picture.
    let frame = ask.frame.or_else(|| {
        let cells = opal_ai::object::MASK_SIDE as f64;
        let (cw, ch) = (canvas.width() as f64 / cells, canvas.height() as f64 / cells);
        let inside: Vec<([f64; 2], bool)> = ask.points.iter().copied().filter(|&(_, inside)| inside).collect();
        let [x0, y0, x1, y1] = round_all(&inside, None, Some(known?));
        let (px0, py0, px1, py1) = (picture.x0 as f64, picture.y0 as f64, picture.x1 as f64, picture.y1 as f64);
        Some([(x0 - cw).max(px0), (y0 - ch).max(py0), (x1 + cw).min(px1), (y1 + ch).min(py1)])
    });
    match whole {
        Some(found) if picture == canvas => Ok((found, canvas)),
        _ => Ok((found_in(s, seen, ask, picture, frame)?, picture)),
    }
}

/// What `ask`'s points and `frame` point at in rectangle `picture` of its image, found by the
/// model's sessions `s` (`picture` encoded unless `seen` holds it), its specks and pinholes
/// taken away.
fn found_in(
    s: &mut [opal_ai::runtime::Loaded],
    seen: &mut Vec<Seen>,
    ask: &Ask,
    picture: IRect,
    frame: Option<[f64; 4]>,
) -> Result<opal_ai::object::Found, RunError> {
    let (encoder, decoder) = s.split_at_mut(1);
    let embedding = embedding(&mut encoder[0], seen, ask, picture)?;
    let prompt = prompt(&ask.points, frame, &picture);
    Ok(opal_ai::object::decode(&mut decoder[0].session, embedding, &prompt)?.cleaned(ask.clean, &prompt))
}

/// A square of the canvas `seen` holds of `ask`'s image as it is, if one holds `region` with at
/// least half the margin [`picture_for`] would give it (none past the canvas's edge, where the
/// square stops too), and is at most twice as large across as `wanted` (the square it would
/// give): looked at again in its place.
fn kept_square(seen: &[Seen], ask: &Ask, region: [f64; 4], wanted: IRect) -> Option<IRect> {
    let [x0, y0, x1, y1] = region;
    let room = (x1 - x0).max(y1 - y0) * MARGIN / 2.0;
    let c = ask.canvas;
    let holds = |r: &IRect| {
        (r.x0 as f64 <= x0 - room || r.x0 <= c.x0)
            && (r.y0 as f64 <= y0 - room || r.y0 <= c.y0)
            && (x1 + room <= r.x1 as f64 || r.x1 >= c.x1)
            && (y1 + room <= r.y1 as f64 || r.y1 >= c.y1)
            && r.x0 as f64 <= x0
            && r.y0 as f64 <= y0
            && x1 <= r.x1 as f64
            && y1 <= r.y1 as f64
    };
    let small = |r: &IRect| r.width() <= 2 * wanted.width() && r.height() <= 2 * wanted.height();
    seen.iter().filter(|v| v.of(ask) && v.rect != c).map(|v| v.rect).find(|r| holds(r) && small(r))
}

/// What the encoder (its session, `encoder`) makes of rectangle `rect` of `ask`'s image: what `seen` holds of
/// it, if it is of the image as it is; else made, and kept there in place of what was looked at
/// longest ago (at most [`SEEN_KEPT`] kept).
fn embedding<'a>(
    encoder: &mut opal_ai::runtime::Loaded,
    seen: &'a mut Vec<Seen>,
    ask: &Ask,
    rect: IRect,
) -> Result<&'a opal_ai::object::Embedding, RunError> {
    let held = |v: &Seen| v.of(ask) && v.rect == rect;
    match seen.iter().position(held) {
        // (The latest last.)
        Some(i) => {
            let v = seen.remove(i);
            seen.push(v);
        }
        None => {
            let small = opal_core::composite::downscaled(&ask.layers, &rect, crate::ai::PICTURE_SIDE, &|| false)
                .ok_or_else(|| RunError::Failed("there is nothing of the canvas to look at".into()))?;
            let embedding = opal_ai::object::encode(&mut encoder.session, &crate::ai::over_white(&small), &|| false)?;
            let layers = ask.layers.iter().map(Arc::downgrade).collect();
            // Of another image, or of this one as it was: no use again.
            seen.retain(|v| v.of(ask));
            if seen.len() >= SEEN_KEPT {
                seen.remove(0);
            }
            seen.push(Seen { doc: ask.doc, layers, canvas: ask.canvas, rect, embedding });
        }
    }
    Ok(&seen.last().expect("kept above").embedding)
}

impl AppState {
    /// Looks after the AI Object tool, between frames: what is pointed at that is no longer
    /// live (something else changed the selection) ended; what the finder found used (once its
    /// image is free for it, see `waits_for`, and not while `pointer_held`); and what each
    /// image points at now asked for (the model offered first, if it has not been downloaded).
    pub(crate) fn poll_objects(&mut self, pointer_held: bool) {
        for d in &mut self.docs {
            if d.pointing.as_ref().is_some_and(|p| !p.live(d)) {
                d.pointing = None;
                d.revision += 1;
            }
        }
        let mut told: Vec<Told> = std::mem::take(&mut self.ai.object_told);
        if let Some(f) = &mut self.ai.finder {
            let came: Vec<Told> = f.told.try_iter().collect();
            f.out = f.out.saturating_sub(came.len());
            told.extend(came);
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
        let (model, gpu) = (self.model_for(Task::Object), crate::ai::on_card(&self.prefs));
        let (has, offered) = (self.ai.store.has(model), self.ai.offer.is_some());
        let downloading = self.ai.download.as_ref().is_some_and(|d| std::ptr::eq(d.model, model));
        let Some(d) = self.doc_mut(doc) else { return };
        let Some(p) = d.pointing.as_mut() else { return };
        if !has {
            let awaited = p.awaits.is_some_and(|m| std::ptr::eq(m, model));
            if !awaited {
                p.awaits = Some(model);
                if downloading {
                    // (One a script began: the user is told how it ends, now that it is theirs too.)
                    self.download_model(model, None);
                } else {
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
        let (points, frame) = (p.points.clone(), p.frame);
        let ask = self.ask(doc, model, gpu, &points, frame, None);
        let Some(p) = self.doc_mut(doc).and_then(|d| d.pointing.as_mut()) else { return };
        (p.asked, p.asked_at) = (p.serial, Some(std::time::Instant::now()));
        if let Err(why) = ask {
            if let Some(d) = self.doc_mut(doc) {
                d.pointing = None;
            }
            self.message(MessageKind::Error, "AI Object", why);
        }
    }

    /// Asks the finder, begun if it has not been, for what `points` and `frame` point at in
    /// image `doc` with `model` (on the graphics card if it can, when `gpu`), for the tool's
    /// pointing there, or for a script's `call`.
    fn ask(
        &mut self,
        doc: DocId,
        model: &'static Model,
        gpu: bool,
        points: &[([f64; 2], bool)],
        frame: Option<[f64; 4]>,
        call: Option<(u64, Combine, Option<f64>)>,
    ) -> Result<(), String> {
        let measure = crate::memory::Measure::here();
        // (A call's clean-up, if it gives one; else the tool's.)
        let clean = call.and_then(|(_, _, clean)| clean);
        let target = self.target_now(Some(doc));
        let d = self.doc(doc).expect("checked by the caller");
        let canvas = d.doc().canvas.rect();
        let (serial, base, combine, call) = match (call, d.pointing.as_ref()) {
            (Some((n, combine, _)), _) => {
                let call = Call { n, groups: d.groups.clone(), from: d.history.current() };
                (0, d.pixel_selection().cloned(), combine, Some(call))
            }
            (None, Some(p)) => (p.serial, p.base.clone(), p.combine, None),
            (None, None) => return Err("Nothing is pointed at.".into()),
        };
        let ask = Ask {
            doc,
            serial,
            target,
            layers: d.doc().layers.clone(),
            canvas,
            points: points.to_vec(),
            frame,
            base,
            combine,
            model,
            paths: [self.ai.store.path(&model.files[0]), self.ai.store.path(&model.files[2])],
            gpu,
            measure,
            call,
            clean: clean_cells(
                clean.unwrap_or_else(|| self.tool_settings(crate::tools::ToolId::Object).f64("object.clean")),
            ),
        };
        if self.ai.finder.is_none() {
            let finder = Finder::start(self.repaint.clone()).map_err(|e| format!("It could not be begun: {e}."))?;
            self.ai.finder = Some(finder);
        }
        let finder = self.ai.finder.as_mut().expect("begun");
        (finder.holds, finder.out) = (Some((model.id, gpu)), finder.out + 1);
        // (Its thread gone, it is begun again.)
        if let Err(mpsc::SendError(Message::Find(ask))) = finder.asks.send(Message::Find(Box::new(ask))) {
            self.ai.finder = None;
            let mut finder = Finder::start(self.repaint.clone()).map_err(|e| format!("It could not be begun: {e}."))?;
            (finder.holds, finder.out) = (Some((model.id, gpu)), 1);
            let _ = finder.asks.send(Message::Find(ask));
            self.ai.finder = Some(finder);
        }
        Ok(())
    }

    /// Uses what the finder told: for a script's call, its answer (the selection made, as one
    /// history state joining the call's groups; refused if the image changed since); for the
    /// tool, the selection it made, if it is still for what is pointed at, and what is selected
    /// has not changed since (else dropped), and was found in the image as it is (else asked
    /// again). Kept for later while the image is not free for it (see `waits_for`) or the
    /// pointer is held (an edit in progress, which would be committed under it). Made selecting
    /// nothing, the status bar says so (`select_made`).
    fn found(&mut self, told: Told, pointer_held: bool) {
        let Some(d) = self.doc(told.doc) else {
            if let Some(c) = told.call {
                self.answered.push((c.n, Err("The image was closed before the object was found.".into())));
            }
            return;
        };
        if d.busy.is_some() || self.waits_for(&told.target).is_some() || pointer_held {
            self.ai.object_told.push(told);
            return;
        }
        let d = self.doc_mut(told.doc).expect("found above");
        if let Some(c) = told.call {
            let answer = match told.made {
                Ok(_) if d.history.current() != c.from => {
                    Err("The image was changed while this was being worked out, so it was not applied.".to_owned())
                }
                Ok((made, _, _, sure)) => {
                    let mine = std::mem::replace(&mut d.groups, c.groups);
                    d.select_made(made, "Select object");
                    d.groups = mine;
                    let mut answer = crate::api::selection_json(d);
                    answer["sure"] = serde_json::json!(sure);
                    Ok(answer)
                }
                Err(why) => Err(format!("select_object: {why}")),
            };
            self.answered.push((c.n, answer));
            return;
        }
        let Some(p) = d.pointing.as_ref().filter(|p| p.serial == told.serial) else { return };
        if !p.live(d) {
            d.pointing = None;
            return;
        }
        // Found in the image as it was (an undo, a turn of the image, since): asked again.
        let now = &d.doc();
        if told.canvas != now.canvas.rect() || !same_layers(&told.layers, &now.layers) {
            d.pointing.as_mut().expect("found above").asked = 0;
            return;
        }
        let next = d.pointing.as_mut().map(|p| std::mem::take(&mut p.next)).unwrap_or_default();
        match told.made {
            Ok((made, device, no_gpu, sure)) => {
                let at_odds = d.pointing.as_ref().is_some_and(Pointing::at_odds);
                d.select_made(made, "Select object");
                // The model unsure: said, after what is said already (nothing selected); not
                // when a point outside the box, which was told, is why.
                if !at_odds && let Some(doubt) = doubt(sure) {
                    d.notice = Some(match d.notice.take() {
                        Some(first) => format!("{first} {doubt}"),
                        None => doubt,
                    });
                }
                let now = d.pixel_selection().cloned();
                let p = d.pointing.as_mut().expect("found above");
                (p.made, p.answered) = (Some(now), told.serial);
                d.revision += 1;
                // Another object begun meanwhile: begun now, over what this one selected.
                for (pointed, modifiers, chosen) in next {
                    point(d, pointed, modifiers, chosen);
                }
                self.tell_ran_on_processor("AI Object", device, no_gpu);
            }
            Err(why) => {
                d.pointing = None;
                d.revision += 1;
                for (pointed, modifiers, chosen) in next {
                    point(d, pointed, modifiers, chosen);
                }
                if why != crate::edits::CANCELLED {
                    self.message(MessageKind::Error, "AI Object", why);
                }
            }
        }
    }

    /// Selects what `points` (each in it or not) and `frame` (a box round it, its corners)
    /// point at in image `doc` (document pixels), combined with what is selected as `combine`
    /// says: answered as call `n` once it is found (`select_object`); or why it was not asked.
    pub(crate) fn select_object(
        &mut self,
        doc: DocId,
        points: Vec<([f64; 2], bool)>,
        frame: Option<[f64; 4]>,
        combine: Combine,
        n: u64,
        clean: Option<f64>,
    ) -> Result<(), String> {
        let (model, gpu) = (self.model_for(Task::Object), crate::ai::on_card(&self.prefs));
        self.ask(doc, model, gpu, &points, frame, Some((n, combine, clean)))
    }
}

impl DocState {
    /// Ends what is pointed at with the tool, the selection kept (Enter, Esc); or, `back`,
    /// takes its last point (or else its box) back, and once nothing is left puts back what was
    /// selected before it began (Backspace). Whether anything live was pointed at.
    pub fn end_pointing(&mut self, back: bool) -> bool {
        if !self.pointing.as_ref().is_some_and(|p| p.live(self)) {
            return false;
        }
        let p = self.pointing.as_mut().expect("looked at");
        self.revision += 1;
        if !back {
            self.pointing = None;
            return true;
        }
        // (What waits to begin is the last pointed with.)
        if p.next.pop().is_some() {
            return true;
        }
        if p.frame.is_some() && p.frame_after == p.points.len() {
            p.frame = None;
        } else {
            p.points.pop();
        }
        p.serial = next_serial();
        if p.points.is_empty() && p.frame.is_none() {
            let base = p.base.clone();
            self.pointing = None;
            self.set_pixel_selection(base.map(|b| (*b).clone()), "Select object");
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
        point(st.active_mut().unwrap(), Pointed::At(at, true), modifiers, Combine::Replace);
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
    fn backspace_takes_back_what_was_pointed_with_last_and_a_point_outside_the_box_is_told() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        keep_fixtures(&st);
        let doc = st.active().unwrap().id;
        let none = egui::Modifiers::NONE;
        click(&mut st, [200.0, 150.0], none);
        until_found(&mut st, doc);
        // A box round the white: nothing at odds; then a point in the object outside it: told.
        point(st.active_mut().unwrap(), Pointed::Frame([90.0, 40.0, 310.0, 260.0]), none, Combine::Replace);
        until_found(&mut st, doc);
        assert!(st.active().unwrap().notice.is_none(), "{:?}", st.active().unwrap().notice);
        click(&mut st, [20.0, 20.0], none);
        let said = st.active().unwrap().notice.clone().unwrap_or_default();
        assert!(said.contains("outside the box"), "{said}");
        until_found(&mut st, doc);
        // Told once: another point outside the box says nothing more (taken back after).
        st.active_mut().unwrap().notice = None;
        click(&mut st, [25.0, 20.0], none);
        assert!(st.active().unwrap().notice.is_none(), "{:?}", st.active().unwrap().notice);
        until_found(&mut st, doc);
        st.active_mut().unwrap().end_pointing(true);
        // Backspace: the point, then the box, then the first point.
        let left = |st: &AppState| st.active().unwrap().pointing.as_ref().map(|p| (p.points.len(), p.frame.is_some()));
        assert_eq!(left(&st), Some((2, true)));
        st.active_mut().unwrap().end_pointing(true);
        assert_eq!(left(&st), Some((1, true)));
        st.active_mut().unwrap().end_pointing(true);
        assert_eq!(left(&st), Some((1, false)));
        // What is selected is shown while the tool points at it, whatever the preference.
        let d = st.active().unwrap();
        assert_eq!(crate::canvas::overlay_shown(None, 0.5, crate::tools::ToolId::Object, d), Some(0.5));
        assert_eq!(crate::canvas::overlay_shown(None, 0.5, crate::tools::ToolId::Select, d), None);
    }

    #[test]
    fn the_user_is_told_when_the_model_is_unsure_and_clean_up_is_a_share_of_the_picture() {
        assert!(doubt(0.986).is_none());
        let said = doubt(0.149).expect("not told");
        assert!(said.contains("15% sure"), "{said}");
        assert_eq!((clean_cells(0.1), clean_cells(0.0)), (66, 0));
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
        // Found while the pointer is held: used once it is let go. (What was found for the first
        // may come meanwhile, held back too, and is not taken for this one's.)
        click(&mut st, [200.0, 150.0], egui::Modifiers::NONE);
        let serial = st.active().unwrap().pointing.as_ref().unwrap().serial;
        for _ in 0..4000 {
            st.poll_objects(true);
            if st.ai.object_told.iter().any(|t| t.serial == serial) {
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
        assert!(answer["sure"].as_f64().is_some_and(|s| (0.0..=1.0).contains(&s)), "{answer}");
        assert_eq!(level(&st, 200, 150), FULL);
    }

    #[test]
    fn the_model_is_shown_a_square_round_a_small_object_and_the_canvas_round_a_large_one() {
        let canvas = IRect::new(0, 0, 4000, 3000);
        // A figure 160 × 490: a square half as large again as its height, centered on it.
        assert_eq!(picture_for([2000.0, 1700.0, 2160.0, 2190.0], &canvas), IRect::new(1713, 1578, 2448, 2313));
        // Something small in a corner: the least square, moved onto the canvas.
        assert_eq!(picture_for([3950.0, 10.0, 3990.0, 50.0], &canvas), IRect::new(3744, 0, 4000, 256));
        // Something large: the canvas.
        assert_eq!(picture_for([500.0, 500.0, 3500.0, 2500.0], &canvas), canvas);
        // A canvas narrower than the square: cut to it.
        let wide = IRect::new(0, 0, 6000, 1000);
        assert_eq!(picture_for([100.0, 100.0, 500.0, 900.0], &wide), IRect::new(0, 0, 1200, 1000));
        assert_eq!(round_all(&[([5.0, 7.0], true)], Some([9.0, 1.0, 3.0, 2.0]), None), [3.0, 1.0, 9.0, 7.0]);
    }

    #[test]
    fn a_small_object_s_thin_parts_are_found_in_a_large_picture() {
        // 2048 × 1536, black but for a square of 40 pixels with an arm 3 wide and 40 long rising
        // from it. Seen whole at the model's 1024, each of its mask's cells would be 8 × 6 of
        // the image's pixels, which the arm is lost in.
        let white = |x: u32, y: u32| {
            ((1500..1540).contains(&x) && (1000..1040).contains(&y))
                || ((1518..1521).contains(&x) && (960..1000).contains(&y))
        };
        let dir = tempfile::tempdir().unwrap();
        let mut st = crate::ai::tests::editor_of(dir.path(), false, 2048, 1536, &white);
        keep_fixtures(&st);
        let doc = st.active().unwrap().id;
        let found = |st: &AppState| {
            [(1519, 975), (1520, 1020), (1530, 975), (1600, 1100), (100, 100)].map(|(x, y)| level(st, x, y))
        };
        // A script's box round it.
        let ctx = egui::Context::default();
        let args = serde_json::json!({ "box": [[1490, 950], [1550, 1050]] });
        let crate::api::Reply::Later(n) = st.call("select_object", &serde_json::from_value(args).unwrap(), &ctx) else {
            panic!("not answered later")
        };
        for _ in 0..4000 {
            st.poll_objects(false);
            if st.answered.iter().any(|(m, _)| *m == n) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(st.answered.iter().any(|(m, r)| *m == n && r.is_ok()), "{:?}", st.answered);
        assert_eq!(found(&st), [FULL, FULL, 0, 0, 0], "the arm, the square, beside the arm, round it, far off");
        // The tool's click on the square, which says nothing of how far it goes: found over the
        // whole picture first, then in a square round it.
        st.active_mut().unwrap().set_pixel_selection(None, "Deselect");
        click(&mut st, [1520.0, 1020.0], egui::Modifiers::NONE);
        until_found(&mut st, doc);
        assert_eq!(found(&st), [FULL, FULL, 0, 0, 0], "the arm, the square, beside the arm, round it, far off");
    }

    #[test]
    fn a_square_looked_at_before_the_canvas_changed_is_not_looked_at_again() {
        // A square object on a 2048 × 1536 canvas, found by a box; then the canvas cropped
        // through it (the layers kept as they are): found again by the same box, the square
        // looked at is of the canvas as it is, so nothing past its edge is selected.
        let white = |x: u32, y: u32| (1500..1540).contains(&x) && (1000..1040).contains(&y);
        let dir = tempfile::tempdir().unwrap();
        let mut st = crate::ai::tests::editor_of(dir.path(), false, 2048, 1536, &white);
        keep_fixtures(&st);
        let ctx = egui::Context::default();
        let select = |st: &mut AppState| {
            let args = serde_json::json!({ "box": [[1490, 950], [1520, 1050]] });
            let crate::api::Reply::Later(n) = st.call("select_object", &serde_json::from_value(args).unwrap(), &ctx)
            else {
                panic!("not answered later")
            };
            for _ in 0..4000 {
                st.poll_objects(false);
                if let Some(i) = st.answered.iter().position(|(m, _)| *m == n) {
                    return st.answered.remove(i).1.expect("refused");
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("never answered")
        };
        select(&mut st);
        let crop = serde_json::json!({ "x": 0, "y": 0, "width": 1520, "height": 1536 });
        assert!(matches!(st.call("crop", &serde_json::from_value(crop).unwrap(), &ctx), crate::api::Reply::Now(Ok(_))));
        let answer = select(&mut st);
        let right = answer["bounds"][0].as_i64().unwrap() + answer["bounds"][2].as_i64().unwrap();
        assert!(right <= 1520, "selected past the canvas's edge: {answer}");
    }

    /// Looks after the tool until what the finder found for `serial` is held back (or used).
    fn until_told(st: &mut AppState, serial: u64, pointer_held: bool) {
        for _ in 0..4000 {
            st.poll_objects(pointer_held);
            let answered = st.active().unwrap().pointing.as_ref().is_some_and(|p| p.answered >= serial);
            if answered || st.ai.object_told.iter().any(|t| t.serial == serial) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("never told");
    }

    #[test]
    fn what_is_found_waits_while_a_dialog_is_open_and_keys_act_only_on_what_is_live() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        keep_fixtures(&st);
        click(&mut st, [200.0, 150.0], egui::Modifiers::NONE);
        st.poll_objects(false);
        // A dialog opened after the click: what is found waits for it.
        st.message(MessageKind::Info, "Something", "said");
        let serial = st.active().unwrap().pointing.as_ref().unwrap().serial;
        until_told(&mut st, serial, false);
        st.poll_objects(false);
        assert_eq!(st.active().unwrap().pixel_selection().map(|s| s.steps().len()), None, "used under a dialog");
        st.messages.clear();
        st.poll_objects(false);
        assert_eq!(steps(&st), [(MaskOf::Object, Combine::Replace)]);
        // Something else changes the selection: the object pointed at is no longer live, and
        // Esc, Enter and Backspace are not its.
        st.active_mut().unwrap().set_pixel_selection(None, "Deselect");
        assert!(!st.active_mut().unwrap().end_pointing(false), "Esc ended what was no longer live");
        st.poll_objects(false);
        assert!(st.active().unwrap().pointing.is_none(), "kept though no longer live");
    }

    #[test]
    fn another_object_begun_before_the_first_is_found_adds_to_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        keep_fixtures(&st);
        let doc = st.active().unwrap().id;
        click(&mut st, [200.0, 150.0], egui::Modifiers::NONE);
        st.poll_objects(false);
        // Shift+click before the first is found: waits for it.
        click(&mut st, [150.0, 100.0], egui::Modifiers::SHIFT);
        assert_eq!(st.active().unwrap().pointing.as_ref().unwrap().next.len(), 1);
        until_found(&mut st, doc);
        until_found(&mut st, doc);
        assert_eq!(steps(&st), [(MaskOf::Object, Combine::Replace), (MaskOf::Object, Combine::Add)]);
    }

    #[test]
    fn a_script_s_object_joins_its_call_s_step_and_is_refused_if_the_image_changed_meanwhile() {
        use crate::api::Reply;
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        keep_fixtures(&st);
        let ctx = egui::Context::default();
        let states = st.active().unwrap().history.nodes().count();
        let call = |st: &mut AppState| {
            let args = serde_json::from_value(serde_json::json!({ "points": [[200, 150]] })).unwrap();
            match st.call_from(&[7], true, "select_object", &args, &ctx) {
                Reply::Later(n) => n,
                Reply::Now(r) => panic!("answered at once: {r:?}"),
            }
        };
        let answer = |st: &mut AppState, n: u64| {
            for _ in 0..4000 {
                st.poll_objects(false);
                if let Some(i) = st.answered.iter().position(|(m, _)| *m == n) {
                    return st.answered.remove(i).1;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("never answered");
        };
        let n = call(&mut st);
        answer(&mut st, n).expect("refused");
        st.group_ended(7, "Script: run", false);
        let d = st.active().unwrap();
        assert_eq!(d.history.undo_label(), Some("Script: run"), "not the run's");
        assert_eq!(d.history.nodes().count(), states + 1);
        // The user deselects while it is found: theirs stays.
        let n = call(&mut st);
        st.active_mut().unwrap().set_pixel_selection(None, "Deselect");
        let why = answer(&mut st, n).expect_err("applied over the user's change");
        assert!(why.contains("was changed"), "{why}");
        assert_eq!(st.active().unwrap().history.undo_label(), Some("Deselect"));
    }

    #[test]
    fn the_finder_lets_go_of_a_model_no_longer_chosen_or_deleted_and_is_not_refused_memory_it_holds() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        keep_fixtures(&st);
        let doc = st.active().unwrap().id;
        click(&mut st, [200.0, 150.0], egui::Modifiers::NONE);
        until_found(&mut st, doc);
        let model = st.model_for(Task::Object);
        let holds = |st: &AppState| st.ai.finder.as_ref().and_then(|f| f.holds);
        assert_eq!(holds(&st).map(|(id, _)| id), Some(model.id));
        // Held: a click more needs no more memory than what is found takes.
        {
            let _short = crate::memory::testing::pretend_free(Some(model.memory.card / 10));
            click(&mut st, [150.0, 100.0], egui::Modifiers::NONE);
            until_found(&mut st, doc);
        }
        assert!(st.messages.is_empty(), "refused: {:?}", st.messages.front().map(|m| &m.body));
        // Another chosen: let go of.
        st.prefs.set("ai.object_model", crate::settings::Value::Choice("sam2.1-tiny".into()));
        st.poll_models(false);
        assert_eq!(holds(&st), None, "still held, another chosen");
        // Deleted: let go of.
        keep_fixtures(&st);
        click(&mut st, [200.0, 150.0], egui::Modifiers::SHIFT);
        until_found(&mut st, doc);
        let tiny = st.model_for(Task::Object);
        assert_eq!(holds(&st).map(|(id, _)| id), Some(tiny.id));
        st.delete_model(tiny);
        assert_eq!(holds(&st), None, "still held, deleted");
    }

    #[test]
    fn a_closed_image_s_layers_are_not_kept_by_the_finder() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        keep_fixtures(&st);
        let doc = st.active().unwrap().id;
        click(&mut st, [200.0, 150.0], egui::Modifiers::NONE);
        until_found(&mut st, doc);
        let layers: Vec<Weak<Layer>> = st.active().unwrap().doc().layers.iter().map(Arc::downgrade).collect();
        st.close_now(doc);
        assert!(layers.iter().all(|l| l.upgrade().is_none()), "a closed image's layers kept");
    }

    #[test]
    fn what_is_found_waits_for_the_pointer_and_is_asked_again_once_the_image_changed() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        keep_fixtures(&st);
        let doc = st.active().unwrap().id;
        click(&mut st, [200.0, 150.0], egui::Modifiers::NONE);
        st.poll_objects(false);
        assert!(st.work_under_way(), "finding is not work under way");
        // The image changes (a layer added) before what was found is used: asked again.
        let d = st.active_mut().unwrap();
        let _ = d.apply("Add", |doc, made| {
            let layer = Layer::new_raster(made.layer(), made.object(), "More", opal_core::raster::RasterImage::new());
            doc.insert(opal_core::document::Position { parent: None, index: 0 }, layer).map_err(|_| ())
        });
        let serial = st.active().unwrap().pointing.as_ref().unwrap().serial;
        until_told(&mut st, serial, true);
        st.poll_objects(false);
        assert_eq!(st.active().unwrap().history.undo_label(), Some("Add"), "used, found in the image as it was");
        until_found(&mut st, doc);
        assert_eq!(st.active().unwrap().history.undo_label(), Some("Select object"));
        assert!(!st.work_under_way(), "still work under way");
        // A script's answer waits for the pointer too.
        let args = serde_json::from_value(serde_json::json!({ "points": [[200, 150]], "combine": "add" })).unwrap();
        let crate::api::Reply::Later(n) = st.call("select_object", &args, &egui::Context::default()) else {
            panic!("not answered later")
        };
        for _ in 0..4000 {
            st.poll_objects(true);
            if st.ai.object_told.iter().any(|t| t.call.as_ref().is_some_and(|c| c.n == n)) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!st.answered.iter().any(|(m, _)| *m == n), "used under the user's hand");
        st.poll_objects(false);
        assert!(st.answered.iter().any(|(m, _)| *m == n), "not used once the pointer was let go");
    }

    #[test]
    fn points_off_the_canvas_are_not_taken_and_a_box_is_cut_to_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        keep_fixtures(&st);
        click(&mut st, [-20.0, 150.0], egui::Modifiers::NONE);
        assert!(st.active().unwrap().pointing.is_none(), "a point off the canvas taken");
        let d = st.active_mut().unwrap();
        point(d, Pointed::Frame([-50.0, -50.0, 200.0, 500.0]), egui::Modifiers::NONE, Combine::Replace);
        assert_eq!(d.pointing.as_ref().unwrap().frame, Some([0.0, 0.0, 200.0, 300.0]));
        point(d, Pointed::Frame([500.0, 10.0, 600.0, 20.0]), egui::Modifiers::NONE, Combine::Replace);
        assert_eq!(d.pointing.as_ref().unwrap().frame, Some([0.0, 0.0, 200.0, 300.0]), "a box off the canvas taken");
        let args = serde_json::from_value(serde_json::json!({ "points": [[500, 20]] })).unwrap();
        let crate::api::Reply::Now(Err(why)) = st.call("select_object", &args, &egui::Context::default()) else {
            panic!("a point off the canvas not refused")
        };
        assert!(why.contains("off the canvas"), "{why}");
    }

    #[test]
    fn what_is_pointed_at_after_another_object_waits_goes_to_that_one_and_nothing_selected_is_said() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        keep_fixtures(&st);
        let doc = st.active().unwrap().id;
        click(&mut st, [200.0, 150.0], egui::Modifiers::NONE);
        st.poll_objects(false);
        click(&mut st, [150.0, 100.0], egui::Modifiers::SHIFT);
        click(&mut st, [160.0, 110.0], egui::Modifiers::NONE);
        assert_eq!(st.active().unwrap().pointing.as_ref().unwrap().points.len(), 1, "the first refined");
        // Backspace takes back the last pointed with, the click waiting.
        assert!(st.active_mut().unwrap().end_pointing(true));
        assert_eq!(st.active().unwrap().pointing.as_ref().unwrap().next.len(), 1);
        click(&mut st, [160.0, 110.0], egui::Modifiers::NONE);
        until_found(&mut st, doc);
        let p = st.active().unwrap().pointing.as_ref().unwrap();
        assert_eq!(p.points.len(), 2, "the second's points: {:?}", p.points);
        until_found(&mut st, doc);
        assert_eq!(steps(&st), [(MaskOf::Object, Combine::Replace), (MaskOf::Object, Combine::Add)]);
        // Nothing left selected: said.
        st.active_mut().unwrap().end_pointing(false);
        st.active_mut().unwrap().set_pixel_selection(None, "Deselect");
        click(&mut st, [200.0, 150.0], egui::Modifiers::ALT);
        until_found(&mut st, doc);
        assert!(st.active().unwrap().pixel_selection().is_none());
        assert!(st.active().unwrap().notice.is_some(), "nothing selected, and nothing said");
    }

    #[test]
    fn the_memory_a_model_takes_is_checked_when_the_finder_loads_it_whatever_the_interface_thinks_it_holds() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        keep_fixtures(&st);
        let doc = st.active().unwrap().id;
        click(&mut st, [200.0, 150.0], egui::Modifiers::NONE);
        until_found(&mut st, doc);
        // The finder lets go of it of itself (idle a while), the interface still thinking it
        // holds it.
        let f = st.ai.finder.as_ref().unwrap();
        f.asks.send(Message::LetGo).unwrap();
        assert!(f.holds.is_some());
        {
            // (Enough for what is found, not for the model.)
            let _short = crate::memory::testing::pretend_free(Some(100_000_000));
            st.active_mut().unwrap().end_pointing(false);
            click(&mut st, [200.0, 150.0], egui::Modifiers::NONE);
            until_found(&mut st, doc);
        }
        let said = st.messages.pop_front().map(|m| m.body).unwrap_or_default();
        assert!(said.contains("would need"), "loaded without its memory: {said:?}");
    }

    #[test]
    fn a_click_waiting_on_a_download_a_script_began_is_told_how_it_ends() {
        let dir = tempfile::tempdir().unwrap();
        let mut st = editor(dir.path(), false);
        // A server of something else than the model: the download fails.
        crate::ai::tests::serve_bytes(&mut st, b"not a model".to_vec(), 4);
        let args = serde_json::from_value(serde_json::json!({ "model": "sam2.1-base-plus" })).unwrap();
        let crate::api::Reply::Later(_) = st.call("download_model", &args, &egui::Context::default()) else {
            panic!("not answered later")
        };
        click(&mut st, [200.0, 150.0], egui::Modifiers::NONE);
        st.poll_objects(false);
        assert!(st.ai.offer.is_none(), "offered while it downloads");
        crate::ai::tests::until_downloaded(&mut st);
        assert!(!st.messages.is_empty(), "the user not told the download failed");
    }
}
