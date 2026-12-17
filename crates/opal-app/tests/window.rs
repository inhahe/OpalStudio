//! The editor with its window serves scripts whatever the window's state: minimized (when
//! eframe draws no frame, and only runs the app's logic), it answers calls at once, and a file
//! handed to it by another editor started with one opens there and brings the window back.
//! Closed while minimized, it asks about unsaved images rather than losing them.
//!
//! The editor runs with a settings folder of the test's own (`OPAL_STUDIO_SETTINGS`), so that
//! neither the user's settings nor the editor they may have running are touched.

#![cfg(windows)]

use serde_json::{Value, json};
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetWindow, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
    PostMessageW, SW_MINIMIZE, ShowWindow, WM_CLOSE,
};

/// The editor started, stopped when dropped (whether the test passed or not). It goes before
/// a `Client` of it: the client gone first, the editor hands the end of that connection to a
/// thread of interprocess's to be flushed, and that thread, started as the editor is killed,
/// is refused by Windows, which the editor's panic says in the test's output.
struct Editor(Child);

impl Drop for Editor {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The editor's window, of process `pid`: a top-level window of its own called Opal Studio,
/// visible, owned by no other.
fn window_of(pid: u32) -> Option<HWND> {
    struct Search {
        pid: u32,
        found: Option<HWND>,
    }
    unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
        // SAFETY: `lparam` is the `Search` `window_of` passed, alive while EnumWindows runs.
        let search = unsafe { &mut *(lparam.0 as *mut Search) };
        let (mut pid, mut title) = (0, [0u16; 64]);
        // SAFETY: plain queries of a window handle the system gave; they fail harmlessly if it
        // has gone meanwhile.
        let (visible, owned, len) = unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let owned = GetWindow(hwnd, GW_OWNER).is_ok_and(|o| !o.is_invalid());
            (IsWindowVisible(hwnd).as_bool(), owned, GetWindowTextW(hwnd, &mut title))
        };
        let titled = String::from_utf16_lossy(&title[..len.max(0) as usize]) == "Opal Studio";
        if pid == search.pid && visible && !owned && titled {
            search.found = Some(hwnd);
            return false.into();
        }
        true.into()
    }
    let mut search = Search { pid, found: None };
    // SAFETY: the callback reads `search` only while EnumWindows runs. (It "fails" when the
    // callback stops it early, having found the window.)
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut search as *mut Search as isize)) };
    search.found
}

/// Waits up to `within` for `ready` to give something; fails, saying `what`, past that, or
/// once `editor` has ended.
fn wait_for<T>(editor: &mut Editor, within: Duration, what: &str, mut ready: impl FnMut() -> Option<T>) -> T {
    let until = Instant::now() + within;
    loop {
        if let Some(t) = ready() {
            return t;
        }
        if let Ok(Some(status)) = editor.0.try_wait() {
            panic!("the editor ended ({status}) before {what}");
        }
        assert!(Instant::now() < until, "{what} did not happen within {within:?}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A connection to the editor, past hello.
struct Client {
    conn: Option<BufReader<std::fs::File>>,
}

impl Client {
    /// Connects to the editor connection file `file` names, into `slot`, and says hello with
    /// its token. (Put in a slot bound before the editor, it is dropped after the editor if
    /// the hello fails; see `Editor`.)
    fn connect<'a>(file: &Path, slot: &'a mut Option<Client>) -> &'a mut Client {
        let info: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        let pipe = info["pipe"].as_str().unwrap();
        let conn = std::fs::OpenOptions::new().read(true).write(true).open(pipe).unwrap();
        let client = slot.insert(Client { conn: Some(BufReader::new(conn)) });
        let hello = client.ask("hello", json!({ "token": info["token"] }));
        assert!(hello.get("result").is_some(), "{hello}");
        client
    }

    /// Sends `method` with `params` as a notification, which is not answered.
    fn notify(&mut self, method: &str, params: Value) {
        let line = json!({ "jsonrpc": "2.0", "method": method, "params": params }).to_string();
        let conn = self.conn.as_mut().expect("a call before was never answered");
        conn.get_mut().write_all(format!("{line}\n").as_bytes()).expect("sent");
    }

    /// Calls `method` with `params`, and waits for its answer, a few seconds at most: what a
    /// call to an editor whose calls wait for a frame would never get while it is minimized.
    /// (Written and read on a thread of its own, which a call never answered leaves blocked
    /// until the editor ends.)
    fn ask(&mut self, method: &str, params: Value) -> Value {
        let mut conn = self.conn.take().expect("a call before was never answered");
        let line = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }).to_string();
        let (tell, told) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut answer = String::new();
            let read =
                conn.get_mut().write_all(format!("{line}\n").as_bytes()).and_then(|()| conn.read_line(&mut answer));
            let _ = tell.send((conn, read.map(|_| answer)));
        });
        let (conn, answer) =
            told.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|_| panic!("{method} had no answer within 10 s"));
        self.conn = Some(conn);
        serde_json::from_str(&answer.expect("read")).expect("JSON")
    }
}

