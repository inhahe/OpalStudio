//! The command line: what the program's arguments start it to do, and what it says of them
//! (`--help`, `--version`, an argument it cannot take). Shared by the editor (`main.rs`) and its
//! console launcher (`opal-studio.com`, `console_launcher.rs`, which takes this file as a module
//! of its own), so that the two read every command line alike: it uses nothing of the editor's.

use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

/// What the program is started to do, as its arguments say.
#[derive(Debug, PartialEq)]
pub enum Launch {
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
    /// Say how to start it ([`help`]), and end.
    Help,
    /// Say which version it is ([`version`]), and end.
    Version,
    /// Arguments it cannot take: what is wrong with them, to be said ([`wrong`]) before it
    /// ends with exit code 2.
    Wrong(String),
}

/// What `args` (the program's arguments, without its own name) start it to do. Only the first
/// can choose a mode other than the window (`--mcp`, `--headless`, `--serve`; a help option
/// right after one asks for the help). The window's arguments are files: an option among them
/// asks for the help (`--help`, `-h`, and on Windows `/?`) or the version (`--version`),
/// wherever it is, or is wrong, rather than taken for a file. After a `--` every argument is a
/// file, whatever it begins with: how a file name never chooses a mode, nor is refused.
pub fn launch(mut args: Vec<OsString>) -> Launch {
    let mode = args.first().and_then(|a| a.to_str());
    if mode.is_some_and(|m| matches!(m, "--mcp" | "--headless" | "--serve"))
        && args.get(1).is_some_and(|a| option(a) == Some(Opt::Help))
    {
        return Launch::Help;
    }
    match mode {
        Some("--mcp") if args.len() > 1 => Launch::Wrong("--mcp takes no other arguments.".to_owned()),
        Some("--mcp") => Launch::Mcp,
        Some("--headless") => Launch::Headless(args.split_off(1)),
        Some("--serve") => Launch::Serve(args.split_off(1)),
        _ => window(args),
    }
}

/// What the window's arguments, `args`, start it to do (see [`launch`]).
fn window(args: Vec<OsString>) -> Launch {
    let mut files = Vec::new();
    let mut args = args.into_iter();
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
