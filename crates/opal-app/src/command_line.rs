//! The command line: what the program's arguments start it to do, or what they ask only to be
//! told (`--help`, `--version`, what is wrong with arguments it cannot take), which [`start`]
//! says. Shared by the editor (`main.rs`) and its console launcher (`opal-studio.com`,
//! `console_launcher.rs`, which takes this file as a module of its own), so that the two read
//! every command line alike, and answer alike: it uses nothing of the editor's.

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
}

/// What the program's arguments ask only to be told, rather than starting anything.
#[derive(Debug, PartialEq)]
pub enum Answer {
    /// How to start it ([`help`]).
    Help,
    /// Which version it is ([`version`]).
    Version,
    /// What is wrong with arguments it cannot take ([`wrong`]), said before it ends with exit
    /// code 2.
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

/// What `args` (the program's arguments, without its own name) start the program to do; if
/// they ask only to be told something ([`launch`]'s [`Answer`]), that is said ([`say`]) and the
/// process ends: with exit code 2 for arguments it cannot take, else 0. After a mode
/// (`--headless`, `--serve`, `--mcp`), whose arguments are a program's (an assistant's client,
/// a script), which wants an exit code and its standard error, never in a message box.
pub fn start(args: Vec<OsString>) -> Launch {
    let after_mode = args.first().is_some_and(|first| option(first) == Some(Opt::Mode));
    let (text, error) = match launch(args) {
        Ok(launch) => return launch,
        Err(Answer::Help) => (help(), false),
        Err(Answer::Version) => (version(), false),
        Err(Answer::Wrong(why)) => (wrong(&why), true),
    };
    std::process::exit(say(&text, error, !after_mode))
}

/// What `args` (the program's arguments, without its own name) start it to do, or ask only to
/// be told. Only the first can choose a mode other than the window (`--mcp`, `--headless`,
/// `--serve`), whose own arguments are checked here too. The window's arguments are files: an
/// option among them asks for the help (`--help`, `-h`, and on Windows `/?`) or the version
/// (`--version`), wherever it is (and so does one where a mode takes its first argument), or is
/// wrong, rather than taken for a file. After a `--` every argument is a file, whatever it
/// begins with: how a file name never chooses a mode, nor is refused.
pub fn launch(args: Vec<OsString>) -> Result<Launch, Answer> {
    let mut args = args.into_iter();
    let first = args.next();
    match first.as_deref().and_then(OsStr::to_str) {
        Some("--mcp") => match args.next() {
            None => Ok(Launch::Mcp),
            Some(arg) => Err(asks(&arg).unwrap_or_else(|| Answer::Wrong("--mcp takes no other arguments.".to_owned()))),
        },
        Some("--headless") => headless(args),
        Some("--serve") => serve(args),
        _ => window(first.into_iter().chain(args)),
    }
}

/// What `arg` asks for, if it is `--help` or `--version` (or another help option).
fn asks(arg: &OsStr) -> Option<Answer> {
    match option(arg)? {
        Opt::Help => Some(Answer::Help),
        Opt::Version => Some(Answer::Version),
        _ => None,
    }
}

/// What the arguments after `--headless`, `args`, start it to do.
fn headless(mut args: impl Iterator<Item = OsString>) -> Result<Launch, Answer> {
    const USAGE: &str = "opal-studio --headless [--python PATH] SCRIPT [ARG...]";
    let mut next = args.next();
    let mut python = None;
    if next.as_deref() == Some(OsStr::new("--python")) {
        let Some(path) = args.next() else {
            return Err(Answer::Wrong(format!("--python needs the Python to run the script with: {USAGE}")));
        };
        python = Some(path);
        next = args.next();
    }
    let Some(script) = next else { return Err(Answer::Wrong(format!("--headless needs a script to run: {USAGE}"))) };
    match asks(&script) {
        Some(asked) => Err(asked),
        None => Ok(Launch::Headless(Script { python, script, args: args.collect() })),
    }
}

/// What the arguments after `--serve`, `args`, start it to do: one, the connection file, which
/// is not an option.
fn serve(mut args: impl Iterator<Item = OsString>) -> Result<Launch, Answer> {
    const USAGE: &str = "opal-studio --serve FILE";
    let one = || Err(Answer::Wrong(format!("--serve takes one argument, the connection file: {USAGE}")));
    let Some(file) = args.next() else { return one() };
    match option(&file) {
        Some(Opt::Help) => Err(Answer::Help),
        Some(Opt::Version) => Err(Answer::Version),
        _ if args.next().is_some() => one(),
        None => Ok(Launch::Serve(file.into())),
        Some(Opt::Unknown) => Err(Answer::Wrong(format!("Unknown option {}.", file.display()))),
        Some(Opt::Mode | Opt::Python) => {
            Err(Answer::Wrong(format!("--serve takes a connection file, not {}: {USAGE}", file.display())))
        }
    }
}

/// What the window's arguments, `args`, start it to do (see [`launch`]).
fn window(mut args: impl Iterator<Item = OsString>) -> Result<Launch, Answer> {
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
        return Err(match opt {
            Opt::Help => Answer::Help,
            Opt::Version => Answer::Version,
            Opt::Mode => Answer::Wrong(format!("{} must be the first argument. {}", arg.display(), as_file())),
            Opt::Python => {
                Answer::Wrong("--python goes after --headless: opal-studio --headless --python PATH SCRIPT".to_owned())
            }
            Opt::Unknown => Answer::Wrong(format!("Unknown option {}. {}", arg.display(), as_file())),
        });
    }
    Ok(Launch::Window(files))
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
fn version() -> String {
    format!("Opal Studio {}", env!("CARGO_PKG_VERSION"))
}

/// What `--help` says: every way the program can be started, and each option, a line each.
fn help() -> String {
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
fn wrong(why: &str) -> String {
    format!("{why}\nopal-studio --help lists what it takes.")
}

/// Says `text` (what is wrong, if `error`) to whoever started the program; the exit code to end
/// with: 2 for an error, else 0. It goes where the program's output (or its errors) go, if
/// someone will see it there, or whoever started the program chose where that is ([`written`]).
/// Else, on Windows, if `may_box` and someone could answer one ([`someone_to_answer`]), it is
/// shown in a message box: the editor started from Explorer, a shortcut or Run, which gives a
/// windowed program no console, or the console launcher started so, given a console of its own
/// that closes as it ends. Else it goes where its output goes all the same (nowhere, if none),
/// rather than into a box that would wait for ever.
fn say(text: &str, error: bool, may_box: bool) -> i32 {
    let code = if error { 2 } else { 0 };
    #[cfg(not(windows))]
    let _ = may_box;
    #[cfg(windows)]
    if !written(error) && may_box && someone_to_answer() {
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

/// Lets this process write to the console of the program that started it, if it has none of its
/// own (the editor, built for release, is a windowed program) and that one has one: a command
/// prompt, say, and so a script the editor runs, which shares it.
#[cfg(windows)]
pub fn use_parent_console() {
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // SAFETY: AttachConsole has no preconditions; it fails harmlessly when there is no parent
    // console, or this process has one already.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

/// Whether what this process writes to its standard output (or, `error`, its standard error)
/// goes where whoever started it means it to: to a file or a pipe; to a console that stays when
/// it ends (another process's too: the prompt that ran it), not one made for it alone, which
/// closes with it; or to one made with no window, which a program starting it so asks for. A
/// windowed program (the editor, built for release) has no console of its own, and is first
/// attached to that of the program that started it, if it has one (a command prompt that ran
/// `opal-studio.exe`, which does not wait for it, its prompt back before the text).
#[cfg(windows)]
fn written(error: bool) -> bool {
    use windows::Win32::Storage::FileSystem::{FILE_TYPE_CHAR, FILE_TYPE_DISK, FILE_TYPE_PIPE, GetFileType};
    use windows::Win32::System::Console::{
        CONSOLE_MODE, GetConsoleMode, GetConsoleProcessList, GetConsoleWindow, GetStdHandle, STD_ERROR_HANDLE,
        STD_OUTPUT_HANDLE,
    };
    let which = if error { STD_ERROR_HANDLE } else { STD_OUTPUT_HANDLE };
    // SAFETY (here and below): plain queries of this process's own standard handle and console,
    // which fail harmlessly when there is none.
    let handle = || unsafe { GetStdHandle(which) }.ok().filter(|h| !h.is_invalid());
    let kind = |h| unsafe { GetFileType(h) };
    if handle().is_some_and(|h| matches!(kind(h), FILE_TYPE_DISK | FILE_TYPE_PIPE)) {
        return true;
    }
    use_parent_console();
    let Some(h) = handle().filter(|&h| kind(h) == FILE_TYPE_CHAR) else { return false };
    let mut mode = CONSOLE_MODE::default();
    if unsafe { GetConsoleMode(h, &mut mode) }.is_err() {
        // A device such as NUL, written to as asked.
        return true;
    }
    let mut processes = [0u32; 2];
    let sharing = unsafe { GetConsoleProcessList(&mut processes) };
    sharing > 1 || unsafe { GetConsoleWindow() }.is_invalid()
}

/// Whether someone could answer a message box: this process is on the window station the user
/// sees (not that of a service, or of a task run whether the user is logged on or not, where a
/// box would wait for ever unseen), in a session a user can see (not session 0, the services',
/// whose window station counts as one seen all the same), and was not started hidden (a program
/// that starts it so wants no window).
#[cfg(windows)]
fn someone_to_answer() -> bool {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows::Win32::System::StationsAndDesktops::{
        GetProcessWindowStation, GetUserObjectInformationW, UOI_FLAGS, USEROBJECTFLAGS,
    };
    use windows::Win32::System::Threading::{GetStartupInfoW, STARTF_USESHOWWINDOW, STARTUPINFOW};
    use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, WSF_VISIBLE};
    let mut session = 0;
    // SAFETY: this process's own number, and where to put its session's.
    if unsafe { ProcessIdToSessionId(std::process::id(), &mut session) }.is_err() || session == 0 {
        return false;
    }
    let mut flags = USEROBJECTFLAGS::default();
    // SAFETY: the process's window station, which is not to be closed, asked for its flags into
    // a struct of the size given.
    let seen = unsafe { GetProcessWindowStation() }.is_ok_and(|station| {
        let into = Some((&raw mut flags).cast());
        let size = size_of::<USEROBJECTFLAGS>() as u32;
        unsafe { GetUserObjectInformationW(HANDLE(station.0), UOI_FLAGS, into, size, None) }.is_ok()
            && flags.dwFlags & WSF_VISIBLE as u32 != 0
    });
    let mut started = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    // SAFETY: a struct of the size its `cb` gives, filled in.
    unsafe { GetStartupInfoW(&mut started) };
    let hidden = started.dwFlags.contains(STARTF_USESHOWWINDOW) && i32::from(started.wShowWindow) == SW_HIDE.0;
    seen && !hidden
}
