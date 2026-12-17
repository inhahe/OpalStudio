//! The application: the window's layout, keyboard handling, and the panel tree.

use crate::canvas;
use crate::commands::Cmd;
use crate::config;
use crate::dialogs;
use crate::doc::DocId;
use crate::gpu::CanvasRenderer;
use crate::gpu_memory::GpuMemory;
use crate::help;
use crate::icons;
use crate::panels;
use crate::ribbon::{self, button_keytips, tab_keytips};
use crate::state::{AppState, Confirm, Keytips, ScreenMode};
use crate::theme;
use crate::tools::ToolId;
use eframe::egui::{self, Event, Key, Modifiers, RichText, ViewportCommand};
use egui_tiles::{SimplificationOptions, TileId, Tiles, UiResponse};
use opal_io::bytes;
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// What a tile of the panel tree shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    /// Shown where the images go while none is open.
    Welcome,
    Document(DocId),
    Layers,
    /// The steps that make the active image's selection (`selection_panel`).
    Selection,
    History,
    ToolSettings,
    /// What scripts run from the editor print.
    Console,
    /// The colours under the pointer and at the color samplers (`color_sampler`).
    Info,
}

pub struct OpalApp {
    st: AppState,
    tree: egui_tiles::Tree<Pane>,
    gpu_memory: Option<GpuMemory>,
    last_gpu_poll: Option<Instant>,
    /// Whether Alt was down last frame, and whether it has been pressed alone (for keytips).
    alt_down: bool,
    alt_alone: bool,
    /// While R is held (pressed outside a field): when it was pressed, and whether anything
    /// else (a button, another key) was pressed meanwhile (see [`OpalApp::rotate_key`]).
    r_held: Option<(std::time::Instant, bool)>,
    /// Whether the status bar's angle was being dragged or typed into last frame: shown still,
    /// though the view is straight now, so that a drag through straight goes on.
    angle_in_use: bool,
    /// Whether a field had the keyboard at the end of the last frame: the keys pressed since
    /// are its, though egui lets go of the focus on Esc before the frame begins.
    field_had_keys: bool,
    /// Whether the window has been put where windows go on its monitor ([`fit_to_monitor`]):
    /// once, at the start, as soon as where it is can be told.
    fitted_to_monitor: bool,
    /// Where windows go on the monitor at a point ([`work_area`]; another in tests).
    work_area: fn(egui::Pos2) -> Option<egui::Rect>,
    /// What the status bar is to show of what other threads change, in place of reading it,
    /// in tests ([`OpalApp::pretend_status`]).
    #[cfg(test)]
    status_given: Option<StatusSeen>,
    /// Whether settings are saved (not in tests).
    persist: bool,
    /// The images shown, and their views, at the end of the last frame, and the active one then
    /// (Lock Views matches the others to whichever has moved since: see `sync_views`).
    last_views: Vec<(DocId, crate::doc::View)>,
    views_active: Option<DocId>,
    /// The image active at the end of the last frame: images opened go into its tabs.
    last_active: Option<DocId>,
    /// The API's connection for scripts and assistants (not in tests); `None` if it could
    /// not be opened.
    server: Option<crate::server::Server>,
    /// Whether another editor served scripts when this one started: this one takes over
    /// once that one has gone (see [`OpalApp::take_over_serving`]).
    server_waits: bool,
    /// When this one last looked whether it could, and last asked the other one.
    server_looked: (std::time::Instant, std::time::Instant),
    /// MCP over HTTP, while the preference has it served (and this editor serves scripts).
    mcp_http: Option<crate::mcp_http::HttpServer>,
    /// The port it could not be served on, not tried again until the preferences change.
    mcp_http_failed: Option<u16>,
    /// Whether the window was last asked to be full screen (see `AppState::screen`), and
    /// whether it has been seen so since.
    full_screen: bool,
    full_screen_seen: bool,
    /// Whether the window has been brought up, minimized, for the dialog open now (once for
    /// each: minimized again, it is left so).
    brought_up: bool,
    /// While the window's input is dropped, a file dialog being open: where egui last knew the
    /// pointer to be as it began, where a button held then is let go once it ends.
    input_dropped: Option<egui::Pos2>,
}

impl OpalApp {
    /// Sets up the app; `files` are opened at once (from the command line).
    pub fn new(cc: &eframe::CreationContext<'_>, files: Vec<PathBuf>) -> OpalApp {
        OpalApp::create(cc, files, true)
    }

    /// The app as tests use it: the user's saved settings are neither read nor written.
    #[cfg(test)]
    pub fn for_tests(cc: &eframe::CreationContext<'_>) -> OpalApp {
        OpalApp::create(cc, Vec::new(), false)
    }

    fn create(cc: &eframe::CreationContext<'_>, files: Vec<PathBuf>, persist: bool) -> OpalApp {
        theme::install_fonts(&cc.egui_ctx);
        crate::paste_keys::wake(&cc.egui_ctx);
        // Ctrl+Plus and Ctrl+Minus zoom the canvas; the interface's size is a preference.
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let mut st = AppState::new();
        st.repaint = cc.egui_ctx.clone();
        if persist {
            config::load(&mut st);
        }
        st.apply_prefs(&cc.egui_ctx);
        crate::number_field::load_entries(&cc.egui_ctx, st.field_entries.clone());
        // Before any file is opened, so that its tiles may go to disk.
        st.apply_tile_budget();
        let mut gpu_memory = None;
        if let Some(rs) = cc.wgpu_render_state.as_ref() {
            CanvasRenderer::install(rs);
            let info = rs.adapter.get_info();
            st.gpu.adapter = info.name.clone();
            st.gpu.backend = format!("{:?}", info.backend);
            gpu_memory = Some(GpuMemory::new(info.vendor, info.device));
        }
        for f in files {
            st.open_path(&f);
        }
        let tree = default_tree(&st);
        st.opened.clear();
        let (server, server_waits) = if persist { start_server(&mut st, &cc.egui_ctx) } else { (None, false) };
        OpalApp {
            st,
            tree,
            gpu_memory,
            last_gpu_poll: None,
            alt_down: false,
            field_had_keys: false,
            fitted_to_monitor: false,
            last_views: Vec::new(),
            views_active: None,
            last_active: None,
            full_screen: false,
            full_screen_seen: false,
            brought_up: false,
            input_dropped: None,
            #[cfg(test)]
            status_given: None,
            work_area,
            alt_alone: false,
            r_held: None,
            angle_in_use: false,
            persist,
            server,
            server_waits,
            server_looked: (std::time::Instant::now(), std::time::Instant::now()),
            mcp_http: None,
            mcp_http_failed: None,
        }
    }

    /// The state, for tests.
    #[cfg(test)]
    pub fn state(&self) -> &AppState {
        &self.st
    }

    #[cfg(test)]
    pub fn state_mut(&mut self) -> &mut AppState {
        &mut self.st
    }

    /// The documents whose tabs are showing, for tests.
    #[cfg(test)]
    pub fn shown_docs(&self) -> Vec<DocId> {
        shown_docs(&self.tree)
    }

    /// Sets the share of the root container's first child (the documents), for tests;
    /// returns it.
    #[cfg(test)]
    pub fn set_root_share(&mut self, share: f32) -> f32 {
        let root = self.tree.root().expect("the tree has a root");
        let Some(egui_tiles::Tile::Container(egui_tiles::Container::Linear(l))) = self.tree.tiles.get_mut(root) else {
            panic!("the root is a row")
        };
        let first = l.children[0];
        l.shares.set_share(first, share);
        share
    }

    /// The share of the root container's first child, for tests.
    #[cfg(test)]
    pub fn root_share(&self) -> f32 {
        let root = self.tree.root().expect("the tree has a root");
        let Some(egui_tiles::Tile::Container(egui_tiles::Container::Linear(l))) = self.tree.tiles.get(root) else {
            panic!("the root is a row")
        };
        l.shares[l.children[0]]
    }

    /// Gives the tabs holding `pane` the share `share` of the column or row they are in, for
    /// tests.
    #[cfg(test)]
    pub fn set_pane_share(&mut self, pane: Pane, share: f32) {
        let tiles = &mut self.tree.tiles;
        let tabs = tiles.find_pane(&pane).and_then(|p| tiles.parent_of(p)).expect("the pane is in tabs");
        let Some(egui_tiles::Tile::Container(egui_tiles::Container::Linear(l))) =
            tiles.parent_of(tabs).and_then(|c| tiles.get_mut(c))
        else {
            panic!("its tabs are in a column or row")
        };
        l.shares.set_share(tabs, share);
    }

    /// Brings `pane`'s tab to the front, for tests.
    #[cfg(test)]
    pub fn show(&mut self, pane: Pane) {
        show_pane(&mut self.tree, pane);
    }

    /// Where `pane`'s contents showed in the last frame (below its tab, within its inset), for
    /// tests.
    #[cfg(test)]
    pub fn pane_rect(&self, pane: Pane) -> egui::Rect {
        let tile = self.tree.tiles.find_pane(&pane).expect("the pane is in the tree");
        self.tree.tiles.rect(tile).expect("the pane was shown").shrink(f32::from(PANE_INSET))
    }

    /// Makes the status bar show `scripts` connected (none in a step, none shut out) and
    /// `on_disk` bytes of tiles on disk, whatever the server and the tile store say, for tests.
    #[cfg(test)]
    pub fn pretend_status(&mut self, scripts: usize, on_disk: u64) {
        let tiles = opal_core::store::Status { on_disk, ..Default::default() };
        self.status_given = Some(StatusSeen { clients: scripts, steps: Vec::new(), shut_out: false, tiles });
    }

    /// Makes the GPU memory shown `memory` (used and budget, in bytes), no longer polled, for
    /// tests.
    #[cfg(test)]
    pub fn pin_gpu_memory(&mut self, memory: (u64, u64)) {
        self.st.gpu.memory = Some(memory);
        self.gpu_memory = None;
    }

    /// Makes `f` say where windows go on the monitor at a point, for tests.
    #[cfg(test)]
    pub fn set_work_area(&mut self, f: fn(egui::Pos2) -> Option<egui::Rect>) {
        self.work_area = f;
    }

    /// Whether the start page is in the panel tree, for tests.
    #[cfg(test)]
    pub fn shows_welcome(&self) -> bool {
        self.tree.tiles.find_pane(&Pane::Welcome).is_some()
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        // Taken every frame, so a press made while a dialog is open or a field has the
        // keyboard does not paste later.
        let paste_presses = crate::paste_keys::take();
        // While a dialog is open, keys belong to it: no command may change what is behind
        // it, or the dialog's own fields.
        if self.st.dialog_open() {
            self.alt_down = false;
            self.alt_alone = false;
            return;
        }
        // Esc typed into a field leaves the field, not the box the field is about.
        let typing = ctx.egui_wants_keyboard_input() || self.field_had_keys;
        // While a mouse button is held on an image, or a drag on it is under way (one may
        // outlive the button, Space making the tool the hand), keys that would change it do
        // nothing (as in Photoshop): a drag works its edit out again from where it began, and
        // would carry on past what they did. Esc still gives up what it gives up (a paste being
        // read first, as ever), and the view's keys act.
        let held = self.st.canvas_held && ctx.input(|i| i.pointer.any_down());
        if !typing && (held || self.st.active().is_some_and(crate::doc::DocState::dragging)) {
            if keys_held_back(ctx) || paste_presses > 0 {
                self.st.notify(KEYS_WAIT);
            }
            if !egui::Popup::is_any_open(ctx) {
                self.cancel_paste_key(ctx);
                self.editing_keys(ctx);
            }
            // Alt held with the button is not alone (and is down, when let go of after it).
            (self.alt_down, self.alt_alone) = (ctx.input(|i| i.modifiers.alt), false);
            return self.view_keys(ctx);
        }
        if !typing {
            self.clipboard_events(ctx, paste_presses);
            // (A menu open takes Esc and the keys that move about it: closed, nothing else is.)
            if !egui::Popup::is_any_open(ctx) {
                self.cancel_paste_key(ctx);
                self.editing_keys(ctx);
            }
        }
        // Keytips: Alt pressed and released on its own toggles them. Held with a button down
        // (pressed in the middle of a drag, to draw from the middle, say), it is not alone.
        let (alt, other_input) = ctx.input(|i| {
            let other = i.pointer.any_down()
                || i.events.iter().any(|e| {
                    matches!(
                        e,
                        Event::Key { pressed: true, .. } | Event::PointerButton { .. } | Event::MouseWheel { .. }
                    )
                });
            (i.modifiers.alt, other)
        });
        if alt && !self.alt_down {
            self.alt_alone = true;
        }
        if alt && other_input {
            self.alt_alone = false;
        }
        if !alt && self.alt_down && self.alt_alone && !typing {
            self.st.ribbon.keytips = if self.st.ribbon.keytips == Keytips::Off { Keytips::Tabs } else { Keytips::Off };
        }
        self.alt_down = alt;
        // Alt held with a tab's letter opens the tab with its buttons' keytips, as in Office:
        // elsewhere it would open a menu, and nothing happening would leave the user
        // wondering. (Not while a tab's buttons show theirs: the letter is a button's then.
        // After the above, which counted the letter, so that Alt let go is not alone.)
        if !typing
            && !matches!(self.st.ribbon.keytips, Keytips::Buttons(_))
            && let Some(t) = alt_tab_key(ctx)
        {
            self.st.ribbon.tab = t;
            self.st.ribbon.keytips = Keytips::Buttons(t);
        }
        if self.st.ribbon.keytips != Keytips::Off {
            self.keytip_keys(ctx);
            return;
        }
        if typing {
            return;
        }
        for &(s, cmd) in shortcuts_most_specific_first() {
            if ctx.input_mut(|i| take_shortcut(i, &s)) {
                self.st.queue.push(cmd);
            }
        }
        // [ and ] make the Brush's or the Eraser's tip smaller and larger.
        let tool = self.st.tool();
        if matches!(tool, ToolId::Brush | ToolId::Eraser) {
            let key = if tool == ToolId::Brush { "brush.size" } else { "eraser.size" };
            for (k, grow) in [(Key::OpenBracket, false), (Key::CloseBracket, true)] {
                if ctx.input_mut(|i| took(i, k)) {
                    let s = self.st.tool_settings.get_mut(&tool).expect("every tool has settings");
                    // By a quarter, a pixel at least (small tips would stay where they are).
                    let was = s.f64(key);
                    let size =
                        if grow { (was * 1.25).round().max(was + 1.0) } else { (was / 1.25).round().min(was - 1.0) };
                    s.set(key, crate::settings::Value::Float(size.clamp(1.0, 5000.0)));
                    self.st.settings_touched();
                }
            }
        }
        // (The Rotate View tool's key chooses it when let go: see `rotate_key`.)
        for t in ToolId::ALL.into_iter().filter(|&t| t != ToolId::RotateView) {
            if ctx.input_mut(|i| took(i, t.info().key)) {
                self.st.set_tool(t);
            }
        }
    }