/// Starts this build's editor with its window, in settings folder `settings` (its current
/// folder too), with arguments `args`.
fn start(settings: &Path, args: &[&OsStr]) -> Child {
    use std::os::windows::process::CommandExt;
    // (No console window of its own, which a debug build, a console program, would get.)
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    Command::new(env!("CARGO_BIN_EXE_opal-studio"))
        .args(args)
        .current_dir(settings)
        .env("OPAL_STUDIO_SETTINGS", settings)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .expect("started")
}

/// An editor started in settings folder `settings`, its window minimized once it has settled;
/// a connection to it, past hello, and its window. (In that order: bound so, the editor is
/// dropped first, as it must be; see `Editor`.)
fn minimized_editor(settings: &Path) -> (Client, HWND, Editor) {
    // Bound before the editor, so as to be dropped after it whatever happens.
    let mut client = None;
    let mut editor = Editor(start(settings, &[]));
    let file = settings.join("api.json");
    let pid = editor.0.id();
    let window = wait_for(&mut editor, Duration::from_secs(60), "its window showed and it served scripts", || {
        window_of(pid).filter(|_| file.is_file())
    });
    // Answered while shown, and then left to settle (its first frames fit it to its monitor,
    // which would undo a minimize made meanwhile).
    let connected = Client::connect(&file, &mut client);
    assert_eq!(connected.ask("documents", json!({}))["result"], json!([]));
    std::thread::sleep(Duration::from_secs(1));
    wait_for(&mut editor, Duration::from_secs(10), "the window was minimized", || {
        // SAFETY: a window handle the system gave, of a process this test started.
        unsafe {
            let _ = ShowWindow(window, SW_MINIMIZE);
        }
        std::thread::sleep(Duration::from_millis(250));
        minimized(window).then_some(())
    });
    // Settled minimized: eframe draws no frames for it.
    std::thread::sleep(Duration::from_millis(500));
    (client.take().expect("connected"), window, editor)
}

/// Whether `window` is minimized.
fn minimized(window: HWND) -> bool {
    // SAFETY: a plain query of a window handle the system gave; false once it has gone.
    unsafe { IsIconic(window).as_bool() }
}

