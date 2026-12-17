#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")] // no console window in release builds

//! Opal Studio, a 2D graphics editor. See `design.md` for the architecture.

mod ai;
mod api;
mod api_image;
mod app;
mod arrange;
mod assistant;
mod background;
mod box_fields;
mod canvas;
mod clipboard;
mod clock;
mod color_match;
mod color_picker;
mod color_sampler;
mod command_line;
mod commands;
mod compare;
mod config;
mod console;
mod crop;
mod curve_editor;
mod dialogs;
mod doc;
mod edit_box;
mod edits;
mod file_dialog;
mod file_info;
mod gallery;
mod gpu;
mod gpu_memory;
mod headless;
mod help;
mod icons;
mod image_ops;
mod layer_ops;
mod lengths;
mod mask_view;
mod mcp;
mod mcp_http;
mod measure_tool;
mod memory;
mod move_tool;
mod number_field;
mod object_tool;
mod opening;
mod outline_tool;
mod paint_tool;
mod panels;
mod paste;
mod paste_keys;
mod prefs;
mod projector;
mod recent;
mod ribbon;
mod rulers;
mod secret;
mod select;
mod select_tool;
mod selection_panel;
mod server;
mod settings;
mod shared_memory;
mod snap;
mod state;
mod theme;
mod thumbs;
mod tools;
mod transform;
mod transform_ui;
#[cfg(test)]
mod ui_tests;
mod wand_tool;
mod widgets;
mod writer;

use command_line::Launch;
use eframe::egui;

// Tiles are 512 KiB, just past the size from which Windows' heap hands each allocation
// back to the system when freed, so with it every new tile costs fresh pages (and the page
// faults serialize the threads compositing in parallel). mimalloc keeps memory for reuse.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() -> eframe::Result {
    let files = match command_line::launch(std::env::args_os().skip(1).collect()) {
        Launch::Mcp => std::process::exit(mcp::run_stdio()),
        Launch::Headless(args) => std::process::exit(headless::run(args)),
        Launch::Serve(args) => std::process::exit(headless::serve(args)),
        Launch::Help => std::process::exit(say(&command_line::help(), false)),
        Launch::Version => std::process::exit(say(&command_line::version(), false)),
        Launch::Wrong(why) => std::process::exit(say(&command_line::wrong(&why), true)),
        Launch::Window(files) => files,
    };
    // For scripts to start this program with no window when it is not running.
    config::note_program();
    // Opened from Explorer with an editor already running: they open in that one, but for any
    // it cannot be handed, which open here.
    let files = match server::connection_file() {
        Some(file) if !files.is_empty() => match server::hand_to_running(&file, &files) {
            left if left.is_empty() => return Ok(()),
            left => left,
        },
        _ => files,
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Opal Studio")
            // Moved, or maximized, where it does not fit (app.rs, fit_to_monitor).
            .with_inner_size(app::START_SIZE)
            .with_min_inner_size([720.0, 480.0])
            .with_drag_and_drop(true),
        renderer: eframe::Renderer::Wgpu,
        // In the middle of its monitor, rather than cascaded down from its corner.
        centered: true,
        // See paste_keys.rs: Ctrl+V with only files on the clipboard.
        #[cfg(windows)]
        event_loop_builder: Some(Box::new(|builder| {
            use winit::platform::windows::EventLoopBuilderExtWindows;
            builder.with_msg_hook(paste_keys::hook);
        })),
        ..Default::default()
    };
    eframe::run_native("Opal Studio", options, Box::new(move |cc| Ok(Box::new(app::OpalApp::new(cc, files)))))
}

/// Says `text` (what is wrong, if `error`) to whoever started the program; the exit code to end
/// with: 2 for an error, else 0. A release build is a windowed program, with no console of its
/// own: the text goes where its output (or its errors) go if that is a file or a pipe (the
/// console launcher's answers these itself), else to the console of the program that started
/// it (a command prompt that ran `opal-studio.exe`, whose prompt is back before the text, as
/// it does not wait for a windowed program), else, started with no console at all (from
/// Explorer, a shortcut, Run), into a message box.
fn say(text: &str, error: bool) -> i32 {
    let code = if error { 2 } else { 0 };
    #[cfg(windows)]
    if !console_or_file(error) {
        let level = if error { rfd::MessageLevel::Error } else { rfd::MessageLevel::Info };
        let dialog = rfd::MessageDialog::new().set_level(level).set_title("Opal Studio").set_description(text);
        dialog.set_buttons(rfd::MessageButtons::Ok).show();
        return code;
    }
    if error {
        eprintln!("{text}");
    } else {
        println!("{text}");
    }
    code
}

