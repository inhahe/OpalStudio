//! The application's state, and the actions commands run.

use crate::clipboard::Clipboard;
use crate::commands::{Cmd, availability};
use crate::doc::{DocId, DocState};
use crate::file_dialog::{FileAsk, Picks, Purpose};
use crate::image_ops::{ResizeCanvas, ResizeImage, RotateBy, Turn};
use crate::prefs::PREFS;
use crate::settings::{Settings, Value};
use crate::theme::{self, Palette, Scheme};
use crate::tools::{self, ToolId};
use crate::writer::{Failure, Then, Written};
use eframe::egui;
use opal_core::document::{Document, IdGen, Layer, LayerId, Position};
use opal_core::geom::IRect;
use opal_core::history::History;
use opal_core::raster::RasterImage;
use opal_core::tile::pixel_from_f32;
use opal_io::image_files::{self, ExportFormat};
use opal_io::native;
use serde_json::json;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MessageKind {
    Info,
    Warning,
    Error,
}

/// Something to tell the user in a dialog.
#[derive(Clone, Debug)]
pub struct Message {
    pub kind: MessageKind,
    pub title: String,
    pub body: String,
}

/// A question about unsaved changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Confirm {
    /// Closing one document.
    Close(DocId),
    /// Quitting with these documents unsaved.
    Exit(Vec<DocId>),
}

/// Images without a file to be saved (by "Save all" or "Save all to folder…" in the quit
/// question, or "Save" in the close question; see [`AppState::save_all`]): asked where one at
/// a time, each made the active image as its Save As dialog opens, under the run's note naming
/// it, so that the window shows the image the dialog asks about; or, `into_folder`, saved all
/// into one folder asked for once, under the run's note saying so. Once it ends, however it
/// ends, the user is given back the images they had in front.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveRun {
    /// The images still to ask about, the one being asked about first.
    pub left: VecDeque<DocId>,
    /// How many have been asked about already.
    pub asked: usize,
    /// What follows each save once it is written (into a folder, the folder's count instead:
    /// that run is the quit question's, whose saves nothing follows).
    pub then: Then,
    /// Whether to quit once all have been asked about and every write is done. A Cancel in
    /// a dialog ends the run, and so the quit; a write that fails or is cancelled meanwhile
    /// ends the quit only.
    pub quit: bool,
    /// Whether the images are saved into one folder, asked for once, each under a name of its
    /// own (see [`AppState::files_in_folder`]), rather than asked about one at a time.
    pub into_folder: bool,
    /// The image the user was on when the run began.
    pub was_on: Option<DocId>,
    /// The images in front then (each its tabs' front tab).
    pub was_shown: Vec<DocId>,
}

/// Saves into one folder ("Save all to folder…"), counted as they are done, so that once the
/// last is, how many were saved there is said.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderSave {
    /// The number their writes are followed by (`Then::IntoFolder`).
    pub id: u64,
    pub folder: PathBuf,
    /// How many writes were started, and how many were written.
    pub of: usize,
    pub saved: usize,
    /// Why each of those done and not written was not (failed or cancelled), to be said
    /// together once all are done: once `saved` and these make `of`.
    pub failed: Vec<String>,
}

/// The title of the dialog asking for the folder to save `n` images into, and of the save run's
/// note while it is open.
pub fn folder_title(n: usize) -> String {
    format!("Save {n} {} to Folder", if n == 1 { "Image" } else { "Images" })
}

impl SaveRun {
    /// The place of the image being asked about among those of the run, and how many there
    /// are: `(2, 3)` for "2 of 3".
    pub fn place(&self) -> (usize, usize) {
        (self.asked + 1, self.asked + self.left.len())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Background {
    White,
    Transparent,
}

/// The New Image dialog's fields.
#[derive(Clone, Debug)]
pub struct NewImage {
    pub width: u32,
    pub height: u32,
    pub background: Background,
    /// Pixels per inch.
    pub resolution: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportKind {
    Png,
    Jpeg,
}

/// The Export dialog's fields.
#[derive(Clone, Debug)]
pub struct ExportDialog {
    pub doc: DocId,
    pub kind: ExportKind,
    /// The size to export at, the canvas's to begin with.
    pub width: u32,
    pub height: u32,
    pub keep_aspect: bool,
}

/// What the ribbon remembers between frames.
#[derive(Clone, Debug, Default)]
pub struct RibbonState {
    pub tab: usize,
    pub search: String,
    pub focus_search: bool,
    pub search_selected: usize,
    pub keytips: Keytips,
    /// The command whose button the pointer is over (for F1).
    pub hovered: Option<Cmd>,
    /// The tool whose button the pointer is over (for F1).
    pub hovered_tool: Option<ToolId>,
    /// The help topic of the group whose button or label the pointer is over (for F1).
    pub hovered_group: Option<(usize, usize)>,
}

/// Keytip mode: letters shown on the ribbon after pressing Alt.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub enum Keytips {
    #[default]
    Off,
    /// Letters on the tabs.
    Tabs,
    /// Letters on the buttons of tab `n`.
    Buttons(usize),
}

/// Where the help window is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum HelpTopic {
    Start,
    /// Tab and group index into `RIBBON`.
    Group(usize, usize),
    Tools,
    Shortcuts,
    /// A box's exact numbers: its position and size, what x and y measure, and Align.
    BoxNumbers,
}

#[derive(Clone, Debug, Default)]
pub struct GpuStatus {
    pub adapter: String,
    pub backend: String,
    /// Bytes in use by this process, and the budget the system gives it.
    pub memory: Option<(u64, u64)>,
    pub textures: usize,
}

pub struct AppState {
    pub docs: Vec<DocState>,
    /// The document the panels and commands act on: the one last used.
    pub active_doc: Option<DocId>,
    next_doc: u64,
    untitled: u32,
    /// The tool chosen: changed by [`AppState::set_tool`].
    tool: ToolId,
    pub tool_settings: HashMap<ToolId, Settings>,
    /// Named sets of tool settings, per tool.
    pub presets: HashMap<ToolId, BTreeMap<String, BTreeMap<String, Value>>>,
    /// The name being typed for a new preset of the chosen tool's settings (let go when
    /// another is chosen).
    pub preset_name: Option<String>,
    pub prefs: Settings,
    pub palette: Palette,
    pub ribbon: RibbonState,
    /// Whether the fields for a box's exact position and size are open beside the transform
    /// or crop box (see `box_fields`).
    pub box_numbers: bool,
    /// Whether this editor has no window (`--headless`, or the one `--mcp` starts): what
    /// would be told in a dialog is printed or answered instead, and nothing waits for one.
    pub windowless: bool,
    /// Commands to run once this frame's UI is done.
    pub queue: Vec<Cmd>,
    /// Documents whose tab must be created.
    pub opened: Vec<DocId>,
    /// The document made active by a command (opened, closed onto, shown again) whose tab must
    /// be brought to the front, so the panels never act on a document that is not on screen;
    /// or those a save run gives back, in turn, the one made active last.
    pub reveal: Vec<DocId>,
    pub messages: VecDeque<Message>,
    /// The last number given an API call answered once its write is done.
    pub next_answer: u64,
    /// The answers to such calls whose writes have finished, by number, until taken.
    pub answered: Vec<(u64, Result<serde_json::Value, String>)>,
    /// The answers being made off this thread for such calls (`image`, `pixels`), by
    /// number: where each will come.
    pub made: Vec<(u64, std::sync::mpsc::Receiver<Result<crate::api::Made, String>>)>,
    /// The shared memory holding pixels a call asked for, by name, until the caller releases
    /// it, and since when.
    pub shared_out: HashMap<String, (crate::shared_memory::Mapping, std::time::Instant)>,
    /// Changes made ready off this thread for such calls (`put_pixels`), by number, waiting
    /// for the user not to be busy to be made.
    pub finishing: VecDeque<(u64, crate::api::Finish)>,
    /// Whether the window should come to the front (a file was handed to it to open).
    pub raise_window: bool,
    /// Scripts run from the editor, and what they printed.
    pub console: crate::console::Console,
    /// What was entered lately in each field remembered by name (see
    /// `NumberField::remember`), the latest first: kept with the settings.
    pub field_entries: std::collections::BTreeMap<String, Vec<String>>,
    /// The connection file of this editor's server, which scripts it runs connect through;
    /// `None` while it serves none (another editor does).
    pub scripts_file: Option<PathBuf>,
    /// Why this editor serves no scripts though no other does (its connection could not be
    /// opened), if that is why.
    pub scripts_unserved: Option<String>,
    /// Whether the Console panel should come to the front (a script was started).
    pub show_console: bool,
    /// Whether the Info panel should come to the front (the Color Sampler tool chosen).
    pub show_info: bool,
    /// The colors the painting tools paint with, primary and secondary (linear, not
    /// premultiplied); see `paint_tool`.
    pub colors: [opal_core::tile::PixelF32; 2],
    /// Which of them the color picker is open on, if it is, and the hue, saturation and value
    /// it shows (the hue kept through greys); see `color_picker`.
    pub picking: Option<usize>,
    pub picker_hsv: [f32; 3],
    /// Whether scripts shut out should be let in again (the user started one).
    pub let_scripts_in: bool,
    /// Whether Connect an Assistant is open.
    pub assistant_open: bool,
    /// MCP over HTTP while it is served: the port, and the token clients give.
    pub mcp_http: Option<(u16, String)>,
    /// Whether that token should be replaced (clients given it are then refused).
    pub renew_mcp_token: bool,
    /// Why MCP over HTTP is not served though the preference asks for it, if it could not
    /// be; and whether to try again.
    pub mcp_http_trouble: Option<String>,
    pub retry_mcp_http: bool,
    /// The copies on their way to the clipboard, in the order they were started.
    pub copying: VecDeque<crate::paste::Copying>,
    pub confirm: Option<Confirm>,
    /// Images being asked where to save, one at a time or into one folder, after a question
    /// about unsaved changes was answered "Save" (see [`SaveRun`]).
    pub save_run: Option<SaveRun>,
    /// Saves into a folder under way, and the number the next is given (see [`FolderSave`]).
    pub folder_saves: Vec<FolderSave>,
    next_folder_save: u64,
    pub new_image: Option<NewImage>,
    pub last_new: NewImage,
    pub export: Option<ExportDialog>,
    /// File Info, while it is open.
    pub file_info: Option<crate::file_info::FileInfo>,
    /// File Info's templates, by name.
    pub metadata_templates: std::collections::BTreeMap<String, crate::file_info::Template>,
    /// The format last exported to, offered first next time.
    pub last_export: ExportKind,
    pub prefs_open: bool,
    pub prefs_section: usize,
    pub about_open: bool,
    pub gallery_open: bool,
    pub gallery: crate::gallery::Gallery,
    pub help: Option<HelpTopic>,
    /// A layer being renamed in the Layers panel: its document, the layer, the text so far.
    pub renaming: Option<(DocId, LayerId, String)>,
    pub reset_panels: bool,
    /// The images' panes to be tiled (true) or put back in tabs, as asked (see `compare`).
    pub arrange_images: Option<bool>,
    /// Images opened as references, to be pinned beside the others once their panes exist,
    /// each with the image active when it was asked for.
    pub pin: Vec<(DocId, Option<DocId>)>,
    /// Whether the images shown take the active one's zoom and place as it moves (Lock
    /// Views), and whether they are to now (Match Zoom and Location).
    pub lock_views: bool,
    pub match_views: bool,
    /// The images whose panes are in front, as the panel tree has them (each frame, whatever
    /// the screen mode).
    pub shown: Vec<DocId>,
    /// Set when the window may close (unsaved changes were dealt with).
    pub exit_confirmed: bool,
    pub exit_requested: bool,
    /// Saves and exports, written off the interface thread.
    pub writer: crate::writer::Writer,
    /// Files another editor handed on to this one (`server::hand_to_running`) before the
    /// user asked to quit, still to be opened then: opened if the quit does not go ahead (once
    /// the user is free), else handed to an editor started for them as this one ends
    /// (`OpalApp::on_exit`), with any still waiting then.
    pub handed_on: Vec<PathBuf>,
    /// The system's file dialog asked for or open, if one is (see `file_dialog`).
    pub file_dialog: Option<crate::file_dialog::FileDialog>,
    /// For tests, in place of the system's file dialogs (see `file_dialog::testing`): each
    /// asked for; the files they answer with, in turn; and whether one with none left to
    /// answer stays open (else it is cancelled).
    #[cfg(test)]
    pub(crate) file_asked: Vec<crate::file_dialog::FileAsk>,
    #[cfg(test)]
    pub(crate) file_answers: VecDeque<PathBuf>,
    #[cfg(test)]
    pub(crate) hold_file_dialogs: bool,
    /// Quitting waits for files being written ("Save all" in the quit question, or quitting
    /// while they were) and for an edit under way: it goes ahead when they are done, unless a
    /// write fails.
    pub exit_after_work: bool,
    /// Documents to ask about closing once the question on screen is answered.
    pub close_queue: VecDeque<DocId>,
    /// When settings last changed and have not been written to disk yet.
    pub settings_changed: Option<Instant>,
    /// The image under the pointer, and the pixel of it, set by its canvas during the frame
    /// (another image's than the active one's, where several are shown).
    pub cursor_canvas: Option<(DocId, i64, i64)>,
    /// The position the status bar and the Info panel show: last frame's `cursor_canvas`
    /// (they are laid out before the canvas reports this frame's).
    pub cursor_shown: Option<(DocId, i64, i64)>,
    /// Whether a mouse button pressed on an image is held, set by the canvas during the frame.
    pub canvas_held_now: bool,
    /// Last frame's `canvas_held_now`, which the keys (handled before the canvas is drawn) go
    /// by: while it holds, those that would change the image do nothing.
    pub canvas_held: bool,
    pub gpu: GpuStatus,
    pub clipboard: Box<dyn Clipboard>,
    /// A short note for the status bar, and when it was given (it fades after a while: see
    /// [`notice_shown`]).
    pub notice: Option<(String, Instant)>,
    /// The notes given, the latest last ([`NOTICES_KEPT`] of them), each with the time of day
    /// it was given: the status bar's list of them, for one missed.
    pub notices: std::collections::VecDeque<(String, String)>,
    pub resize_image: Option<ResizeImage>,
    pub resize_canvas: Option<ResizeCanvas>,
    pub rotate_by: Option<RotateBy>,
    /// The Trim dialog, while it is open; and what it was last given.
    pub trim: Option<crate::image_ops::Trim>,
    pub last_trim: crate::image_ops::Trim,
    /// The Defringe dialog's width (pixels), while it is open; and what it was last given.
    pub defringe: Option<f64>,
    pub last_defringe: f64,
    /// The Save Selection and Load Selection dialogs, while open.
    pub save_selection: Option<crate::select::SaveSelection>,
    pub load_selection: Option<crate::select::LoadSelection>,
    /// The Grow or Shrink, or Feather, dialog, while open.
    pub modifying: Option<crate::select::Modifying>,
    /// Files dropped on the window and not yet opened, first dropped first (see
    /// [`open_dropped`](Self::open_dropped)).
    pub dropped: VecDeque<PathBuf>,
    /// The window's, which work done elsewhere asks for a frame when it ends (one of its own,
    /// which asks no one, with no window).
    pub repaint: egui::Context,
    /// How the window shows the image (F cycles through them).
    pub screen: ScreenMode,
    /// The script's call being carried out, while one is.
    pub calling: Option<crate::api::Calling>,
    /// The thread the modifier dialogs' previews are worked out on, the latest only: the
    /// editor's own, as its dialogs are (a job given replaces one waiting).
    pub previews: crate::background::LatestJob,
    /// How long an edit is waited for as it begins (see `edits::WAITED_FOR`).
    pub edit_wait: std::time::Duration,
    pub thumbs: crate::thumbs::Thumbnails,
    /// A paste waiting for the clipboard to be read.
    pub reading: Option<Reading>,
    /// Files being read for Open, Place or Open as Layers, or waiting to be used, in the order
    /// asked for (see `opening`).
    pub file_readings: Vec<crate::opening::FileReading>,
    /// The memory images' tiles may take before going to disk, as last given to the store.
    tile_budget: Option<u64>,
    /// The memory this computer has, if known.
    memory_total: Option<u64>,
    /// Whether tiles failing to go to disk has been said.
    told_store_trouble: bool,
    /// The models: those downloaded, one offered or being downloaded, the one loaded.
    pub ai: crate::ai::Ai,
}

/// How long the status bar shows a notice at least.
pub const NOTICE_SHOWN: std::time::Duration = std::time::Duration::from_secs(6);

/// How long the status bar shows notice `text`: [`NOTICE_SHOWN`], or a long one long enough to
/// read (two seconds and a third of one a word), half a minute at most.
pub fn notice_shown(text: &str) -> std::time::Duration {
    let words = text.split_whitespace().count() as u64;
    std::time::Duration::from_millis((2000 + words * 330).clamp(NOTICE_SHOWN.as_millis() as u64, 30_000))
}

/// How many notes the status bar's list keeps.
pub const NOTICES_KEPT: usize = 30;

/// A paste whose clipboard reading runs on a worker thread.
pub struct Reading {
    pub rx: std::sync::mpsc::Receiver<crate::clipboard::ReadResult>,
    /// What the reading gave, once it has come back (at once, for a copy made here), while
    /// the paste waits to be placed.
    pub result: Option<crate::clipboard::ReadResult>,
    pub in_place: bool,
    /// The document it goes to: the one active when it was asked for, as it was then.
    pub target: Target,
    /// The status-bar notice this paste put up, taken down when it is placed.
    pub notice: String,
    /// The API call the paste answers once it is placed, if it was one's.
    pub answer: Option<PasteAnswer>,
}

/// The image what is asked for now goes into later (a paste, files read), as the user had it
/// then: its transform box (its session's serial), and its crop box. A box opened (or a crop
/// box changed) since is the user's newer work, which what goes in waits for rather than
/// ending it (see [`AppState::waits_for`]).
#[derive(Clone, Copy, Debug)]
pub struct Target {
    /// The image; none, a new one.
    pub id: Option<DocId>,
    box_then: Option<u64>,
    crop_then: Option<crate::edit_box::EditBox>,
}

impl AppState {
    /// Image `id` (none: a new one) as the user has it now (see [`Target`]).
    pub(crate) fn target_now(&self, id: Option<DocId>) -> Target {
        let d = id.and_then(|t| self.doc(t));
        Target {
            id,
            box_then: d.and_then(|d| d.transform.as_ref()).map(|s| s.serial),
            crop_then: d.and_then(|d| d.held_crop()),
        }
    }

