//! `opal-studio.com`: Opal Studio from a command prompt (see design.md, *Scripting*).
//!
//! The editor is a windowed program, which a prompt (cmd, PowerShell) does not wait for, so
//! `opal-studio --headless script.py` would come back at once, before the script had run,
//! with no exit code to test. This small console program, which a prompt finds before the
//! `.exe` beside it (`.COM` comes first in `PATHEXT`), runs the editor with the same
//! arguments, on the same console: for `--headless`, `--mcp` and `--serve` it waits for it
//! and ends with its exit code; for the window, it starts it and ends at once. It reads the
//! command line with the editor's own code, so what the editor would only say (`--help`,
//! `--version`, arguments it cannot take) it says itself, as the editor would, without starting
//! it: on its console, or, started with one of its own that would close at once (from Run or a
//! shortcut), in a message box.

#[path = "command_line.rs"]
mod command_line;

use command_line::Launch;
use std::process::Command;

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let waits = match command_line::launch(args.clone()) {
        Launch::Help => std::process::exit(command_line::say(&command_line::help(), false)),
        Launch::Version => std::process::exit(command_line::say(&command_line::version(), false)),
        Launch::Wrong(why) => std::process::exit(command_line::say(&command_line::wrong(&why), true)),
        Launch::Mcp | Launch::Headless(_) | Launch::Serve(_) => true,
        Launch::Window(_) => false,
    };
    let Ok(launcher) = std::env::current_exe() else { std::process::exit(1) };
    let editor = launcher.with_file_name(format!("opal-studio{}", std::env::consts::EXE_SUFFIX));
    let mut command = Command::new(&editor);
    command.args(&args);
    let code = if waits {
        match command.status() {
            Ok(status) => status.code().unwrap_or(1),
            Err(e) => {
                eprintln!("{} could not be started: {e}", editor.display());
                1
            }
        }
    } else {
        match command.spawn() {
            Ok(_) => 0,
            Err(e) => {
                eprintln!("{} could not be started: {e}", editor.display());
                1
            }
        }
    };
    std::process::exit(code)
}
