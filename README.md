# Opal Studio

> **Pre-alpha.** Opal Studio is in early development: much of what is planned is not built
> yet, the `.opal` file format and the scripting interface may still change, and it has
> not been tried widely. Do not trust it with work you cannot afford to lose.

A 2D graphics editor that aims to be more intuitive than the usual ones: everything stays
editable, every setting that affects a result can be adjusted, and the interface always
says what a command does and, when it cannot run, why.

![A pasted badge in the transform box, its x being typed as Opal.right + 5mm, with what that comes to shown below the field](docs/screenshot.png)

Milestones 0 (the foundation), 1 (paste and place), S (scripting and MCP) and E
(expressions) of the roadmap are built. You can open and create images, paste and place
images, move, scale, rotate, crop and resize, arrange and merge layers, type arithmetic
that names other layers into any number field (`Logo.right + 5mm`) and have a layer
placed so again once they move, undo through a branching history, save and export, and
drive it all from Python scripts or an AI assistant; selections and painting come next. See `roadmap.md` for what is planned
and `design.md` for how it is built. Known problems are listed in `known-issues.md`.

Free software under the GNU General Public License, version 3 or later (`LICENSE`).

## Downloading

Windows builds are on the [releases page](https://github.com/inhahe/OpalStudio/releases):
unzip one anywhere and run `opal-studio.exe` (`opal-studio.com` is the same program for a
command prompt, which waits for it). The `python` folder in it is the `opal` package for
scripts (see *Scripting* below). It needs a 64-bit processor from 2013 or later (Intel's
Haswell or later, any AMD Ryzen: x86-64-v3, which the ONNX Runtime built into it asks for).

## Building and running

Needs Rust 1.95 or later. On Windows, the Visual Studio C++ build tools as well: the
project builds for the MSVC target (`.cargo/config.toml`).

```
cargo run -p opal-app --release            # start Opal Studio
cargo run -p opal-app --release -- a.png   # and open files
cargo test --workspace                     # all tests, interface tests included
```

## What works so far

- **Files.** Open PNG and JPEG (8 and 16 bits; EXIF orientation honored) and Opal
  Studio's own `.opal` files, which keep every layer, the selections saved, what is selected
  (steps and all: opened again, it can still be changed in the Selection panel; such a file
  needs Opal Studio 0.42 or later), the metadata and, unless chosen otherwise, the undo
  history (see History, below). An 8-bit image takes half the
  memory until it is changed: its pixels are kept as they were read. Images larger than
  memory can be worked on, saved and opened again: past a share of it (a preference), or
  past what is free while something needing memory is done, the parts not looked at
  lately go to a scratch file on disk. Save as `.opal`;
  export the canvas to PNG (8 or 16 bits; with transparency only if some of it is not
  opaque, so an opaque picture stays RGB) or JPEG, at its own size or another. Saving and
  exporting run in the background, so the window stays usable; the status bar shows how far
  they have got and can cancel them. A save that fails or is cancelled never damages the
  existing file. Drop files on the window to open them, or name them on the command line
  (`opal-studio a.png b.png`; after `--`, every argument is a file, even one whose name
  begins with `-`), which opens them in the Opal Studio already running, if one is; several
  images open as tabs. An
  image opened from a file saves back to it without asking; a file is never open as two
  images (opening it again shows it), and no image can be saved over a file another open
  image has, so neither loses the other's changes. Quitting with unsaved images asks about
  them all at once; Save all saves each to its file, then shows each image without one in
  turn as it asks where to save it (`Save "Untitled 2" As (2 of 3)`), and once it is done,
  or cancelled, puts back the image you were on. With two or more images that have no file,
  Save all to folder… asks for one folder instead and saves each of those there under its own
  name and `.opal`, made a name Windows takes (`What?` becomes `What_`), and numbered if the
  folder or another open image has it already (`Untitled 1 2.opal`): nothing is ever saved
  over. Each image then has that file, and a notice says how many went to which folder.
  While a file dialog (Open, Save As,
  Export…) is open, the window goes on showing the images as they are, but takes no input
  until the dialog closes.
- **Units and resolution.** Sizes and positions can be shown and typed in pixels,
  points, picas, inches, feet, yards, millimeters, centimeters or meters (Preferences ›
  Interface, or the menu beside any size): every image has a resolution (pixels per inch,
  or per centimeter) that converts them, read from PNG and JPEG files (one that does not
  say gets a preference's, 72 unless changed) and written back on export; the status bar
  shows it, and clicking it changes it. A length typed with a unit after it ("21 cm") is read in that unit whatever the
  field shows. New Image has paper and photo sizes; Resize Image changes the resolution,
  with or without changing the pixels.
- **Expressions in every number field.** Any field that takes a number takes arithmetic
  too, in mixed units (`2in + 3mm`, `width / 2`), naming the canvas and layers
  (`Logo.right + 5mm`, `canvas.center.x`, `layer("Back ground").height`) and the box's own
  numbers (`x + 1cm`). What it comes to shows as you type, or what is wrong and where, and
  it takes effect when you press Enter or Tab (a box's fields outline the box as it will be
  until then);
  Up and Down bring back what was entered before, in this session or an earlier one.
  `min`, `max`, `round` (`round(x, 1mm)`),
  `sqrt`, the trigonometric functions, `mid`, `lerp` and `dist` are there too. A layer
  placed by a box given expressions that name the canvas or other layers remembers them,
  and so does one placed by a position measured from another layer (aligned with it, say,
  by the box's *Align to*): once those have moved, Re-apply Placement (Home › Transform, or the box's numbers, under
  Placed by) puts it where they say now, and Re-apply All Placements does so for every
  layer, each after those it is placed relative to (layers placed relative to each other in
  a loop are left as they are, and said).
- **Metadata.** What a photograph's file says besides its pixels (the camera's EXIF, IPTC,
  XMP) is kept: through the `.opal` file, to export. Image › File Info (Ctrl+Shift+Alt+I)
  shows how it was taken (camera, lens, exposure, when, where) and edits its title,
  caption, creators, contact, copyright and keywords, written to all three as other
  programs read them; templates fill in the creator's and copyright fields at once. Export's
  Metadata setting chooses what goes out: all of it, all but where it was taken and serial
  numbers (the default), copyright and contact only, or none. Whatever goes says the image
  is upright and the size it was exported at. Scripts read and change all of it
  (`metadata`, `set_metadata`), and a JPEG's or PNG's without opening it
  (`file_metadata`, `set_file_metadata`: rewritten in place, no quality lost).
- **Paste and place.** Ctrl+V pastes an image (from Opal Studio, another program, or an
  image file copied in Explorer) into a box that moves, scales and rotates it; Enter places
  it. **Snapping**, here and wherever something is dragged (the Move tool, the Select tool's
  shapes and their box), is sticky: an edge, a center or the corner dragged stops on an edge
  or the middle of the canvas, another layer or the selection when it reaches or crosses it,
  however fast you drag, and stays there, a thin line showing it, until you drag the
  snapping distance (Preferences › Transform) past it; nothing jumps to a line as it comes
  near. Alt turns it off or on while dragging (Ctrl while drawing a selection), and the
  box's button until clicked again. A pasted image keeps its own pixels, so it
  can be resized again later without losing quality. The numbers button by the box (and
  the tool settings) gives its exact position, size and angle, in any unit. *Align to*
  moves the box with one click: into a corner of the canvas (or of the selection, or of
  another layer), against a side, or centered, by the box round it however it is turned;
  the outline of where it would go shows as you point at a button.
  The position is that of the box's top-left corner from the canvas's, as the line after
  the numbers says ("x, y: box's top left, from canvas's top left"); opened, it makes it
  any of nine points of the box (*Box point*)
  from any of nine points of the canvas, the selection or another layer (*Measured from*), marked on
  the canvas while you use them, with the distances named. Choosing these never moves the
  box: only what x and y measure changes. The **?** buttons open the help page *A box's
  numbers*, and **×** closes the numbers, keeping the box as it is. The numbers also fit
  the box inside, or make it fill, a rectangle you type, keeping its proportions. Place (File)
  puts an image file in the box the same way, at its print size (scaled by its resolution
  against the image's) unless a preference says pixel for pixel; a button on the box
  switches between the two. Open as Layers (File) brings in several image files at once,
  a layer each, centered, selected and ready to align; with nothing open, they make a new
  image the size of the first. Paste in Place, Copy and Copy Merged;
  pasting with nothing open makes a new image. Copies keep their full precision when pasted
  back, and on Windows reach other programs as 16-bit PNG. A large image, pasted, opened,
  placed or opened as layers, is read in the background, the window answering meanwhile
  (Esc cancels it): anything started meanwhile (a dialog, a drag, another box) is
  finished first.
- **Moving and transforming.** The Move tool drags the selected layers, snapping as the box
  does (clicking picks the layer under the pointer; right-click lists every layer there);
  the arrow keys nudge;
  Transform (Ctrl+T) scales and rotates layers, losslessly; Transform Again (Ctrl+Shift+T)
  does the same again, to the layers selected now, and Transform Again as a Copy
  (Ctrl+Shift+Alt+T) to copies, a press at a time, a row or a ring of them. Layer › Align (and the Move
  tool's settings) lines the selected layers up by their edges or centers, and spaces their
  centers or the gaps between them evenly: to each other, the canvas, the selection, or the
  active layer (Align to); with the transform box open, it aligns the box instead, with what
  the box's own *Align to* says.
- **The image.** The Crop tool (drag across the image to choose what to keep, then Enter),
  with aspect ratios, guides and straightening, and its box's exact numbers by it as for
  the transform box; Crop to
  Content; Trim, by transparency or a corner's colour within a tolerance (a scan's white
  margin), from the sides you choose; Reveal All, which grows the canvas to show everything
  the layers hold; Resize Image and Resize Canvas; quarter turns, flips and rotation by any
  angle.
  Cropping and resizing the canvas never delete anything unless asked to. Canvases go up
  to 300,000 pixels a side; anything that would need more memory than the computer has
  free (counting room on disk for the parts that can go there) is refused, with how much
  it needs, rather than run out of it.
- **Measuring.** The Measure tool (N) measures between two points: the length, the angle
  (as a protractor reads it), the width and height, in any unit, shown on the image and in
  the tool settings, where numbers can be typed in too. Drag an end to move it, Shift for
  multiples of 45°, Alt+drag from an end for a protractor's second arm and the angle
  between. What is measured stays until the next measure, and goes with the image turned or
  resized. Image › Straighten turns the image so the line is level, or plumb, and crops it
  so no corner is left empty (or grows the canvas instead); Straighten Layers turns the
  selected layers instead.
- **Color samplers.** The Color Sampler tool (I) pins up to ten points on the image; the
  Info panel shows their colours (and the colour under the pointer) in sRGB or any other
  model you choose for each (HSB, HSL, Lab, LCh, OKLab, linear, a hex code…), averaged over
  as large a square as you like, and while an edit is shown before being applied, each value
  as it was beside it. They are kept in the image's file.
- **Selections** (in progress). A selection can be soft: each pixel is selected from not at
  all to fully, and everything acting on it acts on each pixel that much. So far: the Select
  tool (M), dragging rectangles and ellipses on whole pixels (snapping to the edges of the
  canvas, the layers, a pasted image's included, and the selection), or clicking for a single
  row or column of pixels the canvas across, Shift adding to the selection and Alt taking
  away; the
  Outline tool (L), a loop dragged freehand round what to select, or clicked point by point
  (a drag from the last point bending the side into a curve; Enter closes it, Backspace takes a
  point back; one half drawn waits while another image is in front, and turns or scales with
  the image if it is turned, flipped or resized meanwhile), and the last outline
  edited with it: points dragged, added by a click on a side,
  taken away with Alt+click or Delete, made smooth or sharp with a double-click, their handles
  and sides dragged to bend them, the whole outline moved with Alt+drag from a point, a stretch
  of it drawn again with a right-drag (or R + drag) from it back to it, the nearer stretch
  between replaced, shown in red as you draw (Tab for the other); and
  symmetric outlines (Symmetry and Mirror in Tool settings): one slice drawn, completed by its
  copies turned round a center, mirrored across an axis, or both, the center and axis dragged
  on the image (and turning, flipping or scaling with it), its points edited and stretches
  redrawn on any copy; Select All, Deselect,
  Reselect and Invert Selection; a layer's pixels
  selected by Ctrl+clicking its thumbnail (with Shift to add, Alt to take away); Clear, Cut and
  Copy within it (saying why, when they change nothing you can see: a layer hidden, at 0%
  opacity or locked, no pixels there, a layer above covering them, named, a layer too faint,
  or what lies beneath looking the same); Layer via Copy
  (Ctrl+J) and Layer via Cut; Crop to Selection; Transform Selection (the
  selection itself moved, sized or turned in the transform box); marching ants round it. The last shape keeps a box whose handles
  move, size and turn it, and whose numbers button gives its exact position, size and angle,
  in any unit, measured and aligned as a paste's are; scripts select shapes so too (`select_rectangle`, `select_ellipse`). View ›
  Selection Overlay shows what is not selected under red, fading with a soft selection. Grow
  or Shrink (round, square or diamond corners), Feather (inward, outward or centered;
  Gaussian, straight, or a curve you draw), Smooth (pinholes, specks and jagged corners gone) and Border (a band
  along the outline) change its edge, shown as you set them. The Selection panel lists the
  steps that made the selection: change a modifier's settings, how a shape combines, or take a
  step away, and the selection is worked out again from them. Save Selection keeps one under
  a name in the image and its file; Load Selection brings it back, or adds it to what is
  selected, takes it away, or keeps what is in both, inverted if you like.
  Selections are part of history, and turn, flip and resize with the image.
- **Select Subject** (Select tab) selects the main subject of the picture, hair and fur
  soft at their edges, found by a model run on this computer (BiRefNet, or its lite or
  portrait version; or BRIA AI's RMBG-2.0, for non-commercial use only, which you download
  with your own Hugging Face account: Preferences › AI models), on the graphics card if it
  can (DirectML), else on the processor. With something selected, it looks within it. The
  model is downloaded the first time, once you agree to it (BiRefNet: 490 MB, and its
  license, MIT, allows any use), in a window that shows how far it has got and how long is
  left (Stop, or Hide to leave it to the status bar) and says when it is ready; Preferences ›
  AI models lists the models, to download or
  delete them, or to go on with a download you stopped. BiRefNet needs about 7 GB of free
  memory to run on the processor, 1 GB on the graphics card (RMBG-2.0, about 8 GB and
  1.75 GB). Scripts download a model only when they ask for it (`download_model`).
  RMBG-2.0 (1 GB; CC BY-NC 4.0) is gated: accept its terms on [its
  page](https://huggingface.co/briaai/RMBG-2.0), make a token of the Read type at
  [huggingface.co/settings/tokens](https://huggingface.co/settings/tokens) (a fine-grained
  token needs read access to public gated repositories), and paste it in Preferences › AI
  models. The token is kept in Windows Credential Manager, not in the preferences, is sent
  only to Hugging Face, and *Forget it* removes it (as does Hugging Face refusing it).
- **Painting** (in progress). The Brush (B; its Pencil variant paints hard-edged pixels) paints
  with the primary color, the Eraser (E) erases to transparency: size, hardness, opacity, flow
  and spacing; each stroke one undo, Esc gives one up, Shift+click paints a straight line from
  where the last ended, [ and ] size the tip. The Fill tool (G) fills what is like the pixel
  clicked, as the Magic Wand matches (a tolerance, and a softness for soft edges; joined to
  it or anywhere). Select › Fill with Primary Color
  (Alt+Backspace) or Secondary Color (Ctrl+Backspace) fills what is selected. Painting stays
  within the selection. The two colors show beside the tools: click one to change it (a
  color square, hue and opacity sliders, RGB and hex); D makes them black and white, X swaps
  them, Alt+click picks a color from the image. Scripts call `paint`, `bucket_fill` and
  `set_colors`.
- **Magic Wand** (U): click and the pixels alike in colour to the one clicked are selected:
  within the Tolerance wholly, a little further in part (Softness), so that edges where colours
  blend stay soft; joined to it, or anywhere with Contiguous off; judged by the active layer
  (a pasted picture too) or by the whole image. Colours are compared as the eye sees them, so
  a black background with faint traces left in it (a near-black 2/255) is still black. Shift+click
  adds, Alt+click takes away. Then Delete makes what is selected transparent. Scripts call
  `magic_wand`.
- **AI Object** tool (W): click on an object and it is selected, as an AI model run on this
  computer finds it (SAM 2.1; base+, or its large, small or tiny version: Preferences › AI
  models; 164 MB for base+, whose license, Apache-2.0, allows any use; downloaded the first
  time, once you agree). Click more of it to add what was missed, Alt+click what is not part of it, or drag a
  box round it: the selection follows each click, shaded while you point. Shift+click selects
  another object too; Enter or Esc ends one, Backspace takes back the last point or box. A
  point outside the box, or a model unsure of what you mean, is said in the status bar; specks
  and pinholes are cleaned up (Clean up, in the advanced settings). For an area of one colour,
  the Magic Wand is the better tool. A small object in a large photograph is looked at
  closely (a square round it, at the model's full detail), so its edge is as fine as a large
  one's. On the graphics card it answers
  a click at once; on the processor it looks at an image for a few seconds first (and at
  a small object's surroundings again, closely, when it is first clicked or boxed), then
  answers each click refining that object in a tenth of a second. Scripts call
  `select_object`.
- **Layers and groups.** Add, duplicate, delete, group, reorder (buttons or dragging,
  into and out of groups; Bring to Front and Send to Back within each group, Reverse),
  rename, hide, lock, change opacity; select several with Ctrl and Shift, or all of them
  (Ctrl+Alt+A), or none; merge down, merge selected, merge visible, merge a group, stamp visible,
  flatten; rasterize; thumbnails. Layers have no edges: content past the canvas is kept and
  shown dimmed.
- **Matting.** Set right the edges of something cut out of one background and put on
  another: Defringe gives the outer pixels the colour of those further in, and Remove Black
  Matte and Remove White Matte take back out of a soft edge the black or white it was
  blended with.
- **Long edits in the background.** Merging, flattening, rasterizing, rotating, flipping,
  resizing and straightening a large image are worked out in the background: the window
  stays usable, and the status bar shows how far the edit has got, with Cancel. That image
  can't be changed until it is done (its commands say why), but you can look at it, copy
  from it, and work on other images.
- **History.** Doing something new after undoing starts a branch instead of discarding the
  redo states, and the History panel goes to any state on any branch. History may use a
  set amount of memory (a preference); past it, the oldest states and abandoned branches
  are dropped, never the newest work. Saving keeps the history in the `.opal` file, every
  branch included, so that once the file is opened again Undo, Redo and the History panel go
  on from where they were; the file grows only by what the earlier states hold that the
  image no longer does. *Save in file*, atop the History panel, turns this off for one image
  (its file then opens with it off: to share an image without its history, say), and
  Preferences › History › *Save history in files* sets it for new images. Such a file needs
  Opal Studio 0.44 or later; scripts' `save` and `save_as` take `history=True` or `False`.
- **Viewing.** Zoom with the wheel, the Zoom tool, pinching or the zoom commands; scroll
  with the Hand tool, Space-drag or the middle button. Turn the view (not the image), as a
  drawing is turned on a desk, with the Rotate View tool, by holding R and dragging with any
  other tool, by typing an angle, or a step at a time from the View tab; Esc with the tool,
  or Reset Rotation, puts it straight. F goes full screen, then shows the
  image alone with nothing round it, then back. The image is drawn on the GPU in
  linear light, smoothly when zoomed out and as sharp pixels when zoomed in. Rulers along
  the top and left of the view (View › Rulers, Ctrl+R) count from the canvas's corner in
  the unit sizes are shown in, and mark where the pointer is.
- **Comparing.** View › Tile All shows every open image at once, in a grid laid out to
  show them largest, and Consolidate to Tabs puts them back. Match Zoom and Location
  shows the other images at the active one's zoom and place; Lock Views keeps them so
  while you zoom and scroll, to go over versions of a photograph together. Open Reference
  opens an image in a pane of its own beside the one you are editing, to match its look.
  Before and After splits the view by a line you drag: left of it, the image as it was
  opened or made (or any state of its history: right-click the state in the History
  panel and choose Compare with This State), right of it, as it is now; Esc ends it.
- **The interface.**
  - A ribbon of commands whose groups shrink to fit the window, with tooltips that say
    why a disabled command cannot run.
  - Alt shows a letter on every tab and button, and Alt with a tab's letter (Alt+H) opens
    that tab with its buttons' letters shown; Ctrl+K searches for any command; F1 opens
    help for the button under the pointer.
  - While a mouse button is held on the image, keys that would change it do nothing (the
    status bar says so); Esc, Space, the zoom keys and Ctrl+R (the rulers) still work.
  - The status bar's notices stay long enough to read; one too long for it shows whole
    above it, and the button at its left end lists the recent ones, for one you missed.
  - Tools are pinned to the ribbon or a side strip.
  - Every preference shows its default, marks changes and can be reset, and tool
    settings can be saved as named presets.
  - Dark and light color schemes.
- **Scripting.** Python scripts can drive the running editor through the `opal` package in
  `python/` (put it on `PYTHONPATH`, or `pip install ./python`):

  ```python
  import opal
  with opal.connect() as editor:
      editor.new(width=1920, height=1080)
      editor.new_layer(name="Sky")
      editor.export(path="sky.png")
  ```

  Most commands can be called this way, with their settings as named parameters, as can
  the queries `documents`, `layers` (with where each layer's content lies, and a placed
  image's box) and `image` (what an image looks like, as a PNG: all of it or a rectangle,
  in detail, with what is selected outlined, tinted as the overlay tints it, or alone as a
  grey mask);
  `python/API.md` lists them all. Sizes and positions take any unit, at the image's
  resolution (`editor.new(width="8.5in", height="11in", resolution=300)`), and every
  number may be an expression, as in the fields, worked out when the call runs
  (`editor.transform(x="x + 1cm")`, `editor.place(path=p, x="Logo.right + 5mm")`), or
  built with the package's own `opal.layer`, `opal.canvas`, `opal.box`, `opal.fn` and
  units (`x=opal.layer(logo).right + opal.mm(5)`); `place` and `paste` bring an image in
  at its own size, centered on the canvas (fitted to the canvas only if asked: `fit`), and
  they and `transform` take the box's exact position and size (fitted inside or covering a
  rectangle, or shrunk into it only if larger, if asked) and answer with where it ended,
  `crop` a rectangle, `set_layers` a layer's name, opacity, visibility and lock (several at
  once, one undo), `move_layer` its place in the stack, `select_layers` which layers are
  selected and active (layers named in other calls are acted on without being selected:
  `paint`, `bucket_fill`, the fills and a paste into a layer take the `layer` to act on, and
  new layers the one to go `above`, rather than the active one),
  and `preferences` and
  `set_preference` read and change the preferences (but for those of scripting). `editor.pixels()` gives an image's pixels, or a layer's,
  as a numpy array, and `editor.put_pixels(array)` puts some in, as a new layer or into a
  layer; on Windows they pass through shared memory, so even large images move at once.
  What a script changes in an image becomes one history state, named after it, when it
  ends, so one undo takes it back (from an interactive Python session, or with
  `connect(script=None)`, each call is a history state of its own); `with editor.step("name"):`
  makes the calls inside it one step of their own, and `editor.history()` gives an image's
  undo tree. With no editor running, `opal.connect()` starts one of its own with no
  window, which ends with the script, so `python script.py` works whether or not Opal
  Studio is open; `connect(windowless=True)` always does, leaving your open images alone.
  Only programs of the user's own
  can connect (through a token in the settings folder), and the status bar says when one is
  connected, with a button to disconnect it (which keeps scripts out until you let them in
  again there). Run Script (File › Scripts) runs one from the editor, with the Python set
  in Preferences › Scripting (a virtual environment's, say, or `py -3.12`); the Console
  panel shows what it prints, can stop it, and runs it, or another of the scripts run
  lately (its Recent menu), again.
- **Batch work.** `opal-studio --headless script.py [arguments]` runs a script against an
  editor with no window (the Python is `--python PATH`, or `OPAL_PYTHON`, or the one set in
  the preferences), and ends with the script's exit code once the files it asked for are
  written. As with Python itself, `-c "code"` runs code given on the command line, and `-`
  a script read from standard input. Nothing needs the window: everything a script needs
  (placing files, exact boxes, cropping, the preferences) has a method. From a command prompt, run it as `opal-studio` (not `opal-studio.exe`), so that
  the prompt waits for it: that finds `opal-studio.com`, which waits.
- **The command line.** `opal-studio --help` (or `-h`, or `/?`) lists every way to start it
  and each option, and `opal-studio --version` says which version it is. An option it does
  not take is refused, naming it (exit code 2), rather than opened as a file: a file whose
  name begins with `-` goes after `--` (`opal-studio -- -draft.png`). Run from a command
  prompt as `opal-studio`, they print there; started with no console at all (from Run, or
  a shortcut), it shows them in a message box. It never shows one where nobody could answer
  it (run by a service, a task set to run whether you are logged on or not, or a program
  that starts it hidden), nor after `--headless`, `--serve` or `--mcp`: those end at once,
  with their exit code.
- **AI assistants.** `opal-studio --mcp` is an MCP server for assistants whose clients
  launch their servers, its tools the same commands and queries, the image coming back as
  an image so the assistant sees what it is doing. For Claude Code, for example:
  `claude mcp add opal-studio -- "C:\path\to\opal-studio.exe" --mcp`. For clients that
  connect by URL, Preferences › Scripting can serve MCP over HTTP on this computer, with a
  token. Connect an Assistant (File › Scripts) shows what to put in a client's settings
  either way. With no editor running, `--mcp` starts one of its own with no window, and
  says so: what it makes lasts as long as the server, so save or export it.
- **A settings folder of its own.** Started with `OPAL_STUDIO_SETTINGS` naming a folder, the
  editor keeps its preferences there instead of in your own settings folder, and so does
  what scripts find it by: a second Opal Studio, kept apart from yours (to try things out,
  or for tests), which scripts and `--mcp` started with the same variable reach (Connect an
  Assistant's commands include it). The folder holds the scripting connection's token and
  the MCP token, so make it one only you can read, as your own settings folder is.

## Layout

| Crate | What it holds |
|---|---|
| `crates/opal-color` | Color models and conversions (a port of the author's colorpicker, plus OKLab). |
| `crates/opal-core` | The document: tiles, layers, the history tree, compositing, curves. |
| `crates/opal-io` | PNG and JPEG import and export, and the `.opal` format. |
| `crates/opal-app` | The application: interface, canvas rendering, settings, the scripting API. |
| `python` | The `opal` package for scripts, and the API's reference (`API.md`). |
