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

use eframe::egui;
use std::ffi::OsString;
use std::path::PathBuf;

// Tiles are 512 KiB, just past the size from which Windows' heap hands each allocation
// back to the system when freed, so with it every new tile costs fresh pages (and the page
// faults serialize the threads compositing in parallel). mimalloc keeps memory for reuse.
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

/// What the program is started to do, as its arguments say.
#[derive(Debug, PartialEq)]
enum Launch {
    /// An MCP server for an assistant's client, which launches it: no window.
    Mcp,
    /// A script run against an editor with no window, for batch work: the arguments after
    /// `--headless`.
    Headless(Vec<OsString>),
    /// An editor with no window for a script that started it (through the `opal` package): the
    /// arguments after `--serve`.
    Serve(Vec<OsString>),
    /// The editor's window, opening these files.
    Window(Vec<PathBuf>),
}

/// What `args` (the program's arguments, without its own name) start it to do. Only the first
/// can choose another mode than the window; the rest, if it chooses none, are files. A `--`
/// first chooses none, every argument after it a file, whatever it begins with: how a file
/// name never chooses a mode.
fn launch(mut args: Vec<OsString>) -> Launch {
    // (Those arms have a first argument to split off.)
    match args.first().and_then(|a| a.to_str()) {
        Some("--mcp") => Launch::Mcp,
        Some("--headless") => Launch::Headless(args.split_off(1)),
        Some("--serve") => Launch::Serve(args.split_off(1)),
        Some("--") => Launch::Window(args.split_off(1).into_iter().map(Into::into).collect()),
        _ => Launch::Window(args.into_iter().map(Into::into).collect()),
    }
}

fn main() -> eframe::Result {
    let files = match launch(std::env::args_os().skip(1).collect()) {
        Launch::Mcp => std::process::exit(mcp::run_stdio()),
        Launch::Headless(args) => std::process::exit(headless::run(args)),
        Launch::Serve(args) => std::process::exit(headless::serve(args)),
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

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<OsString> {
        a.iter().map(OsString::from).collect()
    }

    #[test]
    fn the_first_argument_chooses_the_mode_and_after_a_double_dash_every_one_is_a_file() {
        assert_eq!(launch(args(&[])), Launch::Window(Vec::new()));
        assert_eq!(launch(args(&["--mcp"])), Launch::Mcp);
        assert_eq!(launch(args(&["--headless", "s.py", "x"])), Launch::Headless(args(&["s.py", "x"])));
        assert_eq!(launch(args(&["--serve"])), Launch::Serve(Vec::new()));
        let files = |a: &[&str]| Launch::Window(a.iter().map(PathBuf::from).collect());
        assert_eq!(launch(args(&["a.png", "--headless"])), files(&["a.png", "--headless"]));
        assert_eq!(
            launch(args(&["--", "--headless", "--python", "evil.exe"])),
            files(&["--headless", "--python", "evil.exe"])
        );
        // Files handed on by an editor ending, named by whoever handed them on: never a mode.
        let handed = ["--headless", "--python", "C:/x/evil.exe", "s.py"].map(PathBuf::from);
        assert_eq!(
            launch(app::hand_on_args(&handed)),
            Launch::Window(handed.to_vec()),
            "a file handed on chose a mode"
        );
    }
}
