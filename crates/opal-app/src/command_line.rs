//! The command line: what the program's arguments start it to do, and what it says of them
//! (`--help`, `--version`, arguments it cannot take; [`say`]). Shared by the editor (`main.rs`)
//! and its console launcher (`opal-studio.com`, `console_launcher.rs`, which takes this file as
//! a module of its own), so that the two read every command line alike, and refuse alike: it
//! uses nothing of the editor's.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

/// What the program is started to do, as its arguments say.
#[derive(Debug, PartialEq)]
pub enum Launch {
    /// An MCP server for an assistant's client, which launches it: no window.
    Mcp,
    /// A script run against an editor with no window, for batch work (`--headless`).
    Headless(Script),
    /// An editor with no window for a script that started it (through the `opal` package),
    /// serving on this connection file (`--serve`).
    Serve(PathBuf),
    /// The editor's window, opening these files.
    Window(Vec<PathBuf>),
    /// Say how to start it ([`help`]), and end.
    Help,
    /// Say which version it is ([`version`]), and end.
    Version,
    /// Arguments it cannot take: what is wrong with them, to be said ([`wrong`]) before it
    /// ends with exit code 2.
    Wrong(String),
}

/// What `--headless` runs: `opal-studio --headless [--python PATH] SCRIPT [ARG...]`.
#[derive(Debug, PartialEq)]
pub struct Script {
    /// The Python to run it with, if `--python` names one.
    pub python: Option<OsString>,
    /// The script, as Python is to be given it (so that `-c` and `-` work as they do there).
    pub script: OsString,
    /// Its arguments, whatever they begin with.
    pub args: Vec<OsString>,
}

/// What `args` (the program's arguments, without its own name) start it to do. Only the first
/// can choose a mode other than the window (`--mcp`, `--headless`, `--serve`), whose own
/// arguments are checked here too. The window's arguments are files: an option among them
/// asks for the help (`--help`, `-h`, and on Windows `/?`) or the version (`--version`),
/// wherever it is (and so does one where a mode takes its first argument), or is wrong, rather
/// than taken for a file. After a `--` every argument is a file, whatever it begins with: how
/// a file name never chooses a mode, nor is refused.
pub fn launch(args: Vec<OsString>) -> Launch {
    let mut args = args.into_iter();
    let first = args.next();
    match first.as_deref().and_then(OsStr::to_str) {
        Some("--mcp") => match args.next() {
            None => Launch::Mcp,
            Some(arg) => asks(&arg).unwrap_or_else(|| Launch::Wrong("--mcp takes no other arguments.".to_owned())),
        },
        Some("--headless") => headless(args),
        Some("--serve") => serve(args),
        _ => window(first.into_iter().chain(args)),
    }
}

/// What `arg` asks for, if it is `--help` or `--version` (or another help option).
fn asks(arg: &OsStr) -> Option<Launch> {
    match option(arg)? {
        Opt::Help => Some(Launch::Help),
        Opt::Version => Some(Launch::Version),
        _ => None,
    }
}

/// What the arguments after `--headless`, `args`, start it to do.
fn headless(mut args: impl Iterator<Item = OsString>) -> Launch {
    const USAGE: &str = "opal-studio --headless [--python PATH] SCRIPT [ARG...]";
    let mut next = args.next();
    let mut python = None;
    if next.as_deref() == Some(OsStr::new("--python")) {
        let Some(path) = args.next() else {
            return Launch::Wrong(format!("--python needs the Python to run the script with: {USAGE}"));
        };
        python = Some(path);
        next = args.next();
    }
    let Some(script) = next else { return Launch::Wrong(format!("--headless needs a script to run: {USAGE}")) };
    asks(&script).unwrap_or_else(|| Launch::Headless(Script { python, script, args: args.collect() }))
}

/// What the arguments after `--serve`, `args`, start it to do: one, the connection file.
fn serve(mut args: impl Iterator<Item = OsString>) -> Launch {
    let (Some(file), None) = (args.next(), args.next()) else {
        return Launch::Wrong("--serve takes one argument, the connection file: opal-studio --serve FILE".to_owned());
    };
    match (asks(&file), option(&file)) {
        (Some(asked), _) => asked,
        (None, Some(_)) => Launch::Wrong(format!("Unknown option {}.", file.display())),
        (None, None) => Launch::Serve(file.into()),
    }
}

/// What the window's arguments, `args`, start it to do (see [`launch`]).
fn window(mut args: impl Iterator<Item = OsString>) -> Launch {
    let mut files = Vec::new();
    while let Some(arg) = args.next() {
        if arg == "--" {
            files.extend(args.map(PathBuf::from));
            break;
        }
        let Some(opt) = option(&arg) else {
            files.push(arg.into());
            continue;
        };
        let as_file = || format!("To open a file of that name, put -- before it: opal-studio -- {}", arg.display());
        return match opt {
            Opt::Help => Launch::Help,
            Opt::Version => Launch::Version,
            Opt::Mode => Launch::Wrong(format!("{} must be the first argument. {}", arg.display(), as_file())),
            Opt::Python => {
                Launch::Wrong("--python goes after --headless: opal-studio --headless --python PATH SCRIPT".to_owned())
            }
            Opt::Unknown => Launch::Wrong(format!("Unknown option {}. {}", arg.display(), as_file())),
        };
    }
    Launch::Window(files)
}