    /// R, the Rotate View tool's key, as in Photoshop: tapped (let go within [`TAP`], nothing
    /// else pressed meanwhile), it chooses the tool, once let go; held, it chooses nothing
    /// (while it is held, a drag on the image with any other tool turns the view, and the
    /// outline tool's redraws: R+drag), so the tool there was stays.
    fn rotate_key(&mut self, ctx: &egui::Context) {
        let typing = ctx.egui_wants_keyboard_input() || self.field_had_keys;
        let key = ToolId::RotateView.info().key;
        let (pressed, released, pointer, others) = ctx.input(|i| {
            let pressed = i.events.iter().any(|e| {
                matches!(e, Event::Key { key: k, pressed: true, repeat: false, modifiers, .. } if *k == key && modifiers.is_none())
            });
            let released = i.events.iter().any(|e| matches!(e, Event::Key { key: k, pressed: false, .. } if *k == key));
            let others = i.events.iter().any(|e| matches!(e, Event::Key { key: k, pressed: true, .. } if *k != key));
            // (A press counts though let go in the same frame: a tap on a touchpad.)
            (pressed, released, i.pointer.any_down() || i.pointer.any_pressed(), others)
        });
        // (Not a keytip's R, nor one typed or pressed behind a dialog.)
        if pressed && !typing && !self.st.dialog_open() && self.st.ribbon.keytips == Keytips::Off {
            self.r_held = Some((std::time::Instant::now(), false));
        }
        if let Some((_, more)) = &mut self.r_held {
            *more |= pointer || others;
        }
        // (Not during a drag, which a tool's key waits for, as every other's does.)
        let dragging = self.st.active().is_some_and(crate::doc::DocState::dragging);
        let tapped = self.r_held.take_if(|_| released).is_some_and(|(at, more)| !more && at.elapsed() < TAP);
        if tapped && !dragging {
            self.st.set_tool(ToolId::RotateView);
        }
    }

    /// The view's commands' shortcuts (zooming, screen modes, what the canvas shows), which
    /// act even while a mouse button is held on an image.
    fn view_keys(&mut self, ctx: &egui::Context) {
        for &(s, cmd) in shortcuts_most_specific_first().iter().filter(|(_, c)| acts_during_drag(*c)) {
            if ctx.input_mut(|i| take_shortcut(i, &s)) {
                self.st.queue.push(cmd);
            }
        }
    }

    /// Copy and Paste arrive as events of their own rather than as keys (the windowing layer
    /// turns Ctrl+C, Ctrl+V and their alternatives into them): outside text fields, they
    /// are the image commands.
    ///
    /// Where the paste keys are counted by `paste_keys` (Windows), egui's paste events are
    /// dropped and `presses` pastes instead, since egui reports no event for some clipboards.
    fn clipboard_events(&mut self, ctx: &egui::Context, presses: u32) {
        let counted = crate::paste_keys::counted();
        let mut events = ctx.input_mut(|i| {
            let mut out = Vec::new();
            i.events.retain(|e| match e {
                Event::Copy => {
                    out.push(Cmd::Copy);
                    false
                }
                Event::Cut => {
                    out.push(Cmd::Cut);
                    false
                }
                Event::Paste(_) | Event::PasteImage(_) => {
                    if !counted {
                        out.push(Cmd::Paste);
                    }
                    false
                }
                _ => true,
            });
            out
        });
        events.extend(std::iter::repeat_n(Cmd::Paste, presses as usize));
        for cmd in events {
            // Copying with nothing open does nothing rather than explaining itself.
            if cmd == Cmd::Copy && self.st.active().is_none() {
                continue;
            }
            self.st.queue.push(cmd);
        }
    }

    /// Esc cancels a paste still being read, or waiting to be placed, and files being read
    /// (see `opening`), unless a box on the image shown takes it first.
    fn cancel_paste_key(&mut self, ctx: &egui::Context) {
        if self.st.reading.is_none() && !self.st.reading_files() {
            return;
        }
        if !self.st.box_takes_escape() && ctx.input_mut(|i| took(i, Key::Escape)) {
            if self.st.reading.is_some() {
                self.st.cancel_paste();
            }
            if self.st.reading_files() {
                self.st.cancel_files();
            }
        }
    }

    /// Enter, Esc and the arrow keys: applying or cancelling the transform box, and moving
    /// it or the selected layers by a pixel (or, with Shift, by the nudge distance).
    fn editing_keys(&mut self, ctx: &egui::Context) {
        let far = self.st.prefs.f64("nav.nudge").round() as i64;
        let crop_tool = self.st.tool() == ToolId::Crop;
        let crop_delete = self.st.tool_settings(ToolId::Crop).bool("crop.delete");
        let sampling = crate::prefs::sampling(&self.st.prefs, "transform");
        let outline_smooth = self.st.tool_settings(ToolId::Outline).bool("outline.smooth");
        let outline_tool = self.st.tool() == ToolId::Outline;
        let rotate_tool = self.st.tool() == ToolId::RotateView;
        let measure_tool = self.st.tool() == ToolId::Measure;
        let object_tool = self.st.tool() == ToolId::Object;
        let Some(d) = self.st.active_mut() else { return };
        // Esc gives up a turn of the view before anything else it would end (a box the turn is
        // over), its angle put back; the rest of the drag does nothing.
        if let Some(crate::doc::Drag::TurnView(t)) = &mut d.drag
            && !t.given_up
            && ctx.input_mut(|i| took(i, Key::Escape))
        {
            t.given_up = true;
            let angle = t.angle;
            d.view.turn_to(angle);
            d.revision += 1;
            return;
        }
        // While an edit is under way on the image, they change nothing (see `edits`).
        if d.busy.is_some() {
            return;
        }
        // Esc gives up a Move drag, the layers back where they were (the tools' own drags see
        // to their Esc themselves).
        if matches!(d.drag, Some(crate::doc::Drag::Move(_))) && ctx.input_mut(|i| took(i, Key::Escape)) {
            return d.give_up_drag();
        }
        // The crop box is shown while the tool is chosen, unless a transform box is open; Esc is
        // its only while there is a box of the user's own to put back.
        let cropping = crop_tool && d.transform.is_none();
        let crop_held = cropping && d.held_crop().is_some();
        // An outline being drawn takes Enter (closing it), Esc (giving it up) and Backspace
        // (taking its last point back), before any command does.
        if d.outlining.is_some() {
            let smooth = outline_smooth;
            let (enter, escape, back) =
                ctx.input_mut(|i| (took(i, Key::Enter), took(i, Key::Escape), took(i, Key::Backspace)));
            if enter {
                crate::outline_tool::close(d, smooth);
            } else if escape {
                d.outlining = None;
                d.revision += 1;
            } else if back {
                let left = d.outlining.as_mut().is_some_and(|o| o.take_back());
                if !left {
                    d.outlining = None;
                }
                d.revision += 1;
            }
            return;
        }
        // A stroke of the Brush or the Eraser takes Esc, giving it up.
        if matches!(d.drag, Some(crate::doc::Drag::Paint(_))) && ctx.input_mut(|i| took(i, Key::Escape)) {
            return d.give_up_drag();
        }
        // An object pointed at with the AI Object tool takes Enter and Esc (ending it, its
        // selection kept) and Backspace (taking its last point back), before any command does;
        // not while a box is open (whose keys they are), nor while a box round the object is
        // being dragged (whose Esc gives it up: see `object_tool::canvas`).
        let held = ctx.input(|i| i.pointer.primary_down());
        if object_tool && !held && d.pointing.as_ref().is_some_and(|p| p.live(d)) && d.transform.is_none() {
            let (end, back) = ctx.input_mut(|i| (took(i, Key::Enter) || took(i, Key::Escape), took(i, Key::Backspace)));
            if end || back {
                d.end_pointing(back);
                return;
            }
        }
        // Points picked on the outline edited take Delete and Backspace (taking them away) and
        // Esc (letting go of them), before any command does; not while a box is open (whose
        // keys they are) or a drag on the outline is under way (whose Esc gives it up).
        if outline_tool && d.transform.is_none() && d.drag.is_none() && !crate::outline_tool::picked(d).is_empty() {
            let (delete, escape) =
                ctx.input_mut(|i| (took(i, Key::Delete) || took(i, Key::Backspace), took(i, Key::Escape)));
            if delete {
                return crate::outline_tool::delete_picked(d);
            }
            if escape {
                d.picked = None;
                d.revision += 1;
                return;
            }
        }
        // The Rotate View tool's Esc puts the view straight, when no box takes it.
        if rotate_tool
            && d.view.angle() != 0.0
            && d.transform.is_none()
            && !d.dragging()
            && !crop_held
            && ctx.input_mut(|i| took(i, Key::Escape))
        {
            d.view.turn_to(0.0);
            return;
        }
        // The Measure tool's Esc removes what it measured, when no box takes it.
        if measure_tool
            && d.measure.is_some()
            && d.transform.is_none()
            && !d.dragging()
            && ctx.input_mut(|i| took(i, Key::Escape))
        {
            d.measure = None;
            d.revision += 1;
            return;
        }
        // Before and After ends with Esc, when no box takes it, nor a drag (which gives itself up).
        if d.compare.is_some()
            && d.transform.is_none()
            && !d.dragging()
            && !crop_held
            && ctx.input_mut(|i| took(i, Key::Escape))
        {
            d.compare = None;
            d.revision += 1;
            return;
        }
        let boxed = d.transform.is_some() || cropping;
        let box_takes_escape = d.transform.is_some() || crop_held;
        let mut refused = None;
        let (enter, escape, arrows, held) = ctx.input_mut(|i| {
            let step = if i.modifiers.shift { far } else { 1 };
            let mut d = [0i64, 0];
            for (key, dx, dy) in
                [(Key::ArrowLeft, -1, 0), (Key::ArrowRight, 1, 0), (Key::ArrowUp, 0, -1), (Key::ArrowDown, 0, 1)]
            {
                let n = take_key(i, Modifiers::SHIFT, key) + take_key(i, Modifiers::NONE, key);
                d[0] += dx * step * n as i64;
                d[1] += dy * step * n as i64;
            }
            let held = [Key::ArrowLeft, Key::ArrowRight, Key::ArrowUp, Key::ArrowDown].iter().any(|k| i.key_down(*k));
            // Enter belongs to the box only while there is one; Esc, only while it has
            // something to give up (the crop box untouched, it goes to a paste, say).
            let enter = boxed && took(i, Key::Enter);
            let escape = box_takes_escape && took(i, Key::Escape);
            (enter, escape, d, held)
        });
        if cropping {
            if enter {
                let (b, _) = d.crop_box();
                if !b.crops_nothing(&d.doc().canvas) || crop_delete {
                    let id = d.id;
                    refused = self.st.crop_with(id, b, crop_delete, sampling).err();
                }
            } else if escape {
                d.let_go_crop();
            }
            if let Some(why) = refused {
                self.st.message(crate::state::MessageKind::Info, "Crop", why);
            }
            return;
        }
        if d.transform.is_some() {
            if enter {
                let id = d.id;
                self.st.commit_box(id);
            } else if escape {
                d.cancel_transform();
            } else if arrows != [0, 0]
                && let Some(s) = d.transform.as_ref()
            {
                let m = s.current.then(opal_core::geom::Affine::translate(arrows[0] as f64, arrows[1] as f64));
                d.set_box(m, None);
            }
            return;
        }
        if arrows != [0, 0] && !d.selected_layers().is_empty() {
            match crate::move_tool::locked_in_selected_layers(d) {
                Some(name) => self.st.notify(format!("\"{name}\" is locked, so it cannot be moved. Unlock it first.")),
                None => d.nudge_selected_layers(arrows),
            }
        } else if !held && d.pending_label() == Some("Nudge") {
            d.commit_pending();
        }
    }