    /// What something going into `target` must wait for, if anything: a dialog closing, the
    /// edit under way on the image finishing, a box the user opened (or a crop box changed)
    /// since it was asked for.
    pub(crate) fn waits_for(&self, target: &Target) -> Option<&'static str> {
        if self.dialog_open() {
            return Some("the dialog closes");
        }
        let d = target.id.and_then(|t| self.doc(t))?;
        if d.busy.is_some() {
            Some("the edit under way on the image finishes")
        } else if d.transform.as_ref().is_some_and(|s| Some(s.serial) != target.box_then) {
            Some("the transform box closes")
        } else if d.held_crop().is_some() && d.held_crop() != target.crop_then {
            Some("you crop or leave the Crop tool")
        } else {
            None
        }
    }
}

/// An API call a paste or a placed file answers: its number, where it puts the box, whether
/// it goes into the active layer, the layer it goes by in place of the active one if the call
/// named one (drawn into, or its new layer put above), and the call's groups (a script run, a
/// step), which its history state joins.
pub struct PasteAnswer {
    pub n: u64,
    pub place: crate::api::BoxArgs,
    pub into_active: bool,
    pub layer: Option<opal_core::document::LayerId>,
    pub groups: Vec<u64>,
}

impl AppState {
    /// The tool chosen.
    pub fn tool(&self) -> ToolId {
        self.tool
    }

    /// Chooses `tool`; a preset's name being typed for another is let go.
    pub fn set_tool(&mut self, tool: ToolId) {
        if tool != self.tool {
            self.preset_name = None;
            // What it places shows there.
            self.show_info |= tool == ToolId::ColorSampler;
            // What the AI Object tool points at ends with it (what it selected stays).
            if self.tool == ToolId::Object {
                for d in &mut self.docs {
                    d.end_pointing(false);
                }
            }
        }
        self.tool = tool;
    }

    pub fn new() -> AppState {
        let mut tool_settings = HashMap::new();
        for t in ToolId::ALL {
            tool_settings.insert(t, Settings::new(t.info().settings));
        }
        AppState {
            docs: Vec::new(),
            active_doc: None,
            next_doc: 1,
            untitled: 0,
            tool: ToolId::Hand,
            tool_settings,
            presets: HashMap::new(),
            preset_name: None,
            prefs: Settings::new(PREFS),
            palette: theme::palette(Scheme::Dark),
            ribbon: RibbonState::default(),
            queue: Vec::new(),
            opened: Vec::new(),
            reveal: Vec::new(),
            messages: VecDeque::new(),
            next_answer: 0,
            answered: Vec::new(),
            made: Vec::new(),
            shared_out: HashMap::new(),
            finishing: VecDeque::new(),
            raise_window: false,
            console: crate::console::Console::default(),
            field_entries: std::collections::BTreeMap::new(),
            scripts_file: None,
            show_console: false,
            show_info: false,
            colors: crate::paint_tool::DEFAULT_COLORS,
            picking: None,
            picker_hsv: [0.0, 0.0, 0.0],
            scripts_unserved: None,
            let_scripts_in: false,
            assistant_open: false,
            mcp_http: None,
            renew_mcp_token: false,
            mcp_http_trouble: None,
            retry_mcp_http: false,
            copying: VecDeque::new(),
            confirm: None,
            save_run: None,
            folder_saves: Vec::new(),
            next_folder_save: 0,
            box_numbers: false,
            windowless: false,
            new_image: None,
            last_new: NewImage {
                width: 1920,
                height: 1080,
                background: Background::White,
                resolution: opal_core::units::DEFAULT_PPI,
            },
            export: None,
            file_info: None,
            metadata_templates: std::collections::BTreeMap::new(),
            last_export: ExportKind::Png,
            prefs_open: false,
            prefs_section: 0,
            about_open: false,
            gallery_open: false,
            gallery: crate::gallery::Gallery::default(),
            help: None,
            renaming: None,
            reset_panels: false,
            arrange_images: None,
            pin: Vec::new(),
            lock_views: false,
            match_views: false,
            shown: Vec::new(),
            exit_confirmed: false,
            exit_requested: false,
            writer: crate::writer::Writer::default(),
            handed_on: Vec::new(),
            file_dialog: None,
            #[cfg(test)]
            file_asked: Vec::new(),
            #[cfg(test)]
            file_answers: VecDeque::new(),
            #[cfg(test)]
            hold_file_dialogs: false,
            exit_after_work: false,
            close_queue: VecDeque::new(),
            settings_changed: None,
            cursor_canvas: None,
            cursor_shown: None,
            canvas_held_now: false,
            canvas_held: false,
            gpu: GpuStatus::default(),
            // Tests never touch the real clipboard.
            #[cfg(not(test))]
            clipboard: Box::new(crate::clipboard::SystemClipboard::default()),
            #[cfg(test)]
            clipboard: Box::new(crate::clipboard::TestClipboard::default()),
            notice: None,
            notices: std::collections::VecDeque::new(),
            resize_image: None,
            resize_canvas: None,
            rotate_by: None,
            trim: None,
            last_trim: crate::image_ops::Trim::default(),
            defringe: None,
            last_defringe: 1.0,
            save_selection: None,
            load_selection: None,
            modifying: None,
            dropped: VecDeque::new(),
            repaint: egui::Context::default(),
            screen: ScreenMode::Standard,
            calling: None,
            previews: crate::background::LatestJob::new("selection previews"),
            edit_wait: crate::edits::WAITED_FOR,
            thumbs: Default::default(),
            reading: None,
            file_readings: Vec::new(),
            tile_budget: None,
            memory_total: crate::memory::total(),
            told_store_trouble: false,
            // (Tests download nowhere but a folder of their own, which none makes unless it
            // puts a model there.)
            ai: crate::ai::Ai::new(if cfg!(test) {
                std::env::temp_dir().join(format!("opal-test-models-{}", std::process::id()))
            } else {
                crate::ai::models_dir()
            }),
        }
    }

    /// Shows `text` in the status bar for a while (see [`notice_shown`]), and keeps it in the
    /// list of notes given (the same note again, once, at its latest time).
    pub fn notify(&mut self, text: impl Into<String>) {
        let text = text.into();
        let at = crate::clock::now().0.rsplit(' ').next().unwrap_or_default().to_owned();
        if self.notices.back().is_some_and(|(last, _)| *last == text) {
            self.notices.pop_back();
        }
        self.notices.push_back((text.clone(), at));
        while self.notices.len() > NOTICES_KEPT {
            self.notices.pop_front();
        }
        self.notice = Some((text, Instant::now()));
    }

    /// Whether the status bar shows no notice now.
    pub fn notice_free(&self) -> bool {
        self.notice.as_ref().is_none_or(|(text, at)| at.elapsed() >= notice_shown(text))
    }

    /// Whether work that a call will be answered with once it is done is under way: a
    /// write, a copy, a paste or files being read, an answer being made off this thread, a
    /// change made ready waiting to be made, an object being found (the AI Object tool's
    /// model's), or an answer made and not yet passed on.
    pub fn work_under_way(&self) -> bool {
        !self.answered.is_empty()
            || self.ai.finding()
            || self.writer.busy()
            || self.reading.is_some()
            || self.reading_files()
            || !self.copying.is_empty()
            || !self.made.is_empty()
            || !self.finishing.is_empty()
            || self.editing()
    }

    /// Whether a dialog is open, so keys and the canvas belong to it: one of the editor's, a
    /// save run, or one of the system's file dialogs. Meanwhile nothing but the save run makes
    /// another image the active one (what would, waits). With no window, none is ever shown,
    /// nor waited for.
    pub fn dialog_open(&self) -> bool {
        !self.windowless
            && (self.confirm.is_some()
                || !self.messages.is_empty()
                || self.new_image.is_some()
                || self.export.is_some()
                || self.resize_image.is_some()
                || self.resize_canvas.is_some()
                || self.rotate_by.is_some()
                || self.trim.is_some()
                || self.defringe.is_some()
                || self.save_selection.is_some()
                || self.load_selection.is_some()
                || self.modifying.is_some()
                || self.file_info.is_some()
                || self.ai.offer.is_some()
                || self.save_run.is_some()
                || self.file_dialog.is_some())
    }

    /// Whether the user has asked to quit: the quit goes ahead once what it waits for is done
    /// (writes, an edit, the save run's dialogs, a question or dialog on screen answered first),
    /// unless something stops it. Meanwhile files another instance would hand on are refused,
    /// for it to open them itself, and scripts' calls too.
    pub fn quitting(&self) -> bool {
        self.exit_confirmed
            || self.exit_requested
            || self.exit_after_work
            || self.save_run.as_ref().is_some_and(|r| r.quit)
    }

    /// The color scheme in use: the chosen one, or the system's when following it.
    pub fn scheme(&self, ctx: &egui::Context) -> Scheme {
        match ctx.theme() {
            egui::Theme::Dark => Scheme::Dark,
            egui::Theme::Light => Scheme::Light,
        }
    }

    /// Applies the preferences that live in egui's state: colors, sizes, tooltips.
    pub fn apply_prefs(&mut self, ctx: &egui::Context) {
        let choice = match self.prefs.choice("ui.theme").as_str() {
            "light" => egui::ThemePreference::Light,
            "system" => egui::ThemePreference::System,
            _ => egui::ThemePreference::Dark,
        };
        theme::apply(ctx, choice);
        self.palette = theme::palette(self.scheme(ctx));
        ctx.set_zoom_factor((self.prefs.f64("ui.scale") / 100.0) as f32);
        let tooltips = self.prefs.bool("ui.tooltips");
        let delay = self.prefs.f64("ui.tooltip_delay");
        ctx.global_style_mut(|s| {
            s.interaction.tooltip_delay = if tooltips { delay as f32 } else { f32::INFINITY };
        });
    }

    /// What is done between frames, with or without a window: the edits that have finished
    /// applied (`edits`), the copies and writes that have finished reported, files read used
    /// (`opening`), the models looked after (`ai`), and a paste whose clipboard has been read
    /// placed (`pointer_held` as for [`poll_writes`](Self::poll_writes) and
    /// [`poll_paste`](Self::poll_paste)), each image's history kept within the memory the
    /// preferences give it, and the tiles' share of memory kept to (and trouble writing them
    /// to disk told of).
    pub fn between_frames(&mut self, pointer_held: bool) {
        self.poll_edits();
        self.poll_copies();
        self.poll_writes(pointer_held);
        self.poll_paste(pointer_held);
        self.poll_files(pointer_held);
        self.poll_models(pointer_held);
        self.poll_objects(pointer_held);
        let budget = self.history_budget();
        for d in &mut self.docs {
            d.set_history_budget(budget);
        }
        self.apply_tile_budget();
    }

    /// How much memory each image's history may use beyond the image (Preferences › History).
    pub(crate) fn history_budget(&self) -> u64 {
        crate::prefs::bytes(&self.prefs, "history.memory")
    }

    /// Lets images' tiles take the share of memory the preference says, before they go to
    /// disk (work that needs memory caps them lower while it runs: `memory::Allowance`); and
    /// says once if they could not go.
    pub fn apply_tile_budget(&mut self) {
        let budget = tile_budget(self.prefs.f64("memory.tiles"), self.memory_total);
        if budget != self.tile_budget {
            self.tile_budget = budget;
            opal_core::store::set_budget(budget);
        }
        if !self.told_store_trouble
            && let Some(why) = opal_core::store::status().trouble
        {
            self.told_store_trouble = true;
            self.message(
                MessageKind::Warning,
                "Images can no longer go to disk",
                format!(
                    "{why}. Images now stay in memory (but for parts already on disk), so working on more than it \
                     holds will be refused."
                ),
            );
        }
    }

    pub fn settings_touched(&mut self) {
        self.settings_changed = Some(Instant::now());
    }

    pub fn active(&self) -> Option<&DocState> {
        self.active_doc.and_then(|id| self.doc(id))
    }

    pub fn active_mut(&mut self) -> Option<&mut DocState> {
        let id = self.active_doc?;
        self.doc_mut(id)
    }

    pub fn doc(&self, id: DocId) -> Option<&DocState> {
        self.docs.iter().find(|d| d.id == id)
    }

    pub fn doc_mut(&mut self, id: DocId) -> Option<&mut DocState> {
        self.docs.iter_mut().find(|d| d.id == id)
    }

    pub fn tool_settings(&self, t: ToolId) -> &Settings {
        &self.tool_settings[&t]
    }

    pub fn message(&mut self, kind: MessageKind, title: impl Into<String>, body: impl Into<String>) {
        self.messages.push_back(Message { kind, title: title.into(), body: body.into() });
    }

    fn add_doc(&mut self, title: String, doc: Document, ids: IdGen, label: &str) -> DocId {
        self.add_doc_with(title, History::new(doc, label), ids)
    }

    /// Opens an image of `history`, its current state the image; saving keeps its history in
    /// its file as the preference says (an image opened from a file says otherwise: see
    /// [`open_read`](Self::open_read)).
    fn add_doc_with(&mut self, title: String, history: History, ids: IdGen) -> DocId {
        let id = DocId(self.next_doc);
        self.next_doc += 1;
        let mut d = DocState::with_history(id, title, history, ids);
        d.keep_history_as_file_does(self.prefs.bool("history.save"));
        self.docs.push(d);
        self.opened.push(id);
        self.show_doc(id);
        id
    }

    /// Makes `id` the active document and brings its tab to the front.
    pub fn show_doc(&mut self, id: DocId) {
        self.active_doc = Some(id);
        // (In place of one shown before it, in the same frame: made active, then given back.)
        self.reveal = vec![id];
    }

