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

## Script and MCP calls wait while the window is minimized

`crates/opal-app/src/server.rs` (the connection thread wakes the interface with
`ctx.request_repaint()` and the call is carried out between frames) and `app.rs`. Found
2026-12-15 driving the windowed editor through `opal-studio --mcp`: with its main window
minimized (`GetWindowRect` -21333,-21333, 158 × 26 at 150 %, though `IsIconic` said no), an
`open` call had no answer for about four minutes. It ran at once, with the rest of the
script, the moment the window was restored without being activated
(`ShowWindow(SW_SHOWNOACTIVATE)`). Probable cause, not yet confirmed: eframe does not run
`update` while the window is minimized, so no frame comes to carry the call out. **Fix:**
serve calls whatever the window's state (minimized, covered, on another virtual desktop):
carry them out off the frame loop when no frame comes, as `headless::serve_windowless`
does, without spinning while idle; a regression test that minimizes the window and makes a
call.

## Over the API, `select_subject` ignores what is selected

`crates/opal-app/src/api.rs` (`combine` defaults to `replace`, line ~3313), against
`state.rs` (~804–808), where the window's button looks within the selection when there is
one. A rectangle round one figure followed by `select_subject` selected that figure and
everything else the model found across the picture. Its description says it looks within
the selection, as the button does. `intersect` also runs the model on the selection's
bounds alone, which gives much finer edges on a large picture; `API.md` does not say so.
**Fix:** default `combine` as the button chooses (`intersect` with a selection, `replace`
without), and say in the method's help that within a selection the model sees only its
bounds.

## `toggle_visible` with `layers` given changes which layers are selected

`crates/opal-app/src/api.rs` (where a command given `layers` acts on them; the exact place
not yet looked at). Hiding and showing layers by id from a script left a different layer
selected afterwards (`Fill`, of `Alice`/`Fill`/`Background`). Showing or hiding a layer
from a script must not move the user's layer selection. **Fix:** act on the layers given
without selecting them (or put the selection back), with a test that the selection is
unchanged.

## The `image` query shows no region, and nothing shows the selection

`crates/opal-app/src/api.rs` (`image`, ~line 4037: the whole canvas or a layer, scaled to
`max_side`). To look closely at part of a large picture an assistant must ask for all of it
at `max_side` 8192 and crop it itself; to see what is selected, it must `layer_via_copy`,
fetch that layer, and undo. **Fix:** a canvas rectangle to show (at its own `max_side`), and
a way to see the selection (its mask as a grey image, or the canvas under the selection
overlay).

## `select_object` gives coarse masks on a large picture

`crates/opal-app/src/api.rs` (`select_object_by_args`, ~line 3679), and the AI Object
tool's model call (not yet looked at). On a 2944 × 1648 picture, a box round a figure about
270 × 470 gave stair-stepped edges, took in bits of the ground and missed thin parts; adding
points made it worse (holes, stray specks). The model sees the whole canvas at its own
input size. **Fix:** run SAM on a crop round the box and points (with a margin), as
`select_subject` with `intersect` runs on the selection's bounds, so a small object in a
large picture gets the model's full resolution; the window's tool and the API alike.

## Export writes RGBA even when the image is wholly opaque

`crates/opal-io/src/image_files.rs` (`set_color(png::ColorType::Rgba)`, lines ~222 and
~666). An opaque RGB picture opened, changed and exported came out RGBA, a quarter larger
than it need be, and different in kind from what went in. **Fix:** write RGB (8 or 16 bits)
when every pixel exported is opaque; check the other formats the same way.

## The `layers` query gives no bounds

`crates/opal-app/src/api.rs` (`layer_json`, ~line 4497). Only `place` reports where a placed
layer's box is; nothing reports where any layer's content lies, so a script must keep track
of it itself or fetch the layer's pixels. **Fix:** each layer's bounds (of what it holds), and
for placed layers their box, in `layers`.