    /// While keytips are shown, letters pick tabs and commands instead of doing what they
    /// usually do.
    fn keytip_keys(&mut self, ctx: &egui::Context) {
        let pointer = ctx.input(|i| i.pointer.any_pressed());
        if pointer {
            self.st.ribbon.keytips = Keytips::Off;
            return;
        }
        let keys: Vec<Key> = ctx.input_mut(|i| {
            let mut keys = Vec::new();
            // (Not a key's repeats: Alt+L held a little long, which opens the Layer tab, would
            // run its L.)
            i.events.retain(|e| match e {
                Event::Key { key, pressed: true, repeat: false, .. } => {
                    keys.push(*key);
                    false
                }
                Event::Text(_) | Event::Key { .. } => false,
                _ => true,
            });
            keys
        });
        for key in keys {
            if key == Key::Escape {
                self.st.ribbon.keytips = match self.st.ribbon.keytips {
                    Keytips::Buttons(_) => Keytips::Tabs,
                    _ => Keytips::Off,
                };
                continue;
            }
            let Some(c) = key.name().chars().next().filter(|_| key.name().len() == 1) else {
                self.st.ribbon.keytips = Keytips::Off;
                continue;
            };
            match self.st.ribbon.keytips {
                Keytips::Tabs => {
                    if let Some(t) = tab_keytips().iter().position(|&k| k == c) {
                        self.st.ribbon.tab = t;
                        self.st.ribbon.keytips = Keytips::Buttons(t);
                    } else {
                        self.st.ribbon.keytips = Keytips::Off;
                    }
                }
                Keytips::Buttons(t) => {
                    if let Some((cmd, _)) = button_keytips(t).iter().copied().find(|&(_, k)| k == c) {
                        self.st.queue.push(cmd);
                    }
                    self.st.ribbon.keytips = Keytips::Off;
                }
                Keytips::Off => {}
            }
        }
    }