    /// Runs `cmd` if it is available now; otherwise explains why not.
    pub fn run(&mut self, cmd: Cmd, ctx: &egui::Context) {
        if let Err(why) = availability(self, cmd) {
            self.message(MessageKind::Info, cmd.info().name, why);
            return;
        }
        match cmd {
            Cmd::AlignLeft
            | Cmd::AlignHorizontalCenters
            | Cmd::AlignRight
            | Cmd::AlignTop
            | Cmd::AlignVerticalCenters
            | Cmd::AlignBottom
            | Cmd::DistributeHorizontalCenters
            | Cmd::DistributeVerticalCenters
            | Cmd::DistributeHorizontalSpace
            | Cmd::DistributeVerticalSpace => {
                let how = crate::arrange::Arrange::of(cmd).expect("one of them");
                if let Err(why) = self.arrange(how, crate::arrange::To::chosen(self)) {
                    self.message(MessageKind::Info, cmd.info().name, why);
                }
            }
            Cmd::New => self.new_image = Some(self.last_new.clone()),
            Cmd::Open => self.open_dialog(),
            Cmd::Save => self.save_active(false, ctx),
            Cmd::SaveAs => self.save_active(true, ctx),
            Cmd::SaveHistory => {
                let d = self.active_mut().expect("available");
                let keeps = !d.keeps_history();
                d.choose_keeps_history(keeps);
                self.notify(if keeps {
                    "Saving keeps this image's history in its file."
                } else {
                    "Saving keeps this image alone in its file, without its history."
                });
            }
            Cmd::Export => {
                let doc = self.active_doc.expect("available");
                let c = self.active().expect("available").doc().canvas;
                self.export = Some(ExportDialog {
                    doc,
                    kind: self.last_export,
                    width: c.width,
                    height: c.height,
                    keep_aspect: true,
                });
            }
            Cmd::Close => {
                let id = self.active_doc.expect("available");
                self.request_close(id);
            }
            Cmd::Preferences => self.prefs_open = true,
            Cmd::RunScript => self.run_script_dialog(),
            Cmd::ConnectAssistant => self.assistant_open = true,
            Cmd::Exit => self.exit_requested = true,
            Cmd::Undo => {
                self.active_mut().expect("available").undo();
            }
            Cmd::Copy => self.copy(false, ctx),
            Cmd::CopyMerged => self.copy(true, ctx),
            Cmd::Paste => self.paste(false, ctx),
            Cmd::PasteInPlace => self.paste(true, ctx),
            Cmd::Place => self.place_dialog(),
            Cmd::OpenAsLayers => self.open_as_layers_dialog(),
            Cmd::Transform => self.transform(),
            Cmd::TransformAgain => self.transform_again(false),
            Cmd::TransformAgainCopy => self.transform_again(true),
            Cmd::ReapplyPlacement => {
                let sampling = crate::prefs::sampling(&self.prefs, "transform");
                let d = self.active_mut().expect("available");
                let layer = d.active_layer().expect("available");
                if let Err(why) = d.reapply_placement(layer, sampling) {
                    self.message(MessageKind::Info, "Re-apply Placement", why);
                }
            }
            Cmd::ReapplyAllPlacements => {
                let sampling = crate::prefs::sampling(&self.prefs, "transform");
                let d = self.active_mut().expect("available");
                let done = d.reapply_all_placements(sampling);
                let s = |n: usize| if n == 1 { "" } else { "s" };
                let mut said = vec![format!("{} placement{} re-applied.", done.done, s(done.done))];
                said.extend(done.notes);
                if done.left.is_empty() {
                    self.notify(said.join(" "));
                } else {
                    let name =
                        |l| d.doc().layer(l).map_or_else(|| format!("layer {}", l.0), |x| format!("“{}”", x.name));
                    let left: Vec<String> = done.left.iter().map(|(l, why)| format!("{}: {why}.", name(*l))).collect();
                    let n = left.len();
                    let not = format!("{n} {} not:\n{}", if n == 1 { "was" } else { "were" }, left.join("\n"));
                    self.message(MessageKind::Warning, "Re-apply All Placements", format!("{} {not}", said.join(" ")));
                }
            }
            Cmd::CropToContent => self.crop_to_content(),
            Cmd::SelectAll => self.select_all(),
            Cmd::Deselect => self.deselect(),
            Cmd::Reselect => self.reselect(),
            Cmd::SelectLayerPixels => {
                let layer = self.active().and_then(|d| d.active_layer()).expect("available");
                self.select_layer_pixels(layer, opal_core::mask::Combine::Replace);
            }
            // Within what is selected, keeping only what is in both; else over the canvas.
            Cmd::SelectSubject => {
                let doc = self.active_doc.expect("available");
                self.select_subject(self.subject_combine(doc));
            }
            Cmd::InvertSelection => self.invert_selection(),
            Cmd::TransformSelection => self.transform_selection(),
            Cmd::GrowSelection | Cmd::FeatherSelection | Cmd::SmoothSelection | Cmd::BorderSelection => {
                self.modify_selection(cmd, ctx)
            }
            Cmd::Clear => self.clear_selected(),
            Cmd::Cut => {
                self.cut(None, ctx);
            }
            Cmd::CropToSelection => self.crop_to_selection(),
            Cmd::ResizeImage => {
                let doc = self.active().expect("available").doc();
                let (c, resolution) = (doc.canvas, doc.resolution);
                self.resize_image = Some(ResizeImage {
                    width: c.width,
                    height: c.height,
                    keep_aspect: true,
                    resolution,
                    keep_print_size: false,
                });
            }
            Cmd::ResizeCanvas => {
                let c = self.active().expect("available").doc().canvas;
                self.resize_canvas = Some(ResizeCanvas {
                    width: c.width,
                    height: c.height,
                    anchor: [1, 1],
                    by_margins: false,
                    margins: [0; 4],
                });
            }
            Cmd::RotateBy => self.rotate_by = Some(RotateBy { degrees: 0.0, grow: true }),
            Cmd::Straighten => {
                let crop = self.tool_settings(crate::tools::ToolId::Measure).bool("measure.crop");
                if let Err(why) = self.straighten(crop) {
                    self.message(MessageKind::Info, "Straighten", why);
                }
            }
            Cmd::StraightenLayers => {
                if let Err(why) = self.straighten_layers() {
                    self.message(MessageKind::Info, "Straighten Layers", why);
                }
            }
            Cmd::ClearMeasurement => {
                let d = self.active_mut().expect("available");
                d.measure = None;
                d.revision += 1;
            }
            Cmd::ClearColorSamplers => {
                let d = self.active_mut().expect("available");
                d.samplers.clear();
                d.samplers_changed();
            }
            Cmd::ResetColors => self.colors = crate::paint_tool::DEFAULT_COLORS,
            Cmd::SwapColors => self.colors.swap(0, 1),
            Cmd::FillPrimary => self.fill_selected(false),
            Cmd::FillSecondary => self.fill_selected(true),
            Cmd::Trim => self.trim = Some(self.last_trim.clone()),
            Cmd::RevealAll => self.reveal_all(),
            Cmd::Defringe => self.defringe = Some(self.last_defringe),
            Cmd::RemoveBlackMatte => self.matte(crate::layer_ops::Matting::RemoveMatte(0.0)),
            Cmd::RemoveWhiteMatte => self.matte(crate::layer_ops::Matting::RemoveMatte(1.0)),
            Cmd::SaveSelection => {
                let name = crate::select::next_selection_name(self.active().expect("available").doc());
                self.save_selection = Some(crate::select::SaveSelection { name });
            }
            Cmd::LoadSelection => {
                let saved = &self.active().expect("available").doc().saved;
                let name = saved.first().expect("available").name.clone();
                self.load_selection = Some(crate::select::LoadSelection {
                    name,
                    combine: opal_core::mask::Combine::Replace,
                    invert: false,
                });
            }
            Cmd::RotateCw => self.turn(Turn::Clockwise),
            Cmd::RotateCcw => self.turn(Turn::Counterclockwise),
            Cmd::Rotate180 => self.turn(Turn::Half),
            Cmd::FlipHorizontal => self.turn(Turn::FlipHorizontal),
            Cmd::FlipVertical => self.turn(Turn::FlipVertical),
            Cmd::FileInfo => self.open_file_info(),
            Cmd::Redo => {
                self.active_mut().expect("available").redo();
            }
            Cmd::NewLayer => self.new_layer(false),
            Cmd::NewGroup => self.new_layer(true),
            Cmd::Duplicate => {
                self.duplicate_layers();
            }
            Cmd::LayerViaCopy => self.layer_via(false),
            Cmd::LayerViaCut => self.layer_via(true),
            Cmd::GroupLayers => self.group_layers(),
            Cmd::DeleteLayer => self.delete_layers(),
            Cmd::BringToFront => self.order_layers(crate::layer_ops::Order::Front),
            Cmd::SendToBack => self.order_layers(crate::layer_ops::Order::Back),
            Cmd::ReverseLayers => self.order_layers(crate::layer_ops::Order::Reverse),
            Cmd::SelectAllLayers => {
                let d = self.active_mut().expect("available");
                d.select_all_layers();
            }
            Cmd::DeselectLayers => {
                let d = self.active_mut().expect("available");
                d.deselect_layers();
            }
            Cmd::MoveUp => self.move_layer(true),
            Cmd::MoveDown => self.move_layer(false),
            Cmd::MergeDown => self.merge_down(),
            Cmd::MergeSelected => self.merge_selected(),
            Cmd::MergeVisible => self.merge_visible(),
            Cmd::MergeGroup => self.merge_group(),
            Cmd::StampVisible => self.stamp_visible(),
            Cmd::Flatten => self.flatten(),
            Cmd::Rasterize => self.rasterize(),
            Cmd::ToggleVisible => self.toggle_layer(true),
            Cmd::ToggleLock => self.toggle_layer(false),
            Cmd::Rename => {
                let d = self.active().expect("available");
                let id = d.active_layer().expect("available");
                let name = d.doc().layer(id).map(|l| l.name.clone()).unwrap_or_default();
                self.renaming = Some((d.id, id, name));
            }
            Cmd::ZoomIn | Cmd::ZoomOut => {
                let up = cmd == Cmd::ZoomIn;
                let v = &mut self.active_mut().expect("available").view;
                let z = tools::next_preset(v.zoom, up);
                let center = v.viewport * 0.5;
                v.zoom_about(z, center);
            }
            Cmd::RotateViewLeft | Cmd::RotateViewRight => {
                let step = self.tool_settings(ToolId::RotateView).f64("rotate_view.step") as f32;
                let by = if cmd == Cmd::RotateViewLeft { -step } else { step };
                let v = &mut self.active_mut().expect("available").view;
                v.turn_to(v.angle() + by);
            }
            Cmd::ResetRotation => self.active_mut().expect("available").view.turn_to(0.0),
            Cmd::ZoomFit => {
                let fit_max = (self.prefs.f64("nav.fit_max") / 100.0) as f32;
                let d = self.active_mut().expect("available");
                let canvas = crate::doc::canvas_rect(&d.doc().canvas);
                let vp = d.view.viewport;
                d.view.fit(canvas, vp, fit_max);
            }
            Cmd::Zoom100 => {
                let v = &mut self.active_mut().expect("available").view;
                let vp = v.viewport;
                v.actual_pixels(vp);
            }
            Cmd::ToggleOffCanvas => {
                let shown = self.prefs.bool("canvas.off_canvas_shown");
                self.prefs.set("canvas.off_canvas_shown", Value::Bool(!shown));
                self.settings_touched();
            }
            Cmd::ToggleRulers => {
                let shown = self.prefs.bool("canvas.rulers");
                self.prefs.set("canvas.rulers", Value::Bool(!shown));
                self.settings_touched();
            }
            Cmd::ToggleSelectionOverlay => {
                let shown = self.prefs.bool("selection.overlay");
                self.prefs.set("selection.overlay", Value::Bool(!shown));
                self.settings_touched();
            }
            Cmd::ToggleTheme => {
                let next = if self.scheme(ctx) == Scheme::Dark { "light" } else { "dark" };
                self.prefs.set("ui.theme", Value::Choice(next.into()));
                self.apply_prefs(ctx);
                self.settings_touched();
            }
            Cmd::ToggleRibbon => {
                let next = if self.prefs.choice("ui.ribbon") == "full" { "single" } else { "full" };
                self.prefs.set("ui.ribbon", Value::Choice(next.into()));
                self.settings_touched();
            }
            Cmd::CycleToolsPlace => {
                let next = match self.prefs.choice("ui.tools").as_str() {
                    "ribbon" => "left",
                    "left" => "right",
                    _ => "ribbon",
                };
                self.prefs.set("ui.tools", Value::Choice(next.into()));
                self.settings_touched();
            }
            Cmd::ResetPanels => self.reset_panels = true,
            Cmd::TileImages => self.arrange_images = Some(true),
            Cmd::TabImages => self.arrange_images = Some(false),
            Cmd::MatchViews => self.match_views = true,
            Cmd::LockViews => {
                self.lock_views = !self.lock_views;
                // Locked, they are matched at once.
                self.match_views = self.lock_views;
            }
            Cmd::BeforeAfter => {
                let d = self.active_mut().expect("available");
                d.compare = match d.compare.take() {
                    Some(_) => None,
                    None => Some(crate::doc::Compare::new(d.history.root())),
                };
                d.revision += 1;
            }
            Cmd::OpenReference => self.open_reference_dialog(),
            Cmd::ScreenMode => {
                self.screen = self.screen.next();
                match self.screen {
                    ScreenMode::Standard => {}
                    ScreenMode::FullScreen => self.notify("Full screen: F again shows the image alone."),
                    ScreenMode::ImageAlone => self.notify("The image alone: F brings the window back."),
                }
            }
            Cmd::Search => self.ribbon.focus_search = true,
            Cmd::Help => self.help = Some(self.help_topic_here()),
            Cmd::Shortcuts => self.help = Some(HelpTopic::Shortcuts),
            Cmd::About => self.about_open = true,
            Cmd::WidgetGallery => self.gallery_open = true,
        }
    }

    /// The help topic for what the pointer is over: a tool, a command (wherever its button
    /// is), a ribbon group, or else the start page.
    fn help_topic_here(&self) -> HelpTopic {
        if self.ribbon.hovered_tool.is_some() {
            return HelpTopic::Tools;
        }
        if let Some(cmd) = self.ribbon.hovered {
            // Its group on the tab shown, if it is there; else the first group that has it.
            let groups: Vec<(usize, usize)> = crate::commands::RIBBON
                .iter()
                .enumerate()
                .flat_map(|(t, tab)| tab.groups.iter().enumerate().map(move |(g, group)| (t, g, group)))
                .filter(|(_, _, group)| group.cmds.contains(&cmd))
                .map(|(t, g, _)| (t, g))
                .collect();
            if let Some(&(t, g)) = groups.iter().find(|(t, _)| *t == self.ribbon.tab).or(groups.first()) {
                return HelpTopic::Group(t, g);
            }
        }
        match self.ribbon.hovered_group {
            Some((t, g)) => HelpTopic::Group(t, g),
            None => HelpTopic::Start,
        }
    }

    // ---- Files ------------------------------------------------------------------------

    /// Creates the image described by the New Image dialog.
    pub fn create_image(&mut self, spec: &NewImage) {
        self.last_new = spec.clone();
        let mut ids = IdGen::default();
        let mut doc = Document::new(spec.width, spec.height);
        doc.resolution = spec.resolution;
        let image = match spec.background {
            Background::Transparent => RasterImage::new(),
            Background::White => RasterImage::filled(
                &IRect::from_size(i64::from(spec.width), i64::from(spec.height)),
                pixel_from_f32([1.0; 4]),
            ),
        };
        let layer = Layer::new_raster(ids.layer(), ids.object(), "Background", image);
        doc.insert(Position { parent: None, index: 0 }, layer).expect("an empty document takes a layer");
        self.new_untitled(doc, ids, "New image");
    }

    /// Opens `doc` as a new, untitled image: "Untitled n", n counting up, past any name an
    /// open image has (an image opened from "Untitled 1.opal", say). Saving it suggests its
    /// name as the file's, which so is never the file of an image open.
    pub(crate) fn new_untitled(&mut self, doc: Document, ids: IdGen, label: &str) {
        let title = loop {
            self.untitled += 1;
            let title = format!("Untitled {}", self.untitled);
            if !self.docs.iter().any(|d| names_alike(&d.stem(), &title)) {
                break title;
            }
        };
        self.add_doc(title, doc, ids, label);
    }

    /// The Open dialog, whose files [`open_later`](Self::open_later) opens.
    fn open_dialog(&mut self) {
        self.ask_file(FileAsk {
            title: "Open".into(),
            picks: Picks::Files,
            filters: vec![
                ("Images and Opal Studio files", &["opal", "png", "jpg", "jpeg"]),
                ("Opal Studio files", &["opal"]),
                ("PNG and JPEG images", &["png", "jpg", "jpeg"]),
            ],
            name: None,
            purpose: Purpose::Open,
        });
    }

    /// Opens the files dropped on the window, in the order dropped, while no dialog is open
    /// (one opened behind a dialog would become the image it acts on): read in the
    /// background (see [`open_later`](Self::open_later)).
    pub fn open_dropped(&mut self, ctx: &egui::Context) {
        if self.dialog_open() {
            return;
        }
        let paths: Vec<PathBuf> = self.dropped.drain(..).collect();
        if !paths.is_empty() {
            self.open_later(paths, None, ctx);
        }
    }

    /// Opens `paths` as Open does, each read on a worker thread (see
    /// [`read_then`](Self::read_then)), so the window keeps answering; one open already just
    /// shown. For call `answer` (its number and groups), answers with the image last opened
    /// or shown (and what reading said), or why it could not be opened; else tells the user.
    pub(crate) fn open_later(&mut self, paths: Vec<PathBuf>, answer: Option<(u64, Vec<u64>)>, ctx: &egui::Context) {
        let mut shown = None;
        let mut to_read = Vec::new();
        for path in paths {
            match self.open_already(&path) {
                Some(id) => {
                    self.show_doc(id);
                    shown = Some(id);
                }
                None => to_read.push(path),
            }
        }
        if to_read.is_empty() {
            if let Some((n, _)) = answer {
                self.answered.push((n, Ok(shown.map_or_else(|| json!({}), |id| json!({ "document": id.0 })))));
            }
            return;
        }
        // A notification's answer nobody reads: what opening says goes to the user.
        let scripted = answer.is_some() && self.calling.as_ref().is_none_or(|c| c.heard);
        let then: crate::opening::Then = Box::new(move |st: &mut AppState, read| {
            let (mut last, mut notes, mut failed) = (shown, Vec::new(), Vec::new());
            for (path, file) in read {
                match st.open_read(&path, file) {
                    Ok((id, said)) => {
                        last = Some(id);
                        if scripted {
                            notes.extend(said);
                        } else {
                            for w in said {
                                st.message(MessageKind::Warning, format!("Opened {}", file_title(&path)), w);
                            }
                        }
                    }
                    Err(why) => failed.push(why),
                }
            }
            if !failed.is_empty() && (scripted || last.is_none()) {
                return Err(format!("Could not open the file: {}", failed.join("\n")));
            }
            for why in failed {
                st.message(MessageKind::Error, "Could not open the file", why);
            }
            let value = last.map_or_else(|| json!({}), |id| json!({ "document": id.0 }));
            Ok(crate::api::with_notes(value, notes))
        });
        self.read_then(to_read, None, answer, true, then, ctx);
    }

    /// The image whose file `path` is, if it is open: named so, or otherwise (see
    /// [`same_file`]), so that a file is never open as two images, each saving over the other.
    fn open_already(&self, path: &Path) -> Option<DocId> {
        self.docs.iter().find(|d| d.path.as_deref().is_some_and(|p| same_file(p, path))).map(|d| d.id)
    }

    /// The image other than `id` whose file `path` is, if one is open (see [`same_file`]).
    pub(crate) fn file_open_as(&self, path: &Path, id: DocId) -> Option<DocId> {
        let theirs = |d: &&DocState| d.id != id && d.path.as_deref().is_some_and(|p| same_file(p, path));
        self.docs.iter().find(theirs).map(|d| d.id)
    }

    /// Why image `id` may not be saved to `path`, if it may not: another image open has that
    /// file, and saving over it would leave both writing to it, the last write losing the
    /// other's changes (closed first, it can be saved over).
    pub(crate) fn save_refused(&self, id: DocId, path: &Path) -> Option<String> {
        let other = self.file_open_as(path, id)?;
        let title = self.doc(other).map_or_else(|| file_title(path), |d| d.title.clone());
        Some(format!(
            "\"{title}\" is open as another image. Close that image first, or save this one under another name."
        ))
    }