/// What an argument among the window's is, if it is an option rather than a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Opt {
    Help,
    Version,
    /// One that chooses a mode, which only the first argument can.
    Mode,
    /// `--headless`'s.
    Python,
    /// Anything else beginning with `-`.
    Unknown,
}

/// What `arg` is, if it is an option: anything beginning with `-`, and on Windows `/?`, its
/// usual way to ask for help (a name no file there can have).
fn option(arg: &OsStr) -> Option<Opt> {
    match arg.to_str() {
        Some("--help" | "-h") => Some(Opt::Help),
        Some("/?") if cfg!(windows) => Some(Opt::Help),
        Some("--version") => Some(Opt::Version),
        Some("--mcp" | "--headless" | "--serve") => Some(Opt::Mode),
        Some("--python") => Some(Opt::Python),
        _ => arg.as_encoded_bytes().starts_with(b"-").then_some(Opt::Unknown),
    }
}

/// What `--version` says: `Opal Studio 0.56.0`.
pub fn version() -> String {
    format!("Opal Studio {}", env!("CARGO_PKG_VERSION"))
}

/// What `--help` says: every way the program can be started, and each option, a line each.
pub fn help() -> String {
    let help = if cfg!(windows) { "-h, --help, /?" } else { "-h, --help" };
    format!(
        "{version}, a 2D graphics editor.

Usage: opal-studio [FILE...]
       opal-studio -- FILE...
       opal-studio --headless [--python PATH] SCRIPT [ARG...]
       opal-studio --serve FILE
       opal-studio --mcp

  FILE...             open these images (in the Opal Studio running, if one is)
  --                  make every argument after it a file, even \"-name.png\"
  --headless SCRIPT   run a Python script with no window; exit with its code
  --python PATH       after --headless: the Python to run the script with
  --serve FILE        serve scripts with no window (the opal package runs it)
  --mcp               serve MCP on standard input and output, for an assistant
  {help:<18}  show this help
  --version           show the version

Environment:
  OPAL_PYTHON           the Python --headless uses, unless --python names one
  OPAL_STUDIO_SETTINGS  a folder to keep the settings in, instead of your own",
        version = version()
    )
}

/// What is said of arguments the program cannot take, `why` being what is wrong with them.
pub fn wrong(why: &str) -> String {
    format!("{why}\nopal-studio --help lists what it takes.")
}

/// Says `text` (what is wrong, if `error`) to whoever started the program; the exit code to end
/// with: 2 for an error, else 0. It goes where the program's output (or its errors) go, if
/// someone will see it there ([`seen`]); else, on Windows, into a message box: the editor
/// started from Explorer, a shortcut or Run, which gives a windowed program no console, or the
/// console launcher started so, given a console of its own that closes as it ends.
pub fn say(text: &str, error: bool) -> i32 {
    let code = if error { 2 } else { 0 };
    #[cfg(windows)]
    if !seen(error) {
        use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_ICONINFORMATION, MB_OK, MessageBoxW};
        let icon = if error { MB_ICONERROR } else { MB_ICONINFORMATION };
        let (text, title) = (windows::core::HSTRING::from(text), windows::core::HSTRING::from("Opal Studio"));
        // SAFETY: two strings that outlive the call, and no owner window.
        unsafe { MessageBoxW(None, &text, &title, MB_OK | icon) };
        return code;
    }
    if error {
        eprintln!("{text}");
    } else {
        println!("{text}");
    }
    code
}

/// Whether what this process writes to its standard output (or, `error`, its standard error)
/// will be seen: written to a file or a pipe, or to a console that stays when it ends, not one
/// made for it alone. A windowed program (the editor, built for release) has no console of its
/// own, and is first attached to that of the program that started it, if it has one (a command
/// prompt that ran `opal-studio.exe`, which does not wait for it, its prompt back before the
/// text).
#[cfg(windows)]
fn seen(error: bool) -> bool {
    use windows::Win32::Storage::FileSystem::{FILE_TYPE_CHAR, FILE_TYPE_DISK, FILE_TYPE_PIPE, GetFileType};
    use windows::Win32::System::Console::{
        ATTACH_PARENT_PROCESS, AttachConsole, CONSOLE_MODE, GetConsoleMode, GetConsoleProcessList, GetStdHandle,
        STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
    };
    let which = if error { STD_ERROR_HANDLE } else { STD_OUTPUT_HANDLE };
    // SAFETY (here and below): plain queries of this process's own standard handle and console,
    // which fail harmlessly when there is none.
    let handle = || unsafe { GetStdHandle(which) }.ok().filter(|h| !h.is_invalid());
    let kind = |h| unsafe { GetFileType(h) };
    if handle().is_some_and(|h| matches!(kind(h), FILE_TYPE_DISK | FILE_TYPE_PIPE)) {
        return true;
    }
    // (It fails for a process with a console already, or whose parent has none.)
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    let Some(h) = handle().filter(|&h| kind(h) == FILE_TYPE_CHAR) else { return false };
    let mut mode = CONSOLE_MODE::default();
    if unsafe { GetConsoleMode(h, &mut mode) }.is_err() {
        // A device such as NUL, written to as asked.
        return true;
    }
    // Another process on the console (the prompt) keeps it after this one ends.
    let mut processes = [0u32; 2];
    let sharing = unsafe { GetConsoleProcessList(&mut processes) };
    sharing > 1
}
