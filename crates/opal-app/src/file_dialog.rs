//! The system's file dialogs (Open, Save As, Export and the rest): each owned by the main
//! window, and open while the editor goes on drawing.
//!
//! A dialog is asked for where the need arises ([`AppState::ask_file`]), opened at the end of
//! the frame, where the window is at hand to own it ([`AppState::open_file_dialog`], from
//! `OpalApp::ui`), and runs off the interface thread (rfd's `AsyncFileDialog`, on a thread of
//! its own on Windows): the window goes on drawing behind it, as it is. On Windows a dialog a
//! window owns is modal to it: the system keeps it in front of the window and disables the
//! window while it is open. Its answer is taken in a later frame
//! ([`AppState::poll_file_dialog`], from `OpalApp::logic`), and acted on as its [`Purpose`]
//! says. Meanwhile it counts as a dialog open (`AppState::dialog_open`): keys, the canvas,
//! scripts' calls, close questions and quitting wait for it, and the window's input is dropped
//! (`OpalApp::raw_input_hook`), on any system, as Windows drops it.

use crate::doc::DocId;
use crate::state::{AppState, ExportDialog};
use crate::writer::Then;
use eframe::egui;
use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

/// What a file dialog's answer is for.
#[derive(Clone, Debug)]
pub enum Purpose {
    /// Images to open (Open).
    Open,
    /// An image to open as a reference.
    OpenReference,
    /// Images to open as layers of image `into`, the active one when asked (none: of a new
    /// image).
    OpenAsLayers { into: Option<DocId> },
    /// An image to place in image `into`, the active one when asked.
    Place { into: DocId },
    /// A script to run.
    RunScript,
    /// Where to save image `doc`, `then` done once it is written; `in_run`, for the save run
    /// (see `state::SaveRun`), which the answer moves on or ends.
    SaveAs { doc: DocId, then: Then, in_run: bool },
    /// Where to export, as the Export dialog was left.
    Export(ExportDialog),
}

/// What a file dialog picks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Picks {
    /// A file there.
    File,
    /// One or more files there.
    Files,
    /// A file to write, there or not.
    Save,
}