    /// Files dropped on the window open as documents.
    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect()
        });
        self.st.dropped.extend(dropped);
        // Those waiting open in the frame after the dialog closes, which closing it brings
        // (the dialogs are part of `signature`).
        self.st.open_dropped(ctx);
    }

    /// Closing the window, or Exit, asks about unsaved changes first. Called after the
    /// frame's commands, and by `logic` (whatever the window shows): twice in a frame, it
    /// does what it does once.
    fn handle_exit(&mut self, ctx: &egui::Context) {
        let window_close = ctx.input(|i| i.viewport().close_requested());
        let wants = window_close || std::mem::take(&mut self.st.exit_requested);
        if !wants || self.st.exit_confirmed {
            return;
        }
        // A question about closing an image is answered first (the quit asks after it), and
        // so are the Save As dialogs its "Save" opens, and any file dialog open; one about
        // quitting, or its "Save all", is under way already.
        let closing_first = match (&self.st.confirm, &self.st.save_run) {
            (Some(c), _) => Some(matches!(c, Confirm::Close(_))),
            (None, Some(run)) => Some(!run.quit),
            (None, None) => self.st.file_dialog.is_some().then_some(true),
        };
        if let Some(closing_first) = closing_first {
            if window_close {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            }
            if closing_first {
                self.st.exit_requested = true;
            }
            return;
        }
        // Quitting once the work under way is done already (asked again, or in the same frame).
        if self.st.exit_after_work {
            if window_close {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            }
            return;
        }
        // An edit under way is finished first, then the image's question asked.
        if self.st.editing() {
            if window_close {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            }
            self.st.exit_after_work = true;
            self.st.notify("Quitting once the edit under way is done (Cancel in the status bar gives it up).");
            return;
        }
        // Files still being written are finished first.
        if self.st.writer.busy() {
            if window_close {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            }
            self.st.exit_after_work = true;
            self.st.notify("Quitting once the files being written are done.");
            return;
        }
        let dirty = self.st.dirty_docs();
        if dirty.is_empty() {
            self.st.exit_confirmed = true;
            if !window_close {
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        } else {
            if window_close {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            }
            self.st.confirm = Some(Confirm::Exit(dirty));
        }
    }

    fn poll_gpu(&mut self) {
        let due = self.last_gpu_poll.is_none_or(|t| t.elapsed() > Duration::from_secs(1));
        if due && let Some(m) = &self.gpu_memory {
            self.st.gpu.memory = m.query();
            self.last_gpu_poll = Some(Instant::now());
        }
    }

    fn save_settings_if_due(&mut self, ctx: &egui::Context) {
        let Some(changed) = self.st.settings_changed.filter(|_| self.persist) else { return };
        let wait = Duration::from_secs(1);
        if changed.elapsed() < wait {
            // Come back when it is due, even if nothing else happens meanwhile.
            ctx.request_repaint_after(wait - changed.elapsed());
            return;
        }
        self.st.settings_changed = None;
        if let Err(e) = config::save(&self.st) {
            self.st.message(crate::state::MessageKind::Warning, "Settings not saved", e.to_string());
        }
    }

    /// Adds tabs for newly opened documents and shows the start page when none is open.
    fn sync_panes(&mut self, ctx: &egui::Context) {
        // A closed document's pane is still in the tree until the next frame drops it (see
        // `retain_pane`), so the documents' container can still be found through it now.
        let anchor = find_docs_container(&self.tree.tiles, &[self.st.active_doc, self.last_active]);
        let tiles = &mut self.tree.tiles;
        for id in std::mem::take(&mut self.st.opened) {
            let pane = tiles.insert_pane(Pane::Document(id));
            match anchor.and_then(|a| tiles.get_mut(a)) {
                Some(egui_tiles::Tile::Container(egui_tiles::Container::Tabs(tabs))) => tabs.add_child(pane),
                _ => {
                    self.tree = default_tree(&self.st);
                    return;
                }
            }
        }
        // The start page is shown exactly when no image is open.
        let welcome = tiles.find_pane(&Pane::Welcome);
        match (self.st.docs.is_empty(), welcome) {
            (false, Some(w)) => {
                if let Some(parent) = tiles.parent_of(w)
                    && let Some(egui_tiles::Tile::Container(c)) = tiles.get_mut(parent)
                {
                    c.remove_child(w);
                }
                tiles.remove(w);
            }
            (true, None) => {
                let pane = tiles.insert_pane(Pane::Welcome);
                match anchor.and_then(|a| tiles.get_mut(a)) {
                    Some(egui_tiles::Tile::Container(egui_tiles::Container::Tabs(tabs))) => {
                        tabs.add_child(pane);
                        tabs.set_active(pane);
                    }
                    _ => self.tree = default_tree(&self.st),
                }
            }
            _ => {}
        }
        // The active document is the one on screen: a document a command made active has
        // its tab brought to the front; otherwise, if the tab shown changed some other way,
        // the active document follows it.
        // The panel tree is drawn already this frame: a tab brought to the front shows in
        // the next, which is asked for.
        if std::mem::take(&mut self.st.show_console) {
            show_pane(&mut self.tree, Pane::Console);
            ctx.request_repaint();
        }
        if std::mem::take(&mut self.st.show_info) {
            show_pane(&mut self.tree, Pane::Info);
            ctx.request_repaint();
        }
        let reveal: Vec<DocId> =
            std::mem::take(&mut self.st.reveal).into_iter().filter(|&id| self.st.doc(id).is_some()).collect();
        let shown = shown_docs(&self.tree);
        // Whatever the screen mode (the image alone draws no panels: see `sync_views`), as
        // the tabs will be drawn next.
        self.st.shown = if !reveal.is_empty() {
            for id in reveal {
                show_pane(&mut self.tree, Pane::Document(id));
            }
            ctx.request_repaint();
            shown_docs(&self.tree)
        } else {
            if self.st.active_doc.is_none_or(|a| !shown.contains(&a))
                && let Some(&first) = shown.iter().find(|id| self.st.doc(**id).is_some())
            {
                self.st.active_doc = Some(first);
            }
            shown
        };
    }

    /// A digest of everything the window shows that can change without input: the
    /// documents and their views, the settings, the tool, the open windows.
    pub(crate) fn signature(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let st = &self.st;
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for d in &st.docs {
            d.id.hash(&mut h);
            d.history.current().hash(&mut h);
            d.pending.is_some().hash(&mut h);
            for l in &d.doc().layers {
                (std::sync::Arc::as_ptr(l) as usize).hash(&mut h);
            }
            d.active_layer().hash(&mut h);
            d.selected_layers().hash(&mut h);
            d.expanded.len().hash(&mut h);
            d.view.zoom.to_bits().hash(&mut h);
            d.view.offset.x.to_bits().hash(&mut h);
            d.view.offset.y.to_bits().hash(&mut h);
            d.view.angle().to_bits().hash(&mut h);
            d.title.hash(&mut h);
            d.saved_at.hash(&mut h);
            d.revision.hash(&mut h);
        }
        st.active_doc.hash(&mut h);
        // A position reported this frame is shown in the next one.
        st.cursor_canvas.hash(&mut h);
        st.prefs.revision().hash(&mut h);
        for t in ToolId::ALL {
            st.tool_settings(t).revision().hash(&mut h);
        }
        st.tool().hash(&mut h);
        (st.ribbon.tab, &st.ribbon.keytips, st.renaming.is_some(), st.messages.len(), st.confirm.is_some())
            .hash(&mut h);
        (st.new_image.is_some(), st.export.is_some(), st.prefs_open, st.about_open, st.gallery_open, &st.help)
            .hash(&mut h);
        (st.assistant_open, &st.mcp_http).hash(&mut h);
        (st.resize_image.is_some(), st.resize_canvas.is_some(), st.rotate_by.is_some(), st.modifying.is_some())
            .hash(&mut h);
        // Any dialog (a command opens one at the end of a frame, which the next must show).
        st.dialog_open().hash(&mut h);
        st.reading.is_some().hash(&mut h);
        st.writer.busy().hash(&mut h);
        (st.lock_views, st.match_views).hash(&mut h);
        st.notice.as_ref().map(|n| &n.0).hash(&mut h);
        h.finish()
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let weak = self.st.palette.weak_text;
        // What the canvas does: the transform box's, while one is open, takes its drags.
        let chosen = self.st.tool();
        let (glyph, does) = match self.st.active().and_then(|d| d.transform.as_ref()) {
            Some(_) => (crate::icons::TRANSFORM, crate::transform_ui::HINT),
            None => (chosen.icon_with(self.st.tool_settings(chosen)), chosen.info().description),
        };
        // A recent notice, for long enough to read it, instead of what the canvas does.
        let notice = self.st.notice.clone().filter(|(text, at)| at.elapsed() < crate::state::notice_shown(text));
        let said = match &notice {
            Some((text, at)) => {
                ui.ctx().request_repaint_after(crate::state::notice_shown(text).saturating_sub(at.elapsed()));
                RichText::new(format!("{}  {text}", crate::icons::INFO)).color(self.st.palette.strong_text)
            }
            None => RichText::new(format!("{glyph}  {does}")).color(weak),
        };
        let bar = ui.max_rect();
        // What other threads change, read once, so that the parts are chosen and drawn by it.
        let seen = self.status_seen();
        // The parts at the bar's right, as wide as they were when last shown: the least needed
        // left out until the rest leave the text room enough.
        let widths_id = egui::Id::unique("status-bar-widths");
        let mut widths: StatusWidths = ui.data(|d| d.get_temp(widths_id)).unwrap_or_default();
        let listed = if self.st.notices.is_empty() { 0.0 } else { NOTICES_BUTTON };
        let room = ui.available_width() - ui.spacing().item_spacing.x - STATUS_TEXT_ROOM - listed;
        let mut shown = self.status_parts(&seen);
        for least in StatusPart::LEAST_NEEDED_FIRST {
            if widths.of(&shown) <= room {
                break;
            }
            shown.retain(|p| *p != least);
        }
        let parts_wide = widths.of(&shown);
        let mut cut = false;
        ui.horizontal(|ui| {
            // The text first, so that it is read out first, in the room the parts leave: cut
            // short where it does not fit (whole on hover, and a notice whole above the bar),
            // rather than run under them.
            let gap = ui.spacing().item_spacing.x;
            let room = egui::vec2((ui.available_width() - gap - parts_wide).max(0.0), ui.available_height());
            ui.allocate_ui_with_layout(room, egui::Layout::left_to_right(egui::Align::Center), |ui| {
                // (The list's button after the text, its room kept for it.)
                let text = egui::vec2((ui.available_width() - listed).max(0.0), ui.available_height());
                ui.allocate_ui_with_layout(text, egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let whole = egui::WidgetText::from(said.clone())
                        .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body)
                        .size()
                        .x;
                    cut = whole > ui.available_width();
                    ui.add(egui::Label::new(said).truncate());
                });
                self.notices_button(ui);
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                for (i, &part) in shown.iter().enumerate() {
                    if i > 0 {
                        widths.between = ui.separator().rect.width() + 2.0 * gap;
                    }
                    let r = ui.scope(|ui| self.status_part(ui, part, &seen));
                    widths.parts.insert(part, r.response.rect.width());
                }
            });
        });
        if let Some((text, _)) = notice.filter(|_| cut) {
            self.notice_whole(ui.ctx(), &text, bar.left_top());
        }
        // Grown past the room they were given (a part shown the first time, or longer): laid
        // out again at once, so as not to run over the text. Narrower, the next frame will do.
        if widths.of(&shown) > parts_wide + 0.5 {
            ui.ctx().request_discard("the status bar's parts grew");
        }
        ui.data_mut(|d| d.insert_temp(widths_id, widths));
    }

    /// The status bar's list of the notes given (once one has been), newest first, behind a
    /// button: for a notice missed, or gone before it was read.
    fn notices_button(&mut self, ui: &mut egui::Ui) {
        if self.st.notices.is_empty() {
            return;
        }
        let weak = self.st.palette.weak_text;
        let r = ui.small_button(crate::icons::HISTORY.to_string());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Recent notices"));
        let r = r.on_hover_text("The notes the status bar gave, newest first.");
        egui::Popup::menu(&r).show(|ui| {
            ui.set_max_width(520.0);
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                for (text, at) in self.st.notices.iter().rev() {
                    ui.label(RichText::new(at).small().color(weak));
                    ui.add(egui::Label::new(text).wrap());
                    ui.add_space(4.0);
                }
            });
            ui.separator();
            if ui.button("Clear the list").clicked() {
                self.st.notices.clear();
            }
        });
    }

    /// Notice `text`, which the status bar cut short, whole above it (its left end at the bar's
    /// top-left corner, `at`), wrapped, until it fades. It lies over the canvas, so it takes no
    /// clicks: they go through it to the image (the list keeps it, once it has faded).
    fn notice_whole(&self, ctx: &egui::Context, text: &str, at: egui::Pos2) {
        egui::Area::new(egui::Id::unique("status-notice-whole"))
            .order(egui::Order::Foreground)
            .interactable(false)
            .pivot(egui::Align2::LEFT_BOTTOM)
            .fixed_pos(at + egui::vec2(6.0, -6.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.set_max_width(560.0);
                    ui.add(egui::Label::new(format!("{}  {text}", crate::icons::INFO)).wrap());
                });
            });
    }

    /// What the status bar shows of what other threads change.
    fn status_seen(&self) -> StatusSeen {
        #[cfg(test)]
        if let Some(given) = &self.status_given {
            return given.clone();
        }
        let (clients, steps, shut_out) = match &self.server {
            Some(s) => (s.clients(), s.open_steps(), s.shut_out()),
            None => (0, Vec::new(), false),
        };
        StatusSeen { clients, steps, shut_out, tiles: opal_core::store::status() }
    }

    /// With the image alone, which has no status bar, what the status bar would show, over the
    /// image's foot: a recent notice, and an edit under way, with how far it has got and Cancel.
    fn alone_status(&mut self, ctx: &egui::Context) {
        let notice = self.st.notice.clone().filter(|(text, at)| at.elapsed() < crate::state::notice_shown(text));
        let edit = self.shown_edit().is_some();
        if notice.is_none() && !edit {
            return;
        }
        let seen = self.status_seen();
        egui::Area::new(egui::Id::unique("image-alone-status")).anchor(egui::Align2::CENTER_BOTTOM, [0.0, -16.0]).show(
            ctx,
            |ui| {
                egui::Frame::popup(ui.style()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if let Some((text, at)) = &notice {
                            let shown = crate::state::notice_shown(text);
                            ui.ctx().request_repaint_after(shown.saturating_sub(at.elapsed()));
                            ui.set_max_width(560.0);
                            ui.add(egui::Label::new(format!("{}  {text}", icons::INFO)).wrap());
                        }
                        if edit {
                            self.status_part(ui, StatusPart::Edit, &seen);
                        }
                    });
                });
            },
        );
    }

    /// The window as usual, round the panels: the ribbon, the status bar, the tools' strip if
    /// they are at a side, and the panels.
    fn frame_ui(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("ribbon").frame(egui::Frame::NONE).resizable(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            ribbon::ribbon_ui(ui, &mut self.st);
        });
        egui::Panel::bottom("status").resizable(false).show(ui, |ui| self.status_bar(ui));
        let strip = self.st.prefs.choice("ui.tools");
        if strip != "ribbon" {
            let panel =
                if strip == "left" { egui::Panel::left("tools-strip") } else { egui::Panel::right("tools-strip") };
            panel.exact_size(44.0).resizable(false).show(ui, |ui| {
                let mut y = ui.max_rect().top() + 6.0;
                for t in ToolId::ALL {
                    let r = egui::Rect::from_min_size(
                        egui::pos2(ui.max_rect().center().x - 16.0, y),
                        egui::Vec2::splat(32.0),
                    );
                    ribbon::tool_button(ui, &mut self.st, t, r);
                    y += 36.0;
                }
            });
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE.fill(ui.visuals().panel_fill)).show(ui, |ui| {
            let mut behavior = Behavior { st: &mut self.st };
            self.tree.ui(&mut behavior, ui);
        });
        self.sync_views();
    }

    /// Notes which images are shown, and gives the others shown the active one's zoom and place
    /// when asked (Match Zoom and Location), or, while Lock Views is on, whenever the active
    /// image or its view has changed since (see `compare::matched`).
    fn sync_views(&mut self) {
        let shown = shown_docs(&self.tree);
        self.st.shown.clone_from(&shown);
        // (Asked for before the active image is shown, it waits until it is.)
        let shown_active = self.st.active_doc.is_some_and(|a| shown.contains(&a));
        let matching = shown_active && std::mem::take(&mut self.st.match_views);
        let view_of = |st: &AppState, id: DocId| st.doc(id).map(|d| d.view);
        let was = |id: DocId| self.last_views.iter().find(|(i, _)| *i == id).map(|(_, v)| *v);
        let moved = |id: DocId| was(id).is_some_and(|v| Some(v) != view_of(&self.st, id));
        let active = self.st.active_doc.filter(|a| shown.contains(a));
        // What the others are matched to: the active image (asked to, or, locked, become active
        // or moved since); else, locked, another shown that moved (scrolling over an image
        // moves it, active or not).
        let source = if matching {
            active
        } else if self.st.lock_views {
            active
                .filter(|&a| self.views_active != Some(a) || moved(a))
                .or_else(|| shown.iter().copied().find(|&id| moved(id)))
        } else {
            None
        };
        // Locked, an image shown since takes the active one's view.
        let newly: Vec<DocId> = shown.iter().copied().filter(|&id| was(id).is_none()).collect();
        let (from_id, to) = match (source, active) {
            (Some(s), _) => (Some(s), shown.iter().copied().filter(|&o| o != s).collect::<Vec<_>>()),
            (None, Some(a)) if self.st.lock_views => (Some(a), newly.into_iter().filter(|&o| o != a).collect()),
            _ => (None, Vec::new()),
        };
        let corner = |d: &crate::doc::DocState| egui::Vec2::new(d.doc().canvas.x as f32, d.doc().canvas.y as f32);
        if let Some(d) = from_id.and_then(|id| self.st.doc(id)) {
            let (from, from_corner) = (d.view, corner(d));
            for other in to {
                if let Some(o) = self.st.doc_mut(other) {
                    let to_corner = corner(o);
                    o.view = crate::compare::matched(&from, from_corner, &o.view, to_corner);
                }
            }
        }
        self.last_views = shown.iter().filter_map(|&id| view_of(&self.st, id).map(|v| (id, v))).collect();
        self.views_active = active;
    }

    /// The image whose edit the status bar shows under way, if one is (see `edits`): the active
    /// image's, else the first busy image's, once it has run long enough to be shown.
    fn shown_edit(&self) -> Option<DocId> {
        let shown = |d: &&crate::doc::DocState| d.busy.as_ref().is_some_and(crate::edits::Busy::shown);
        self.st.active().filter(shown).or_else(|| self.st.docs.iter().find(shown)).map(|d| d.id)
    }

    /// The parts of the status bar there is something for, from its right end, by `seen`.
    fn status_parts(&self, seen: &StatusSeen) -> Vec<StatusPart> {
        let mut parts = Vec::new();
        if seen.clients > 0 || seen.shut_out {
            parts.push(StatusPart::Scripts);
        }
        if self.st.writer.pending().next().is_some() {
            parts.push(StatusPart::Write);
        }
        if self.shown_edit().is_some() {
            parts.push(StatusPart::Edit);
        }
        if self.st.ai.download.is_some() {
            parts.push(StatusPart::Download);
        }
        if seen.tiles.on_disk > 0 {
            parts.push(StatusPart::Disk);
        }
        if self.st.gpu.memory.is_some() {
            parts.push(StatusPart::Gpu);
        }
        if let Some(d) = self.st.active() {
            // The view's angle, while it is turned (or the field is in use).
            if d.view.angle() != 0.0 || self.angle_in_use {
                parts.push(StatusPart::Angle);
            }
            parts.extend([StatusPart::Zoom, StatusPart::Size, StatusPart::Resolution]);
            if self.st.cursor_shown.is_some() {
                parts.push(StatusPart::Pointer);
            }
        }
        parts
    }

    /// The part `part` of the status bar (one [`OpalApp::status_parts`] gives for `seen`).
    fn status_part(&mut self, ui: &mut egui::Ui, part: StatusPart, seen: &StatusSeen) {
        let weak = self.st.palette.weak_text;
        // A text that could be long, cut short (whole on hover).
        let capped = |ui: &mut egui::Ui, text: RichText| {
            ui.scope(|ui| {
                ui.set_max_width(STATUS_PART_MAX);
                ui.add(egui::Label::new(text).truncate());
            });
        };
        match part {
            // Scripts and assistants connected, and a way to send them off; once sent off, a
            // way to let them in again. Drawn by `seen` alone (the server only told a click).
            StatusPart::Scripts => {
                let n = seen.clients;
                if n > 0 {
                    if ui
                        .small_button("Disconnect")
                        .on_hover_text(
                            "Drop every connected script and assistant (each is cut off at its next \
                             request), and keep them out until you let them in again.",
                        )
                        .clicked()
                        && let Some(server) = &self.server
                    {
                        server.disconnect_all();
                    }
                    let mut who =
                        if n == 1 { "A script is connected".to_owned() } else { format!("{n} scripts are connected") };
                    // A step open is told, so that one a script or assistant forgot is seen.
                    if !seen.steps.is_empty() {
                        let names: Vec<String> = seen.steps.iter().map(|s| format!("\u{201c}{s}\u{201d}")).collect();
                        who += &format!(", in step {}", names.join(", "));
                    }
                    let strong = self.st.palette.strong_text;
                    capped(ui, RichText::new(format!("{}  {who}", crate::icons::INFO)).color(strong));
                } else {
                    if ui.small_button("Let in").on_hover_text("Let scripts and assistants connect again.").clicked()
                        && let Some(server) = &self.server
                    {
                        server.let_in();
                    }
                    ui.label(RichText::new(format!("{}  Scripts are disconnected", crate::icons::INFO)).color(weak));
                }
            }
            // The edit shown under way (see `edits`): how far it has got, and a way to stop it.
            StatusPart::Edit => {
                let Some(id) = self.shown_edit() else { return };
                let d = self.st.doc(id).expect("found");
                let b = d.busy.as_ref().expect("found");
                let label = b.label.clone();
                // Another image's says which.
                let what =
                    if Some(id) == self.st.active_doc { label.clone() } else { format!("{label} in {}", d.title) };
                let fraction = b.progress.fraction();
                let tip = format!("Stop {}; the image stays as it was.", label.to_lowercase());
                if ui.small_button("Cancel").on_hover_text(tip).clicked() {
                    self.st.cancel_edit(id);
                    return;
                }
                match fraction {
                    Some(f) => {
                        let pct = format!("{}%", (f * 100.0).floor());
                        ui.add(egui::ProgressBar::new(f).desired_width(90.0).desired_height(14.0).text(pct));
                    }
                    None => {
                        ui.spinner();
                    }
                }
                capped(ui, RichText::new(format!("{what}\u{2026}")).color(weak));
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            }
            // A model being downloaded: how much has come, and a way to stop it.
            StatusPart::Download => {
                let Some(d) = &self.st.ai.download else { return };
                let (name, of) = (d.model.name, d.model.bytes());
                // (Asked to stop, it ends once the piece of the file it waits for comes.)
                if d.stopping() {
                    capped(ui, RichText::new(format!("Stopping the download of {name}…")).color(weak));
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                    return;
                }
                let (done, _, f) = d.progress();
                let tip = "Stop the download; what came is kept, and the next download goes on from it.";
                if ui.small_button("Stop").on_hover_text(tip).clicked() {
                    self.st.stop_download();
                    return;
                }
                let pct = format!("{}%", (f * 100.0).floor());
                ui.add(egui::ProgressBar::new(f).desired_width(90.0).desired_height(14.0).text(pct));
                let (done, of) = (crate::ai::megabytes(done), crate::ai::megabytes(of));
                capped(ui, RichText::new(format!("Downloading {name}: {done} of {of}")).color(weak));
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            }
            // The write under way: how far it has got, and a way to stop it.
            StatusPart::Write => {
                let Some((w, progress)) = self.st.writer.pending().next() else { return };
                let (doing, path) = match w {
                    crate::writer::Written::Save { path, .. } => ("Saving", path),
                    crate::writer::Written::Export { path, .. } => ("Exporting", path),
                };
                let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                if progress.is_cancelled() {
                    ui.label(RichText::new("Cancelling…").color(weak));
                } else if ui
                    .small_button("Cancel")
                    .on_hover_text(format!("Stop {} {name}; the file is left as it was.", doing.to_lowercase()))
                    .clicked()
                {
                    progress.cancel();
                }
                if let Some(f) = progress.fraction() {
                    // As text of its own, so that it is read out too.
                    let pct = format!("{}%", (f * 100.0).floor());
                    ui.add(egui::ProgressBar::new(f).desired_width(90.0).desired_height(14.0).text(pct));
                }
                capped(ui, RichText::new(format!("{}  {doing} {name}…", crate::icons::SAVE)).color(weak));
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            }
            StatusPart::Disk => {
                let tiles = &seen.tiles;
                ui.label(RichText::new(format!("{} on disk", bytes(tiles.on_disk))).color(weak)).on_hover_text(
                    format!(
                        "Parts of the open images not looked at lately, kept in a scratch file until they are \
                         needed again (Preferences › Memory); {} of them are in memory.",
                        bytes(tiles.resident)
                    ),
                );
            }
            StatusPart::Gpu => {
                let Some((used, budget)) = self.st.gpu.memory else { return };
                ui.label(RichText::new(format!("GPU {} / {}", bytes(used), bytes(budget))).color(weak)).on_hover_text(
                    format!(
                        "{} ({})\nGPU memory this process uses, and the budget the system gives it.",
                        self.st.gpu.adapter, self.st.gpu.backend
                    ),
                );
            }
            StatusPart::Zoom => {
                let unit = self.st.unit();
                let Some(d) = self.st.active_mut() else { return };
                let mut pct = f64::from(d.view.zoom) * 100.0;
                let scope = crate::lengths::image_scope(Some(d.doc()), unit, d.doc().resolution);
                let r = ui.add(
                    crate::number_field::NumberField::number(&mut pct, scope)
                        .range(f64::from(crate::doc::MIN_ZOOM) * 100.0..=f64::from(crate::doc::MAX_ZOOM) * 100.0)
                        .suffix("%")
                        .speed(1.0)
                        .decimals(0, 1)
                        .remember("zoom"),
                );
                if r.changed() {
                    let c = d.view.viewport * 0.5;
                    d.view.zoom_about((pct / 100.0) as f32, c);
                }
                r.on_hover_text("Zoom: drag or type a value");
            }
            StatusPart::Angle => {
                let unit = self.st.unit();
                let Some(d) = self.st.active_mut() else { return };
                let mut angle = f64::from(d.view.angle());
                let scope = crate::lengths::image_scope(Some(d.doc()), unit, d.doc().resolution);
                let field = crate::number_field::NumberField::angle(&mut angle, scope);
                // (Any angle: `turn_to` takes it round, whatever a drag adds up to.)
                let r = ui.add(field.range(f64::NEG_INFINITY..=f64::INFINITY).speed(0.5).remember("view.angle"));
                if r.changed() {
                    d.view.turn_to(angle as f32);
                }
                self.angle_in_use = r.dragged() || r.has_focus();
                r.on_hover_text(
                    "The view is turned (not the image): drag or type a value; Reset Rotation puts it straight",
                );
            }
            StatusPart::Size => {
                let (unit, per) = (self.st.unit(), self.st.resolution_unit());
                let Some(d) = self.st.active() else { return };
                let (c, ppi) = (d.doc().canvas, d.doc().resolution);
                let (w, h) = (f64::from(c.width), f64::from(c.height));
                let mut size = format!("{} × {} px", c.width, c.height);
                if unit != opal_core::units::Unit::Px {
                    size = format!("{} ({size})", crate::lengths::show_size(w, h, unit, ppi));
                }
                let print = crate::lengths::print_note(c.width, c.height, ppi, unit, per);
                ui.label(RichText::new(size).color(weak)).on_hover_text(format!(
                    "The canvas's size. {print} (Preferences › Interface: the unit sizes are shown in.)"
                ));
            }
            StatusPart::Resolution => {
                let per = self.st.resolution_unit();
                let Some(d) = self.st.active() else { return };
                let shown = crate::lengths::show_resolution_short(d.doc().resolution, per);
                let r = ui.add(egui::Button::new(RichText::new(shown).color(weak)).frame(false)).on_hover_text(
                    "The image's resolution: how large its pixels print, which sizes in units other than pixels \
                     are counted at. Click to change it (Image › Resize Image), with or without its pixels.",
                );
                if r.clicked() {
                    self.st.queue.push(Cmd::ResizeImage);
                }
            }
            // Positions count from the canvas's corner, wherever cropping has put it.
            StatusPart::Pointer => {
                let unit = self.st.unit();
                // (Of the image it is over, which need not be the active one.)
                let Some((id, x, y)) = self.st.cursor_shown else { return };
                let Some(d) = self.st.doc(id) else { return };
                let (c, ppi) = (d.doc().canvas, d.doc().resolution);
                let (x, y) = ((x - c.x) as f64, (y - c.y) as f64);
                let at = if unit == opal_core::units::Unit::Px {
                    format!("{x}, {y}")
                } else {
                    let x = crate::lengths::show(x, unit, ppi);
                    format!(
                        "{}, {}",
                        x.rsplit_once(' ').map_or(x.as_str(), |(n, _)| n),
                        crate::lengths::show(y, unit, ppi)
                    )
                };
                ui.label(RichText::new(at).color(weak));
            }
        }
    }
}