#[test]
fn a_minimized_editor_answers_calls_and_opens_files_handed_to_it() {
    let settings = tempfile::Builder::new().prefix("opal-window-test-").tempdir().unwrap();
    let picture = settings.path().join("picture.png");
    let handed = settings.path().join("handed.png");
    for p in [&picture, &handed] {
        image::RgbaImage::from_pixel(12, 8, image::Rgba([40, 120, 200, 255])).save(p).unwrap();
    }
    let (mut client, window, mut editor) = minimized_editor(settings.path());
    let opened = client.ask("open", json!({ "path": picture.display().to_string() }));
    assert!(opened.get("result").is_some(), "{opened}");
    let made = client.ask("new", json!({ "width": 20, "height": 10 }));
    assert!(made.get("result").is_some(), "{made}");
    let docs = client.ask("documents", json!({}));
    assert_eq!(docs["result"].as_array().map(Vec::len), Some(2), "{docs}");
    assert!(minimized(window), "the window had to be shown for the calls to be answered");
    // Another editor started with a file hands it to this one, which opens it and comes back.
    let mut second = Editor(start(settings.path(), &[handed.as_os_str()]));
    let until = Instant::now() + Duration::from_secs(30);
    let ended = loop {
        if let Some(status) = second.0.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < until, "the editor started with a file did not hand it over and end");
        std::thread::sleep(Duration::from_millis(50));
    };
    assert!(ended.success(), "the editor handed the file ended with {ended}");
    wait_for(&mut editor, Duration::from_secs(10), "the file handed over was opened", || {
        let docs = client.ask("documents", json!({}));
        (docs["result"].as_array().map(Vec::len) == Some(3)).then_some(())
    });
    wait_for(&mut editor, Duration::from_secs(5), "the window came back", || (!minimized(window)).then_some(()));
}

#[test]
fn closing_a_minimized_editor_with_unsaved_images_asks_first() {
    let settings = tempfile::Builder::new().prefix("opal-window-test-").tempdir().unwrap();
    let (mut client, window, mut editor) = minimized_editor(settings.path());
    assert!(client.ask("new", json!({ "width": 20, "height": 10 })).get("result").is_some());
    assert!(client.ask("new_layer", json!({})).get("result").is_some());
    // As the taskbar's Close window does.
    // SAFETY: a window handle the system gave, of a process this test started.
    unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) }.expect("posted");
    // (A window closed is not minimized either: wait_for fails once the editor has ended.)
    std::thread::sleep(Duration::from_secs(1));
    wait_for(&mut editor, Duration::from_secs(5), "the window came back to ask", || {
        // SAFETY: a plain query of a window handle the system gave; false once it has gone.
        let there = unsafe { IsWindow(Some(window)) }.as_bool();
        (there && !minimized(window)).then_some(())
    });
    std::thread::sleep(Duration::from_secs(1));
    assert!(editor.0.try_wait().unwrap().is_none(), "it closed, the unsaved image lost");
}

#[test]
fn a_dialog_opened_while_minimized_brings_the_window_up() {
    let settings = tempfile::Builder::new().prefix("opal-window-test-").tempdir().unwrap();
    let (mut client, window, mut editor) = minimized_editor(settings.path());
    let blank = json!({ "width": 20, "height": 10, "background": "transparent" });
    assert!(client.ask("new", blank).get("result").is_some());
    // What a notification has to say (here, that there is nothing to crop to) is told in a
    // dialog, which holds every call after it up till answered: the window comes up to show it.
    client.notify("crop_to_content", json!({}));
    wait_for(&mut editor, Duration::from_secs(5), "the window came up for the dialog", || {
        (!minimized(window)).then_some(())
    });
}

#[test]
fn a_file_whose_name_begins_with_a_dash_opens_after_a_double_dash() {
    let settings = tempfile::Builder::new().prefix("opal-window-test-").tempdir().unwrap();
    let picture = settings.path().join("-dash.png");
    image::RgbaImage::from_pixel(12, 8, image::Rgba([40, 120, 200, 255])).save(&picture).unwrap();
    // Bound before the editor, so as to be dropped after it whatever happens.
    let mut client = None;
    // Named as it would be typed in a command prompt in its folder (without the --, refused as
    // an option: command_line.rs).
    let mut editor = Editor(start(settings.path(), &[OsStr::new("--"), OsStr::new("-dash.png")]));
    let file = settings.path().join("api.json");
    wait_for(&mut editor, Duration::from_secs(60), "it served scripts", || file.is_file().then_some(()));
    let client = Client::connect(&file, &mut client);
    wait_for(&mut editor, Duration::from_secs(30), "the file was opened", || {
        let docs = client.ask("documents", json!({}));
        let titles: Vec<&str> = docs["result"].as_array()?.iter().filter_map(|d| d["title"].as_str()).collect();
        (titles == ["-dash.png"]).then_some(())
    });
}