    /// Opens a file, reading it here (see [`open_later`](Self::open_later) for reading it in
    /// the background), telling the user if that fails or if anything about it needs saying.
    pub fn open_path(&mut self, path: &Path) {
        if let Some(id) = self.open_already(path) {
            self.show_doc(id);
            return;
        }
        match self.open_read(path, crate::opening::read_file(path, Some(self.history_budget()))) {
            Ok((_, said)) => {
                for w in said {
                    self.message(MessageKind::Warning, format!("Opened {}", file_title(path)), w);
                }
            }
            Err(why) => self.message(MessageKind::Error, "Could not open the file", why),
        }
    }

    /// Opens the file at `path` as `file` (what reading it gave) holds it, as an image of its
    /// own (or shows the image it is open as already): the image, and what should be said of
    /// it; or why it could not be read.
    pub(crate) fn open_read(
        &mut self,
        path: &Path,
        file: Result<crate::opening::ReadFile, String>,
    ) -> Result<(DocId, Vec<String>), String> {
        // Asked for again while it was being read, it is the image it is open as now.
        if let Some(id) = self.open_already(path) {
            self.show_doc(id);
            return Ok((id, Vec::new()));
        }
        let title = file_title(path);
        match file? {
            crate::opening::ReadFile::Native(loaded) => {
                let loaded = *loaded;
                // As its file kept it, its history too, if it kept one.
                let history = loaded.history.unwrap_or_else(|| History::new(loaded.doc, "Open"));
                let keeps = loaded.keeps_history.unwrap_or_else(|| self.prefs.bool("history.save"));
                let id = self.add_doc_with(title, history, loaded.ids);
                let d = self.doc_mut(id).expect("just added");
                d.path = Some(path.to_owned());
                d.keep_history_as_file_does(keeps);
                d.set_pinned(&loaded.samplers);
                d.samplers_saved = d.pinned();
                Ok((id, loaded.notes))
            }
            crate::opening::ReadFile::Image(imported) => {
                let imported = *imported;
                let mut ids = IdGen::default();
                let (mut doc, said) = self.image_for(imported.width, imported.height, imported.resolution);
                let mut warnings = imported.warnings;
                warnings.extend(said);
                let layer = Layer::new_raster(ids.layer(), ids.object(), "Background", imported.image);
                doc.insert(Position { parent: None, index: 0 }, layer).expect("an empty document takes a layer");
                doc.metadata = imported.metadata;
                let id = self.add_doc(title, doc, ids, "Open");
                Ok((id, warnings))
            }
        }
    }

    /// A new image `width × height` for a file's pixels, at the resolution across the file
    /// gives (`resolution`, across and down, if it gives one that can be), else the default;
    /// and what should be said: that the file's pixels are not square, which Opal Studio's
    /// are.
    pub(crate) fn image_for(&self, width: u32, height: u32, resolution: Option<[f64; 2]>) -> (Document, Vec<String>) {
        let mut doc = Document::new(width, height);
        doc.resolution = self.default_resolution();
        let mut said = Vec::new();
        if let Some([x, y]) = resolution.filter(|&[x, _]| opal_core::units::valid_ppi(x)) {
            doc.resolution = x;
            if (x - y).abs() > x.max(y) * 1e-3 {
                said.push(format!(
                    "This image's pixels are not square ({x} by {y} per inch). Opal Studio's are, so it \
                     takes the resolution across ({x} pixels per inch) for both."
                ));
            }
        }
        (doc, said)
    }

    fn save_active(&mut self, choose: bool, ctx: &egui::Context) {
        let id = self.active_doc.expect("available");
        self.save(id, choose, Then::Nothing, ctx);
    }

    /// Saves a document to its file, or, if it has none or `choose` is set, asks where in the
    /// Save As dialog, and saves it there once answered; once it is written (off the interface
    /// thread), `then` is done. Returns whether the write was started now (not if the dialog
    /// asks).
    pub fn save(&mut self, id: DocId, choose: bool, then: Then, ctx: &egui::Context) -> bool {
        let Some(d) = self.doc(id) else { return false };
        match (&d.path, choose) {
            (Some(p), false) => self.save_chosen(id, p.clone(), then, ctx),
            _ => {
                self.ask_where_to_save(id, then, false);
                false
            }
        }
    }

    /// Saves document `id` to `path`, then does `then`, unless another open image has that
    /// file (which is said). Whether the write was started.
    pub(crate) fn save_chosen(&mut self, id: DocId, path: PathBuf, then: Then, ctx: &egui::Context) -> bool {
        if let Some(why) = self.save_refused(id, &path) {
            self.message(MessageKind::Error, "Could not save", why);
            return false;
        }
        self.save_to(id, path, then, ctx);
        true
    }

    /// "Save" in a question about unsaved changes, for images `ids`: those with a file are
    /// saved to it at once, then those without are asked where to save, one at a time, each
    /// shown as it is asked about, or, `into_folder`, saved into one folder asked for once (a
    /// [`SaveRun`]); each save once written does `then`. With `quit`, quits once all are saved.
    /// A save refused stops it there, and so does a Cancel in a dialog later.
    pub(crate) fn save_all(&mut self, ids: &[DocId], then: Then, quit: bool, into_folder: bool, ctx: &egui::Context) {
        // The questions that ask wait for a run under way, which would otherwise lose the
        // images it has still to ask about, and its quit.
        assert!(self.save_run.is_none(), "a save run begun while another is under way");
        // Its saves are followed by the folder's count (`save_run_into`), nothing else.
        assert!(!into_folder || then == Then::Nothing, "a save run into a folder to be followed by {then:?}");
        let (filed, unfiled): (Vec<_>, Vec<_>) =
            ids.iter().filter_map(|&id| Some((id, self.doc(id)?.path.is_some()))).partition(|&(_, filed)| filed);
        // (Each has a file, so none asks.)
        if !filed.into_iter().all(|(id, _)| self.save(id, false, then, ctx)) {
            return;
        }
        if unfiled.is_empty() {
            self.exit_after_work |= quit;
        } else {
            let left = unfiled.into_iter().map(|(id, _)| id).collect();
            let (was_on, was_shown) = (self.active_doc, self.shown.clone());
            self.save_run = Some(SaveRun { left, asked: 0, then, quit, into_folder, was_on, was_shown });
        }
    }

    /// Goes on with the save run, if there is one, in a frame with nothing shown over it (a
    /// question, a message: answered first). Unless its dialog is open, it makes the next image
    /// to ask about the active one, and asks where to save it, or, saving into a folder, asks
    /// for the folder; or, none being left (closed meanwhile), ends the run. The answer moves
    /// it on ([`save_run_answered`](Self::save_run_answered)), or, for the folder, ends it
    /// ([`save_run_into`](Self::save_run_into)).
    pub(crate) fn go_on_saving(&mut self) {
        let Some(run) = &self.save_run else { return };
        if self.file_dialog.is_some() {
            return;
        }
        match run.left.front() {
            Some(_) if run.into_folder => {
                let title = folder_title(run.left.len());
                self.ask_file(FileAsk {
                    title,
                    picks: Picks::Folder,
                    filters: Vec::new(),
                    name: None,
                    purpose: Purpose::FolderForRun,
                });
            }
            Some(&next) => {
                let then = run.then;
                self.show_doc(next);
                self.ask_where_to_save(next, then, true);
            }
            None => self.end_save_run(true),
        }
    }

    /// The save run's folder was chosen, `folder` (none: the dialog was cancelled): each image
    /// left to save is saved there under a name of its own ([`files_in_folder`]), as Save As
    /// would save it there, and the run ends, quitting once the writes are done if it is to.
    /// Cancelled, the run ends there, and its quit with it.
    ///
    /// [`files_in_folder`]: Self::files_in_folder
    pub(crate) fn save_run_into(&mut self, folder: Option<PathBuf>, ctx: &egui::Context) {
        let Some(run) = &self.save_run else { return };
        let Some(folder) = folder else { return self.end_save_run(false) };
        let ids: Vec<DocId> = run.left.iter().copied().collect();
        let id = self.next_folder_save;
        self.next_folder_save += 1;
        let files = self.files_in_folder(&folder, &ids);
        let of = files.len();
        if of > 0 {
            self.folder_saves.push(FolderSave { id, folder, of, saved: 0, failed: Vec::new() });
        }
        let before = self.writer.pending().count();
        for (doc, path) in files {
            debug_assert!(self.save_refused(doc, &path).is_none(), "{} is another image's", path.display());
            self.save_to_file(doc, path, Then::IntoFolder(id), true, ctx);
        }
        // Each a write (each image open), else the count is never reached, and the folder's
        // notice never comes.
        debug_assert_eq!(self.writer.pending().count() - before, of, "a folder save's write not started");
        self.end_save_run(true);
    }

    /// The files images `ids` (in turn) are saved to in `folder` by "Save all to folder…": each
    /// its name, made a file name Windows takes ([`valid_stem`]), and `.opal`; or, that being
    /// taken, its name with the first number after it that is not, as Save As suggests
    /// ([`free_name`]). A name is taken by anything in the folder (as the system finds names,
    /// in any case on Windows), by the file of an image before it here (names alike but for
    /// case, on Windows, being one), or by another open image's file (which `save_refused`
    /// would refuse).
    pub(crate) fn files_in_folder(&self, folder: &Path, ids: &[DocId]) -> Vec<(DocId, PathBuf)> {
        let mut chosen: Vec<String> = Vec::new();
        let mut files = Vec::new();
        for &id in ids {
            let Some(d) = self.doc(id) else { continue };
            let name = free_name(&valid_stem(&d.stem()), |name| {
                let path = folder.join(name);
                chosen.iter().any(|t| names_alike(t, name))
                    || path.symlink_metadata().is_ok()
                    || self.file_open_as(&path, id).is_some()
            });
            files.push((id, folder.join(&name)));
            chosen.push(name);
        }
        files
    }

    /// The save run's dialog for image `doc` was answered, its write started if `saved`: the
    /// run goes on to the next image, or, none being left, ends. Not saved (the dialog
    /// cancelled, or the save refused), the run ends there, and its quit with it.
    pub(crate) fn save_run_answered(&mut self, doc: DocId, saved: bool) {
        let Some(run) = &mut self.save_run else { return };
        if !saved {
            return self.end_save_run(false);
        }
        run.left.retain(|&d| d != doc);
        run.asked += 1;
        if run.left.is_empty() {
            self.end_save_run(true);
        }
    }

    /// Ends the save run: `done`, each image's save begun, quitting once the writes are done if
    /// it is to quit (unless one fails); else not quitting. However it ends, the images that
    /// were in front when it began are brought to the front again, the image the user was on
    /// the active one.
    fn end_save_run(&mut self, done: bool) {
        let Some(run) = self.save_run.take() else { return };
        self.exit_after_work |= done && run.quit;
        let back: Vec<DocId> =
            run.was_shown.into_iter().chain(run.was_on).filter(|&id| self.doc(id).is_some()).collect();
        // In turn, the image the user was on last, in front of its tabs.
        self.reveal = back;
        if let Some(on) = run.was_on.filter(|&id| self.doc(id).is_some()) {
            self.active_doc = Some(on);
        }
    }

    /// The Save As dialog's title for image `id`: `Save "Untitled 2" As`, and, `place` being
    /// its place among the images a save run asks about and how many there are (more than
    /// one), `(2 of 3)` after it.
    pub(crate) fn save_as_title(&self, id: DocId, place: Option<(usize, usize)>) -> String {
        let image = self.doc(id).map_or("", |d| d.title.as_str());
        match place {
            Some((n, of)) if of > 1 => format!("Save \"{image}\" As ({n} of {of})"),
            _ => format!("Save \"{image}\" As"),
        }
    }

