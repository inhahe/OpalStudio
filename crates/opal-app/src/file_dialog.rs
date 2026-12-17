//! The system's file dialogs (Open, Save As, Export and the rest), each owned by the main
//! window.

use crate::state::AppState;
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle, WindowHandle,
};

/// The main window, given to the system's file dialogs as their owner. The window cannot be
/// drawn while one is open (the dialog runs on the interface thread). On Windows a dialog
/// with no owner is not modal to it: clicked, the window came in front of the dialog and hid
/// it, and the editor seemed to hang. Owned, the dialog opens over the window and stays in
/// front of it, and the window takes no input meanwhile.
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
        // SAFETY: the main window is there as long as the app, whose state holds this, and a
        // dialog is opened only in one of its frames.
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