/// A part of the status bar at its right, as they are shown from its right end.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum StatusPart {
    Scripts,
    Edit,
    Download,
    Write,
    Disk,
    Gpu,
    Angle,
    Zoom,
    Size,
    Resolution,
    Pointer,
}

impl StatusPart {
    /// The order they are left out in where the bar is too short for all of them.
    const LEAST_NEEDED_FIRST: [StatusPart; 11] = [
        StatusPart::Disk,
        StatusPart::Gpu,
        StatusPart::Pointer,
        StatusPart::Resolution,
        StatusPart::Size,
        StatusPart::Angle,
        StatusPart::Zoom,
        StatusPart::Scripts,
        StatusPart::Write,
        StatusPart::Download,
        StatusPart::Edit,
    ];
}

/// What the status bar shows of what other threads change (the server's, the tile store's),
/// read once a frame, so that its parts are chosen and drawn by the same.
#[derive(Clone)]
struct StatusSeen {
    clients: usize,
    steps: Vec<String>,
    shut_out: bool,
    tiles: opal_core::store::Status,
}

/// How wide the status bar's parts were when last shown, in points, and what stands between
/// two (a separator, and the spacing either side of it).
#[derive(Clone, Default)]
struct StatusWidths {
    parts: std::collections::HashMap<StatusPart, f32>,
    between: f32,
}

impl StatusWidths {
    /// How wide `parts` are, shown side by side.
    fn of(&self, parts: &[StatusPart]) -> f32 {
        let each: f32 = parts.iter().map(|p| self.parts.get(p).copied().unwrap_or(0.0)).sum();
        each + parts.len().saturating_sub(1) as f32 * self.between
    }
}

/// The room the status bar keeps for what the canvas does, before its parts, in points.
pub(crate) const STATUS_TEXT_ROOM: f32 = 160.0;

/// The widest a part of the status bar's text may be, in points (the scripts' open steps,
/// the file being written): longer, it is cut short.
const STATUS_PART_MAX: f32 = 260.0;

/// The room the status bar keeps for its list of notices' button, once there is a notice.
const NOTICES_BUTTON: f32 = 28.0;