    /// The file name Save As suggests for image `id`: its name and `.opal`; that being the name
    /// of another open image's file (one opened after it was made, say), its name with the first
    /// number after it that is not.
    fn suggested_name(&self, id: DocId) -> String {
        let stem = self.doc(id).map(DocState::stem).unwrap_or_default();
        free_name(&stem, |name| {
            self.docs.iter().any(|d| {
                let file = d.path.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned());
                d.id != id && file.is_some_and(|f| names_alike(&f, name))
            })
        })
    }

    /// Asks where to save image `doc` in the Save As dialog, suggesting the image's name; the
    /// file chosen (given `.opal` if it lacks it) is saved to, `then` done once it is written.
    /// `in_run`: for the save run, its title giving the image's place among the run's.
    fn ask_where_to_save(&mut self, doc: DocId, then: Then, in_run: bool) {
        let place = self.save_run.as_ref().filter(|_| in_run).map(SaveRun::place);
        self.ask_file(FileAsk {
            title: self.save_as_title(doc, place),
            picks: Picks::Save,
            filters: vec![("Opal Studio file", &["opal"])],
            name: Some(self.suggested_name(doc)),
            purpose: Purpose::SaveAs { doc, then, in_run },
        });
    }

    /// Saves document `id` to `path` (off the interface thread), then does `then`. The image
    /// takes the file at once, so a save asked for before this one is written goes to it too.
    pub fn save_to(&mut self, id: DocId, path: PathBuf, then: Then, ctx: &egui::Context) {
        self.save_to_file(id, path, then, false, ctx);
    }

    /// [`save_to`](Self::save_to). `new`: to a file that must not be there, so that one made
    /// since its name was chosen is left as it is and the save fails (nothing is at the path until
    /// the file is complete). A save of the image to the same file asked for while such a save is
    /// still to be written replaces the file only if that one has written it (else it must not be
    /// there either).
    fn save_to_file(&mut self, id: DocId, path: PathBuf, then: Then, new: bool, ctx: &egui::Context) {
        let after = self.writer.claim(id, &path);
        let Some(d) = self.doc_mut(id) else { return };
        // Applied first, so that the file keeps what the image shows: an open box, and an edit
        // in progress that changes what a file keeps (as `to_save` has it). Left in progress:
        // one that changes nothing kept, and what a dialog still open shows (a modifier's
        // preview), which its OK or Cancel decides, the file keeping what was before it.
        if d.transform.is_some() || !d.to_save().saves_as(d.history.doc()) {
            d.commit_pending();
        }
        let before = (d.path.replace(path.clone()), std::mem::replace(&mut d.title, file_title(&path)));
        // The document as it is now, and its history if the file keeps it: it can be edited
        // while this is written.
        let (doc, ids, at) = (d.history.doc().clone(), d.ids.clone(), d.history.current());
        let tree = d.keeps_history().then(|| d.history.tree());
        let pinned = d.pinned();
        let history = tree.is_some();
        let claim = (new || after.is_some()).then(|| Arc::new(AtomicBool::new(false)));
        let written = Written::Save {
            doc: id,
            at,
            path: path.clone(),
            before,
            pinned: pinned.clone(),
            history,
            claim: claim.clone(),
        };
        let job = Box::new(move |p: &_| {
            // (Written in the order asked, so the save before this one has set its claim.)
            let replace = !new && after.is_none_or(|a| a.load(Ordering::Relaxed));
            let keep = tree.as_ref().map_or(native::KeepHistory::No, native::KeepHistory::Yes);
            let how = if replace { opal_io::Replace::Yes } else { opal_io::Replace::No };
            let saved =
                staked(claim.as_deref(), replace, || native::save_keeping(&doc, &ids, &pinned, keep, &path, how, p));
            saved.map_err(|e| match e {
                opal_io::IoError::Exists { .. } => format!(
                    "\"{}\" was made in \"{}\" by something else while it was being saved; it was left as it was.",
                    file_title(&path),
                    path.parent().map_or_else(String::new, |p| p.display().to_string())
                ),
                e => e.to_string(),
            })
        });
        self.writer.write(written, then, job, ctx);
    }

    /// Reports the saves and exports done since the last frame, and does what was to follow
    /// them. A close waits for a free moment: no dialog, no box open on the image, and the
    /// button not held (`pointer_held`), so its question never lands in the middle of a drag.
    pub fn poll_writes(&mut self, pointer_held: bool) {
        let finished = self.writer.finished();
        // A failure stops a quit, so that it is seen (but not one a script asked for, which
        // only the script is told of): one waiting for the writes, or for the images still to
        // be asked where to save, or held while a question or dialog is answered first.
        if finished.iter().any(|f| f.result.is_err() && !matches!(f.then, Then::Answer(_))) {
            self.exit_after_work = false;
            self.exit_requested = false;
            if let Some(run) = &mut self.save_run {
                run.quit = false;
            }
        }
        let mut finished = VecDeque::from(finished);
        while let Some(f) = finished.pop_front() {
            match (f.written, f.result) {
                (Written::Save { doc, at, path, pinned, history, .. }, Ok(())) => {
                    // The image may have been closed meanwhile; what was to follow still is.
                    // It is saved if it still goes to this file, named so or otherwise (not if
                    // saved as another since).
                    let title = file_title(&path);
                    if let Some(d) = self.doc_mut(doc)
                        && d.path.as_deref().is_some_and(|p| same_file(p, &path))
                    {
                        d.saved_at = Some(at);
                        d.samplers_saved = pinned;
                        d.history_written(history);
                    }
                    match f.then {
                        // Changed while it was written: asked about again.
                        Then::Close => self.close_queue.push_back(doc),
                        Then::Nothing => self.notify(format!("Saved \"{title}\".")),
                        Then::Answer(n) => {
                            self.notify(format!("Saved \"{title}\"."));
                            self.answered.push((n, Ok(serde_json::json!({ "path": path.display().to_string() }))));
                        }
                        Then::IntoFolder(n) => self.folder_save_done(n, Ok(())),
                    }
                }
                (Written::Save { doc, path, before, .. }, Err(failure)) => {
                    // The next save of the image asked for while it had this file decides the
                    // file it has: it may yet write this one (or the one it was given since),
                    // and failing too, gives back the file it had before this. With none, the
                    // image gets back that file now, unless another image has it open since,
                    // when it is left with none (the two would save over each other).
                    let later = finished.iter_mut().map(|f| &mut f.written);
                    let passed =
                        crate::writer::pass_on(later, doc, &path, &before) || self.writer.pass_on(doc, &path, &before);
                    let taken = before.0.as_deref().is_some_and(|p| self.file_open_as(p, doc).is_some());
                    if let Some(d) = self.doc_mut(doc)
                        && !passed
                        && d.path.as_ref() == Some(&path)
                    {
                        d.path = if taken { None } else { before.0 };
                        d.title = before.1;
                    }
                    match (failure, f.then) {
                        (Failure::Cancelled, Then::Answer(n)) => {
                            self.answered.push((n, Err("The save was cancelled; the file was left as it was.".into())))
                        }
                        (Failure::Error(e), Then::Answer(n)) => {
                            self.answered.push((n, Err(format!("Could not save: {e}"))))
                        }
                        (failure, Then::IntoFolder(n)) => {
                            let why = match failure {
                                Failure::Cancelled => format!("\"{}\": the save was cancelled.", file_title(&path)),
                                Failure::Error(e) => e,
                            };
                            self.folder_save_done(n, Err(why));
                        }
                        (Failure::Cancelled, _) => self.notify(format!(
                            "Saving \"{}\" was cancelled; the file was left as it was.",
                            file_title(&path)
                        )),
                        (Failure::Error(e), _) => self.message(MessageKind::Error, "Could not save", e),
                    }
                }
                (Written::Export { path, notes }, Ok(())) => {
                    self.notify(format!("Exported \"{}\".", file_title(&path)));
                    match f.then {
                        Then::Answer(n) => {
                            let answer = json!({ "path": path.display().to_string() });
                            self.answered.push((n, Ok(crate::api::with_notes(answer, notes))));
                        }
                        _ => {
                            for note in notes {
                                self.message(MessageKind::Warning, format!("Exported {}", file_title(&path)), note);
                            }
                        }
                    }
                }
                (Written::Export { path, .. }, Err(failure)) => match (failure, f.then) {
                    (Failure::Cancelled, Then::Answer(n)) => {
                        self.answered.push((n, Err("The export was cancelled; the file was left as it was.".into())))
                    }
                    (Failure::Error(e), Then::Answer(n)) => {
                        self.answered.push((n, Err(format!("Could not export: {e}"))))
                    }
                    (Failure::Cancelled, _) => self.notify(format!(
                        "Exporting \"{}\" was cancelled; the file was left as it was.",
                        file_title(&path)
                    )),
                    (Failure::Error(e), _) => self.message(MessageKind::Error, "Could not export", e),
                },
            }
        }
        if self.exit_after_work && !self.writer.busy() && !self.editing() {
            self.exit_after_work = false;
            self.exit_requested = true;
        }
        while !self.dialog_open()
            && !pointer_held
            && let Some(&id) = self.close_queue.front()
            && self.doc(id).is_none_or(|d| d.transform.is_none())
        {
            self.close_queue.pop_front();
            self.request_close(id);
        }
    }

    /// A save into folder save `id` (see [`FolderSave`]) is done: written, or why not. Once all
    /// are, how many were saved, and where, is said, and why any were not, in one message (a
    /// folder that cannot be written fails them all).
    fn folder_save_done(&mut self, id: u64, saved: Result<(), String>) {
        let Some(at) = self.folder_saves.iter().position(|f| f.id == id) else { return };
        let f = &mut self.folder_saves[at];
        match saved {
            Ok(()) => f.saved += 1,
            Err(why) => f.failed.push(why),
        }
        if f.saved + f.failed.len() < f.of {
            return;
        }
        let f = self.folder_saves.remove(at);
        let images = if f.of == 1 { "image" } else { "images" };
        let folder = f.folder.display();
        match f.saved {
            0 => {}
            n if n == f.of => self.notify(format!("Saved {n} {images} to \"{folder}\".")),
            n => self.notify(format!("Saved {n} of {} {images} to \"{folder}\".", f.of)),
        }
        if !f.failed.is_empty() {
            let title = format!("Could not save {} of {} {images}", f.failed.len(), f.of);
            self.message(MessageKind::Error, title, f.failed.join("\n"));
        }
    }

    /// Asks where to export in the Export dialog, as `spec`, the Export dialog, was left; the
    /// file chosen is written ([`export_chosen`](Self::export_chosen)).
    pub fn export_to_file(&mut self, spec: &ExportDialog) {
        let Some(d) = self.doc(spec.doc) else { return };
        let (ext, filter, exts) = export_file_kind(spec.kind);
        self.ask_file(FileAsk {
            title: "Export".into(),
            picks: Picks::Save,
            filters: vec![(filter, exts)],
            name: Some(format!("{}.{ext}", d.stem())),
            purpose: Purpose::Export(spec.clone()),
        });
    }

    /// Exports as `spec`, the Export dialog, was left, to `path` (given the kind's extension if
    /// it has none of its): the file written off the interface thread.
    pub(crate) fn export_chosen(&mut self, spec: &ExportDialog, path: PathBuf, ctx: &egui::Context) {
        let Some(d) = self.doc(spec.doc) else { return };
        let (ext, _, exts) = export_file_kind(spec.kind);
        let path = if exts.iter().any(|e| path.extension().is_some_and(|x| x.eq_ignore_ascii_case(e))) {
            path
        } else {
            with_extension(path, ext)
        };
        let format = self.export_format(spec.kind, None, None);
        let doc = d.doc().clone();
        let c = doc.canvas;
        let size = (spec.width, spec.height) != (c.width, c.height);
        let size = size.then(|| image_files::ExportSize {
            width: spec.width,
            height: spec.height,
            sampling: crate::prefs::sampling(&self.prefs, "export"),
        });
        let keep = self.export_metadata();
        self.export_to(doc, path, format, size, keep, None, Then::Nothing, ctx);
    }

    /// What of an image's metadata export writes, as the preference says.
    pub(crate) fn export_metadata(&self) -> opal_io::metadata::Keep {
        opal_io::metadata::Keep::named(&self.prefs.choice("export.metadata"))
            .unwrap_or(opal_io::metadata::Keep::NotPlace)
    }

    /// What export writes into a file of `format` of `doc`'s metadata, as `keep` says, made true
    /// of the image exported (at `size`, or the canvas's); and what should be said of it.
    fn embedded(
        doc: &Document,
        format: &ExportFormat,
        size: Option<&image_files::ExportSize>,
        keep: opal_io::metadata::Keep,
    ) -> (image_files::Embed, Vec<String>) {
        use opal_io::metadata;
        let (width, height) = size.map_or((doc.canvas.width, doc.canvas.height), |s| (s.width, s.height));
        let (exif_now, exif_zone, xmp_now) = crate::clock::now();
        let software = format!("Opal Studio {}", env!("CARGO_PKG_VERSION"));
        let out = metadata::Exported { width, height, ppi: doc.resolution, exif_now, exif_zone, xmp_now, software };
        let prepared = metadata::for_export(&doc.metadata, keep, &out);
        let mut notes = Vec::new();
        let embed = match format {
            ExportFormat::Jpeg { .. } => {
                image_files::Embed { jpeg: prepared.jpeg_segments(&mut notes), png: Vec::new() }
            }
            ExportFormat::Png { .. } => image_files::Embed { jpeg: Vec::new(), png: prepared.png_chunks() },
        };
        (embed, notes)
    }

    /// How an export of `kind` is written: as the preferences say, but for `sixteen_bit` (a
    /// PNG's) and `quality` (a JPEG's) where given.
    pub(crate) fn export_format(
        &self,
        kind: ExportKind,
        sixteen_bit: Option<bool>,
        quality: Option<u8>,
    ) -> ExportFormat {
        match kind {
            ExportKind::Png => {
                ExportFormat::Png { sixteen_bit: sixteen_bit.unwrap_or_else(|| self.prefs.bool("export.png_16")) }
            }
            ExportKind::Jpeg => {
                let bg = self.prefs.color("export.jpeg_background");
                ExportFormat::Jpeg {
                    quality: quality.unwrap_or_else(|| self.prefs.f64("export.jpeg_quality").round() as u8),
                    background: [bg.r(), bg.g(), bg.b()],
                }
            }
        }
    }

    /// Writes `doc`'s canvas to `path` (off the interface thread; a failure inside the
    /// encoders is reported like any other), with what of its metadata `keep` keeps, or says
    /// why not if it would need more memory than is free when its turn comes (or than
    /// `memory`, for tests); then does `then`.
    #[allow(clippy::too_many_arguments)]
    pub fn export_to(
        &mut self,
        doc: Document,
        path: PathBuf,
        format: ExportFormat,
        size: Option<image_files::ExportSize>,
        keep: opal_io::metadata::Keep,
        memory: Option<crate::memory::Allowance>,
        then: Then,
        ctx: &egui::Context,
    ) {
        let (embed, notes) = Self::embedded(&doc, &format, size.as_ref(), keep);
        let written = Written::Export { path: path.clone(), notes };
        let job = Box::new(move |p: &_| {
            // Measured now, not when asked for: the write may have waited behind others.
            let mut memory = memory.unwrap_or_else(crate::memory::Allowance::now);
            // Kept while exporting: it caps the tiles' memory.
            memory.take(image_files::export_memory(&doc, size.as_ref()))?;
            let pool = Some(crate::background::pool());
            image_files::export_in(&doc, &path, &format, size.as_ref(), &embed, pool, p).map_err(|e| e.to_string())
        });
        self.writer.write(written, then, job, ctx);
    }

    /// Closes a document, first asking about unsaved changes (after the question on screen,
    /// or the save run, if there is one). One already to close once its save is written just
    /// waits.
    pub fn request_close(&mut self, id: DocId) {
        if self.writer.closing(id) {
            let title = self.doc(id).map(|d| d.title.clone()).unwrap_or_default();
            return self.notify(format!("\"{title}\" closes once it is saved."));
        }
        match self.doc(id) {
            Some(d) if d.is_dirty() => {
                if self.confirm.is_some() || self.save_run.is_some() {
                    self.close_queue.push_back(id);
                } else {
                    self.confirm = Some(Confirm::Close(id));
                }
            }
            Some(_) => self.close_now(id),
            None => {}
        }
    }

    pub fn close_now(&mut self, id: DocId) {
        // An edit under way on it is given up, as it was never part of the image.
        self.give_up_edit(id, "the image was closed");
        // A question about it goes with it.
        match &mut self.confirm {
            Some(Confirm::Close(c)) if *c == id => self.confirm = None,
            Some(Confirm::Exit(ids)) => {
                ids.retain(|d| *d != id);
                if ids.is_empty() {
                    self.confirm = None;
                }
            }
            _ => {}
        }
        if let Some(run) = &mut self.save_run {
            run.left.retain(|d| *d != id);
        }
        self.docs.retain(|d| d.id != id);
        if self.renaming.as_ref().is_some_and(|r| r.0 == id) {
            self.renaming = None;
        }
        if self.active_doc == Some(id) {
            self.active_doc = None;
            if let Some(next) = self.docs.last().map(|d| d.id) {
                self.show_doc(next);
            }
        }
    }

    /// The documents with unsaved changes.
    pub fn dirty_docs(&self) -> Vec<DocId> {
        self.docs.iter().filter(|d| d.is_dirty()).map(|d| d.id).collect()
    }

    pub(crate) fn report<E: std::fmt::Display>(&mut self, r: Result<(), crate::doc::NotMade<E>>) {
        // Refused for an edit under way, the status bar says so already.
        if let Err(crate::doc::NotMade::Failed(e)) = r {
            self.message(MessageKind::Error, "That did not work", e.to_string());
        }
    }
}

/// How the window shows the image (design.md, *The window*).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ScreenMode {
    /// As usual.
    #[default]
    Standard,
    /// The window full screen, as it is otherwise.
    FullScreen,
    /// The window full screen, with the active image alone in it: no ribbon, panels or status
    /// bar (as usual while no image is open).
    ImageAlone,
}

impl ScreenMode {
    /// The one F goes to from this one.
    pub fn next(self) -> ScreenMode {
        match self {
            ScreenMode::Standard => ScreenMode::FullScreen,
            ScreenMode::FullScreen => ScreenMode::ImageAlone,
            ScreenMode::ImageAlone => ScreenMode::Standard,
        }
    }
}

/// The memory images' tiles may take before going to disk: `percent` of the computer's
/// `total` memory; none set (they never go) if the total is not known.
fn tile_budget(percent: f64, total: Option<u64>) -> Option<u64> {
    total.map(|t| (t as f64 * percent.clamp(0.0, 100.0) / 100.0) as u64)
}

/// Writes a save's file with `write`, setting its claim, if it has one (see `Written::Save`),
/// to whether the file is the image's own once the write is done: so already (`own`: replaced
/// then, or left as it was, however the write ends, a panic too), or written by it. (Set before
/// the write, for a write that panics; a later save reads it only once this one is done.)
fn staked(
    claim: Option<&AtomicBool>,
    own: bool,
    write: impl FnOnce() -> Result<(), opal_io::IoError>,
) -> Result<(), opal_io::IoError> {
    if let Some(claim) = claim {
        claim.store(own, Ordering::Relaxed);
    }
    let written = write();
    if let (Some(claim), Ok(())) = (claim, &written) {
        claim.store(true, Ordering::Relaxed);
    }
    written
}

/// Whether `a` and `b` name the same file: the very same path, or the same once resolved (in
/// another case on Windows, relative or absolute, through a link). One there and the other not,
/// they are two (the system, finding the one, would have found the other by its name: in a
/// folder that tells case apart, say). Neither there yet (files saves still to be written make),
/// each is told by its folder, resolved, and its name, alike as the system takes names.
pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => return x == y,
        (Ok(_), Err(e)) | (Err(e), Ok(_)) if e.kind() == std::io::ErrorKind::NotFound => return false,
        _ => {}
    }
    let resolved = |p: &Path| {
        let folder = p.parent().filter(|f| !f.as_os_str().is_empty()).unwrap_or(Path::new("."));
        Some((std::fs::canonicalize(folder).ok()?, p.file_name()?.to_string_lossy().into_owned()))
    };
    match (resolved(a), resolved(b)) {
        (Some((fa, na)), Some((fb, nb))) => fa == fb && names_alike(&na, &nb),
        _ => false,
    }
}

/// Whether two file names name one file in a folder: on Windows, alike but for case as its file
/// systems take them, which `CompareStringOrdinal` compares by: each letter made a capital by
/// the system's table, one for one (so `ß` is not `SS`, nor the ligature `ﬁ` `FI`, and the table
/// leaves some letters as they are that Unicode gives a capital: a final `ς` is not `σ`, nor
/// `ı` `I`). Elsewhere, the very same.
fn names_alike(a: &str, b: &str) -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::Globalization::{CSTR_EQUAL, CompareStringOrdinal};
        let (a, b): (Vec<u16>, Vec<u16>) = (a.encode_utf16().collect(), b.encode_utf16().collect());
        // SAFETY: two slices, which the call only reads.
        unsafe { CompareStringOrdinal(&a, &b, true) == CSTR_EQUAL }
    }
    #[cfg(not(windows))]
    {
        a == b
    }
}

/// The first file name of `stem` and `.opal` that is not `taken`: `photo.opal`, else
/// `photo 2.opal`, `photo 3.opal` and so on.
fn free_name(stem: &str, taken: impl Fn(&str) -> bool) -> String {
    let mut name = format!("{stem}.opal");
    let mut n = 2;
    while taken(&name) {
        name = format!("{stem} {n}.opal");
        n += 1;
    }
    name
}

/// The longest stem [`valid_stem`] gives, in UTF-16 units: with ` 9999.opal` after it, well
/// within the 255 a name may have on Windows' file systems.
const LONGEST_STEM: usize = 200;

/// `stem`, an image's name, made the stem of a file name Windows takes (on every system, so
/// that the file can be taken there too): each character Windows refuses in a name (`<>:"/\|?*`
/// and the control characters) made `_`; spaces at either end, and dots at the end, which
/// Windows drops, dropped; no longer than [`LONGEST_STEM`]; a name Windows keeps for a device
/// (`CON`, `NUL`, `COM1`…, before any dot, which it ignores after one) given `_` after it; and
/// nothing left, `Untitled`.
fn valid_stem(stem: &str) -> String {
    const REFUSED: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];
    let mut name: String = stem.chars().map(|c| if c.is_control() || REFUSED.contains(&c) { '_' } else { c }).collect();
    let mut units = 0;
    if let Some((cut, _)) = name.char_indices().find(|&(_, c)| {
        units += c.len_utf16();
        units > LONGEST_STEM
    }) {
        name.truncate(cut);
    }
    let name = name.trim_start_matches(' ').trim_end_matches([' ', '.']);
    if name.is_empty() {
        return "Untitled".to_owned();
    }
    let (device, rest) = name.split_at(name.find('.').unwrap_or(name.len()));
    let base = device.trim_end_matches(' ').to_uppercase();
    let numbered = ["COM", "LPT"].iter().any(|p| {
        let n = base.strip_prefix(p).unwrap_or_default();
        (n.len() == 1 && n.as_bytes()[0].is_ascii_digit()) || matches!(n, "¹" | "²" | "³")
    });
    if numbered || ["CON", "PRN", "AUX", "NUL"].contains(&base.as_str()) {
        format!("{device}_{rest}")
    } else {
        name.to_owned()
    }
}