/// A file dialog: what it shows, and what its answer is for.
#[derive(Clone, Debug)]
pub struct FileAsk {
    pub title: String,
    pub picks: Picks,
    /// The kinds of file it offers, each a name and its extensions; the first is chosen.
    pub filters: Vec<(&'static str, &'static [&'static str])>,
    /// The file name it suggests.
    pub name: Option<String>,
    pub purpose: Purpose,
}

/// The files a dialog answers with: none if it was cancelled.
type Answer = Pin<Box<dyn Future<Output = Vec<PathBuf>> + Send>>;

/// The file dialog asked for: open once it has an answer to come.
pub struct FileDialog {
    pub ask: FileAsk,
    answer: Option<Answer>,
}

impl AppState {
    /// Asks for file dialog `ask`, opened at the end of the frame; what its answer is for is
    /// done once it is given (see the module's doc). One at a time: nothing asks for one while
    /// one is open, everything that could waiting for dialogs (commands queued after the one
    /// that asked too: `OpalApp::ui`).
    pub(crate) fn ask_file(&mut self, ask: FileAsk) {
        assert!(self.file_dialog.is_none(), "file dialog {:?} asked for while one is open", ask.title);
        self.file_dialog = Some(FileDialog { ask, answer: None });
    }

    /// Opens the file dialog asked for, if one is still to be, owned by `window`, the main
    /// window. The dialog keeps the window's handle while it is open, which the window
    /// outlives: quitting waits for an open dialog (`OpalApp::handle_exit`). (Tests open
    /// none: [`testing`] answers in its place.)
    pub(crate) fn open_file_dialog(&mut self, window: &(impl HasWindowHandle + HasDisplayHandle)) {
        let Some(ask) = self.file_dialog.as_ref().filter(|o| o.answer.is_none()).map(|o| o.ask.clone()) else {
            return;
        };
        #[cfg(test)]
        let answer = {
            let _ = window;
            testing::answer(self, &ask)
        };
        #[cfg(not(test))]
        let answer = system_dialog(&ask, window);
        self.file_dialog.as_mut().expect("there").answer = Some(answer);
    }

    /// Takes the open file dialog's answer, if it has been given, and does what it was for.
    /// Asked again by a frame once it is given.
    pub(crate) fn poll_file_dialog(&mut self, ctx: &egui::Context) {
        let Some(answer) = self.file_dialog.as_mut().and_then(|o| o.answer.as_mut()) else { return };
        let waker = Waker::from(Arc::new(Repaint(ctx.clone())));
        let Poll::Ready(paths) = answer.as_mut().poll(&mut Context::from_waker(&waker)) else { return };
        let ask = self.file_dialog.take().expect("there").ask;
        self.file_answered(ask.purpose, paths, ctx);
    }

    /// Does what a file dialog asked for `purpose` was for, with the files it answered,
    /// `paths` (none: it was cancelled).
    fn file_answered(&mut self, purpose: Purpose, paths: Vec<PathBuf>, ctx: &egui::Context) {
        let first = paths.first().cloned();
        match purpose {
            Purpose::Open => self.open_later(paths, None, ctx),
            Purpose::OpenReference => {
                if let Some(path) = first {
                    self.open_reference(path, ctx);
                }
            }
            Purpose::OpenAsLayers { into } => {
                if !paths.is_empty() && self.back_on(into) {
                    self.open_as_layers_later(paths, None, None, ctx);
                }
            }
            Purpose::Place { into } => {
                if let Some(path) = first
                    && self.back_on(Some(into))
                {
                    let print_size = self.prefs.bool("transform.place_print_size");
                    self.place_later(path, None, print_size, None, ctx);
                }
            }
            Purpose::RunScript => {
                if let Some(script) = first {
                    self.run_script(&script, ctx);
                }
            }
            Purpose::SaveAs { doc, then, in_run } => {
                let path = first.map(|p| crate::state::with_extension(p, "opal"));
                let saved = path.is_some_and(|p| self.save_chosen(doc, p, then, ctx));
                if in_run {
                    self.save_run_answered(doc, saved);
                }
            }
            Purpose::Export(spec) => {
                if let Some(path) = first {
                    self.export_chosen(&spec, path, ctx);
                }
            }
        }
    }
}

impl AppState {
    /// Makes image `into` the active one again, if it is not (nothing should have changed it
    /// while a dialog acting on it was open: see `dialog_open`); whether it is still open.
    /// (None, no image: whether none is active still.)
    fn back_on(&mut self, into: Option<DocId>) -> bool {
        match into {
            Some(id) if self.doc(id).is_none() => false,
            Some(id) => {
                if self.active_doc != Some(id) {
                    self.show_doc(id);
                }
                true
            }
            None => self.active_doc.is_none(),
        }
    }
}

/// The system's dialog for `ask`, owned by `window`: the files it will answer with.
#[cfg(not(test))]
fn system_dialog(ask: &FileAsk, window: &(impl HasWindowHandle + HasDisplayHandle)) -> Answer {
    let mut dialog = rfd::AsyncFileDialog::new().set_title(&ask.title).set_parent(window);
    for (name, extensions) in &ask.filters {
        dialog = dialog.add_filter(*name, extensions);
    }
    if let Some(name) = &ask.name {
        dialog = dialog.set_file_name(name);
    }
    match ask.picks {
        Picks::File => {
            let picked = dialog.pick_file();
            Box::pin(async move { paths(picked.await) })
        }
        Picks::Files => {
            let picked = dialog.pick_files();
            Box::pin(async move { paths(picked.await.into_iter().flatten()) })
        }
        Picks::Save => {
            let picked = dialog.save_file();
            Box::pin(async move { paths(picked.await) })
        }
    }
}

/// The paths of the files `handles` a dialog answered with.
#[cfg(not(test))]
fn paths(handles: impl IntoIterator<Item = rfd::FileHandle>) -> Vec<PathBuf> {
    handles.into_iter().map(|h| h.path().to_owned()).collect()
}

/// Asks for a frame when woken: the one that takes a dialog's answer.
struct Repaint(egui::Context);

impl Wake for Repaint {
    fn wake(self: Arc<Self>) {
        self.0.request_repaint();
    }
}

/// File dialogs for tests, which open none: each, where it would open, is answered with the
/// next of `AppState::file_answers`; with none left, it is cancelled, or, while
/// `hold_file_dialogs` is set, stays open until `answer_now` answers it.
#[cfg(test)]
pub(crate) mod testing {
    use super::{Answer, AppState, FileAsk};
    use raw_window_handle::{DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, WindowHandle};
    use std::path::PathBuf;

    /// No window, to own the dialogs of tests that draw no frame.
    pub(crate) struct NoWindow;

    impl HasWindowHandle for NoWindow {
        fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
            Err(HandleError::Unavailable)
        }
    }

    impl HasDisplayHandle for NoWindow {
        fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
            Err(HandleError::Unavailable)
        }
    }

    /// The answer to come for `ask`, which is noted in `file_asked`.
    pub(super) fn answer(st: &mut AppState, ask: &FileAsk) -> Answer {
        st.file_asked.push(ask.clone());
        match st.file_answers.pop_front() {
            Some(path) => Box::pin(std::future::ready(vec![path])),
            None if st.hold_file_dialogs => Box::pin(std::future::pending()),
            None => Box::pin(std::future::ready(Vec::new())),
        }
    }

    /// Answers the file dialog open with `paths` (none: cancels it), taken in the next frame.
    pub(crate) fn answer_now(st: &mut AppState, paths: Vec<PathBuf>) {
        let open = st.file_dialog.as_mut().expect("a file dialog open");
        open.answer = Some(Box::pin(std::future::ready(paths)));
    }

    /// The image the Save As dialog open asks about, if one is open.
    pub(crate) fn saving(st: &AppState) -> Option<crate::doc::DocId> {
        match st.file_dialog.as_ref()?.ask.purpose {
            super::Purpose::SaveAs { doc, .. } => Some(doc),
            _ => None,
        }
    }

    /// The images Save As dialogs were asked about, each with the file name suggested.
    pub(crate) fn saves_asked(st: &AppState) -> Vec<(crate::doc::DocId, String)> {
        st.file_asked
            .iter()
            .filter_map(|a| match a.purpose {
                super::Purpose::SaveAs { doc, .. } => Some((doc, a.name.clone().unwrap_or_default())),
                _ => None,
            })
            .collect()
    }
}
