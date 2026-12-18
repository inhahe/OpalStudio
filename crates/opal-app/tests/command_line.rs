//! The command line, from the editor and from its console launcher (`opal-studio.com`, which a
//! command prompt finds first): `--help` and `--version` say what they say and end with exit
//! code 0, and an option it does not take is refused with exit code 2, rather than opened as a
//! file. (A file whose name begins with `-`, after `--`: `window.rs`.)

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// What `program` run with `args` ended with: its exit code, and what it printed on its
/// standard output and error. It runs in a settings folder of its own, so that, should it open
/// its window after all, it touches neither the user's settings nor the editor they may have
/// running; and it is stopped, failing the test, if it has not ended within 30 seconds.
fn run(program: &str, args: &[&str]) -> (Option<i32>, String, String) {
    let settings = tempfile::Builder::new().prefix("opal-command-line-test-").tempdir().unwrap();
    let mut child = Command::new(program)
        .args(args)
        .env("OPAL_STUDIO_SETTINGS", settings.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("started");
    let read = |mut pipe: Box<dyn Read + Send>| {
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = pipe.read_to_string(&mut text);
            text
        })
    };
    let out = read(Box::new(child.stdout.take().unwrap()));
    let err = read(Box::new(child.stderr.take().unwrap()));
    let until = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if Instant::now() > until {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{program} {args:?} did not end within 30 seconds (it opened its window?)");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    (status.code(), out.join().unwrap(), err.join().unwrap())
}

/// The editor, and its console launcher.
const PROGRAMS: [&str; 2] = [env!("CARGO_BIN_EXE_opal-studio"), env!("CARGO_BIN_EXE_opal-studio-console")];

#[test]
fn help_lists_every_mode_and_option_and_ends() {
    let version = format!("Opal Studio {}", env!("CARGO_PKG_VERSION"));
    let mut asks: Vec<&[&str]> =
        vec![&["--help"], &["-h"], &["a.png", "--help"], &["--headless", "--help"], &["--serve", "--help", "x"]];
    if cfg!(windows) {
        asks.push(&["/?"]);
    }
    for program in PROGRAMS {
        for args in &asks {
            let (code, out, err) = run(program, args);
            assert_eq!(code, Some(0), "{program} {args:?}: {err}");
            assert!(err.is_empty(), "{program} {args:?} said on its standard error: {err}");
            assert!(out.starts_with(&format!("{version}, a 2D graphics editor.")), "{program} {args:?}: {out}");
            for line in [
                "  FILE...  ",
                "  --  ",
                "  --headless SCRIPT  ",
                "  --python PATH  ",
                "  --serve FILE  ",
                "  --mcp  ",
                "-h, --help",
                "  --version  ",
                "  OPAL_PYTHON  ",
                "  OPAL_STUDIO_SETTINGS  ",
            ] {
                assert!(out.contains(line), "{program} {args:?}: no {line:?} in\n{out}");
            }
        }
    }
}

#[test]
fn version_says_which_and_ends() {
    let version = format!("Opal Studio {}", env!("CARGO_PKG_VERSION"));
    for program in PROGRAMS {
        // Where a mode takes its first argument too: never Python's version, nor a connection
        // file named so.
        for args in [
            &["--version"][..],
            &["a.png", "--version"],
            &["--headless", "--version"],
            &["--serve", "--version"],
            &["--serve", "--version", "x"],
        ] {
            let (code, out, err) = run(program, args);
            assert_eq!((code, out.trim_end()), (Some(0), version.as_str()), "{program} {args:?}: {err}");
            assert!(err.is_empty(), "{program} {args:?}: {err}");
        }
    }
}

#[test]
fn an_option_it_does_not_take_is_refused_rather_than_opened() {
    for program in PROGRAMS {
        for (args, says) in [
            (&["--bogus"][..], "Unknown option --bogus. To open a file of that name, put -- before it"),
            (&["-dash.png"][..], "Unknown option -dash.png."),
            (&["a.png", "-x"][..], "Unknown option -x."),
            (&["a.png", "--headless", "s.py"][..], "--headless must be the first argument."),
            (&["--python", "py", "s.py"][..], "--python goes after --headless"),
            (&["--mcp", "extra"][..], "--mcp takes no other arguments."),
            (&["--headless"][..], "--headless needs a script to run"),
            (&["--headless", "--python"][..], "--python needs the Python to run the script with"),
            (&["--serve"][..], "--serve takes one argument, the connection file"),
            (&["--serve", "-x"][..], "Unknown option -x."),
            (&["--serve", "--python"][..], "--serve takes a connection file, not --python"),
        ] {
            let (code, out, err) = run(program, args);
            assert_eq!(code, Some(2), "{program} {args:?}: {out}{err}");
            assert!(out.is_empty(), "{program} {args:?} said on its standard output: {out}");
            assert!(err.contains(says), "{program} {args:?}: {err}");
            assert!(err.contains("opal-studio --help lists what it takes."), "{program} {args:?}: {err}");
        }
    }
}