/// The name a file is shown under.
pub(crate) fn file_title(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// What the Export dialog offers for `kind`: the extension a file is given, the kind's name,
/// and the extensions a file of it may have.
fn export_file_kind(kind: ExportKind) -> (&'static str, &'static str, &'static [&'static str]) {
    match kind {
        ExportKind::Png => ("png", "PNG image", &["png"]),
        ExportKind::Jpeg => ("jpg", "JPEG image", &["jpg", "jpeg"]),
    }
}

pub(crate) fn with_extension(mut path: PathBuf, ext: &str) -> PathBuf {
    let has = path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext));
    if !has {
        let mut name = path.file_name().unwrap_or_default().to_os_string();
        name.push(".");
        name.push(ext);
        path.set_file_name(name);
    }
    path
}

#[cfg(test)]
mod budget_tests {
    use super::*;

    #[test]
    fn between_frames_each_image_s_history_keeps_to_the_preference() {
        let mut st = AppState::new();
        st.create_image(&NewImage {
            width: 8,
            height: 8,
            background: Background::White,
            resolution: opal_core::units::DEFAULT_PPI,
        });
        assert_eq!(st.active().unwrap().history.budget(), u64::MAX);
        st.prefs.set("history.memory", crate::settings::Value::Float(0.5));
        // As a run with no window has it (see `headless`), as well as the window.
        st.between_frames(false);
        assert_eq!(st.active().unwrap().history.budget(), 500_000_000);
    }
}

/// Files and folders for tests.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// A folder of its own, removed when dropped (whether the test passed or not).
    pub(crate) fn folder() -> tempfile::TempDir {
        tempfile::Builder::new().prefix("opal-save-").tempdir().unwrap()
    }

    /// An Opal Studio file at `path`, of one white layer, "Background", 16 × 8 pixels.
    pub(crate) fn opal_file(path: &Path) {
        let mut ids = IdGen::default();
        let mut doc = Document::new(16, 8);
        let image = RasterImage::filled(&IRect::from_size(16, 8), pixel_from_f32([1.0; 4]));
        doc.insert(
            Position { parent: None, index: 0 },
            Layer::new_raster(ids.layer(), ids.object(), "Background", image),
        )
        .unwrap();
        opal_io::native::save(&doc, &ids, &[], path, &Default::default()).unwrap();
    }

    /// Saves image `id` (as Save As does, with `choose`), asked where in the Save As dialog,
    /// whose answer (the next of `file_answers`, if any) is taken, as the next frame takes it.
    pub(crate) fn save_as(st: &mut AppState, id: DocId, choose: bool, ctx: &egui::Context) {
        assert!(!st.save(id, choose, Then::Nothing, ctx), "saved without asking where");
        assert!(st.file_dialog.is_some(), "not asked where to save");
        st.open_file_dialog(&crate::file_dialog::testing::NoWindow);
        st.poll_file_dialog(ctx);
        assert!(st.file_dialog.is_none(), "the dialog was not answered");
    }
}

#[cfg(test)]
mod save_tests {
    use super::testing::{folder, opal_file, save_as};
    use super::*;
    use crate::file_dialog::testing::saves_asked;
    use crate::writer::testing::written;

    /// The layers' names in the file at `path`.
    fn names_in(path: &Path) -> Vec<String> {
        opal_io::native::load(path, None).unwrap().doc.layers.iter().map(|l| l.name.clone()).collect()
    }

    /// Adds a layer to the active image, as the New Layer command does.
    fn edit(st: &mut AppState) {
        st.run(Cmd::NewLayer, &egui::Context::default());
    }

    #[test]
    fn an_image_opened_from_an_opal_file_saves_to_it_without_asking_however_it_was_opened() {
        let folder = folder();
        let dir = folder.path();
        let ctx = egui::Context::default();
        // From the command line, or with Explorer's Open (`open_path`); through the Open dialog,
        // dropped on the window, or handed on by another instance (`open_later`); as a
        // reference (`open_reference`). Scripts' `open` is `open_later` too (see api.rs).
        type Open = fn(&mut AppState, &Path, &egui::Context);
        let ways: [(&str, Open); 3] = [
            ("command line", |st, path, _| st.open_path(path)),
            ("open dialog", |st, path, ctx| {
                st.open_later(vec![path.to_owned()], None, ctx);
                crate::opening::testing::wait(st);
            }),
            ("reference", |st, path, ctx| {
                st.open_reference(path.to_owned(), ctx);
                crate::opening::testing::wait(st);
            }),
        ];
        for (way, open) in ways {
            let path = dir.join(format!("{way}.opal"));
            opal_file(&path);
            let mut st = AppState::new();
            open(&mut st, &path, &ctx);
            let id = st.active_doc.unwrap_or_else(|| panic!("{way}: not opened"));
            assert_eq!(st.doc(id).unwrap().path.as_deref(), Some(path.as_path()), "{way}: opened without its file");
            edit(&mut st);
            assert!(st.doc(id).unwrap().is_dirty());
            assert!(st.save(id, false, Then::Nothing, &ctx), "{way}: not saved");
            written(&mut st);
            assert!(st.file_asked.is_empty(), "{way}: asked where to save: {:?}", st.file_asked);
            assert!(!st.doc(id).unwrap().is_dirty(), "{way}: not marked saved");
            assert_eq!(names_in(&path), ["Background", "Layer 2"], "{way}: the file was not written");
        }
    }

    #[test]
    fn a_file_another_image_has_open_is_not_saved_over() {
        let folder = folder();
        let dir = folder.path();
        let ctx = egui::Context::default();
        let taken = dir.join("photo.opal");
        opal_file(&taken);
        let mut st = AppState::new();
        st.open_path(&taken);
        let a = st.active_doc.unwrap();
        edit(&mut st);
        st.create_image(&NewImage { width: 4, height: 4, background: Background::White, resolution: 72.0 });
        let b = st.active_doc.unwrap();
        // The Save As dialog answered with the other image's file (Windows asked whether to
        // replace it, and was told yes).
        st.file_answers.push_back(taken.clone());
        save_as(&mut st, b, false, &ctx);
        assert!(!st.writer.busy(), "saved over the other image's file");
        written(&mut st);
        let said = st.messages.back().map(|m| (m.title.clone(), m.body.clone()));
        assert!(
            said.as_ref()
                .is_some_and(|(t, b)| t == "Could not save" && b.contains("\"photo.opal\" is open as another image")),
            "{said:?}"
        );
        assert_eq!(st.doc(b).unwrap().path, None);
        assert_eq!(names_in(&taken), ["Background"], "the file was written over");
        // Named otherwise (a relative way to it), it is the same file.
        let sub = dir.join("sub");
        std::fs::create_dir_all(&sub).unwrap();
        st.file_answers.push_back(sub.join("..").join("photo.opal"));
        save_as(&mut st, b, true, &ctx);
        assert!(!st.writer.busy(), "saved over it named another way");
        // The image that has it saves to it still; and once it is closed, the file is free.
        assert!(st.save(a, false, Then::Nothing, &ctx));
        written(&mut st);
        assert_eq!(names_in(&taken), ["Background", "Layer 2"]);
        st.close_now(a);
        st.file_answers.push_back(taken.clone());
        save_as(&mut st, b, false, &ctx);
        written(&mut st);
        assert_eq!(st.doc(b).unwrap().path.as_deref(), Some(taken.as_path()));
    }

    #[test]
    fn a_file_opened_by_another_name_for_it_shows_the_image_it_is_open_as() {
        let folder = folder();
        let dir = folder.path();
        let path = dir.join("photo.opal");
        opal_file(&path);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let mut st = AppState::new();
        st.open_path(&path);
        let first = st.active_doc.unwrap();
        st.create_image(&NewImage { width: 4, height: 4, background: Background::White, resolution: 72.0 });
        // The same file named another way: opened as a second image, each would save over the
        // other.
        st.open_path(&dir.join("sub").join("..").join("photo.opal"));
        assert_eq!(st.docs.len(), 2, "opened twice");
        assert_eq!(st.active_doc, Some(first), "the image it is open as is not shown");
    }

    #[test]
    fn a_save_that_fails_leaves_the_image_its_file_if_a_later_save_to_it_is_written() {
        let folder = folder();
        let dir = folder.path();
        let path = dir.join("later.opal");
        let ctx = egui::Context::default();
        let mut st = AppState::new();
        st.create_image(&NewImage { width: 4, height: 4, background: Background::White, resolution: 72.0 });
        let id = st.active_doc.unwrap();
        edit(&mut st);
        // Saved as a new file, and saved again before the first save is written: the first
        // fails (the disk full a moment), the second is written.
        let d = st.doc_mut(id).unwrap();
        let at = d.history.current();
        let before = (d.path.replace(path.clone()), std::mem::replace(&mut d.title, file_title(&path)));
        let first =
            Written::Save { doc: id, at, path: path.clone(), before, pinned: Vec::new(), history: true, claim: None };
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let fails: crate::writer::Job = Box::new(move |_| {
            let _ = wait.recv();
            Err("The disk is full.".into())
        });
        st.writer.write(first, Then::Nothing, fails, &ctx);
        assert!(st.save(id, false, Then::Nothing, &ctx), "the second save asked where");
        drop(go);
        written(&mut st);
        let said = st.messages.back().map(|m| m.title.clone());
        assert_eq!(said.as_deref(), Some("Could not save"));
        let d = st.doc(id).unwrap();
        assert_eq!(d.path.as_deref(), Some(path.as_path()), "the file written lost, the image without one");
        assert_eq!(d.title, "later.opal");
        assert!(!d.is_dirty(), "not saved, though its file holds it");
        assert_eq!(names_in(&path), ["Background", "Layer 2"]);
        // Three saves: to a new file, to it again, and as another; the first fails, the second
        // is written, the third fails: the image has the file the second wrote.
        let mut st = AppState::new();
        st.create_image(&NewImage { width: 4, height: 4, background: Background::White, resolution: 72.0 });
        let id = st.active_doc.unwrap();
        let (x, y) = (dir.join("x.opal"), dir.join("y.opal"));
        let held = |fail: bool| -> (crate::writer::Job, std::sync::mpsc::Sender<()>) {
            let (go, wait) = std::sync::mpsc::channel::<()>();
            let job: crate::writer::Job = Box::new(move |_| {
                let _ = wait.recv();
                if fail { Err("The disk is full.".into()) } else { Ok(()) }
            });
            (job, go)
        };
        let mut releases = Vec::new();
        for (to, fail) in [(&x, true), (&x, false), (&y, true)] {
            let d = st.doc_mut(id).unwrap();
            let at = d.history.current();
            let before = (d.path.replace(to.clone()), std::mem::replace(&mut d.title, file_title(to)));
            let save =
                Written::Save { doc: id, at, path: to.clone(), before, pinned: Vec::new(), history: true, claim: None };
            let (job, go) = held(fail);
            st.writer.write(save, Then::Nothing, job, &ctx);
            releases.push(go);
        }
        drop(releases);
        written(&mut st);
        assert_eq!(st.doc(id).unwrap().path.as_deref(), Some(x.as_path()), "the file the second save wrote lost");
    }

    #[test]
    fn a_save_that_fails_gives_back_no_file_another_image_has_opened_since() {
        let folder = folder();
        let dir = folder.path();
        let ctx = egui::Context::default();
        let x = dir.join("x.opal");
        opal_file(&x);
        let mut st = AppState::new();
        st.open_path(&x);
        let a = st.active_doc.unwrap();
        // Saved as another file, which fails; meanwhile its old file is opened as an image of
        // its own (the first no longer has it).
        let y = dir.join("y.opal");
        let d = st.doc_mut(a).unwrap();
        let at = d.history.current();
        let before = (d.path.replace(y.clone()), std::mem::replace(&mut d.title, file_title(&y)));
        let save =
            Written::Save { doc: a, at, path: y.clone(), before, pinned: Vec::new(), history: true, claim: None };
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let job: crate::writer::Job = Box::new(move |_| {
            let _ = wait.recv();
            Err("The disk is full.".into())
        });
        st.writer.write(save, Then::Nothing, job, &ctx);
        st.open_path(&x);
        let b = st.active_doc.unwrap();
        assert_ne!(a, b);
        drop(go);
        written(&mut st);
        assert_eq!(st.doc(a).unwrap().path, None, "two images given one file");
        assert_eq!(st.doc(b).unwrap().path.as_deref(), Some(x.as_path()));
    }

    #[test]
    fn a_file_a_save_still_to_be_written_makes_is_not_saved_over_named_otherwise() {
        let folder = folder();
        let dir = folder.path();
        let ctx = egui::Context::default();
        let mut st = AppState::new();
        st.create_image(&NewImage { width: 4, height: 4, background: Background::White, resolution: 72.0 });
        let a = st.active_doc.unwrap();
        st.create_image(&NewImage { width: 4, height: 4, background: Background::White, resolution: 72.0 });
        let b = st.active_doc.unwrap();
        // The first saved, its file not written yet; the second answered the same file in
        // another case (one file, on Windows) or the very same name.
        let photo = dir.join("Photo.opal");
        let d = st.doc_mut(a).unwrap();
        let at = d.history.current();
        let before = (d.path.replace(photo.clone()), std::mem::replace(&mut d.title, file_title(&photo)));
        let save =
            Written::Save { doc: a, at, path: photo.clone(), before, pinned: Vec::new(), history: true, claim: None };
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let job: crate::writer::Job = Box::new(move |_| {
            let _ = wait.recv();
            Ok(())
        });
        st.writer.write(save, Then::Nothing, job, &ctx);
        let other = if cfg!(windows) { dir.join("photo.opal") } else { photo.clone() };
        st.file_answers.push_back(other);
        save_as(&mut st, b, false, &ctx);
        assert_eq!(st.writer.pending().count(), 1, "saved over a file still to be written");
        drop(go);
        written(&mut st);
    }

    #[test]
    fn a_new_image_is_never_named_after_an_image_open() {
        let folder = folder();
        let dir = folder.path();
        let ctx = egui::Context::default();
        // Saved last time under the name suggested for it, and opened again.
        let path = dir.join("Untitled 1.opal");
        opal_file(&path);
        let mut st = AppState::new();
        st.open_path(&path);
        let opened = st.active_doc.unwrap();
        st.create_image(&NewImage { width: 4, height: 4, background: Background::White, resolution: 72.0 });
        let new = st.active_doc.unwrap();
        assert_eq!(st.doc(new).unwrap().title, "Untitled 2");
        // Saving it suggests its own name, not the opened image's file.
        edit(&mut st);
        save_as(&mut st, new, false, &ctx);
        assert!(!st.writer.busy(), "saved with the dialog cancelled");
        assert_eq!(saves_asked(&st), [(new, "Untitled 2.opal".to_owned())]);
        // Closed, the name is free again; numbers still count up.
        st.close_now(opened);
        st.create_image(&NewImage { width: 4, height: 4, background: Background::White, resolution: 72.0 });
        assert_eq!(st.active().unwrap().title, "Untitled 3");
        // Made before the file is opened, an image's name is the file's: saving it suggests
        // another.
        let mut st = AppState::new();
        st.create_image(&NewImage { width: 4, height: 4, background: Background::White, resolution: 72.0 });
        let new = st.active_doc.unwrap();
        st.open_path(&path);
        save_as(&mut st, new, false, &ctx);
        assert_eq!(saves_asked(&st), [(new, "Untitled 1 2.opal".to_owned())]);
    }
}

#[cfg(test)]
mod folder_save_tests {
    use super::testing::folder;
    use super::*;
    use crate::writer::testing::written;

    /// A new image in `st`, changed, renamed `title`.
    fn image(st: &mut AppState, title: &str) -> DocId {
        st.create_image(&NewImage { width: 4, height: 4, background: Background::White, resolution: 72.0 });
        st.run(Cmd::NewLayer, &egui::Context::default());
        let d = st.active_mut().unwrap();
        d.title = title.to_owned();
        d.id
    }