impl eframe::App for OpalApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        // While a file dialog is open, the window takes no input, on any system, as on Windows,
        // where the system disables the window the dialog belongs to. (What tells the window
        // lost the keyboard, or the keys held, is kept: those let go meanwhile are not seen.)
        if self.st.file_dialog.is_some() {
            // (The input read is still the last frame's, from before the dialog took the
            // window's. Knowing no position at all, egui holds no button: a press has one.)
            self.input_dropped.get_or_insert_with(|| {
                ctx.input(|i| i.pointer.latest_pos().or(i.pointer.interact_pos()).or(i.pointer.press_origin()))
                    .unwrap_or_default()
            });
            let kept =
                |e: &Event| matches!(e, Event::WindowFocused(_) | Event::ModifiersChanged(_) | Event::PointerGone);
            raw_input.events.retain(kept);
            raw_input.hovered_files.clear();
        } else if let Some(pos) = self.input_dropped.take() {
            // A button held as the dialog opened was let go unseen (Windows gives a disabled
            // window none of its input): let go of now, so that nothing waits for it; where it
            // was held as the dialog opened, so that what it dragged stays where it was left
            // (the pointer may have gone from the window meanwhile, egui knowing it nowhere).
            for button in [
                egui::PointerButton::Primary,
                egui::PointerButton::Secondary,
                egui::PointerButton::Middle,
                egui::PointerButton::Extra1,
                egui::PointerButton::Extra2,
            ] {
                if ctx.input(|i| i.pointer.button_down(button)) {
                    let modifiers = ctx.input(|i| i.modifiers);
                    raw_input.events.insert(0, Event::PointerButton { pos, button, pressed: false, modifiers });
                }
            }
        }
        crate::outline_tool::take_reshape_keys(&mut self.st.docs, raw_input);
    }

    /// What is done whatever the window shows: run by eframe before each frame, and, while
    /// the window is minimized (when it draws no frame, nor runs `ui`), on its own whenever a
    /// frame is asked for (at most every 100 ms). The work under way is looked after, and
    /// scripts' and assistants' calls are carried out (see design.md, *Scripting*), so that
    /// they are answered whether the window is shown, covered or minimized.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // No button is held on a window not shown (whose input, the last frame's, may still
        // say one is: the window was minimized as it was held, say). One let go in this frame
        // is held still: the frame has yet to end what it held (a stroke), after this; and so
        // is a drag on an image not ended yet (minimized as it went on, it ends once shown).
        let hidden = ctx.input(|i| i.viewport().visible() == Some(false));
        let released = !hidden && ctx.input(|i| i.pointer.any_released());
        let held = (!hidden && (released || ctx.input(|i| i.pointer.any_down())))
            || self.st.docs.iter().any(crate::doc::DocState::dragging);
        if released {
            // For what waited for it, once the frame has ended it.
            ctx.request_repaint();
        }
        self.save_settings_if_due(ctx);
        self.st.between_frames(held);
        self.st.poll_file_dialog(ctx);
        self.st.console.poll(ctx);
        // After the writes, whose answers it passes on.
        if let Some(server) = &mut self.server {
            if server.serve(&mut self.st, ctx, held) && hidden {
                crate::headless::serve_while_hidden(server, &mut self.st, ctx);
            }
        } else if self.server_waits {
            self.take_over_serving(ctx);
        }
        self.sync_mcp_http();
        // The window closed: what is unsaved asked about, here as well as after the frame's
        // commands (`ui`), since eframe runs no `ui` for a window minimized (closed from the
        // taskbar), and closes it unless this asks it not to; brought up to ask.
        let closing = self.st.exit_requested || ctx.input(|i| i.viewport().close_requested());
        self.handle_exit(ctx);
        // A dialog opened while the window is minimized (a question, a warning) holds up
        // scripts' calls till it is answered: the window is brought up, once, to show it.
        let asks = hidden && (self.st.dialog_open() || (closing && self.st.confirm.is_some()));
        if asks && !self.brought_up {
            self.st.raise_window = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(egui::UserAttentionType::Informational));
        }
        // (One the user has seen, shown, they may minimize the window over.)
        self.brought_up = self.st.dialog_open() && (self.brought_up || asks || !hidden);
        if std::mem::take(&mut self.st.raise_window) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if !self.fitted_to_monitor {
            self.fitted_to_monitor = fit_to_monitor(&ctx, self.work_area);
        }
        let before = self.signature();
        // The scheme can change under us when following the system's.
        self.st.palette = theme::palette(self.st.scheme(&ctx));
        self.st.cursor_shown = self.st.cursor_canvas.take();
        self.st.canvas_held = std::mem::take(&mut self.st.canvas_held_now);
        self.st.leave_undrawn(ctx.cumulative_pass_nr());
        self.st.carry_outlines();
        // A rename left open when another document became active is finished, in its own
        // document, as clicking elsewhere would finish it.
        if self.st.renaming.as_ref().is_some_and(|r| Some(r.0) != self.st.active_doc) {
            self.st.finish_rename(true);
        }
        self.rotate_key(&ctx);
        self.handle_keys(&ctx);
        self.handle_dropped_files(&ctx);
        self.poll_gpu();

        // The screen mode: full screen, or not; the image alone, or with the rest. A window
        // seen full screen, then not, left it another way (the system's key): as usual again.
        let shown_full = ctx.input(|i| i.viewport().fullscreen);
        if self.full_screen && shown_full == Some(true) {
            self.full_screen_seen = true;
        } else if self.full_screen && self.full_screen_seen && shown_full == Some(false) {
            self.st.screen = ScreenMode::Standard;
            (self.full_screen, self.full_screen_seen) = (false, false);
        }
        let full = self.st.screen != ScreenMode::Standard;
        if full != self.full_screen {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(full));
            (self.full_screen, self.full_screen_seen) = (full, false);
        }
        match (self.st.screen == ScreenMode::ImageAlone).then_some(self.st.active_doc).flatten() {
            Some(id) => {
                let fill = egui::Frame::NONE.fill(ui.visuals().panel_fill);
                egui::CentralPanel::default().frame(fill).show(ui, |ui| canvas::canvas_ui(ui, &mut self.st, id));
                self.alone_status(&ctx);
            }
            None => self.frame_ui(ui),
        }
        // Over the canvases, once the panels whose fields they answer to have been drawn.
        crate::box_fields::paint_marks(&ctx);

        dialogs::show_all(&ctx, &mut self.st);
        help::help_window(&ctx, &mut self.st);

        // Commands queued after one that opened a dialog (Resize Image, Save As, a message
        // saying why a command could not run) wait for it to close: what they do could change
        // what it acts on (Close, the image it resizes), or ask for a second file dialog.
        let mut queued = std::mem::take(&mut self.st.queue).into_iter();
        while !self.st.dialog_open()
            && let Some(cmd) = queued.next()
        {
            self.st.run(cmd, &ctx);
        }
        self.st.queue.splice(0..0, queued);
        // Panels rearranged now were drawn as they were: another frame shows them.
        let mut rearranged = false;
        if std::mem::take(&mut self.st.reset_panels) {
            self.tree = default_tree(&self.st);
            // (It has every image's pane, those just opened too.)
            self.st.opened.clear();
            rearranged = true;
        }
        // Images just opened given their panes first, so that they are arranged with the rest.
        self.sync_panes(&ctx);
        if let Some(tiled) = self.st.arrange_images.take() {
            rearranged = true;
            let images: Vec<(DocId, f32)> = self
                .st
                .docs
                .iter()
                .map(|d| (d.id, d.doc().canvas.width as f32 / d.doc().canvas.height.max(1) as f32))
                .collect();
            if !crate::compare::arrange(&mut self.tree, &images, self.st.active_doc, tiled) {
                // The images spread among the panels: arranged in the starting layout.
                self.tree = default_tree(&self.st);
                crate::compare::arrange(&mut self.tree, &images, self.st.active_doc, tiled);
            }
        }
        // References opened, now their panes are in the tree. The image being edited stays
        // the active one, in front of its tabs.
        for (id, editing) in std::mem::take(&mut self.st.pin) {
            let order: Vec<DocId> = self.st.docs.iter().map(|d| d.id).collect();
            if self.st.doc(id).is_none() || !crate::compare::pin_beside(&mut self.tree, &order, id) {
                continue;
            }
            rearranged = true;
            if let Some(e) = editing.filter(|&e| self.st.doc(e).is_some()) {
                show_pane(&mut self.tree, Pane::Document(e));
                self.st.active_doc = Some(e);
            }
        }
        if rearranged {
            ctx.request_repaint();
        }
        // The image active now the panes are as they will be drawn (a reference pinned has
        // given way to the image being edited): images opened go into its tabs.
        self.last_active = self.st.active_doc;
        self.handle_exit(&ctx);
        // A file dialog asked for this frame, owned by the window (the frame's own, there till
        // it ends).
        self.st.open_file_dialog(&*frame);
        // (Scripts let in by this frame, a script Run Script began among them, before it
        // says hello.)
        if let Some(server) = &self.server
            && std::mem::take(&mut self.st.let_scripts_in)
        {
            server.let_in();
        }
        self.st.thumbs.end_frame();
        // What operations on documents asked to say.
        let notices: Vec<String> = self.st.docs.iter_mut().filter_map(|d| d.notice.take()).collect();
        for n in notices {
            self.st.notify(n);
        }
        // The first drop of history states is said once the status bar is free, so that it
        // neither hides another notice nor is hidden by one (the status bar repaints when its
        // notice expires).
        if self.st.notice_free()
            && let Some(d) = self.st.docs.iter_mut().find(|d| d.drop_note_due())
        {
            d.drop_note_told();
            self.st.notify(crate::doc::DROP_NOTE);
        }
        // Changes made after something was drawn this frame (commands run at the end of
        // the frame, a panel changing a layer after the canvas drew it) need another frame
        // to show.
        if self.signature() != before {
            ctx.request_repaint();
        }
        self.field_had_keys = ctx.egui_wants_keyboard_input();
        // What the fields remembered by name had entered, kept with the settings.
        if let Some(entries) = crate::number_field::changed_entries(&ctx) {
            self.st.field_entries = entries;
            self.st.settings_touched();
        }
        let st = &mut self.st;
        if let Some(rs) = frame.wgpu_render_state() {
            st.gpu.textures =
                rs.renderer.read().callback_resources.get::<CanvasRenderer>().map_or(0, CanvasRenderer::texture_count);
        }
    }

    fn on_exit(&mut self) {
        if !self.persist {
            return;
        }
        // Saved before an editor started below reads them.
        if self.st.settings_changed.is_some()
            && let Err(e) = config::save(&self.st)
        {
            eprintln!("Opal Studio: could not save settings: {e}");
        }
        // Files other editors handed on that were not opened: kept while quitting, or still
        // waiting (the quit not asked about, nothing being unsaved).
        let mut files = std::mem::take(&mut self.st.handed_on);
        if let Some(server) = &mut self.server {
            files.extend(server.take_handed());
        }
        if !files.is_empty() {
            hand_on(&files);
        }
    }
}

/// Starts another editor with `files`, which others handed on to this one, ending, before it
/// opened them: it opens them itself (this one refuses its hello, being about to end). Says
/// so if it could not be started, naming the files, which would otherwise be opened nowhere.
fn hand_on(files: &[PathBuf]) {
    let started =
        std::env::current_exe().and_then(|exe| std::process::Command::new(exe).args(hand_on_args(files)).spawn());
    if let Err(e) = started {
        let names: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("Opal Studio")
            .set_description(format!(
                "These files were handed to Opal Studio as it closed, and another could not be started to \
                 open them ({e}):\n\n{}\n\nOpen them again.",
                names.join("\n")
            ))
            .set_buttons(rfd::MessageButtons::Ok)
            .show();
    }
}

/// The arguments that start an editor opening `files`, whatever their names: after `--`, so
/// that none (named by whoever handed it on) is read as an option (`command_line::launch`).
pub(crate) fn hand_on_args(files: &[PathBuf]) -> Vec<std::ffi::OsString> {
    std::iter::once("--".into()).chain(files.iter().map(|f| f.clone().into_os_string())).collect()
}

/// The longest R may be held and count as tapped (see `OpalApp::rotate_key`).
const TAP: std::time::Duration = std::time::Duration::from_millis(500);

/// What the status bar says when keys are held back during a drag on the image.
pub const KEYS_WAIT: &str =
    "Keys that would change the image do nothing while a mouse button is held on it: let go first.";

/// Whether `cmd` acts while a mouse button is held on an image: the view's commands, which
/// change nothing a drag works out its edit from. (Not the screen modes: the canvas is drawn
/// elsewhere in another, and would no longer know the button held on it.)
fn acts_during_drag(cmd: Cmd) -> bool {
    matches!(
        cmd,
        Cmd::ZoomIn
            | Cmd::ZoomOut
            | Cmd::ZoomFit
            | Cmd::Zoom100
            | Cmd::RotateViewLeft
            | Cmd::RotateViewRight
            | Cmd::ResetRotation
            | Cmd::ToggleRulers
            | Cmd::ToggleOffCanvas
            | Cmd::ToggleSelectionOverlay
    )
}

/// Whether a key pressed with `pressed` held is a key bound with `pattern`: as egui matches
/// them (an extra Shift allowed, the shortcuts being taken most specific first), but with Alt
/// as bound. egui ignores an Alt held; but Alt and a letter open a ribbon tab, and Alt+Delete
/// is no Delete (it fills, in other editors).
fn key_matches(pressed: Modifiers, pattern: Modifiers) -> bool {
    pressed.matches_logically(pattern) && pressed.alt == pattern.alt
}

/// Takes the presses of `key` with `modifiers` (as [`key_matches`] matches them) out of this
/// frame's input: how many there were.
fn take_key(i: &mut egui::InputState, modifiers: Modifiers, key: Key) -> usize {
    let before = i.events.len();
    i.events.retain(|e| {
        !matches!(e, Event::Key { key: k, pressed: true, modifiers: m, .. } if *k == key && key_matches(*m, modifiers))
    });
    before - i.events.len()
}

/// Takes a press of `key` alone (or with Shift) out of this frame's input: whether there was.
fn took(i: &mut egui::InputState, key: Key) -> bool {
    take_key(i, Modifiers::NONE, key) > 0
}

/// Takes a press of shortcut `s` out of this frame's input: whether there was.
fn take_shortcut(i: &mut egui::InputState, s: &egui::KeyboardShortcut) -> bool {
    take_key(i, s.modifiers, s.logical_key) > 0
}

/// The tab whose keytip letter was pressed with Alt alone this frame (not with Ctrl, so not
/// AltGr's characters either), taken out of the input with the text it typed.
fn alt_tab_key(ctx: &egui::Context) -> Option<usize> {
    let alone = |m: Modifiers| m.alt && !m.ctrl && !m.shift && !m.command && !m.mac_cmd;
    let chord = |e: &Event| matches!(e, Event::Key { pressed: true, modifiers, .. } if alone(*modifiers));
    if !ctx.input(|i| i.events.iter().any(chord)) {
        return None;
    }
    let tabs = tab_keytips();
    let tab_of = |key: Key, m: Modifiers| {
        let name = key.name();
        let letter = name.chars().next().filter(|_| alone(m) && name.len() == 1)?;
        tabs.iter().position(|&k| k == letter)
    };
    ctx.input_mut(|i| {
        let tab = i.events.iter().find_map(|e| match e {
            Event::Key { key, pressed: true, modifiers, .. } => tab_of(*key, *modifiers),
            _ => None,
        })?;
        i.events.retain(|e| match e {
            Event::Key { key, modifiers, .. } => tab_of(*key, *modifiers).is_none(),
            Event::Text(_) => false,
            _ => true,
        });
        Some(tab)
    })
}

