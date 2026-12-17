//! The system's file dialogs (Open, Save As, Export and the rest), each owned by the main
//! window.

use crate::state::AppState;
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle, WindowHandle,
};

/// The main window, given to the system's file dialogs as their owner: a dialog runs on the
/// interface thread, so the window is not drawn while it is open, and on Windows only a dialog
/// the window owns is modal to it (kept in front of it, the window taking no input meanwhile)
/// rather than one the window, clicked, can hide. Taken afresh every frame, from the frame's
/// window.
#[derive(Clone, Copy, Debug)]
pub struct MainWindow {
    window: RawWindowHandle,
    display: RawDisplayHandle,
}

impl MainWindow {
    /// The window `of` has, if it has one (tests have none).
    pub fn of(of: &(impl HasWindowHandle + HasDisplayHandle)) -> Option<MainWindow> {
        Some(MainWindow { window: of.window_handle().ok()?.as_raw(), display: of.display_handle().ok()?.as_raw() })
    }
}

impl HasWindowHandle for MainWindow {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // SAFETY: taken from the window of the frame being drawn (`OpalApp::ui`), which is
        // there till the frame ends, and a dialog is opened only during a frame.
        Ok(unsafe { WindowHandle::borrow_raw(self.window) })
    }
}

impl HasDisplayHandle for MainWindow {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        // SAFETY: as for the window's.
        Ok(unsafe { DisplayHandle::borrow_raw(self.display) })
    }
}

impl AppState {
    /// A file dialog titled `title`, owned by the main window where there is one.
    pub(crate) fn file_dialog(&self, title: &str) -> rfd::FileDialog {
        let dialog = rfd::FileDialog::new().set_title(title);
        match &self.main_window {
            Some(window) => dialog.set_parent(window),
            None => dialog,
        }
    }
}