    /// The names of what is in `dir`, in order.
    fn listed(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> =
            std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn an_image_s_name_is_made_one_windows_takes_for_a_file() {
        assert_eq!(valid_stem(r#"a<b>c:d"e/f\g|h?i*j"#), "a_b_c_d_e_f_g_h_i_j");
        assert_eq!(valid_stem("tab\there\u{7}"), "tab_here_");
        assert_eq!(valid_stem("  draft. . "), "draft");
        for nothing in ["", "...", " . "] {
            assert_eq!(valid_stem(nothing), "Untitled", "{nothing:?}");
        }
        for (device, made) in
            [("CON", "CON_"), ("nul", "nul_"), ("Com3", "Com3_"), ("LPT¹", "LPT¹_"), ("aux.old", "aux_.old")]
        {
            assert_eq!(valid_stem(device), made);
        }
        for fine in ["COM10", "CONSOLE", "COM", "Concert", "v1.5 final"] {
            assert_eq!(valid_stem(fine), fine);
        }
        assert_eq!(valid_stem(&("x".repeat(300) + " end")), "x".repeat(LONGEST_STEM));
        // Cut short within a character of two UTF-16 units, the whole of it goes.
        let wide = "x".repeat(LONGEST_STEM - 1) + "😀";
        assert_eq!(valid_stem(&wide), "x".repeat(LONGEST_STEM - 1));
    }

    #[test]
    fn each_image_takes_the_first_name_not_taken_by_a_file_there_one_before_it_or_another_image_s_file() {
        let folder = folder();
        let dir = folder.path();
        for name in ["Untitled 1.opal", "UNTITLED 2.OPAL"] {
            std::fs::write(dir.join(name), b"theirs").unwrap();
        }
        let mut st = AppState::new();
        let ids = [
            image(&mut st, "Untitled 1"),
            image(&mut st, "Untitled 2"),
            image(&mut st, "photo.png"),
            image(&mut st, "photo.png"),
            image(&mut st, "What? <draft> | v2*"),
            image(&mut st, "con"),
            image(&mut st, "Sketch"),
            image(&mut st, "sketch"),
            image(&mut st, "ΟΔΟΣ"),
            image(&mut st, "οδοσ"),
            // A final sigma, which Windows' file systems tell apart from the others.
            image(&mut st, "οδος"),
        ];
        // Another image open, to be saved in the folder, under a name alike but for case (on
        // Windows), its file not written yet.
        let other = image(&mut st, "Other");
        st.doc_mut(other).unwrap().path = Some(dir.join("Photo.opal"));
        let files = st.files_in_folder(dir, &ids);
        assert!(files.iter().map(|(id, _)| id).eq(&ids), "not each image in turn: {files:?}");
        assert!(files.iter().all(|(_, path)| path.parent() == Some(dir)), "{files:?}");
        let names: Vec<String> = files.iter().map(|(_, path)| file_title(path)).collect();
        let windows = cfg!(windows);
        assert_eq!(
            names,
            [
                "Untitled 1 2.opal",
                if windows { "Untitled 2 2.opal" } else { "Untitled 2.opal" },
                if windows { "photo 2.opal" } else { "photo.opal" },
                if windows { "photo 3.opal" } else { "photo 2.opal" },
                "What_ _draft_ _ v2_.opal",
                "con_.opal",
                "Sketch.opal",
                if windows { "sketch 2.opal" } else { "sketch.opal" },
                "ΟΔΟΣ.opal",
                if windows { "οδοσ 2.opal" } else { "οδοσ.opal" },
                "οδος.opal",
            ]
        );
    }

    #[cfg(windows)]
    #[test]
    fn two_names_are_alike_just_when_the_file_system_takes_them_for_one() {
        // Some alike but for case as Windows' file systems take them, some alike only as
        // Unicode's case mappings have them (`ß` and `SS`, the ligature `ﬁ` and `FI`, a final `ς`
        // and `σ`, the dotless `ı` and `I`, the Kelvin sign and `K`), some not alike.
        const NAME_PAIRS: [(&str, &str); 22] = [
            ("photo.opal", "PHOTO.OPAL"),
            ("élan", "ÉLAN"),
            ("я", "Я"),
            ("σ", "Σ"),
            ("ΟΔΟΣ", "οδοσ"),
            ("ΟΔΟΣ", "οδος"),
            ("ς", "Σ"),
            ("Maße", "MASSE"),
            ("ß", "ẞ"),
            ("ﬁ", "FI"),
            ("ı", "I"),
            ("İ", "i"),
            ("ſ", "S"),
            ("\u{212A}", "k"),
            ("\u{212B}", "å"),
            ("Ω", "\u{2126}"),
            ("µ", "μ"),
            ("ǅ", "ǆ"),
            ("ｆ", "Ｆ"),
            ("ÿ", "Ÿ"),
            ("Ꭰ", "ꭰ"),
            ("a", "b"),
        ];
        let folder = folder();
        let dir = folder.path();
        // A folder that tells case apart (marked so, or on a file system of another system's)
        // cannot show how Windows' own take names.
        std::fs::write(dir.join("case"), b"").unwrap();
        if !dir.join("CASE").exists() {
            eprintln!("{} tells case apart; names were not compared with it", dir.display());
            return;
        }
        std::fs::remove_file(dir.join("case")).unwrap();
        for (a, b) in NAME_PAIRS {
            let made = dir.join(a);
            std::fs::write(&made, b"").unwrap();
            let one = dir.join(b).symlink_metadata().is_ok();
            std::fs::remove_file(&made).unwrap();
            let as_fs = if one { "one" } else { "two" };
            assert_eq!(names_alike(a, b), one, "{a:?} and {b:?}, which the file system takes for {as_fs}");
            assert_eq!(names_alike(b, a), one, "{b:?} and {a:?}, which the file system takes for {as_fs}");
        }
    }

    #[test]
    fn a_file_there_and_a_name_that_is_not_are_two_files() {
        let folder = folder();
        let dir = folder.path();
        // Saved as "Maße.opal" (not written yet), and a file "Masse.opal" there: two.
        std::fs::write(dir.join("Masse.opal"), b"theirs").unwrap();
        assert!(!same_file(&dir.join("Maße.opal"), &dir.join("Masse.opal")));
        // In a folder that tells case apart (on Windows, one so marked), a name in another case
        // than a file's is not that file.
        #[cfg(windows)]
        {
            let cased = dir.join("cased");
            std::fs::create_dir(&cased).unwrap();
            let marked = std::process::Command::new("fsutil")
                .args(["file", "setCaseSensitiveInfo"])
                .arg(&cased)
                .arg("enable")
                .output()
                .is_ok_and(|o| o.status.success());
            if !marked {
                eprintln!("a folder could not be made to tell case apart (fsutil); that part was not tried");
                return;
            }
            std::fs::write(cased.join("Photo.opal"), b"one").unwrap();
            assert!(!cased.join("photo.opal").exists(), "the folder does not tell case apart");
            assert!(!same_file(&cased.join("Photo.opal"), &cased.join("photo.opal")));
            assert!(!same_file(&cased.join("photo.opal"), &cased.join("Photo.opal")));
            // Neither there, the names decide as the system's file systems mostly take them.
            assert!(same_file(&cased.join("Draft.opal"), &cased.join("draft.opal")));
        }
    }

    #[test]
    fn a_file_made_in_the_folder_meanwhile_is_left_as_it_is_and_the_save_failing_stops_the_quit() {
        let folder = folder();
        let dir = folder.path();
        let ctx = egui::Context::default();
        let mut st = AppState::new();
        let ids = [image(&mut st, "Untitled 1"), image(&mut st, "Untitled 2")];
        // A write under way, which holds the saves back.
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let job: crate::writer::Job = Box::new(move |_| {
            let _ = wait.recv();
            Ok(())
        });
        st.writer.write(Written::Export { path: dir.join("other.png"), notes: Vec::new() }, Then::Nothing, job, &ctx);
        // "Save all to folder…" in the quit question: one dialog, for the folder.
        st.save_all(&ids, Then::Nothing, true, true, &ctx);
        st.go_on_saving();
        let asked = st.file_dialog.as_ref().map(|d| (d.ask.title.clone(), d.ask.picks));
        assert_eq!(asked, Some(("Save 2 Images to Folder".to_owned(), Picks::Folder)));
        st.file_answers.push_back(dir.to_owned());
        st.open_file_dialog(&crate::file_dialog::testing::NoWindow);
        st.poll_file_dialog(&ctx);
        assert!(st.save_run.is_none() && st.exit_after_work, "not quitting once the saves are written");
        // Each image has its file at once, as Save As gives it.
        let titles = ids.map(|id| st.doc(id).unwrap().title.clone());
        assert_eq!(titles, ["Untitled 1.opal", "Untitled 2.opal"]);
        // Something else makes the first one's before it is written.
        let theirs = dir.join("Untitled 1.opal");
        std::fs::write(&theirs, b"theirs").unwrap();
        drop(go);
        written(&mut st);
        assert!(std::fs::read(&theirs).unwrap() == b"theirs", "saved over");
        let said: Vec<(&str, &str)> = st.messages.iter().map(|m| (m.title.as_str(), m.body.as_str())).collect();
        assert!(matches!(said[..], [("Could not save 1 of 2 images", why)] if why.contains(MADE)), "{said:?}");
        let first = st.doc(ids[0]).unwrap();
        assert_eq!(
            (first.path.as_deref(), first.title.as_str()),
            (None, "Untitled 1"),
            "kept the file it failed to save"
        );
        let second = st.doc(ids[1]).unwrap();
        assert_eq!(second.path.as_deref(), Some(dir.join("Untitled 2.opal").as_path()));
        assert!(!second.is_dirty());
        assert_eq!(opal_io::native::load(&dir.join("Untitled 2.opal"), None).unwrap().doc.layers.len(), 2);
        assert_eq!(listed(dir), ["Untitled 1.opal", "Untitled 2.opal"], "left something behind");
        assert!(!st.exit_after_work && !st.exit_requested, "quit past the failure");
        let notice = format!("Saved 1 of 2 images to \"{}\".", dir.display());
        assert_eq!(st.notices.back().map(|(text, _)| text.as_str()), Some(notice.as_str()));
    }

    /// What a failure says of a file made in the folder by something else meanwhile.
    const MADE: &str = "\"Untitled 1.opal\" was made in";

    /// A write under way in `st`, which holds back those asked for after it until the sender
    /// returned is dropped.
    fn hold(st: &mut AppState, dir: &Path, ctx: &egui::Context) -> std::sync::mpsc::Sender<()> {
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let job: crate::writer::Job = Box::new(move |_| {
            let _ = wait.recv();
            Ok(())
        });
        st.writer.write(Written::Export { path: dir.join("other.png"), notes: Vec::new() }, Then::Nothing, job, ctx);
        go
    }

    #[test]
    fn a_save_asked_for_while_the_new_file_waits_replaces_it_only_if_that_one_wrote_it() {
        let folder = folder();
        let dir = folder.path();
        let ctx = egui::Context::default();
        let mut st = AppState::new();
        let ids = [image(&mut st, "Untitled 1"), image(&mut st, "Untitled 2")];
        let go = hold(&mut st, dir, &ctx);
        for id in ids {
            st.save_to_file(id, dir.join(format!("Untitled {}.opal", id.0)), Then::Nothing, true, &ctx);
        }
        // Each saved again (Save, or the close question's), changed, before it is written.
        for id in ids {
            st.show_doc(id);
            st.run(Cmd::NewLayer, &ctx);
            assert!(st.save(id, false, Then::Nothing, &ctx));
        }
        // The first one's file made by something else meanwhile.
        let theirs = dir.join(format!("Untitled {}.opal", ids[0].0));
        std::fs::write(&theirs, b"theirs").unwrap();
        drop(go);
        written(&mut st);
        assert!(std::fs::read(&theirs).unwrap() == b"theirs", "saved over by the save asked for after");
        assert_eq!(st.doc(ids[0]).unwrap().path, None, "kept a file it never wrote");
        let said: Vec<&str> = st.messages.iter().map(|m| m.body.as_str()).collect();
        assert!(said.len() == 2 && said.iter().all(|why| why.contains("was made in")), "{said:?}");
        // The second one's new file written, the save after it replaces it.
        let mine = dir.join(format!("Untitled {}.opal", ids[1].0));
        assert_eq!(opal_io::native::load(&mine, None).unwrap().doc.layers.len(), 3);
        assert!(!st.doc(ids[1]).unwrap().is_dirty());
    }

    #[test]
    fn a_save_to_the_new_file_named_otherwise_follows_the_save_that_makes_it() {
        let folder = folder();
        let dir = folder.path();
        std::fs::create_dir(dir.join("sub")).unwrap();
        let ctx = egui::Context::default();
        let mut st = AppState::new();
        let id = image(&mut st, "Untitled 1");
        let go = hold(&mut st, dir, &ctx);
        let new = dir.join("Untitled 1.opal");
        st.save_to_file(id, new.clone(), Then::Nothing, true, &ctx);
        // Saved again before it is written, to its file named another way (as a script's
        // save_as may name it): a relative way to it, and on Windows in another case.
        let named = if cfg!(windows) { "untitled 1.opal" } else { "Untitled 1.opal" };
        st.save_to(id, dir.join("sub").join("..").join(named), Then::Nothing, &ctx);
        // Made by something else meanwhile.
        std::fs::write(&new, b"theirs").unwrap();
        drop(go);
        written(&mut st);
        assert!(std::fs::read(&new).unwrap() == b"theirs", "saved over by the save named otherwise");
        let said: Vec<&str> = st.messages.iter().map(|m| m.body.as_str()).collect();
        assert!(said.len() == 2 && said.iter().all(|why| why.contains("was made in")), "{said:?}");
    }

    #[test]
    fn a_save_written_counts_though_one_to_its_file_named_otherwise_follows_and_is_cancelled() {
        let folder = folder();
        let dir = folder.path();
        std::fs::create_dir(dir.join("sub")).unwrap();
        let ctx = egui::Context::default();
        let mut st = AppState::new();
        let id = image(&mut st, "Untitled 1");
        let go = hold(&mut st, dir, &ctx);
        let file = dir.join("Untitled 1.opal");
        st.save_to(id, file.clone(), Then::Nothing, &ctx);
        // Saved again before it is written, to its file named another way (as a script's save_as
        // may name it); that save cancelled.
        let named = dir.join("sub").join("..").join("Untitled 1.opal");
        st.save_to(id, named.clone(), Then::Nothing, &ctx);
        let second = st.writer.pending().filter(|(w, _)| matches!(w, Written::Save { path, .. } if *path == named));
        second.for_each(|(_, progress)| progress.cancel());
        drop(go);
        written(&mut st);
        let d = st.doc(id).unwrap();
        assert_eq!(d.path.as_deref(), Some(file.as_path()));
        assert!(!d.is_dirty(), "not saved, though its file holds it");
    }

    #[test]
    fn a_save_s_claim_holds_however_its_write_ends_a_panic_too() {
        let error = || opal_io::IoError::Cancelled { path: "x.opal".into() };
        for own in [false, true] {
            // Panicking: the file left as it was, the image's own if it was.
            let claim = AtomicBool::new(!own);
            let panicked = std::panic::catch_unwind(|| staked(Some(&claim), own, || panic!("an encoder went wrong")));
            assert!(panicked.is_err());
            assert_eq!(claim.load(Ordering::Relaxed), own, "a write that panicked, the file the image's own: {own}");
            // Failing: likewise; written: the image's own.
            let claim = AtomicBool::new(!own);
            assert!(staked(Some(&claim), own, || Err(error())).is_err());
            assert_eq!(claim.load(Ordering::Relaxed), own, "a write that failed, the file the image's own: {own}");
            let claim = AtomicBool::new(false);
            assert!(staked(Some(&claim), own, || Ok(())).is_ok());
            assert!(claim.load(Ordering::Relaxed), "a file written not the image's own");
        }
    }

    #[test]
    fn a_folder_that_cannot_be_written_is_said_of_once() {
        let folder = folder();
        let gone = folder.path().join("gone");
        let ctx = egui::Context::default();
        let mut st = AppState::new();
        let ids = [image(&mut st, "Untitled 1"), image(&mut st, "Untitled 2"), image(&mut st, "Untitled 3")];
        st.save_all(&ids, Then::Nothing, true, true, &ctx);
        st.go_on_saving();
        st.file_answers.push_back(gone);
        st.open_file_dialog(&crate::file_dialog::testing::NoWindow);
        st.poll_file_dialog(&ctx);
        written(&mut st);
        let said: Vec<(&str, usize)> = st.messages.iter().map(|m| (m.title.as_str(), m.body.lines().count())).collect();
        assert_eq!(said, [("Could not save 3 of 3 images", 3)]);
        // Each line names the image's file, not the temporary one written first.
        let lines: Vec<&str> = st.messages[0].body.lines().collect();
        for (n, line) in (1..=3).zip(&lines) {
            assert!(line.contains(&format!("Untitled {n}.opal")) && !line.contains(".tmp"), "{lines:?}");
        }
        assert!(ids.iter().all(|&id| st.doc(id).unwrap().path.is_none()));
        assert!(!st.exit_after_work && !st.exit_requested, "quit past the failures");
        assert!(!st.notices.iter().any(|(text, _)| text.starts_with("Saved")), "{:?}", st.notices);
    }

    #[test]
    fn a_write_cancelled_is_counted_among_the_folder_s_and_said_with_the_others_not_written() {
        let folder = folder();
        let dir = folder.path();
        let ctx = egui::Context::default();
        let mut st = AppState::new();
        let ids = [image(&mut st, "Untitled 1"), image(&mut st, "Untitled 2"), image(&mut st, "Untitled 3")];
        let go = hold(&mut st, dir, &ctx);
        st.save_all(&ids, Then::Nothing, true, true, &ctx);
        st.go_on_saving();
        st.file_answers.push_back(dir.to_owned());
        st.open_file_dialog(&crate::file_dialog::testing::NoWindow);
        st.poll_file_dialog(&ctx);
        // The first one's file made by something else meanwhile; the second one's write
        // cancelled (the status bar's Cancel).
        std::fs::write(dir.join("Untitled 1.opal"), b"theirs").unwrap();
        let second = dir.join("Untitled 2.opal");
        let cancelled = st.writer.pending().filter(|(w, _)| matches!(w, Written::Save { path, .. } if *path == second));
        cancelled.for_each(|(_, progress)| progress.cancel());
        drop(go);
        written(&mut st);
        assert!(st.folder_saves.is_empty(), "the folder's writes were not all counted");
        let said: Vec<(&str, &str)> = st.messages.iter().map(|m| (m.title.as_str(), m.body.as_str())).collect();
        let cancel = "\"Untitled 2.opal\": the save was cancelled.";
        assert!(
            matches!(said[..], [("Could not save 2 of 3 images", why)] if why.contains(MADE) && why.contains(cancel)),
            "{said:?}"
        );
        let notice = format!("Saved 1 of 3 images to \"{}\".", dir.display());
        assert!(st.notices.iter().any(|(text, _)| *text == notice), "{:?}", st.notices);
        assert!(!st.notices.iter().any(|(text, _)| text.contains("was cancelled")), "said apart: {:?}", st.notices);
    }
}

#[cfg(test)]
mod history_file_tests {
    use super::testing::{folder, save_as};
    use super::*;
    use crate::writer::testing::written;

    /// The active image's history: each state's label, with those made from it.
    fn shape(st: &AppState) -> (Vec<(String, usize)>, String) {
        let h = &st.active().unwrap().history;
        (h.nodes().map(|(_, n)| (n.label.clone(), n.children.len())).collect(), h.node(h.current()).label.clone())
    }

    fn names(st: &AppState) -> Vec<String> {
        st.active().unwrap().doc().layers.iter().map(|l| l.name.clone()).collect()
    }

    fn new_image(st: &mut AppState) -> DocId {
        st.create_image(&NewImage { width: 8, height: 8, background: Background::White, resolution: 72.0 });
        st.active_doc.unwrap()
    }

    #[test]
    fn an_images_history_saved_in_its_file_is_there_once_it_is_opened_again() {
        let folder = folder();
        let dir = folder.path();
        let path = dir.join("kept.opal");
        let ctx = egui::Context::default();
        let mut st = AppState::new();
        let id = new_image(&mut st);
        assert!(st.doc(id).unwrap().keeps_history(), "not kept by default");
        st.run(Cmd::NewLayer, &ctx);
        st.run(Cmd::Undo, &ctx);
        // A branch: the layer added first is the other way from here.
        st.run(Cmd::NewGroup, &ctx);
        st.run(Cmd::SelectAll, &ctx);
        let (before, saved_shape) = (names(&st), shape(&st));
        st.file_answers.push_back(path.clone());
        save_as(&mut st, id, false, &ctx);
        written(&mut st);
        st.close_now(id);
        st.open_path(&path);
        let opened = st.active_doc.unwrap();
        assert_eq!(shape(&st), saved_shape, "not the history saved");
        let d = st.doc(opened).unwrap();
        assert!(!d.is_dirty() && d.saved_at == Some(d.history.current()), "not saved as it was opened");
        assert!(d.doc().selected().is_some() && d.keeps_history());
        assert_eq!(names(&st), before);
        // Undo goes on past where it was opened: the selection, the group, back to the image
        // as made; redo follows the branch last visited, and the other is there.
        st.run(Cmd::Undo, &ctx);
        assert!(st.active().unwrap().doc().selected().is_none(), "the selection was not undone");
        st.run(Cmd::Undo, &ctx);
        assert_eq!(names(&st), ["Background"]);
        assert!(availability(&st, Cmd::Undo).is_err(), "more to undo than was done");
        st.run(Cmd::Redo, &ctx);
        assert_eq!(names(&st), ["Background", "Group 2"]);
    }

    #[test]
    fn an_image_may_be_saved_without_its_history_and_its_file_keeps_the_choice() {
        let folder = folder();
        let dir = folder.path();
        let path = dir.join("chosen.opal");
        let ctx = egui::Context::default();
        let mut st = AppState::new();
        let id = new_image(&mut st);
        st.run(Cmd::NewLayer, &ctx);
        st.file_answers.push_back(path.clone());
        save_as(&mut st, id, false, &ctx);
        written(&mut st);
        assert!(opal_io::native::load(&path, None).unwrap().history.is_some());
        // Choosing otherwise is a change to save, unless chosen back.
        assert_eq!(crate::commands::checked(&st, Cmd::SaveHistory), Some(true));
        st.run(Cmd::SaveHistory, &ctx);
        assert_eq!(crate::commands::checked(&st, Cmd::SaveHistory), Some(false));
        assert!(st.doc(id).unwrap().is_dirty(), "the choice is not a change to save");
        st.run(Cmd::SaveHistory, &ctx);
        assert!(!st.doc(id).unwrap().is_dirty());
        st.run(Cmd::SaveHistory, &ctx);
        assert!(st.save(id, false, Then::Nothing, &ctx));
        written(&mut st);
        assert!(!st.doc(id).unwrap().is_dirty(), "not saved with the choice");
        let file = opal_io::native::load(&path, None).unwrap();
        assert!(file.history.is_none() && file.keeps_history == Some(false));
        // Opened again, it keeps none, whatever new images do, with nothing to save.
        st.close_now(id);
        st.open_path(&path);
        assert!(!st.active().unwrap().keeps_history());
        assert!(!st.active().unwrap().is_dirty(), "opened unsaved");
        assert_eq!(st.active().unwrap().history.nodes().count(), 1);
        new_image(&mut st);
        assert!(st.active().unwrap().keeps_history());
        // The preference is new images' choice.
        st.prefs.set("history.save", Value::Bool(false));
        new_image(&mut st);
        assert!(!st.active().unwrap().keeps_history());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn a_long_notice_is_shown_long_enough_to_read_and_notices_are_kept() {
        assert_eq!(notice_shown("Saved."), NOTICE_SHOWN);
        let long = "word ".repeat(40);
        let shown = notice_shown(&long);
        assert!(shown > NOTICE_SHOWN && shown < std::time::Duration::from_secs(30), "{shown:?}");
        assert_eq!(notice_shown(&"word ".repeat(1000)), std::time::Duration::from_secs(30));
        let mut st = AppState::new();
        st.notify("One.");
        st.notify("Two.");
        st.notify("Two.");
        let kept: Vec<&str> = st.notices.iter().map(|(t, _)| t.as_str()).collect();
        assert_eq!(kept, ["One.", "Two."], "the same note twice kept twice");
        assert_eq!(st.notices[0].1.len(), 8, "{:?}", st.notices[0].1);
        for i in 0..NOTICES_KEPT + 5 {
            st.notify(format!("Note {i}."));
        }
        assert_eq!(st.notices.len(), NOTICES_KEPT);
        assert_eq!(st.notices.back().map(|(t, _)| t.as_str()), Some("Note 34."));
        // A note of progress taken down, no longer so: off the list too.
        st.notify("Reading the clipboard…");
        st.take_down("Reading the clipboard…");
        assert_eq!(st.notices.back().map(|(t, _)| t.as_str()), Some("Note 34."));
    }

    fn app_with_image() -> AppState {
        let mut st = AppState::new();
        st.create_image(&NewImage {
            width: 300,
            height: 200,
            background: Background::White,
            resolution: opal_core::units::DEFAULT_PPI,
        });
        st
    }

    fn ctx() -> egui::Context {
        egui::Context::default()
    }

    #[test]
    fn files_dropped_while_a_dialog_is_open_wait_until_it_closes() {
        let mut st = app_with_image();
        let first = st.active_doc;
        let path = std::env::temp_dir().join(format!("opal-dropped-{}.png", std::process::id()));
        image::RgbaImage::new(4, 4).save(&path).unwrap();
        // Behind a dialog, it would become the image the dialog acts on: it waits.
        st.rotate_by = Some(RotateBy { degrees: 30.0, grow: true });
        st.dropped.push_back(path.clone());
        let ctx = egui::Context::default();
        st.open_dropped(&ctx);
        assert_eq!(st.active_doc, first, "opened behind the dialog");
        assert_eq!(st.dropped.len(), 1);
        st.rotate_by = None;
        st.open_dropped(&ctx);
        crate::opening::testing::wait(&mut st);
        let _ = std::fs::remove_file(&path);
        assert!(st.dropped.is_empty());
        assert_eq!(st.docs.len(), 2);
        assert_ne!(st.active_doc, first, "not opened once the dialog closed");
    }

    #[test]
    fn an_export_needing_more_memory_than_is_free_is_refused() {
        let mut st = app_with_image();
        let doc = st.active().unwrap().doc().clone();
        let path = std::env::temp_dir().join(format!("opal-refused-{}.png", std::process::id()));
        let png = ExportFormat::Png { sixteen_bit: false };
        st.export_to(
            doc,
            path.clone(),
            png,
            None,
            opal_io::metadata::Keep::All,
            Some(crate::memory::Allowance::memory(Some(1000))),
            Then::Nothing,
            &ctx(),
        );
        for _ in 0..1000 {
            st.poll_writes(false);
            if !st.writer.busy() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let exists = path.exists();
        let _ = std::fs::remove_file(&path);
        assert!(!exists, "written all the same");
        let said = st.messages.back().map(|m| (m.title.as_str(), m.body.as_str()));
        assert!(said.is_some_and(|(t, b)| t == "Could not export" && b.contains("memory")), "{said:?}");
    }

    #[test]
    fn a_copy_needing_more_memory_than_is_free_is_refused() {
        let mut st = app_with_image();
        st.copy_within(true, crate::memory::Allowance::memory(Some(1000)), None, &ctx());
        let said = st.messages.back().map(|m| (m.title.as_str(), m.body.as_str()));
        assert!(said.is_some_and(|(t, b)| t == "Copy" && b.contains("memory")), "{said:?}");
        st.poll_copies();
        assert!(st.notice.is_none(), "copied all the same");
        st.copy_within(true, crate::memory::Allowance::memory(None), None, &ctx());
        st.poll_copies();
        assert!(st.notice.as_ref().is_some_and(|n| n.0.starts_with("Copied")), "{:?}", st.notice);
    }

    #[test]
    fn images_may_keep_the_share_of_memory_the_preference_says() {
        assert_eq!(tile_budget(60.0, Some(32_000_000_000)), Some(19_200_000_000));
        assert_eq!(tile_budget(100.0, Some(8_000_000_000)), Some(8_000_000_000));
        assert_eq!(tile_budget(60.0, None), None, "not knowing the memory, nothing goes to disk");
        assert_eq!(tile_budget(AppState::new().prefs.f64("memory.tiles"), Some(10_000)), Some(6_000), "60% by default");
    }

    #[test]
    fn a_new_white_image_shares_its_tiles_alike() {
        // Tiles inside, along the right edge, along the bottom, and the corner.
        let img = RasterImage::filled(&IRect::from_size(1000, 600), pixel_from_f32([1.0; 4]));
        let distinct: std::collections::HashSet<*const opal_core::tile::Tile> =
            img.tiles().map(|(_, t)| Arc::as_ptr(t)).collect();
        assert_eq!((img.tile_count(), distinct.len()), (12, 4));
        assert_eq!(img.pixel(999, 599), pixel_from_f32([1.0; 4]));
        assert_eq!(img.pixel(1000, 599)[3].to_f32(), 0.0);
        assert_eq!(img.pixel(999, 600)[3].to_f32(), 0.0);
    }

    #[test]
    fn a_new_white_image_is_white_inside_and_empty_outside() {
        let st = app_with_image();
        let d = st.active().unwrap();
        let img = d.doc().layers[0].objects()[0].image().clone();
        assert_eq!(img.pixel(299, 199), pixel_from_f32([1.0; 4]));
        assert_eq!(img.pixel(300, 0)[3].to_f32(), 0.0, "nothing beyond the canvas");
        assert!(!d.history.can_undo());
    }

    #[test]
    fn layer_commands_build_and_undo() {
        let mut st = app_with_image();
        let c = ctx();
        st.run(Cmd::NewLayer, &c);
        st.run(Cmd::Duplicate, &c);
        let d = st.active().unwrap();
        assert_eq!(d.doc().layers.len(), 3);
        let names: Vec<_> = d.doc().layers.iter().map(|l| l.name.clone()).collect();
        assert_eq!(names, ["Background", "Layer 2", "Layer 2 copy"]);
        assert_eq!(d.active_layer(), Some(d.doc().layers[2].id), "the copy is active");
        st.run(Cmd::MoveDown, &c);
        assert_eq!(st.active().unwrap().doc().layers[1].name, "Layer 2 copy");
        st.run(Cmd::Undo, &c);
        st.run(Cmd::Undo, &c);
        assert_eq!(st.active().unwrap().doc().layers.len(), 2);
    }

    #[test]
    fn merge_down_bakes_both_layers_into_the_lower() {
        let mut st = app_with_image();
        let c = ctx();
        st.run(Cmd::NewLayer, &c);
        let d = st.active_mut().unwrap();
        let top = d.active_layer().unwrap();
        d.apply::<()>("paint", |doc, ids| {
            let mut img = RasterImage::new();
            img.set_pixel(0, 0, pixel_from_f32([0.0, 0.0, 0.5, 0.5]));
            *doc.layer_mut(top).unwrap() = Layer::new_raster(top, ids.object(), "Layer 2", img);
            Ok(())
        })
        .unwrap();
        let bottom = d.doc().layers[0].id;
        st.run(Cmd::MergeDown, &c);
        let d = st.active().unwrap();
        assert_eq!(d.doc().layers.len(), 1);
        assert_eq!(d.doc().layers[0].id, bottom);
        assert_eq!(d.active_layer(), Some(bottom));
        let px = d.doc().layers[0].objects()[0].image().pixel(0, 0);
        // Half-transparent blue over white.
        let px = opal_core::tile::pixel_to_f32(px);
        let want = [0.5, 0.5, 1.0, 1.0];
        assert!(px.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-3), "{px:?}");
    }

    #[test]
    fn unavailable_commands_explain_themselves() {
        let mut st = AppState::new();
        assert_eq!(availability(&st, Cmd::Save), Err("Open or create an image first.".into()));
        st.create_image(&NewImage {
            width: 10,
            height: 10,
            background: Background::Transparent,
            resolution: opal_core::units::DEFAULT_PPI,
        });
        assert!(availability(&st, Cmd::Undo).unwrap_err().contains("Nothing to undo"));
        assert!(availability(&st, Cmd::MergeDown).unwrap_err().contains("no layer below"));
        st.run(Cmd::ToggleLock, &ctx());
        assert!(availability(&st, Cmd::DeleteLayer).unwrap_err().contains("locked"));
        // Running an unavailable command tells the user rather than doing nothing.
        st.run(Cmd::DeleteLayer, &ctx());
        assert_eq!(st.active().unwrap().doc().layers.len(), 1);
        assert!(st.messages.back().unwrap().body.contains("locked"));
    }

    #[test]
    fn duplicates_get_fresh_ids_throughout() {
        let mut ids = IdGen::default();
        let mut g = Layer::new_group(ids.layer(), "g");
        if let opal_core::document::LayerContent::Group(c) = &mut g.content {
            c.push(Arc::new(Layer::new_raster(ids.layer(), ids.object(), "x", RasterImage::new())));
        }
        let copy = crate::layer_ops::copy_with_new_ids(&g, &mut ids);
        let child = &copy.children().unwrap()[0];
        assert_ne!(copy.id, g.id);
        assert_ne!(child.id, g.children().unwrap()[0].id);
    }

    #[test]
    fn extensions_are_added_only_when_missing() {
        assert_eq!(with_extension(PathBuf::from("a/b"), "opal"), PathBuf::from("a/b.opal"));
        assert_eq!(with_extension(PathBuf::from("a/b.OPAL"), "opal"), PathBuf::from("a/b.OPAL"));
        assert_eq!(with_extension(PathBuf::from("a/b.png"), "opal"), PathBuf::from("a/b.png.opal"));
    }

    #[test]
    fn f1_over_a_command_opens_its_group_s_help() {
        let mut st = app_with_image();
        st.ribbon.hovered = Some(Cmd::MergeDown);
        st.run(Cmd::Help, &ctx());
        let (t, g) = crate::commands::RIBBON
            .iter()
            .enumerate()
            .find_map(|(t, tab)| tab.groups.iter().position(|g| g.cmds.contains(&Cmd::MergeDown)).map(|g| (t, g)))
            .unwrap();
        assert_eq!(st.help, Some(HelpTopic::Group(t, g)));
    }

    #[test]
    fn locked_layers_stop_flatten_and_deleting_their_group() {
        let mut st = app_with_image();
        let c = ctx();
        st.run(Cmd::ToggleLock, &c);
        assert!(availability(&st, Cmd::Flatten).unwrap_err().contains("locked"));
        st.run(Cmd::ToggleLock, &c);
        // A locked layer inside an unlocked group.
        st.run(Cmd::NewGroup, &c);
        let group = st.active().unwrap().active_layer().unwrap();
        let bg = st.active().unwrap().doc().layers[0].id;
        st.move_layer_to(bg, Position { parent: Some(group), index: 0 });
        st.active_mut().unwrap().select_only(bg);
        st.run(Cmd::ToggleLock, &c);
        st.active_mut().unwrap().select_only(group);
        assert!(availability(&st, Cmd::DeleteLayer).unwrap_err().contains("locked"));
    }

    #[test]
    fn a_rename_finishes_in_the_document_it_began_in() {
        let mut st = app_with_image();
        let a = st.active_doc.unwrap();
        let layer = st.active().unwrap().active_layer().unwrap();
        st.run(Cmd::Rename, &ctx());
        st.renaming.as_mut().unwrap().2 = "Sky".into();
        // Another image opens, with a layer of the same identifier, before Enter.
        st.create_image(&NewImage {
            width: 10,
            height: 10,
            background: Background::White,
            resolution: opal_core::units::DEFAULT_PPI,
        });
        let b = st.active_doc.unwrap();
        assert_ne!(a, b);
        st.finish_rename(true);
        assert_eq!(st.doc(a).unwrap().doc().layer(layer).unwrap().name, "Sky");
        assert_eq!(st.doc(b).unwrap().doc().layers[0].name, "Background");
    }

    #[test]
    fn suggested_names_drop_the_old_extension() {
        let mut st = AppState::new();
        st.create_image(&NewImage {
            width: 10,
            height: 10,
            background: Background::White,
            resolution: opal_core::units::DEFAULT_PPI,
        });
        let d = st.active_mut().unwrap();
        d.title = "photo.jpg".into();
        assert_eq!(d.stem(), "photo");
        d.title = "Untitled 3".into();
        assert_eq!(d.stem(), "Untitled 3");
    }

    #[test]
    fn hiding_content_beyond_the_canvas_keeps_its_strength() {
        let mut st = AppState::new();
        st.prefs.set("canvas.off_canvas", Value::Float(60.0));
        st.run(Cmd::ToggleOffCanvas, &ctx());
        st.run(Cmd::ToggleOffCanvas, &ctx());
        assert_eq!(st.prefs.f64("canvas.off_canvas"), 60.0);
        assert_eq!(crate::commands::checked(&st, Cmd::ToggleOffCanvas), Some(true));
    }
}