/// Takes out of this frame's input, while a drag on an image is under way, every key press but
/// Esc (which gives a drag up), Space (the hand, to scroll) and the view's commands' shortcuts
/// (see [`acts_during_drag`]), and the clipboard's events. Whether any of them would have done
/// something: a command's shortcut, a tool's key, an editing key (arrows, Enter, Delete,
/// Backspace) or a clipboard event; not a key's repeats (R, say, held for R+drag) nor one that
/// does nothing.
fn keys_held_back(ctx: &egui::Context) -> bool {
    let shortcuts = shortcuts_most_specific_first();
    let matches = |s: &egui::KeyboardShortcut, key: Key, modifiers: Modifiers| {
        s.logical_key == key && key_matches(modifiers, s.modifiers)
    };
    let view = |key: Key, modifiers: Modifiers| {
        shortcuts.iter().any(|(s, c)| acts_during_drag(*c) && matches(s, key, modifiers))
    };
    let acts = |key: Key, modifiers: Modifiers| {
        shortcuts.iter().any(|(s, _)| matches(s, key, modifiers))
            // (Not the Rotate View tool's, which chooses it only if nothing is dragged.)
            || (modifiers.is_none() && ToolId::ALL.iter().any(|&t| t != ToolId::RotateView && t.info().key == key))
            || matches!(
                key,
                Key::ArrowLeft
                    | Key::ArrowRight
                    | Key::ArrowUp
                    | Key::ArrowDown
                    | Key::Enter
                    | Key::Delete
                    | Key::Backspace
            )
    };
    ctx.input_mut(|i| {
        let mut held = false;
        i.events.retain(|e| match e {
            Event::Key { key: Key::Escape | Key::Space, .. } | Event::Key { pressed: false, .. } => true,
            Event::Key { key, modifiers, repeat, .. } => {
                let kept = view(*key, *modifiers);
                held |= !kept && !*repeat && acts(*key, *modifiers);
                kept
            }
            Event::Copy | Event::Cut | Event::Paste(_) | Event::PasteImage(_) => {
                held = true;
                false
            }
            _ => true,
        });
        held
    })
}

/// Every command shortcut with its command, those with more modifiers first. egui matches a
/// shortcut ignoring extra Shift and Alt, so Ctrl+S, tried first, would take Ctrl+Shift+S.
/// Made once.
fn shortcuts_most_specific_first() -> &'static [(egui::KeyboardShortcut, Cmd)] {
    static ALL: std::sync::OnceLock<Vec<(egui::KeyboardShortcut, Cmd)>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        let mut all: Vec<(egui::KeyboardShortcut, Cmd)> =
            Cmd::ALL.iter().flat_map(|&c| c.info().shortcuts.iter().map(move |s| (*s, c))).collect();
        let count = |m: Modifiers| u8::from(m.alt) + u8::from(m.shift) + u8::from(m.command || m.ctrl);
        all.sort_by_key(|(s, _)| std::cmp::Reverse(count(s.modifiers)));
        all
    })
}

/// The documents whose tabs are in front of their tabs, and those of theirs, and so on up:
/// those on screen (tabs dragged apart may be tabs within tabs).
fn shown_docs(tree: &egui_tiles::Tree<Pane>) -> Vec<DocId> {
    let tiles = tree.active_tiles().into_iter().filter_map(|id| tree.tiles.get(id));
    tiles
        .filter_map(|t| match t {
            egui_tiles::Tile::Pane(Pane::Document(d)) => Some(*d),
            _ => None,
        })
        .collect()
}

/// Brings `pane`'s tab to the front of its tabs, and those to the front of theirs, and so on
/// up, so that it is on screen.
fn show_pane(tree: &mut egui_tiles::Tree<Pane>, pane: Pane) {
    tree.make_active(|_, tile| matches!(tile, egui_tiles::Tile::Pane(p) if *p == pane));
}

/// The panel tree's tile for the documents: the tabs holding the first of `near` that has a
/// pane, or else any image's tabs or the start page's (images' tabs dragged apart, tiled or
/// pinned beside the others are several).
fn find_docs_container(tiles: &Tiles<Pane>, near: &[Option<DocId>]) -> Option<TileId> {
    let pane = near.iter().flatten().find_map(|&d| tiles.find_pane(&Pane::Document(d))).or_else(|| {
        tiles
            .iter()
            .find(|(_, t)| matches!(t, egui_tiles::Tile::Pane(Pane::Document(_) | Pane::Welcome)))
            .map(|(id, _)| *id)
    })?;
    tiles.parent_of(pane)
}

/// Where windows go on a full-HD screen whose taskbar is 48 pixels tall, in physical pixels,
/// at any point, for tests.
#[cfg(test)]
pub(crate) fn full_hd_work_area(_: egui::Pos2) -> Option<egui::Rect> {
    Some(egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1920.0, 1032.0)))
}

/// The size the window starts at, in points at 100% interface scale (logical pixels).
pub const START_SIZE: [f32; 2] = [1440.0, 900.0];

/// Room a monitor keeps for a taskbar at its bottom, in logical pixels (Windows 11's), where
/// the system does not say what its docks take.
const TASKBAR: f32 = 48.0;

/// Puts the window all where windows go on its monitor (not under the taskbar or another
/// dock): moved there if it fits, maximized if not, as the starting size does not on a small
/// screen or a full-HD one at 125%. `work_area` says where windows go on the monitor at a
/// point (in physical pixels), where the system can say. Returns whether it could tell: not in
/// the first frame (whose sizes are measured before the interface's zoom applies), nor while
/// the window is minimized, nor where the system does not say where it is (Wayland).
fn fit_to_monitor(ctx: &egui::Context, work_area: fn(egui::Pos2) -> Option<egui::Rect>) -> bool {
    if ctx.cumulative_frame_nr() == 0 {
        return false;
    }
    let (outer, inner, monitor, minimized) = ctx.input(|i| {
        let v = i.viewport();
        (v.outer_rect, v.inner_rect, v.monitor_size, v.minimized)
    });
    let (Some(outer), Some(inner), false) = (outer, inner, minimized == Some(true)) else { return false };
    // What of it shows: its frame, less the borders Windows keeps unseen at its left, right and
    // bottom for resizing (its title bar is its top).
    let shown = egui::Rect::from_min_max(egui::pos2(inner.min.x, outer.min.y), inner.max);
    let ppp = ctx.pixels_per_point();
    let room = match work_area(shown.center() * ppp) {
        Some(px) => egui::Rect::from_min_max(px.min / ppp, px.max / ppp),
        // Where the system does not say, the monitor's size, less a taskbar at the bottom; and
        // not where on it the window is, so it is only ever maximized.
        None => {
            let Some(monitor) = monitor else { return false };
            egui::Rect::from_min_size(shown.min, monitor - egui::vec2(0.0, TASKBAR / ctx.zoom_factor()))
        }
    };
    match fitting(shown, room) {
        // Moved by its frame, the unseen borders with it.
        Some(egui::ViewportCommand::OuterPosition(to)) => {
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(to - (shown.min - outer.min)));
        }
        Some(cmd) => ctx.send_viewport_cmd(cmd),
        None => {}
    }
    true
}

/// What puts what shows of the window, `window`, all in `room` (both in points): nothing if it
/// is; moved so that its corner is at the place given, the middle of `room`, if it fits
/// there; else maximized.
fn fitting(window: egui::Rect, room: egui::Rect) -> Option<egui::ViewportCommand> {
    if room.contains_rect(window) {
        None
    } else if window.width() <= room.width() && window.height() <= room.height() {
        Some(egui::ViewportCommand::OuterPosition(room.center() - window.size() / 2.0))
    } else {
        Some(egui::ViewportCommand::Maximized(true))
    }
}

/// Where windows go on the monitor at `point` (in physical pixels): what its taskbar and other
/// docks leave, in physical pixels.
#[cfg(windows)]
fn work_area(point: egui::Pos2) -> Option<egui::Rect> {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
    let at = POINT { x: point.x.round() as i32, y: point.y.round() as i32 };
    let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: MonitorFromPoint takes any point (the nearest monitor, for one on none), and
    // GetMonitorInfoW writes only into `info`, whose size it is told.
    let known = unsafe { GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut info) }.as_bool();
    let r = info.rcWork;
    known.then(|| {
        egui::Rect::from_min_max(egui::pos2(r.left as f32, r.top as f32), egui::pos2(r.right as f32, r.bottom as f32))
    })
}

/// Where windows go on the monitor at a point: not known here.
#[cfg(not(windows))]
fn work_area(_point: egui::Pos2) -> Option<egui::Rect> {
    None
}

/// The margin between the side panels' edges and what they show, in points.
const PANE_INSET: i8 = 8;

/// The starting layout: images in tabs on the left; Tool settings above Layers, Selection,
/// History and Console on the right.
fn default_tree(st: &AppState) -> egui_tiles::Tree<Pane> {
    let mut tiles = Tiles::default();
    let mut docs: Vec<TileId> = st.docs.iter().map(|d| tiles.insert_pane(Pane::Document(d.id))).collect();
    if docs.is_empty() {
        docs.push(tiles.insert_pane(Pane::Welcome));
    }
    let active = st.active_doc.and_then(|a| tiles.find_pane(&Pane::Document(a)));
    let doc_tabs = tiles.insert_tab_tile(docs);
    if let (Some(a), Some(egui_tiles::Tile::Container(egui_tiles::Container::Tabs(t)))) =
        (active, tiles.get_mut(doc_tabs))
    {
        t.set_active(a);
    }
    let tool = tiles.insert_pane(Pane::ToolSettings);
    let tool_tabs = tiles.insert_tab_tile(vec![tool]);
    let layers = tiles.insert_pane(Pane::Layers);
    let selection = tiles.insert_pane(Pane::Selection);
    let history = tiles.insert_pane(Pane::History);
    let info = tiles.insert_pane(Pane::Info);
    let console = tiles.insert_pane(Pane::Console);
    let lh = tiles.insert_tab_tile(vec![layers, selection, history, info, console]);
    // Halves: in a window maximized on a full-HD screen at 125%, so the tool settings show a box's
    // position and size without scrolling (the crop box's after the crop tool's own settings).
    let mut right = egui_tiles::Linear::new(egui_tiles::LinearDir::Vertical, vec![tool_tabs, lh]);
    right.shares.set_share(tool_tabs, 0.5);
    right.shares.set_share(lh, 0.5);
    let right = tiles.insert_container(right);
    let mut root = egui_tiles::Linear::new(egui_tiles::LinearDir::Horizontal, vec![doc_tabs, right]);
    root.shares.set_share(doc_tabs, 0.78);
    root.shares.set_share(right, 0.22);
    let root = tiles.insert_container(root);
    egui_tiles::Tree::new(egui::Id::unique("opal-panels"), root, tiles)
}

struct Behavior<'a> {
    st: &'a mut AppState,
}

impl egui_tiles::Behavior<Pane> for Behavior<'_> {
    fn tab_title_for_pane(&mut self, pane: &Pane) -> egui::WidgetText {
        match pane {
            Pane::Welcome => "Start".into(),
            Pane::Document(id) => match self.st.doc(*id) {
                Some(d) => {
                    let mut title = d.title.clone();
                    if d.is_dirty() {
                        title.push_str("  ●");
                    }
                    // An edit shown under way on it (see `edits`).
                    if d.busy.as_ref().is_some_and(crate::edits::Busy::shown) {
                        title.push_str(&format!("  {}", icons::HISTORY));
                    }
                    title.into()
                }
                None => "Closed".into(),
            },
            Pane::Layers => format!("{}  Layers", icons::LAYER).into(),
            Pane::Selection => format!("{}  Selection", icons::SELECT_ALL).into(),
            Pane::History => format!("{}  History", icons::HISTORY).into(),
            Pane::ToolSettings => format!("{}  Tool settings", icons::OPTIONS).into(),
            Pane::Console => format!("{}  Console", icons::CONSOLE).into(),
            Pane::Info => format!("{}  Info", icons::INFO).into(),
        }
    }

    fn pane_ui(&mut self, ui: &mut egui::Ui, _tile_id: TileId, pane: &mut Pane) -> UiResponse {
        let inset = |ui: &mut egui::Ui, f: &mut dyn FnMut(&mut egui::Ui)| {
            egui::Frame::NONE.inner_margin(egui::Margin::same(PANE_INSET)).show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                f(ui);
            });
        };
        match *pane {
            Pane::Document(id) => canvas::canvas_ui(ui, self.st, id),
            Pane::Welcome => welcome(ui, self.st),
            Pane::Layers => inset(ui, &mut |ui| panels::unless_busy(ui, self.st, panels::layers_panel)),
            Pane::Selection => {
                inset(ui, &mut |ui| panels::unless_busy(ui, self.st, crate::selection_panel::selection_panel))
            }
            Pane::History => inset(ui, &mut |ui| panels::unless_busy(ui, self.st, panels::history_panel)),
            Pane::ToolSettings => inset(ui, &mut |ui| {
                // As wide as the pane, whatever it holds, so that its scroll bar is at its edge.
                let area = egui::ScrollArea::vertical().auto_shrink([false, true]);
                area.show(ui, |ui| panels::tool_settings_panel(ui, self.st));
            }),
            Pane::Console => inset(ui, &mut |ui| crate::console::console_panel(ui, self.st)),
            Pane::Info => inset(ui, &mut |ui| crate::color_sampler::info_panel(ui, self.st)),
        }
        UiResponse::None
    }

    fn is_tab_closable(&self, tiles: &Tiles<Pane>, tile_id: TileId) -> bool {
        matches!(tiles.get_pane(&tile_id), Some(Pane::Document(_)))
    }

    fn on_tab_close(&mut self, tiles: &mut Tiles<Pane>, tile_id: TileId) -> bool {
        if let Some(Pane::Document(id)) = tiles.get_pane(&tile_id) {
            self.st.request_close(*id);
        }
        // The tab goes once the document has closed (see `retain_pane`).
        false
    }

    fn retain_pane(&mut self, pane: &Pane) -> bool {
        match pane {
            Pane::Document(id) => self.st.doc(*id).is_some(),
            _ => true,
        }
    }

    fn on_tab_button(&mut self, tiles: &mut Tiles<Pane>, tile_id: TileId, response: egui::Response) -> egui::Response {
        if (response.clicked() || response.drag_started())
            && let Some(Pane::Document(id)) = tiles.get_pane(&tile_id)
        {
            self.st.active_doc = Some(*id);
        }
        response
    }

    fn simplification_options(&self) -> SimplificationOptions {
        SimplificationOptions { all_panes_must_have_tabs: true, ..Default::default() }
    }

    fn tab_bar_color(&self, _visuals: &egui::Visuals) -> egui::Color32 {
        self.st.palette.tab_bar
    }
}

