//! What the editor and its console launcher say of a command line they only answer (`--help`,
//! `--version`, arguments they cannot take) never waits for someone to answer it when nobody
//! can: on a window station nobody sees (as a service, or a task run whether the user is logged
//! on or not, is started), started hidden, or after a mode (`--headless`, `--serve`, `--mcp`),
//! which programs start. Each program is started as such a run starts it, with no standard
//! handles of the test's (a console of its own, or none), and must end at once.
//!
//! A test program of its own: making a window station switches the test's own for a moment, and
//! a program another test started then would start on it.

#![cfg(windows)]

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::Mutex;
use windows::Win32::Foundation::{CloseHandle, GENERIC_ALL, HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, CloseWindowStation, CreateDesktopW, CreateWindowStationW, DESKTOP_CONTROL_FLAGS,
    GetProcessWindowStation, GetUserObjectInformationW, HDESK, HWINSTA, SetProcessWindowStation, UOI_NAME,
};
use windows::Win32::System::Threading::{
    CREATE_NEW_CONSOLE, CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, GetExitCodeProcess,
    PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, STARTF_USESHOWWINDOW, STARTUPINFOW, TerminateProcess,
    WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{SW_HIDE, WINSTA_ALL_ACCESS};
use windows::core::{PCWSTR, PWSTR, w};

/// The editor, and its console launcher.
const PROGRAMS: [&str; 2] = [env!("CARGO_BIN_EXE_opal-studio"), env!("CARGO_BIN_EXE_opal-studio-console")];

/// Held by each test while it starts programs: none starts one while another has switched the
/// test's window station.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// How a program is started.
struct Start<'a> {
    flags: PROCESS_CREATION_FLAGS,
    /// Asked to show no window (`SW_HIDE`).
    hidden: bool,
    /// The window station and desktop to start it on (`station\desktop`), if not the test's.
    desktop: Option<&'a str>,
}

/// The exit code `program`, run with `args` and started as `start` says, ends with; none if it
/// has not ended within 20 seconds (it is stopped then: a message box waits for an answer).
/// Its settings are kept in `settings`, should it open its window after all.
fn exit_code(program: &str, args: &str, start: &Start, settings: &Path) -> Option<u32> {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let mut line = wide(&format!("\"{program}\" {args}"));
    let mut desktop = start.desktop.map(wide);
    let mut info = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..Default::default() };
    if let Some(desktop) = &mut desktop {
        info.lpDesktop = PWSTR(desktop.as_mut_ptr());
    }
    if start.hidden {
        info.dwFlags = STARTF_USESHOWWINDOW;
        info.wShowWindow = SW_HIDE.0 as u16;
    }
    let mut env: Vec<u16> = Vec::new();
    let ours = std::env::vars_os().filter(|(name, _)| !name.eq_ignore_ascii_case("OPAL_STUDIO_SETTINGS"));
    for (name, value) in ours.chain([("OPAL_STUDIO_SETTINGS".into(), settings.as_os_str().to_owned())]) {
        env.extend(name.encode_wide().chain([u16::from(b'=')]).chain(value.encode_wide()).chain([0]));
    }
    env.push(0);
    let mut process = PROCESS_INFORMATION::default();
    // SAFETY: a mutable command line, a startup info and an environment block that outlive the
    // call, and a struct for what it gives back.
    unsafe {
        CreateProcessW(
            PCWSTR::null(),
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            false,
            start.flags | CREATE_UNICODE_ENVIRONMENT,
            Some(env.as_ptr().cast()),
            PCWSTR::null(),
            &info,
            &mut process,
        )
    }
    .unwrap_or_else(|e| panic!("{program} {args} could not be started: {e}"));
    // SAFETY (here and below): the handles CreateProcessW gave, closed once.
    let ended = unsafe { WaitForSingleObject(process.hProcess, 20_000) } == WAIT_OBJECT_0;
    let mut code = 0;
    if ended {
        unsafe { GetExitCodeProcess(process.hProcess, &mut code) }.unwrap();
    } else {
        let _ = unsafe { TerminateProcess(process.hProcess, 1) };
    }
    unsafe {
        let _ = CloseHandle(process.hProcess);
        let _ = CloseHandle(process.hThread);
    }
    ended.then_some(code)
}

/// A window station of the test's own, which nobody sees (as a service's), with a desktop to
/// start programs on; closed when dropped.
struct Unseen {
    station: HWINSTA,
    desktop: HDESK,
    /// `station\desktop`, as a program is started on it.
    name: String,
}

impl Unseen {
    fn new() -> Unseen {
        // SAFETY: the window station made here, and the test's own, which is not closed; the
        // name read into a buffer of the size given.
        unsafe {
            let ours = GetProcessWindowStation().unwrap();
            // Named by the system: a name of its own is refused to a user who is not an
            // administrator.
            let station = CreateWindowStationW(PCWSTR::null(), 0, WINSTA_ALL_ACCESS as u32, None).unwrap();
            let mut name = [0u16; 256];
            let size = size_of_val(&name) as u32;
            GetUserObjectInformationW(HANDLE(station.0), UOI_NAME, Some(name.as_mut_ptr().cast()), size, None).unwrap();
            let name = String::from_utf16_lossy(&name[..name.iter().position(|&c| c == 0).unwrap()]);
            // A desktop is made on the process's window station.
            SetProcessWindowStation(station).unwrap();
            let desktop =
                CreateDesktopW(w!("Default"), PCWSTR::null(), None, DESKTOP_CONTROL_FLAGS(0), GENERIC_ALL.0, None);
            SetProcessWindowStation(ours).unwrap();
            Unseen { station, desktop: desktop.unwrap(), name: format!("{name}\\Default") }
        }
    }
}

impl Drop for Unseen {
    fn drop(&mut self) {
        // SAFETY: made in `new`, closed once.
        unsafe {
            let _ = CloseDesktop(self.desktop);
            let _ = CloseWindowStation(self.station);
        }
    }
}

/// Runs each program with each of `args` as `start` says, and checks it ends at once with exit
/// code `code`.
fn ends_at_once(start: &Start, how: &str, args: &[(&str, u32)]) {
    let settings = tempfile::Builder::new().prefix("opal-unattended-test-").tempdir().unwrap();
    for program in PROGRAMS {
        for &(args, code) in args {
            let ended = exit_code(program, args, start, settings.path());
            assert_eq!(ended, Some(code), "{program} {args}, {how}: waited for an answer nobody could give");
        }
    }
}

#[test]
fn nothing_waits_on_a_window_station_nobody_sees() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let unseen = Unseen::new();
    let start = Start { flags: CREATE_NEW_CONSOLE, hidden: false, desktop: Some(&unseen.name) };
    ends_at_once(&start, "on a window station nobody sees", &[("--bogus", 2), ("--help", 0)]);
}

#[test]
fn nothing_waits_when_started_hidden() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let hidden = Start { flags: CREATE_NEW_CONSOLE, hidden: true, desktop: None };
    ends_at_once(&hidden, "started hidden", &[("--bogus", 2)]);
    let no_window = Start { flags: CREATE_NO_WINDOW, hidden: false, desktop: None };
    ends_at_once(&no_window, "given a console with no window", &[("--bogus", 2)]);
}

#[test]
fn nothing_waits_after_a_mode() {
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    // A console of its own, shown: the arguments are still a program's.
    let shown = Start { flags: CREATE_NEW_CONSOLE, hidden: false, desktop: None };
    ends_at_once(&shown, "after a mode", &[("--headless", 2), ("--serve a b", 2), ("--mcp --help", 0)]);
}
