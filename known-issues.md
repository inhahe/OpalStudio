# Known issues and technical debt

Each entry says where the problem lives and what the proper fix is. Fixed entries are
deleted (the commit that fixes one says so).

## A copy of a cleared selection is not refused

`crates/opal-app/src/paste.rs` (copy). Selecting an area, pressing Delete, then Ctrl+C with
the same selection still active copied something and said "Copied W × H pixels"; pasted into
another image, it showed nothing, in the box or after Enter. Copy refuses only content that
is exactly empty, so something was left: most likely a faint ring where the selection's soft
edge (a Magic Wand or AI selection's) made Delete clear only in part, the copy taking that
ring at the edge's levels again. Not yet confirmed. **Fix:** milestone 1's follow-ups in
`roadmap.md`: find what was left, count as nothing to copy what cannot be seen, and say the
selected area is transparent.

## Every Ctrl+V decodes the clipboard image on the UI thread

egui-winit 0.37 (`lib.rs`, its Ctrl+V handling, and `clipboard.rs`), and
`crates/opal-app/src/app.rs` (where Opal drops that paste event on Windows). With no text on
the clipboard, egui-winit reads and decodes the clipboard's image on the UI thread at every
Ctrl+V, and Opal, which reads the clipboard itself, throws the result away: a large copy
holds up the window at each paste, against `design.md`'s "a large image never holds up the
interface". **Fix:** the Windows keyboard hook (`paste_keys.rs`) takes Ctrl+V when no text
field has the keyboard, so egui-winit never sees it; fields keep their paste.

## Embedded color profiles are read as sRGB

`crates/opal-io/src/image_files.rs` (`import_bytes`). A PNG or JPEG with an embedded profile
other than sRGB (Adobe RGB, Display P3, a camera profile) is decoded as if it were sRGB, so
its colors are off; the user is warned when the image opens. Whether a profile is sRGB is
judged from its description text. **Fix:** color management with lcms2 in milestone 5:
convert from the embedded profile into the working space on import.

## GPU memory is only reported on Windows

`crates/opal-app/src/gpu_memory.rs`. **Fix:** query `VK_EXT_memory_budget` through wgpu's
Vulkan backend (and Metal's `recommendedMaxWorkingSetSize`) on other platforms.

## The scratch drive's free space is only known on Windows

`crates/opal-app/src/memory.rs` (`disk_free`). Elsewhere it is not known, and none is
counted: tiles still go to disk past the budget, but work is admitted only as far as
memory holds it, so a document larger than memory cannot be opened there. **Fix:**
`statvfs` on the temporary folder on Linux and macOS (through `libc`, or `rustix`), once a
non-Windows build exists to test it on.

## Building on Linux and macOS needs the target override removed

`.cargo/config.toml` sets the MSVC target, because the MinGW toolchain's test binary
crashed at startup. On other platforms that setting must be overridden
(`cargo build --target <host>`). **Fix:** when the first non-Windows build is set up, move
the override into a Windows-only build script or document per-platform `--config`.

## Copies to other programs are 8-bit on Linux and macOS

`crates/opal-app/src/clipboard.rs` (`write_system`). On Windows a copy goes on the clipboard
as a 16-bit PNG and a bitmap; elsewhere `arboard` writes only an 8-bit image, so another
program pasting a copy from Opal Studio gets 8 bits a channel (Opal Studio itself still gets
its full-precision copy back). Waits on a non-Windows build to test against. **Fix:** offer
`image/png` at 16 bits through the platform's clipboard directly (X11 and Wayland
selections, `NSPasteboard`'s `public.png`).

## Pixels pass through shared memory only on Windows

`crates/opal-app/src/shared_memory.rs`. Elsewhere `pixels` and `put_pixels` carry the pixels
in base64 in the connection's lines, and a request's line is at most 1 MB, so a script can
give only small images there. Waits on a non-Windows build to test against. **Fix:** POSIX
shared memory (`shm_open` and `mmap`, through `rustix`), which Python reaches through
`multiprocessing.shared_memory`; the Python package then uses it there as on Windows.

## The scripting connection's Unix side is untried

`crates/opal-app/src/server.rs` (`read_first_line`, and the socket's permissions). The
non-Windows path of the hello deadline uses the socket's receive timeout and has never been
built; the Unix socket lives in the abstract namespace, which any local user can connect to
(the token still keeps them out). And `is_running` takes an editor that crashed, leaving
its socket file behind, for one running (a socket file would; the abstract namespace does
not leave one). Waits on a non-Windows build. **Fix:** build and test it there; consider a
socket file in the user's runtime folder (mode 0600) instead, connected to (not merely
found) to tell whether an editor is there.

## RMBG-2.0 has not been run: its memory figures are estimates, its export unchecked

`crates/opal-ai/src/catalog.rs` (the `rmbg-2.0` entry). Downloading it needs a Hugging Face
account let in to it, which the session that added it did not have: its memory figures are
BiRefNet's (the same network) with its weights' doubling added, not measured, and
`run_needs` admits a run by them; that ONNX Runtime 1.28 loads `onnx/model.onnx` (fp32), on
the processor and through DirectML, and that its output `alphas` is a likelihood from 0 to 1
(`Output::Likelihood`), rest on BRIA's documentation and its repository's discussions; and
the download itself (the pointer id and size, checked against the repository's listing) has
not been made. **Fix, once an account is at hand:** keep its token, download RMBG-2.0, run
`cargo run --release -p opal-ai --example measure_subject -- <rmbg-2.0.onnx> <cpu|gpu>` and put
the figures in the catalog (a tenth added), and run Select Subject with it on a few pictures
to see its masks are right.

## Off Windows, the Hugging Face token is kept only while the editor runs

`crates/opal-app/src/secret.rs`. Only Windows' Credential Manager is used
(`windows-native-keyring-store`); elsewhere the token is held in memory, and pasted again
each time the editor starts. Waits on a non-Windows build. **Fix:** the keyring stores for
macOS (`apple-native-keyring-store`) and Linux (the Secret Service, through
`dbus-secret-service-keyring-store`), chosen by target, as the Windows one is.

## File dialogs off Windows are untried

`crates/opal-app/src/file_dialog.rs`. The system's file dialogs run as rfd's
`AsyncFileDialog`, owned by the main window, while the window goes on drawing: tried on
Windows only (the dialog on a thread of its own, the window disabled while it is open). On
macOS rfd shows a sheet on the window, its answer given to the main thread; on Linux the XDG
portal's dialog, on a thread. The window's input is dropped while a dialog is open
(`OpalApp::raw_input_hook`), so it cannot be used behind one either way. Waits on a
non-Windows build. **Fix:** once one is set up, open each dialog on macOS and Linux, check it
answers, stays in front of the window, and that the window draws on behind it.

## Saves that may not replace a file are untried off Windows

`crates/opal-io/src/lib.rs` (`rename_new`, for `Replace::No`: "Save all to folder…", and a
save chained to one). Off Windows the last step is `renameat2` with `RENAME_NOREPLACE` on
Linux and `renamex_np` with `RENAME_EXCL` on macOS (rustix's `renameat_with`), else a hard
link, else an empty file made new at the path, which the rename then replaces (each going on to
the next only on an error that says it is not done there; the empty file removed, if the rename
fails, only while its device and inode are still the ones made). It compiles
for Linux and macOS (`cargo clippy -p opal-io --target …`) but has never run there. The last
way is two steps, not one: a file another program puts in place of that empty one between
them is replaced. It is reached only on a file system with neither a no-replace rename nor
hard links (FAT on macOS; Linux's FAT has `RENAME_NOREPLACE` since 4.9). Waits on a
non-Windows build. **Fix:** run opal-io's tests there, on ext4 or APFS and on a FAT stick,
and check which way each takes; no single-step way is known for the last case.