fn welcome(ui: &mut egui::Ui, st: &mut AppState) {
    ui.painter().rect_filled(ui.max_rect(), 0.0, st.palette.backdrop);
    ui.vertical_centered(|ui| {
        ui.add_space((ui.available_height() * 0.25).max(20.0));
        ui.label(RichText::new("Opal Studio").size(32.0).color(st.palette.strong_text));
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            let w = 2.0 * 150.0 + ui.spacing().item_spacing.x;
            ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
            let big = |c: char, s: &str| {
                egui::Button::new(RichText::new(format!("{c}  {s}")).size(16.0)).min_size(egui::vec2(150.0, 40.0))
            };
            if ui.add(big(icons::NEW, "New image")).clicked() {
                st.queue.push(Cmd::New);
            }
            if ui.add(big(icons::OPEN, "Open…")).clicked() {
                st.queue.push(Cmd::Open);
            }
        });
        ui.add_space(16.0);
        let weak = st.palette.weak_text;
        for line in [
            "Drop image files here to open them.",
            "Press Ctrl+K to find any command, or Alt to type one from the ribbon.",
            "Press F1 over any button for help.",
        ] {
            ui.label(RichText::new(line).color(weak));
        }
    });
}

/// Opens the API's connection, telling the user if it cannot be; and whether another editor
/// serves scripts already (which they connect to, until it goes).
fn start_server(st: &mut AppState, ctx: &egui::Context) -> (Option<crate::server::Server>, bool) {
    let Some(file) = crate::server::connection_file() else {
        st.scripts_unserved = Some("There is no settings folder to keep the connection's file in.".to_owned());
        return (None, false);
    };
    match crate::server::Server::start(file.clone(), ctx.clone()) {
        Ok(server) => {
            st.scripts_file = Some(file);
            (Some(server), false)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            st.notify("Another Opal Studio is open: scripts and assistants connect to that one.");
            (None, true)
        }
        Err(e) => {
            let why = format!("The connection for scripts and assistants could not be opened: {e}");
            st.message(crate::state::MessageKind::Warning, "Scripts cannot connect", why.clone());
            st.scripts_unserved = Some(why);
            (None, false)
        }
    }
}

/// How often an editor waiting to serve scripts looks whether the connection file has gone
/// (the other editor closed), and how often it asks the other editor (which may have ended
/// without removing it).
const LOOK_EVERY: std::time::Duration = std::time::Duration::from_secs(2);
const ASK_EVERY: std::time::Duration = std::time::Duration::from_secs(15);

impl OpalApp {
    /// Serves MCP over HTTP as the preferences say: started, moved to another port, given a
    /// new token or stopped. Not in tests, and only by the editor that serves scripts (its
    /// sessions are that editor's clients).
    fn sync_mcp_http(&mut self) {
        let wanted = self.persist && self.server.is_some() && self.st.prefs.bool("scripting.mcp_http");
        let port = self.st.prefs.f64("scripting.mcp_port") as u16;
        let renew = std::mem::take(&mut self.st.renew_mcp_token);
        // Asked to try again (Connect an Assistant): what failed is tried once more.
        if std::mem::take(&mut self.st.retry_mcp_http) {
            self.mcp_http_failed = None;
        }
        if !wanted {
            (self.mcp_http, self.mcp_http_failed, self.st.mcp_http, self.st.mcp_http_trouble) =
                (None, None, None, None);
            return;
        }
        let serving = self.mcp_http.as_ref().is_some_and(|h| h.port() == port);
        if (serving && !renew) || (!serving && self.mcp_http_failed == Some(port)) {
            return;
        }
        let (Some(token_file), Some(api)) = (crate::mcp_http::token_file(), self.st.scripts_file.clone()) else {
            return;
        };
        // The token first: if a new one cannot be made, the one served stays.
        let token = match crate::mcp_http::token(&token_file, renew) {
            Ok(token) => token,
            Err(e) => {
                self.mcp_http_failed = Some(port);
                let why = format!("Its token could not be kept in {}: {e}", token_file.display());
                let title = if serving { "No new MCP token was made" } else { "MCP over HTTP is not served" };
                self.st.mcp_http_trouble = (!serving).then(|| why.clone());
                return self.st.message(crate::state::MessageKind::Warning, title, why);
            }
        };
        // The old server goes first, freeing its port.
        (self.mcp_http, self.st.mcp_http) = (None, None);
        let new_caller = move || -> Box<dyn crate::mcp::Caller + Send> { Box::new(crate::mcp::pipe_to(api.clone())) };
        match crate::mcp_http::HttpServer::start(port, token.clone(), new_caller) {
            Ok(server) => {
                (self.st.mcp_http, self.st.mcp_http_trouble) = (Some((port, token)), None);
                (self.mcp_http, self.mcp_http_failed) = (Some(server), None);
            }
            Err(e) => {
                self.mcp_http_failed = Some(port);
                let why = format!("Port {port} could not be opened: {e}. Preferences › Scripting chooses another.");
                self.st.mcp_http_trouble = Some(why.clone());
                self.st.message(crate::state::MessageKind::Warning, "MCP over HTTP is not served", why);
            }
        }
    }

    /// Starts serving scripts once the editor that served them has gone.
    fn take_over_serving(&mut self, ctx: &egui::Context) {
        ctx.request_repaint_after(LOOK_EVERY);
        let now = std::time::Instant::now();
        let (looked, asked) = self.server_looked;
        if now - looked < LOOK_EVERY {
            return;
        }
        let Some(file) = crate::server::connection_file() else { return };
        let ask = now - asked >= ASK_EVERY;
        self.server_looked = (now, if ask { now } else { asked });
        // Starting asks the other editor first (without waiting), and fails while it is there.
        if !ask && file.exists() {
            return;
        }
        match crate::server::Server::start(file.clone(), ctx.clone()) {
            Ok(server) => {
                self.st.scripts_file = Some(file);
                self.server = Some(server);
                self.server_waits = false;
                self.st.notify("The other Opal Studio has closed: scripts and assistants now connect to this one.");
            }
            // Still there.
            Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {}
            Err(e) => {
                self.server_waits = false;
                let why = format!("The connection for scripts and assistants could not be opened: {e}");
                self.st.message(crate::state::MessageKind::Warning, "Scripts cannot connect", why.clone());
                self.st.scripts_unserved = Some(why);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window as it starts, its frame about it (a title bar 31 points tall, borders of 8),
    /// its top-left corner at `at`.
    fn starting(at: [f32; 2]) -> egui::Rect {
        let [w, h] = START_SIZE;
        egui::Rect::from_min_size(at.into(), egui::vec2(w + 16.0, h + 31.0 + 8.0))
    }

    #[test]
    fn the_window_is_moved_or_maximized_into_where_windows_go() {
        // A full-HD screen at 100%, its taskbar 48 points: the window, in its middle, fits.
        let room = full_hd_work_area(egui::Pos2::ZERO).expect("a work area");
        let middle = starting([232.0, 70.0]);
        assert_eq!(fitting(middle, room), None);
        // Cascaded down so that its bottom is under the taskbar: moved up, into the middle.
        let low = starting([300.0, 150.0]);
        let moved = egui::ViewportCommand::OuterPosition(room.center() - low.size() / 2.0);
        assert_eq!(fitting(low, room), Some(moved));
        assert!(room.contains_rect(egui::Rect::from_center_size(room.center(), low.size())));
        // At 125% the same screen is 1536 x 825.6 points where windows go: too short for it.
        let room = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1536.0, 825.6));
        assert_eq!(fitting(starting([40.0, 0.0]), room), Some(egui::ViewportCommand::Maximized(true)));
    }

    /// The interface zoomed (as its size preference does before the first frame), the first
    /// frame's sizes measured as if it were not (as egui-winit measures them then): nothing is
    /// decided by them. In the next frame's, in the zoom's units, a window that fits is left.
    #[test]
    fn the_window_s_fit_waits_for_the_interface_s_zoom() {
        use egui::{Rect, ViewportCommand, ViewportId, pos2, vec2};
        let ctx = egui::Context::default();
        ctx.set_zoom_factor(1.25);
        // In the middle of a full-HD screen at 100%, in physical pixels: it fits.
        let [w, h] = START_SIZE;
        let inner = Rect::from_min_size(pos2(240.0, 97.0), vec2(w, h));
        let outer = Rect::from_min_max(pos2(232.0, 66.0), inner.max + vec2(8.0, 8.0));
        // A frame whose sizes are in points of `scale` physical pixels: whether the fit was
        // decided in it, and the commands it asked for.
        let frame = |scale: f32| {
            let mut input = egui::RawInput::default();
            let v = input.viewports.entry(ViewportId::ROOT).or_default();
            v.native_pixels_per_point = Some(1.0);
            v.outer_rect = Some(Rect::from_min_max(outer.min / scale, outer.max / scale));
            v.inner_rect = Some(Rect::from_min_max(inner.min / scale, inner.max / scale));
            v.monitor_size = Some(vec2(1920.0, 1080.0) / scale);
            let mut decided = false;
            let mut out = ctx.run_ui(input, |ui| decided = fit_to_monitor(ui.ctx(), full_hd_work_area));
            // The fonts' textures, which nothing here draws with.
            out.textures_delta.clear();
            let asked: Vec<ViewportCommand> = out.viewport_output.get(&ViewportId::ROOT).map_or_else(Vec::new, |v| {
                v.commands
                    .iter()
                    .filter(|c| matches!(c, ViewportCommand::Maximized(_) | ViewportCommand::OuterPosition(_)))
                    .cloned()
                    .collect()
            });
            (decided, asked)
        };
        assert_eq!(frame(1.0), (false, vec![]), "decided by the first frame's sizes");
        assert_eq!(frame(1.25), (true, vec![]), "a window that fits was not left");
    }

    #[test]
    fn an_image_in_tabs_within_tabs_is_brought_on_screen_and_those_behind_them_are_not_shown() {
        // Tabs dragged apart: B's tabs and A's side by side, in tabs with C's, C in front.
        let (a, b, c) = (DocId(1), DocId(2), DocId(3));
        let mut tiles = Tiles::default();
        let [pa, pb, pc] = [a, b, c].map(|d| tiles.insert_pane(Pane::Document(d)));
        let (ta, tb) = (tiles.insert_tab_tile(vec![pa]), tiles.insert_tab_tile(vec![pb]));
        let row = tiles.insert_horizontal_tile(vec![tb, ta]);
        let outer = tiles.insert_tab_tile(vec![row, pc]);
        let Some(egui_tiles::Tile::Container(egui_tiles::Container::Tabs(tabs))) = tiles.get_mut(outer) else {
            unreachable!()
        };
        tabs.set_active(pc);
        let mut tree = egui_tiles::Tree::new(egui::Id::unique("tabs within tabs"), outer, tiles);
        assert_eq!(shown_docs(&tree), [c], "images behind C's tab counted as shown");
        // Shown, A's tabs come to the front of the outer tabs, and so B's with them.
        show_pane(&mut tree, Pane::Document(a));
        let mut shown = shown_docs(&tree);
        shown.sort();
        assert_eq!(shown, [a, b], "A not brought on screen");
    }
}