/// Whether this process's standard output (or, `error`, its standard error) reaches someone:
/// a file, a pipe or a console it has, or else the console of the program that started it,
/// which it is attached to if there is one.
#[cfg(windows)]
fn console_or_file(error: bool) -> bool {
    use windows::Win32::Storage::FileSystem::{FILE_TYPE_CHAR, FILE_TYPE_DISK, FILE_TYPE_PIPE, GetFileType};
    use windows::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE};
    let which = if error { STD_ERROR_HANDLE } else { STD_OUTPUT_HANDLE };
    // SAFETY: plain queries of this process's own standard handle, valid or not.
    let kind = || unsafe { GetStdHandle(which) }.ok().filter(|h| !h.is_invalid()).map(|h| unsafe { GetFileType(h) });
    if matches!(kind(), Some(FILE_TYPE_DISK | FILE_TYPE_PIPE)) {
        return true;
    }
    // A console handle may be one inherited from a console this process is not attached to.
    headless::use_parent_console();
    kind() == Some(FILE_TYPE_CHAR)
}

#[cfg(test)]
mod tests {
    use super::*;
    use command_line::launch;
    use std::ffi::OsString;
    use std::path::PathBuf;

    fn args(a: &[&str]) -> Vec<OsString> {
        a.iter().map(OsString::from).collect()
    }

    #[test]
    fn the_first_argument_chooses_the_mode_and_after_a_double_dash_every_one_is_a_file() {
        assert_eq!(launch(args(&[])), Launch::Window(Vec::new()));
        assert_eq!(launch(args(&["--mcp"])), Launch::Mcp);
        assert_eq!(launch(args(&["--headless", "s.py", "-x"])), Launch::Headless(args(&["s.py", "-x"])));
        assert_eq!(launch(args(&["--serve"])), Launch::Serve(Vec::new()));
        let files = |a: &[&str]| Launch::Window(a.iter().map(PathBuf::from).collect());
        assert_eq!(launch(args(&["a.png", "b.png"])), files(&["a.png", "b.png"]));
        assert_eq!(
            launch(args(&["--", "--headless", "--python", "evil.exe"])),
            files(&["--headless", "--python", "evil.exe"])
        );
        assert_eq!(launch(args(&["a.png", "--", "-b.png", "--help"])), files(&["a.png", "-b.png", "--help"]));
        // Files handed on by an editor ending, named by whoever handed them on: never a mode.
        let handed = ["--headless", "--python", "C:/x/evil.exe", "s.py"].map(PathBuf::from);
        assert_eq!(
            launch(app::hand_on_args(&handed)),
            Launch::Window(handed.to_vec()),
            "a file handed on chose a mode"
        );
    }

    #[test]
    fn help_and_version_are_asked_for_anywhere_before_a_double_dash_and_any_other_option_is_wrong() {
        for help in [&["--help"][..], &["-h"], &["a.png", "--help"], &["--headless", "-h"], &["--mcp", "--help"]] {
            assert_eq!(launch(args(help)), Launch::Help, "{help:?}");
        }
        assert_eq!(launch(args(&["/?"])), if cfg!(windows) { Launch::Help } else { Launch::Window(vec!["/?".into()]) });
        assert_eq!(launch(args(&["a.png", "--version"])), Launch::Version);
        let wrong = |a: &[&str]| match launch(args(a)) {
            Launch::Wrong(why) => why,
            other => panic!("{a:?} taken as {other:?}"),
        };
        assert!(wrong(&["--bogus"]).starts_with("Unknown option --bogus. To open a file of that name"));
        assert!(wrong(&["a.png", "-"]).starts_with("Unknown option -."));
        assert!(wrong(&["a.png", "--headless"]).starts_with("--headless must be the first argument."));
        assert!(wrong(&["--python", "py", "s.py"]).starts_with("--python goes after --headless"));
        assert_eq!(wrong(&["--mcp", "x"]), "--mcp takes no other arguments.");
        // The first wrong argument is the one named.
        assert!(wrong(&["--bogus", "--help"]).starts_with("Unknown option --bogus."));
        // Not Unicode, still an option.
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStringExt;
            let odd = OsString::from_wide(&[u16::from(b'-'), 0xD800]);
            assert!(matches!(launch(vec![odd]), Launch::Wrong(_)));
        }
    }
}
