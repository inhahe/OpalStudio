# Opal Studio — design

This file records what was decided in the design discussions that began on 2026-11-04, and
is kept current as features are built; `roadmap.md` says which milestone each feature
belongs to and which are done. Items marked **TBD** are deliberately undecided and get
settled when the milestone that needs them starts.

## Goal

A 2D graphics editor that is more intuitive than Photoshop, GIMP and Affinity, even for the
most basic tasks, and that grows until it is generally useful for photo manipulation and
graphic design.

- **Vector and raster in one document, with no mode to choose.** Affinity (free since
  October 2025) merges its three apps but still makes you switch between Vector, Pixel and
  Layout studios; Opal Studio has no studios and no personas.
- **Free and open source, GPL-3.0-or-later** (`LICENSE`). This lets the project use GPL
  libraries (Potrace, SolveSpace's solver) and borrow code from GIMP, Krita and Inkscape.
  MIT and Apache-2.0 code (the colorpicker, SAM 2.1, Graphite) is compatible.

## Principles

1. **Everything stays editable.** Pixels are produced only when an operation forces it. No
   tool ever refuses to work or asks "rasterize this layer?": a brush on a vector shape makes
   an editable stroke, a blur on text is a live effect, erasing part of text adds a mask.
2. **No hidden state without a visible sign.** When an action has no visible effect, the
   editor says why (see *Diagnostics*).
3. **New things get their own layer.** Pastes, text and shapes go on a new layer by default,
   with a visible control to put them on the active layer instead.
4. **Discoverable without documentation.** The ribbon shows commands grouped and labeled,
   command search finds any action by name, and every task on the *Basic-tasks checklist*
   must be doable by a first-time user.
5. **No hidden constants.** Every value that affects an operation's result can be adjusted,
   in advanced settings if not in the basic ones (see *Adjustable settings*).

## Adjustable settings

- **What is exposed:** every threshold, falloff, kernel, weight, response curve, range and
  formula choice that an operation uses. This covers values other editors hardcode, such as
  the shape of a brush's hardness falloff, the tonal ranges of dodge and burn, or the luma
  weights behind the Luminosity blend mode. Implementation constants that do not change
  results (tile size, cache sizes) are not settings.
- **Basic and advanced.** Each tool and operation shows its few main settings; the rest sit
  in an *Advanced* section, collapsed by default (its open/closed state is remembered).
- **Every setting shows its default, a changed setting is marked, and each can be reset.** A
  tool's settings can be saved as named presets.
- **Ranges and curves over color are edited in a color model the user picks**, with the
  channel curve editor below, wherever the value is about color.

### Channel curve editor

One shared component, used for color-range selection, color matching, the Adjust brush's
tonal range, Blend If, the Channels blend mode, and any other setting defined over the
channels of a color model.

- Pick a color model: any the color engine supports.
- One curve per channel, mapping the channel's value to an amount from 0 to 1. Control
  points can be added, dragged and removed.
- The histogram of the relevant pixels is drawn behind each curve; hue channels wrap around.
- Presets, and reset.

The same component, without a color model, edits every other curve: brush dynamics, tip
falloff, feather falloff, and the falloff of distance-based color matching. Each editor is
read out by what its curve is (`curve_editor::Options::label`: "Falloff curve"), and its menu
of how the points are joined by the same.

## Tech stack

| Concern | Choice |
|---|---|
| Language | Rust |
| GPU | wgpu. Free GPU memory is queried directly from the OS: DXGI `QueryVideoMemoryInfo` on Windows, `VK_EXT_memory_budget` on Vulkan (wgpu does not expose it). |
| UI | egui, with egui_tiles for the dockable panel layout (egui_dock was planned, but it lags a version behind egui); restyled from egui's default look |
| Windowing and input | winit. Its current release reports pen pressure on Windows only and without tilt or the eraser end, so Opal Studio handles Windows' `WM_POINTER` messages itself for those; macOS and Linux pen input come later. |
| ML inference | ONNX Runtime 1.28 through `ort`, run locally, linked into the program (DirectML on Windows): see *Models* |
| Color management | lcms2 (ICC profiles) |
| Text shaping and layout | **TBD** (a HarfBuzz-class shaper with bidi, line breaking and font fallback) |
| Vector rendering | **TBD** (vello, tiny-skia, or our own) |
| Tests | egui's test harness, egui_kittest (simulated input, rendering with wgpu to an image); unit tests for everything below the interface |
| Memory allocator | mimalloc. A tile is 512 KiB, just past the size from which Windows' own heap returns each block to the system when freed, so with it every new tile costs fresh pages, and the page faults serialize the threads compositing in parallel. |
| Toolchain on Windows | the MSVC target (`.cargo/config.toml`). With the MinGW toolchain the app's test binary crashed at startup in a static initializer the GNU linker left unrelocated. |

egui and wgpu also compile to WebAssembly, so a browser build remains possible later; it is
not a goal.

## Document model

- A **document** has a **canvas** (later with a color profile) and a tree of **layers**.
  The canvas is a rectangle in the document's coordinates: what is exported, and how big
  the image is. Cropping and resizing the canvas move or resize that rectangle and change
  no pixels, so what falls outside can be brought back by enlarging the canvas again.
  Coordinates shown to the user count from the canvas's top-left corner.
- **Resolution and units.** A document also has a **resolution**, in pixels per inch
  (from 0.01 to 1,000,000; 72 unless a file or the user says otherwise): how large its
  pixels print. Sizes are always kept in pixels; everything else is a way of showing them.
  The user picks a **unit** (`opal_core::units`: pixels, points, picas, inches, feet, yards,
  millimeters, centimeters, meters; Preferences › Interface, or the menu in any size
  dialog or box's fields, which all share it) and the resolution converts it; a length
  typed with a unit of its own ("21 cm") is read in that unit. A field writes back only
  what the user changes, so showing a length in another unit never moves it. Resolution
  shows as pixels per inch or per centimeter (a preference). The resolution is part of
  the history (Resize Image changes it), read from PNG (`pHYs`) and JPEG (JFIF density,
  else EXIF resolution) files on opening, written into PNG and JPEG exports, and kept in
  `.opal` files. A file's per-meter or per-centimeter density reads as the round number
  its writer most likely meant (2,835 pixels per meter is 72 ppi). Pixels are square: a
  file whose aren't takes the resolution across, and says so. Where it comes from: the
  file; New Image's field (remembered; its paper and photo sizes at 300 ppi); for a file
  that does not say, a preference (72 by default; 96 is Windows' habit); for a paste made
  a new image, what the clipboard says (a PNG's, or the image a copy made here came from),
  else that preference. The status bar shows it beside the size, and clicking it opens
  Resize Image, where it is changed.
- A **layer** is either a **group**, holding child layers, or holds **objects**: pixel
  objects and image objects (below), and later vector paths, text, brush strokes and
  adjustments. A group composites its children by themselves first, then applies its own
  visibility and opacity. Layers have **no boundary**, not even the canvas edge: content
  past the canvas is kept, shown dimmed, and left out of exports.
- **Pixel objects and image objects.** Bitmaps come in two kinds.
  - A **pixel object** is a tiled bitmap on the document's pixel grid. It moves only by
    whole pixels, so moving it never resamples it.
  - An **image object** (a pasted image, or a pixel object transformed freely) keeps its
    own pixels and draws them through a transform: an affine map (position, scale,
    rotation; skew later) and a resampling method of its own (see *Resampling*).
    Transforming it again redraws from those pixels, so any number of transforms loses
    nothing. Rasterize Layer turns it into a pixel object; pasting into an existing layer
    bakes it into that layer's pixels at once.
  - Whole-image operations (Resize Image, Rotate, Straighten) keep the originals the same
    way: pixel objects become image objects, except where the change is exact on the pixel
    grid (quarter turns and flips), which pixel objects undergo directly. Resize Image can
    resample instead, when a smaller file is the point.
  - How painting treats an image object is **TBD** (milestone 3): painting into its own
    pixels through the transform, or onto a pixel object above it in the same layer.
- **Identifiers.** Layers and objects get identifiers that stay unique across every history
  branch, so the generator lives beside the history, not inside a snapshot (two branches
  that each add a layer must not reuse an identifier). The `.opal` file stores the next
  free one.
- **Tiles.** Raster content is stored in 256×256-pixel tiles, and only tiles with content
  exist. Tiles are copy-on-write: an edit copies only the tiles it touches, and untouched
  tiles are shared by every history state and every branch. An image keeps its tiles in
  chunks of 16 × 16 places, each shared between the image's copies until one changes a tile
  in it, so the copy an edit makes of a layer costs a pointer a chunk rather than one a tile
  (a 300,000-pixel canvas: 0.2 ms, against 12 ms). Tiles are a storage detail and never
  appear in the UI.
- **Pixels** are RGBA half floats (8 bytes): linear light, sRGB/Rec.709 primaries with a
  D65 white, premultiplied by alpha, and extended range (out-of-gamut colors are stored as
  values below 0 or above 1, as scRGB does). Half floats keep about 11 significant bits at
  every brightness, more than 8-bit sRGB anywhere, and GPUs sample them natively.
  Computation converts to single precision. A tile whose pixels are no finer than an
  8-bit file's (an 8-bit PNG or JPEG opened, an 8-bit image pasted) keeps them as the
  8-bit sRGB values with straight alpha they came from, in half the memory, and reads as
  exactly the working pixels converting them makes (through a table, one lookup a
  channel); copies that move pixels without changing them (quarter turns, flips,
  cropping) stay 8-bit, and changing a tile makes it working pixels.
- **Tiles go to disk past a budget** (`opal_core::store`): the pixels of open images may
  take a share of the computer's memory (Preferences › Memory, 60% by default), and while
  work that needs memory runs (opening, pasting, copying, exporting, merging, drawing into
  pixels), no more than they took when it began and what was free then, less what the work
  takes in one go (`store::hold`, held by the memory check that admits the work, from the
  same measure, and lowered as the work sets more aside): past either, the tiles read least
  recently go to a scratch file in the temporary folder (deleted when the program ends) and
  come back when next read. The sum of what tiles took and what was free stays right
  however late the cap is applied, as tiles made since only moved memory from one to the
  other; it is measured once a piece of work, not every frame, since tiles written to the
  file sit in the system's cache for a while, uncounted as free, and a cap measured again
  would send more after them. Outside such work the system pages as it does. A cap takes
  away at once only what is past itself; past the budget alone, tiles are left to the
  store's thread. A thread taking memory past the limit sends as much as it took to disk itself, so
  memory never runs ahead of it however fast tiles are made (bringing nothing, a tile
  changed where it lies, it neither sends nor waits); a thread of the store's own takes
  memory down a tenth below it (at most 256 MB), a batch of 32 MB at a time, asking the
  limit again as it goes, so that a lower limit, or a tile brought back by the interface,
  never holds up the thread that crossed it. The order is kept in a queue, made by sorting the
  tiles by when each was last read (read once each, as tiles read meanwhile change it) and
  made again when used up, skipping tiles read since. A tile being read or changed never
  goes meanwhile (each tile's pixels sit behind a read-write lock, which a thread may read
  more than once, as one image's tiles may all be one; loops over many rows hold a tile's
  `Reader` once). A tile brought back keeps its copy on disk while unchanged, so it can go
  again without being written. The scratch file is kept in blocks the size of a tile of
  working pixels, each holding one or two 8-bit tiles, so space let go by either kind
  serves the other; blocks let go at its end are given back to the disk. The status bar
  says how much is on disk; if writing there fails (a full disk), tiles are no longer
  written, those with a copy there still go, and the user is told once.
- **Compositing.** The CPU reference compositor flattens the layers into the
  **projection**, cached per tile, with a pyramid of half-size levels for zoomed-out views.
  A cached tile keeps the list of what produced it: source tiles (as pointers, with the
  offset of pixels moved off the tile grid), each image object's pixels, transform and
  sampling, and opacities. It is recomputed exactly when that list changes, so nothing has
  to report changes to the cache. Stale tiles are computed in parallel, from a thread each
  document has for its projection, on the pool of background threads (which saves, exports
  and copies use too, so a small parallel job of the interface's never waits behind any of
  them): the canvas asks for the view it shows and waits for it
  only briefly (20 ms, on the frame that asks), drawing the last view done meanwhile (the
  previous zoom, or the image before a change), so a huge image never holds up the
  interface; a view behind for more than 150 ms says so, with a spinner and "Drawing…" in
  the canvas's corner. Keys name tiles and
  images by weak reference (compared by address, which cannot be reused while named), and
  a layer's own tile shown as it is is held weakly too, so the cache never keeps alive
  what the document has let go of. A pyramid tile is
  keyed on the versions of the four below it (a version names what a tile shows), so the
  pixels of a tile can be let go while its key stays. Zoomed out, the tiles are worked out
  from the level shown down: a tile over a **uniform block**, where each pixel object
  repeats one stored tile (or none) and no image object reaches, would have every level-0
  tile beneath it alike, so it is made from one of them, halved to its level, and keyed on
  that tile's key, with nothing cached beneath it. Only the tiles over mixed blocks are
  made from the four below, down to level 0. Whether a block is uniform, and whether a
  tile has content under it at all, is asked of the pixel objects' own tiles (a large
  area of an index each image keeps, built on first use, of its tile rows as runs of one
  tile, at a lookup a row) and of each image object (the area carried back into its
  image's pixels, asked of the same index), so the view lists
  no tiles beneath a uniform block: a huge, mostly blank canvas costs about what the
  screen shows (a 300,000-pixel white canvas shown whole: 17 ms after an edit, 10 MB).
  Zoomed out, where the image objects' full-resolution tiles in view (the tiles each
  crosses, or, where its image's tiles leave much of it empty, those its runs of tiles
  cross) would together take more than half the cache's budget (1 GB without one), the
  largest of them, until the rest fit, have the tiles they draw into drawn at the level
  shown instead, as a preview draws them (each object from its own copy at the level: a
  pixel object's reduced tiles, an image object's pyramid with its own sampling, but
  Nearest by area: each pixel the average of what its footprint covers, which is what
  reducing it from full resolution gives), kept while their key holds. An object drawn so stays so
  until the rest would fit in half that, so that panning or zooming near the limit does
  not switch it back and forth, making all of it in view at full resolution each time.
  The reduced tiles those tiles read stay, at that level alone, kept by image (so layers
  showing one image share them); when a pixel object's image changes, its new image's
  start from its last one's, but for those over a tile the change touched (told apart by
  the two images' rows of tiles, which an edit shares where it leaves them alone), so an
  edit beneath makes again only the reduced tiles over what it changed, each from full
  resolution (a tile a layer repeats is halved once a level, and its halvings kept, and
  counted against the budget, while a reduced tile kept is one of them). So an image object
  across a huge canvas costs the tiles shown too (one across a 300,000-pixel canvas shown
  whole: 80 ms; 4 ms when its opacity changes, 9 ms
  when a pixel of the canvas beneath does). Those tiles
  look very slightly different from reducing full resolution where layers overlap, and a
  pixel layer beneath them, off the level's pixel grid, slightly softer; everywhere else
  the view is exact. The cache
  may hold a set amount of memory (a preference, 2 GB by default), counting each tile it
  made once (a layer's own tile shown as it is costs nothing); past it, the tiles farthest
  from the view go first,
  then the pixels of the finer levels under the view, which are made again, locally, only
  when an edit or a zoom needs them. Entries without pixels (keys, a layer's own tiles)
  cost little, but are bounded too, at four times as many as the budget holds in tiles,
  farthest first. The tiles the view shows always stay. The GPU only
  shows projection tiles; a GPU
  compositor matching the reference comes when adjustments need interactive speed
  (milestone 5).
- **Display.** Each projection tile is uploaded as a 258×258 texture: the tile plus a
  one-pixel border from its neighbors, so filtering never shows seams. Below 100% the
  level just finer (or, by preference, just coarser) than the screen is used; at and above
  a set zoom (200% by default) pixels are sharp squares. The viewport is aligned to device
  pixels, so 100% maps pixels one to one, and the shader composites over the checkerboard
  inside the canvas and dims what lies beyond it. Textures not drawn for 600 frames are
  freed, and so are the least recently drawn beyond half the GPU memory the system allows
  the process (1 GB where it does not say); those drawn in the frame always stay.
- The default perceptual color space, for edge detection, color-range selection and
  vectorization, is **OKLab**.

### Resampling

One resampler draws image objects, and serves Resize Image, Rotate, export at a chosen
size, and Rasterize Layer, so each gives the same pixels the canvas shows.

- **Methods:** Nearest (hard pixels, for pixel art), Bilinear, Bicubic (the
  Mitchell–Netravali family, with B and C adjustable; Catmull–Rom by default) and Lanczos
  (2 to 4 lobes). Bicubic is the default.
- **Anti-ringing**, on by default: each result is kept within the range of the source
  pixels nearest it, which removes the halos sharp filters draw along hard edges.
- **Shrinking never aliases.** An image keeps reduced copies (each a power of two
  smaller, made by halving), built when first needed and only those needed (a quarter of
  the image's memory at half size, a sixteenth at a quarter; tiles made from the same four
  tiles are made once and shared, so a uniform area costs a tile at any level); a shrunk image is sampled from the copy just finer than the result along
  its less shrunk axis, with the filter widened by the remaining factor along each axis
  (up to 64 times for a drawing that is not turned, so squashing one axis leaves the
  other's detail alone; only a squash past that ratio takes a coarser copy).
- **Exact cases are exact:** moves by whole pixels, quarter turns and flips copy pixels
  without filtering; tiles copied from the same stored tiles come out alike and are made
  once (a flipped white canvas is still a few tiles). Drawing visits only the tiles some
  stored tile reaches, not every tile of the bounding box.
- While a transform is being dragged, Bilinear is used so the drag keeps up (a setting);
  the object's own method takes over on release.

## Selections

### The mask

A selection is a per-pixel value from 0 (not selected) to 1 (fully selected). Every
operation (filters, adjustments, painting, fills) computes its result and blends it in:

```
new pixel = old pixel × (1 − m) + changed pixel × m        (m = the mask value there)
```

Because every operation goes through this one step, limiting an operation to the selection
and soft (feathered) selections work for all operations without per-operation code. The
marching ants show where the mask crosses a threshold (default 0.5, adjustable:
Preferences › Selection, *Marching ants at*). **View › Selection Overlay** shows the mask as
red over what is not selected, fading out as pixels are more selected (`mask_view`): over the
canvas only, uniform stretches as rectangles, tiles with levels of their own as textures (one
for alike tiles, which share their levels, held weakly; a tile of a level a column or a row,
one line of texture), or as their mean level once smaller on screen than a few points; how
red, a preference.

- **Storage** (`opal_core::mask`). The mask covers the whole plane, as layers do: 16-bit
  levels in 256×256 tiles on the images' grid, sparse, so that a selection across a huge
  canvas costs its edges, not its area. A tile not kept has the mask's *outside* level (0,
  or 1 once inverted, so that a selection can be the plane but for a hole); tiles side by
  side all of one level are kept as one run along their row of tiles; a tile whose levels
  change from column to column alone, or from row to row (along a straight edge on the
  pixel grid), keeps a level a column or a row, alike ones (along one side) sharing them;
  only the rest keep a level a pixel. A Select All on a canvas 300,000 pixels a side takes a
  few hundred kilobytes. A mask keeps no tile past `MASK_REACH` tiles from the origin (2^37
  pixels either way, twice as far as anything a document may hold, `MAX_COORD`, 2^36; the
  pixels past that at its level outside): every mask is cut
  to it as it is made, so that every one can be written to a file and read back, and what
  makes a mask of a shape or outline, or carries one, works nothing out past it, however far
  the shape reaches. A shape's or an outline's mask is made within the memory free: each row
  of tiles admits its edge tiles, at a level a pixel, before they are worked out (giving back
  what they come to less), and an outline its flattened points and its edges' lists by row
  of tiles before making them (`Mask::of_within`, `Outline::filled_within`); a tool's or a
  script's new selection past that is refused, saying so (`DocState::select_with`), and one
  worked out again in an edit (a step changed, the selection carried) ends the edit so. Copies share tiles until one changes, and combining keeps sharing a
  tile the other mask leaves as it is (adding nothing to it, say); history counts a state's
  masks (the one its selection comes to, and those its mask steps keep) with its layers'
  tiles. Operations
  through the mask skip the tiles it leaves wholly alone, and Clear drops those it selects
  wholly, without looking at their pixels.
- **Shapes** (rectangles and ellipses, turned or not) give each pixel the part of it they
  cover, worked out from the exact distance to their edge (an ellipse's by bisection), or,
  with smoothing off, all or nothing by the pixel's middle. Tiles wholly inside or outside
  are told from their middles' distance, so only the tiles the edge crosses are worked out
  pixel by pixel.
- **Combining** soft masks: *add* keeps the greater level, *intersect* the lesser, and
  *subtract* the lesser of the level before and the opposite of the new one; so adding a
  selection to itself changes nothing.
- **The outline** (the marching ants' path) runs along the pixels' edges, round those at the
  threshold or above, as Photoshop's and GIMP's do: at high zoom, where pixels are sharp
  squares, it follows them. Pixels meeting only at a corner have lines of their own. It is
  worked out where tiles differ and within those with levels of their own, an edge along
  tiles of one level taken whole, so it costs its length, not the area it goes round.
- `.opal` files keep what is selected, steps and all, as the selections saved in the image
  are kept (*Saved selections*; *Native file format*, version 10), so that an image opened
  again is selected as it was saved: its steps in the selection panel and the `selection`
  query, its box, its marching ants, a step changed or added as before. It is part of the
  state the image opens in (undo goes no further back). What Reselect would bring back is not
  kept (it belongs to the history, which files do not keep), nor what a dialog still open
  shows (a modifier's preview: see *Native file format*). Selecting is a change to save once
  the image has a file to keep it in; an image made or imported, without one, has none to lose
  (see *Native file format*, unsaved changes).

### Commands

On the Select tab (and for scripts, by the same names):

- **Select All** (Ctrl+A) selects the canvas, as Photoshop's does: what lies past it is
  not selected. **Deselect** (Ctrl+D), or a click with the Select tool. **Reselect**
  (Ctrl+Shift+D) brings back what either last took away in the image, steps and all
  (`Document::deselected`: kept with each history state, its masks counted in history's
  memory, not saved). It is not worked out again as the image is turned, flipped, resized or
  cropped: it keeps how (`Deselected::since`), and Reselect carries it so once, off the
  interface thread, memory measured as it goes. **Invert Selection**
  (Ctrl+Shift+I): a partly selected pixel becomes as selected as it was not, and what lies
  past the canvas becomes selected. Each is a history state.
- **Select Layer's Pixels** selects the active layer's pixels, each as much as it is opaque
  (a pixel half transparent selected half), as the layer holds them, whatever its opacity
  and visibility (`Mask::of_opacity`), past the canvas too. Ctrl+click on a layer's
  thumbnail does the same for that layer, Ctrl+Shift adding it to what is selected,
  Ctrl+Alt taking it away, Ctrl+Shift+Alt keeping only what is in both (the row takes the
  click and tells it apart, so that the thumbnail's other clicks are the row's: a
  right-click's menu, a double-click's rename). It is a step of the
  recipe, a mask step combined as a shape is (a mask step combines as its `combine` says;
  one replacing is what a carried selection becomes; with nothing selected, as a shape's,
  `selection::with_maker`); worked out off the interface thread (*Edits that take long*),
  the memory of the mask's levels asked for as it is made, each tile's as it keeps it (a tile
  of one level, opaque or transparent, takes none: `Mask::of_opacity_within`, as the modifiers
  ask, see *Feather*). One that would select nothing (an empty layer, or nothing left once
  combined) is refused, saying so, and what was selected stays.
- **Clear** (Delete) erases what is selected on the selected layers, as much of each pixel
  as it is selected; inside a selected group, on the layers shown (a hidden one is left as it
  is). It is refused, saying why, when a selected layer or group, or a group one is in, is
  hidden, when a layer it would clear, or a group that layer is in, is locked, and on a layer holding a placed image,
  whose pixels are its own, drawn through its transform (rasterize it first).
- **Copy** and **Copy Merged** copy within the selection; **Cut** (Ctrl+X, on the Home tab
  too) copies, then clears what it copied: within the canvas, so that what lies past it,
  which a copy leaves out, stays. The copy reaches the clipboard off the interface thread,
  after the clearing; should it not get there, the clearing is taken back, gone from history
  as though never made (`History::take_back`: undone first if it is the current state, and
  dropped if it was undone meanwhile, so that no redo cuts without the copy), or, if
  something was made from it since (or a script's run it was part of was joined into one
  state), the user is told to undo it.
- **Layer via Copy** (Ctrl+J; on the Layer tab too) and **Layer via Cut** (Ctrl+Shift+J):
  what Copy would take from the selected layers, as much of each pixel as it is selected,
  but past the canvas too, on a new layer just above the topmost of them (above a locked
  group it is in, as new layers go), named for it and selected; Layer via Cut then erases
  it, as Clear does (refused as Clear is). One history state, worked out off the interface
  thread (*Edits that take long*). With nothing selected, Layer via Copy duplicates the
  layers, as Ctrl+J does in Photoshop (Duplicate Layer keeps its button, without a key).
- **Crop to Selection** makes the canvas the rectangle round the selection (refused for one
  that reaches past every edge).
- **Rotate**, **Flip**, **Resize Image** and the Crop tool's straightening (Straighten's too,
  see *Measuring*) carry what is selected with the layers (`Selection::transformed`). Its shapes are carried exactly, so a
  rectangle on the grid turned a quarter is one on the grid again; a turned rectangle
  stretched along another way, no longer a rectangle, cannot be, so the selection up to it
  becomes a *mask* step: its mask, carried pixel by pixel (exactly through quarter turns and
  flips, read between pixels otherwise), the steps after it carried as before. A mask step
  is told (to scripts) without its mask, and so is never read back as one.
- The `selection` query tells a script the rectangle round what is selected (or that
  nothing is, or that it is unbounded) and the steps that made it, positions counted from the
  canvas's corner as everywhere in the API; Select All, Deselect and Invert Selection answer
  with the same.
- The canvas shows the outline as marching ants: white, with black dashes moving along it a
  step every 100 ms, drawn through the middles of the screen's pixels so that they stay
  sharp. They march only while some of the outline is in view and the window has the focus,
  as each step is a frame of the whole window. The outline is worked out once a selection,
  and kept with a weak reference to its mask, so that it keeps alive no mask history has let
  go; it goes once nothing is selected.

### The Select tool

The Select tool (M) draws rectangles and ellipses, its variants (`select_tool.rs`). A drag
selects the shape from where it began to where it ends, both on the pixels' corners nearest
the pointer, so its edges fall on whole pixels; while it goes on, the shape shows as marching
ants. How it combines with what is selected is the tool's *Combine* setting (replace by
default), or the keys held as it begins: Shift adds, Alt takes away, both keep what is in
both. Shift pressed once it has begun makes it a square or a circle, and Alt draws it from
its middle (the keys held from its beginning count only once let go and pressed again). Esc
gives a drag up, as does showing another image before it is let go; a click with no keys
held selects nothing, and a drag that would change nothing (taking away with nothing
selected) makes no history state. *Smooth edges* (on by default)
selects a pixel the edge crosses as much as the shape covers it. Each selection is a history
state, *Rectangle selection* or *Ellipse selection*. The corner dragged snaps as the
transform box does (*Paste and transform*, Snapping), before it goes to the nearest pixel
corner: to the canvas's, every visible layer's (the active one's too, so that a selection
can be drawn exactly to a pasted image's edges) and the selection's edges and centers; a
square's corner where its diagonal crosses a line; never where that would squash the shape,
as a box is not (a drag begun on a line is not held there). Ctrl toggles
snapping while drawing, as Alt draws from the middle.

**Single row and single column**, its other two variants, select a line of pixels a pixel
thin, the canvas across (or down): the one under the pointer, not the nearest corner, and
the nearest within the canvas when the pointer is past it. A click is enough; while the
button is held it follows the pointer, as marching ants, and the line it is let go on is
selected (*Single row selection*, *Single column selection*), combined as a shape's drag
is. Each is a rectangle step, so the box below edits it once a rectangle or an ellipse is
chosen again, and `select_rectangle` with a `height` (or `width`) of 1 selects one from a
script; while a row or column is chosen the box is not shown, since round a line a pixel
thin it would catch the presses meant for the next one. They do not snap: they take the row
of pixels under the pointer, and a line between two rows would make the one beside an edge
hard to pick.

**Its box.** The selection's last step, when it is a shape, has a box round it (`edit_box`,
shared with the Crop tool; an ellipse's is the rectangle round it, turned with it). Where a
drag would replace what is selected (no key held, *Combine* replace), a drag from inside it
moves the shape, from a handle sizes it (the opposite corner or side staying; Shift keeps its
proportions; the handle moves as far as the pointer, wherever near it it was grabbed, as the
crop box's do), and from just outside a corner turns it; upright, a side dragged goes to the
nearest pixel edge (the others stay where they are), and a move puts its corner on a pixel's
corner, keeping its size as it is. It snaps as the transform box does (*Paste and
transform*, Snapping), before going on the pixels: moved, by its edges and center (the
rectangle's round it, turned); sized, by the corner or side dragged, a corner keeping the
proportions along the line from the corner held; to the canvas, the visible layers, and the
box round what the steps before it select (not the whole selection's, which moves with it).
Alt toggles snapping. Elsewhere, or where a drag would combine a new shape with
what is selected, a drag draws one as above, and the pointer says so. A drag edits that step in place, the steps
before it kept as they were worked out (a selection keeps the mask its steps but the last
make, which its own mask was worked out from), as one history state: *Move selection*,
*Resize selection* or *Rotate selection* (none, if it comes back to where it began); Esc
gives it up, as does its image not being drawn (shown in no pane) before it is let go
(`AppState::leave_undrawn`, which also drops that image's overlay textures). An edit that
leaves nothing selected keeps its steps while it goes on, so that the box stays to be put
right; once done, nothing is selected. The numbers button under the box
shows its exact position, size and angle beside it (`box_fields::selection`), as the
transform and crop boxes' do; what is typed edits the step at once, as one pending edit,
*Edit selection*, until something else is done. Scripts select shapes by the same numbers:
`select_rectangle` and `select_ellipse`, the canvas's box unless told otherwise, with
`combine` and `smooth`, and the box's `x`, `y`, `width`, `height`, `angle`, `anchor`,
`from_layer` and `from_anchor`, which take expressions.

### Saved selections

**Save Selection** (Select › Saved) keeps what is selected under a name in the image
(`Document::saved`, in the order first saved), steps and all, as a history state: what is
selected once an edit in progress (a transform box) is applied, read as the state is made. A
name taken already replaces the selection saved under it, the dialog saying so; names are
told apart without the spaces round them and without regard to case
(`SavedSelection::named`), and one that is empty is refused where it would be kept, whatever
asked. The name offered is the first free "Selection N".
**Load Selection** selects one again: in place of what is selected (its steps come back, to
change in the selection panel), added to it, taken away from it, or keeping what is in both
(a mask step of its own, `MaskOf::Saved`); inverted first, if asked; as a history state,
worked out off the interface thread, memory measured as it goes; refused, saying why, if it
would leave nothing selected. A saved selection is a `KeptSelection`, as what Deselect took
away is: turning, flipping, resizing or cropping the image adds to how it has changed since
(`since`), and loading it carries it so, once. The selection panel lists the saved ones above
the steps, each with buttons to load it (in place of what is selected) and to delete it
(*Delete saved selection*). History counts their masks; they are part of what a file saves,
so saving or deleting one makes the image unsaved. Files keep them (*Native file format*,
version 3): each one's recipe, the mask it comes to and the one its steps but the last come
to, if it has more than one (neither worked out again on opening, nor when its last shape's
box is first touched), and
how the image has changed since. Load Selection and Reselect bring a kept selection back the
same way (`select::brought_back`), refused if it selects nothing. Scripts: `save_selection(name)`, `load_selection(name,
combine, invert)`, `delete_saved_selection(name)`, and the `saved_selections` query (each
one's name, the rectangle round what it selects, carried as the image has changed since, its
steps as saved, and `changed_since`).

### Transform Selection

Transform Selection (Select › Modify) puts the transform box (*Paste and transform*) round
what is selected, as a session of its own (`transform::Kind::Selection`): its frame the
rectangle round the selection; its handles, numbers, snapping (to all but the box round
the selection, which moves with it), Fit and Fill as for layers; no drawing method, since
nothing is drawn. Only the selection changes, not the pixels: it is
carried by the box's change as Rotate, Flip and Resize Image carry it
(`Selection::transformed`), its shapes exactly, its modifiers worked out again where they
are carried to, a step that cannot be carried becoming a mask carried pixel by pixel. While
the box is open, the marching ants go with it (the outline as it was, carried by the box's
change; the selection overlay, of the selection as it was, is not shown), and the selection
is worked out only once the box is applied: by Enter or the box's Apply, off the interface
thread (`AppState::commit_box`, an edit of `edits`), memory measured as it goes; by any
other change made meanwhile, which applies the box first (`DocState::commit_pending`), at
once. Either way it is one history state, *Transform selection*, unless the box is left where
it was; Esc gives it up. A selection reaching past every edge (inverted) has no box, and the
command says so. Scripts: `transform_selection`, with the transform box's numbers (`x`, `y`,
`width`, `height`, `angle`, `fit`, `anchor`, `from_layer`, `from_anchor`), answering with
what is selected then.

### The recipe

A selection is kept as an ordered list of steps, not only as its final mask:

- **Makers** produce a mask and combine with the steps before them by *add*, *subtract*,
  *intersect* or *replace*: outline, rectangle, ellipse, AI object, paint-the-area, color
  range, magic wand, painting on the mask.
- **Modifiers** change the mask so far: feather, grow/shrink, smooth, invert, refine edge.

The **selection panel** (a tab beside Layers; `selection_panel`) lists the steps of the active
image's selection, in the order they were taken, each with what it does in a few words, its
lengths in the user's unit, a shape placed by its top-left corner (turned with it) from the
canvas's corner, as its box's numbers place it ("Rectangle 100 × 70 px at 100 px, 50 px",
"Grown by 5 px, square corners", "A layer's pixels", "The steps before, carried pixel by
pixel": a mask step says which it is, `MaskOf`). A modifier's button opens its dialog on it,
which shows what the selection then comes to with that step changed, as it does when adding
one (`Modifying::at`): the steps before it worked out once, by the first preview that needs
them, and kept for the rest; the steps after it added again; a step set back to what it was
shows the selection as it is, without working anything out. A maker's menu changes how it
combines; each step's button takes it away. Each is one history state (*Change selection
step*, *Remove selection step*), the selection worked out again off the interface thread
(`AppState::rework_selection`, an edit of `edits`, memory measured as it goes); coming to
nothing, what was selected is kept for Reselect, as Deselect keeps it. A step made to replace
what was before it leaves the earlier ones out, as one made so would; one that leaves the
selection as it is (a grow by nothing) is no step, as when it is added. While a box is open
on the image, the panel's buttons wait for it (greyed, saying why), as the modifier commands
do: changing the steps would apply the box under the user. Scripts: `edit_selection_step` (a step by its number among the `selection` query's
steps, and the settings of its kind: a maker's `combine`; a grow's `by` and `corners`; a
feather's `width`, `side`, `falloff`; a smooth's `radius`; a border's `width`, `side`; others
refused) and `remove_selection_step`, answering with what is selected then. Outlines are to be
stored as Bézier curves; makers that produce pixels (AI, color range, painted masks) store
their settings and their resulting mask. AI steps cache their result and rerun only when
their own inputs change. Users who never open the panel just make selections as usual.

The makers that look at the whole picture (Select Subject, color range) work within a
selection that exists (intersect); AI selection inside a selection runs the model on that
crop. Those clicked (the AI Object tool, the Magic Wand) and the shape makers (rectangle,
ellipse, outline) combine as their mode says, replacing it by default.

### Feather

The feather setting is the width of the falloff zone; it can fall inward, outward or be
centered on the outline. The shape of the falloff is a curve (Gaussian by default; linear and
custom curves are options). It is a recipe step, so it stays adjustable. Grow/shrink has an
adjustable shape (round, square, diamond).

Both are built (`opal_core::modify`, `Step::Grow`, `Step::Feather`), from each pixel's distance
to the outline: measured from where the outline crosses between pixels, read between their
levels so that a smooth edge stays smooth (a smooth circle grown is the larger circle to
within a tenth of a pixel), spread to every pixel by Danielsson's sweeps, in the measure the
shape asks for (round: straight across; square: the farther of across and down; diamond:
across and down together; a sharp edge's corners exactly), and only in a band of tiles
round the outline, each side as far as the levels vary there (grown by 900, 900 pixels out
but only beside the outline in, where every pixel stays selected), found run by run, in time
with the outline's length (a tile wholly on one side of half is none of it), worked out in
blocks of tiles, a window each (the block and the band round it), of the size that should
take the least time for the tiles to work out (larger blocks repeat less of their margin, but
fewer fit at once, and may cover more far from the outline), by as many workers as their
windows fit in half a gigabyte (and no more than it has blocks), the other threads left free.
The memory it takes is asked for as it goes (`modify::Bounds`, which also stop it when it is
not wanted): the windows before it begins (given back once it is done, so that the next step
of a recipe may have them), then each block's tiles as they are kept, at the size they take (a
row of levels a tile, for a straight edge; what alike tiles side by side save, once kept as
one, given back), against what was free when it began, measured on its own thread
(`memory::Admission`). A modifier's mask that goes once the next is made (a
pass of Smooth, a step of a recipe worked out again but the last two, whose masks a selection
keeps) gives back what it took. Refused, it stops: the dialog says why, a script's call is
refused, and Rotate, Flip or Resize Image working a carried recipe out again fail, saying
why.
Distances go to 1000 pixels at most (`modify::MAX_DISTANCE`).
Two more modifiers are built the same way. **Smooth** (a radius) closes the outline (grown,
then shrunk back), so that pinholes and notches narrower than twice the radius fill and inward
corners round, then opens it (shrunk, then grown back), so that specks and spurs as thin go
and outward corners round: four passes of exact distances, round, each within the radius (the
two shrinks, one twice as far, would need a band and windows twice as wide, which costs more
than the pass it saves). **Border** (a width; inward,
outward or centered) selects the band of that width along the outline in place of what was
selected, each pixel as much as it lies in the band, in one pass.
They work from the outline, where pixels are half selected, so a soft selection grown or
feathered loses its own softness; growing by nothing, or a feather or smoothing of no width,
is no step.
On the Select tab, *Grow or Shrink*, *Feather*, *Smooth* and *Border* open dialogs (refused
while a box is open) that show what they make on their own image (a pending edit, *Grow
selection*, *Shrink selection*, *Feather selection*, *Smooth selection* or *Border selection*,
a preview, `Pending::preview`: no unsaved change until OK keeps it, and left pending by a
save, which keeps the selection as it was before the dialog),
worked out off the interface thread as the numbers are set (lengths in that image's
resolution), the first included, the image showing the last done meanwhile. The jobs run one
at a time on a thread with a pool of threads of their own (`background::LatestJob`), so they
neither wait behind saves and exports nor keep them waiting; a job set while another runs
replaces any waiting, and work a later setting makes needless stops before it begins or
between blocks. Each job tells its end on a channel, whatever came of it. OK keeps what is
shown once it is what the step set makes: while that is worked out, the dialog waits, saying
so (only Cancel can be pressed), the interface going on. A step that could not be worked out
(not memory enough, or a failure) shows the selection as it was, the dialog saying why, and
OK keeps nothing until another is set. A save applies an open box. Scripts call `grow_selection` (`by`, `corners`) and
`feather_selection` (`width`, `side`, `falloff`), the names the recipe gives them. Rotate,
Flip and Resize Image carry them when they scale every length alike, their distances
scaled, up to the farthest a step may reach; square and diamond corners, measured along the
pixel grid, only by quarter turns and flips. Otherwise the selection up to them is taken as
its mask.

A feather's falloff may be a curve of the user's own (`Falloff::Custom`): *Custom curve* in
the Feather dialog's menu shows the curve editor, starting as the curve last drawn in a
Feather dialog this session (so that Gaussian or Linear chosen to compare loses nothing),
else as the shape chosen before it (`Falloff::curve`: Linear's straight line, the Gaussian's
through six points of it); x runs across the falloff from its outer edge to its inner, y is
how selected a pixel there is. It need not reach 0 or 1 at its ends: what lies beyond the
falloff, inside or out, is as selected as its end there says, far off too, and the dialog
says so when an end is not (a pixel's slip would otherwise select the whole plane faintly,
unseen). The selection panel's button opens it as it was, to change. Its curve is prepared
once for a feather (`curve::Sampler`), not at each pixel. Scripts give it as
`{"custom": {"points": [[x, y], …]}}` (`interpolation` "linear", "smooth" or "spline", either
case, smooth if not given), as the `selection` query tells it. A curve that wraps round, or
with a key not a curve's, is refused, by a call or in a file; one that would be made other
than given (a point outside 0 to 1, or nearer the next than the gap points keep), by a call.
Its points need no cap: a curve keeps them at least a thousandth apart across.

### The outline tool

Freehand, anchor-and-curve, polygon and edge-snapping selection are one tool whose segments
differ by gesture:

- drag: freehand segment
- click: anchor (straight segment)
- drag from an anchor: curve
- hold a key: segments snap to edges (live-wire / Intelligent Scissors: a shortest-path
  search over an edge-cost map computed in OKLab). Controls: snap radius and edge
  sensitivity. Advanced: contrast thresholds per channel in a chosen color model, and the
  weights of the edge-cost terms (edge strength, zero crossings, edge direction).

The snapped segment is previewed live before it is committed; Backspace removes the last
anchor.

**Built so far** (`outline_tool`, the Outline tool, L): a drag draws a loop freehand (a point
kept every 2 screen points), closed and selected once the button is let go. A click begins
one point by point instead: each click a point joined to the last by a straight side; a drag
from the last point (within 7 screen points) pulls the side to it into a cubic curve, smooth
through the point, the handle pulled carried on to the next side; a drag elsewhere draws a
freehand stretch. Enter, a double-click, or a click on the first point (marked) closes it;
Backspace takes the last point back (all of them, and it is given up), ending a pull or
stretch under way, the point now last giving again the handle it gave; Esc gives it up, as
do changing tool, a box opening, an edit beginning on the image, or the image no longer
drawn, but not Space held to scroll the view, while which it waits; Ctrl+click picks a layer
and adds no point. While one is drawn it takes Enter, Esc and Backspace before any command
(Backspace is not Clear then). It holds at most a million points, as a file's may. Keys held as it begins combine
it as the Select tool's shapes do (or the tool's *Combine*); *Smooth edges* (on by default).
It shows as marching ants, closed back to its first point, with the side to the pointer that
a click would add (a curve, after a handle was pulled). It
is a recipe step of its own (`Step::Outline`, an `outline::Outline`: a start and its line
and curve segments; *Outline selection*), carried exactly by any transform (its points
carried), its combine changed in the selection panel ("Outline of N points").

**Editing an outline** (`outline_tool::edit`): while the tool is chosen and none is being drawn,
the selection's last step, if it is an outline, is edited as it stands: its points shown as
squares, those picked filled and their handles drawn out of them. A click on a point picks it
(Shift adds it to those picked, or takes it out); a drag from a point moves it with the
others picked; a drag from a picked point's handle bends its sides, the other handle turning
to stay in line (keeping its length, or mirrored, as the point is joined), or with Alt alone,
the point made a corner; a drag from a side bends it (a curve, its ends staying, the handles
sharing the move as much as each pulls the point held; a straight side moves with its two
ends); a click on a side adds a point there, splitting it exactly; Alt+click takes a point
away (its sides made one, a curve if either was); a double-click on the point the click
before picked makes it smooth (its handles in line, pulled out a third of the way to its
neighbors where it had none) or, if smooth, a corner (its handles taken back in); Alt+drag
from a point moves the whole outline. A press is on the point or picked point's handle
nearest it (on the point, where a handle lies on it); on a side, only when a new outline would
not combine with what is selected (with Shift or Alt held, or the tool's *Combine* not
Replace, a press on a side begins another outline, as one away from it does, as the Select
tool's box gives way). Delete or Backspace takes the points picked away, Esc lets go of them,
before any command (Delete is not Clear then), but not while a box is open on the selection
(whose keys they are) or a drag on the outline is under way (whose Esc gives it up); the
buttons do nothing then either. A click away from it lets go of them too, beginning nothing
(with none picked, it begins another outline). An
outline left with fewer than three points goes, and what the steps before it selected is
selected. Tool settings shows its points, how many are picked, and buttons for them: Smooth,
Sharp, Delete, All. Each edit is a history state (a drag, *Edit outline*, pending while it
goes, as a box's; *Add point*, *Delete points*, *Smooth points*, *Sharp points*), the
selection worked out again within the memory free. Whatever the tool is doing (an outline
being drawn, a drag on the outline or its symmetry, a redrawing) is given up, its pending
state discarded, when another tool is chosen, a box opens, or an edit begins on the image
(`outline_tool::give_up`). An image not drawn (shown in no pane: another tab brought in front
of it, by the user or the program) gives up what a button held on it is doing, as the Select
tool's drag is: a drag, an outline drawn freehand, the drag of one drawn point by point; the
points of one drawn point by point are kept, to be gone on with once it is shown again
(`outline_tool::leave`). An outline being drawn is kept in the image's coordinates as they
were when its points were put down (`Outlining::carried`, the image's `Document::carried`),
and carried before each frame by what has turned, flipped or resized the image since (a
script's call, an edit made while another image was in front), or back by what of that was
undone, so that it stays round what it was drawn round, as a measure and the color samplers
do (`AppState::carry_outlines`); one with a symmetry the change does not keep (a stretch one
way more than the other) is given up. The symmetry new outlines are drawn with is carried
too (`DocState::symmetry_center`, `symmetry_angle`, in the coordinates of
`symmetry_carried`): its center, once moved, and its axis go with the image (`Symmetry::moved_by`), rounded to a
billionth so that a change undone leaves them as they were; the canvas's middle stays the
middle. The points picked are kept with the
selection they were picked on (by a weak pointer, compared by address), and none are once it
is another (after an undo, say); a drag keeps those it began with while the selection it makes
changes. An outline whose last point lies on its first keeps that point (its side back to the
start then a segment of its own).
How the line goes through each point is kept with the outline (`outline::Join`: sharp,
smooth or symmetric, told from the handles where an outline keeps none), and goes with it
through transforms and files; the edits are made on the outline seen as its points going
round (`Ring`), the side back to its start kept as a segment only when it is a curve.

Scripts:
`select_outline(points | outline, combine, smooth)`: points `[x, y]` from the canvas's corner
(as far as a box's may be put, 1e7 pixels; three to a million of them) joined by straight
sides, or an outline in the form the `selection` query tells an outline step (its start, its
segments, lines and curves, and, if given, a join for each point), whatever was told given
back as it was; `edit_selection_step(index, outline=…)` puts another outline in an outline
step's place, its smoothing kept unless it says, as the tool's editing does (any outline step,
not only the last).

**What an outline selects** (`outline::Filled`): what it encloses by the nonzero rule (a loop
crossing itself selects each lobe; loops one inside another going the same way select all of
them), curves flattened to within 0.05 pixels (four million points at most for all its
curves, fewer for each in proportion past that). Its mask is made a row of tiles at a time
(`Coverage::row`): the tiles its edges pass through are worked out, and those between them,
wholly in or out, are told by the winding at their middles, so that the work follows the
outline's length, not the area it encloses. Smooth, each pixel as much as the polygon covers
it, exactly, however it crosses itself or nests (`Coverage::tile`): each row of pixels is cut
where the edges reaching into it begin, end or cross (those wholly left of the tile counted
only as the winding at its left side, which changes where they end), and between the cuts,
the edges taken left to right as they lie at its middle, each stretch the outline goes round
(from where the winding leaves 0 to where it comes back) adds the area it covers along the
row's cells, a running sum along the row giving each pixel's share. Sharp, each pixel by whether its middle is
enclosed, counting the edges crossing its row.
Edge snapping (live-wire) comes with milestone 8.

### Reshaping an outline

- **Right-drag** starting on the outline the outline tool edits redraws part of it, freehand.
  While dragging, the stretch about to be replaced is shown in red with the new line drawn in
  (worked out again only as the line grows or Tab is pressed). On a symmetric outline it may
  be drawn on any copy (`Symmetry::maps`, what carries the slice to each): the press finds
  the nearest place on any of them, and the line, carried back from that copy, redraws the
  slice as it lies there, every copy following.
- The two ends of the new line split the closed outline into two stretches. The one nearer
  the new line is replaced (`Ring::nearness`: the mean distance of the line's points, 64 at
  most evenly spaced along it, from each stretch, sampled); **Tab**, pressed before
  releasing, flips to the other. Tab is taken out of the frame's input before egui sees it
  (`outline_tool::take_reshape_keys`, from the app's `raw_input_hook`), since egui would move
  the keyboard focus to a widget. On a symmetric slice still open, what lies between the ends
  is replaced, the ends kept; one going round (its end on its start) is redrawn as a closed
  outline is, and goes round still.
- The line's ends cut the outline where they land, exactly (curves split, `Ring::cut`); the
  line replaces what lay between as straight sides, its points as the freehand outline's are
  kept (one every 2 screen points), the points cut at made corners, the outline's other
  joins, its smoothing and its symmetry kept (`Outline::reshaping`). The result is a history
  state, *Reshape outline*, the selection worked out again within the memory free as an
  edit's is.
- Where it is let go ends the line too (the last move and the release may come in one
  frame). Releasing far from the outline (the status bar says to let go on it), Esc, choosing
  another tool, or the selection changing meanwhile (an undo, a Deselect: the redrawing keeps
  the selection it began on weakly, compared by address, as the picked points do) cancels, as
  does a result larger than an outline may be (`Outline::refused`; said). One that selects
  nothing is said so, as a new outline's is (`DocState::select_made`). How
  near counts as "on the outline" is the tool's *Reach* setting (`outline.near`, 3 to 20
  screen points, 7 by default), which is also how near a press must be to a point, handle,
  side or the symmetry's handles. A right-click without a drag still opens the context menu.
  **R + left-drag** does the same as right-drag, for touchpads. While it is under way, keys
  that would change the image do nothing (*Keys during a drag*), Delete among them.
- Points of the outline can also be dragged directly.

### AI object and paint-the-area selection

One tool; its prompts are include/exclude clicks, a box, a "somewhere in here" brush and a
"definitely in" brush (everything else counts as out, which forms a trimap), and a **Select
subject** button that needs no prompt at all. The pipeline:

1. Segmentation: for Select subject, **BiRefNet** (MIT), which finds the main subject on its
   own; for prompts, **SAM 2.1** (Apache-2.0), whose image encoder runs once per image and
   whose prompt decoder then answers each click at interactive speed. SAM 3 (Meta's own
   SAM License, which adds text prompts such as "the dog") as an optional download.
2. Matting in a band around the edge (for hair and fur), with **ViTMatte** (MIT).
3. Color decontamination, which removes background color showing through semi-transparent
   pixels.

Adjustable: the clicks and brushes, the model and its size (SAM 2.1 tiny to large, BiRefNet
general, portrait or high-resolution), mask threshold, edge-band width, decontamination
strength, and a hard-edge toggle.

All models run locally through ONNX Runtime (DirectML on Windows, so on the GPU; the CPU as
fallback). None is bundled: each is downloaded on first use, after saying what it is, how
large it is and what its license says, and Preferences › AI models lists them with their
sizes and can delete them. The licenses were checked (November 2026): SAM 2.1 Apache-2.0,
BiRefNet MIT, ViTMatte MIT, LaMa Apache-2.0; the training data of ViTMatte and LaMa carries
its own terms, which the model manager shows.

Models whose terms allow only non-commercial use are offered too where they may do better:
BRIA's RMBG-2.0 for Select subject, marked so wherever it is offered (its license, and
*(non-commercial)* where it is chosen). Their terms bind whoever uses them, not only the
project, so a model that allows commercial use stays the default for each task (a test holds
the catalog to it), and someone editing a client's photographs is never caught out: choosing
such a model is the user's own act (Preferences › AI models), never the editor's. RMBG-2.0 is
gated, too: Hugging Face gives it only to an account that has accepted BRIA's terms, so it is
downloaded with a token of the user's own (*The Hugging Face token*, under *Select
Subject*).

### Models

The models, and what runs them, are the crate `opal-ai`, which knows nothing of images or
documents: the app gives it pictures and takes back what a model found.

- **The runtime** is ONNX Runtime 1.28 through `ort` 2.0.0-rc.13, linked into the program:
  pyke's builds of it, downloaded as the crate is built (attested builds; see `ort`'s
  *Prebuilt binaries*), which ask for a processor of x86-64-v3 (Intel's since 2013, any
  Ryzen): the editor as a whole does not start on an older one. That was weighed in December
  2026 against loading Microsoft's own `onnxruntime.dll` when a model first runs (it chooses
  its processor code as it runs, but is an older runtime, and 20 MB more to ship or
  download), and kept. On Windows its DirectML provider runs a model on the graphics card DirectML
  prefers for speed (`PerformancePreference::HighPerformance`: on a computer with an
  integrated GPU beside a card, the card, which DirectML's adapter 0 is not). `DirectML.dll`
  is an import loaded only when first used, so the program starts without it, and it is not
  shipped: Windows carries its own (1.15.6 on Windows 11 in December 2026, newer than the
  1.15.4 `ort` would copy), and Microsoft's redistributable is under Microsoft's own terms,
  not a free license, beside a program under the GPL. A model the card cannot take, or an
  older Windows whose DirectML is too old, runs on the processor, which is said
  (`runtime::load`); so does a run on the card that fails (a card short of memory, or reset),
  tried once more on the processor (`ai::run_model`). The releases carry ONNX Runtime's
  license and third-party notices (`assets/licenses`), as it is linked into the program.
- **Memory:** sessions plan no memory pattern and the processor's provider has no arena, so
  that what a run takes is given back once it ends. With them, BiRefNet held 17 GB once run
  on the processor (12 GB of it in memory); without, it takes 6.7 GB at most there (lite,
  6.2 GB) and keeps 0.7 GB loaded, at a fifth slower. On the card it takes 1 GB of the
  system's memory at most (lite, 0.6 GB), but DirectML's buffers on the card are charged to
  the editor's committed memory too (about 12 GB while it is loaded, whatever the options),
  so a model loaded is let go of once it has
  not run for three minutes (`ai::KEEP_LOADED`). Each model's figures are in the catalog
  (`Memory`), a tenth added to what `cargo run --release -p opal-ai --example
  measure_subject -- <model> <cpu|gpu>` measures (the most in use, and committed, while it
  loads and runs twice).
- **Speed**, measured in December 2026 on an RTX 4090 through DirectML and a Ryzen 9 9950X's
  sixteen cores: BiRefNet general (fp16, 1024²), loading 3.3 s on the card and 3.7 s on the
  processor, a run 0.1 to 0.6 s on the card (the first the slowest) and 9 s on the processor;
  BiRefNet lite, loading 2.4 s and 2.7 s, a run 0.1 to 0.45 s and 5 s. (CUDA would be faster still, but would ask the
  user to install NVIDIA's toolkit.)
- **The catalog** (`catalog`): each model a list of files, each pinned: its address at a
  fixed commit, its size and its hash (`Hash`): its SHA-256, or, for a gated model's file,
  the git object id of the Git LFS pointer that stands for it at that commit, which Hugging
  Face shows anyone while it shows the SHA-256 only to those let in. The pointer names the
  file's SHA-256 and size, so the file is checked by it as surely (`fetch::lfs_pointer_id`
  makes the pointer of what came, and its id). With each model: what its license allows (its
  name, in a few words, whether commercial use, and where its text is), where the model comes
  from, what it gives for each pixel (`Output`: logits, or likelihoods), and, if it is gated,
  the page where the user is let in. Each task's default comes first, and allows commercial
  use. The exports are fp16 (half the download, faster on the card, and the processor runs
  them as well); but RMBG-2.0's is fp32, its fp16 export being reported not to load.
- **Fetching** (`fetch`): to the file's place with `.part` after its name, hashed as it
  comes; stopped or cut off, what came is kept, and the next download asks for the rest
  (`Range`), from the start again if the server gives the whole; put in place only once whole
  and its hash right, a wrong size or hash throwing it away. What the server answers is used
  only if it says it is what was asked for: the rest from where it was asked (its
  `Content-Range`), or the whole (its `Content-Length` the file's, said when what came before
  would be begun again), so that a proxy's page in its place never takes the place of what
  came. A server silent for a minute
  (`fetch::STALL`: to connect, to answer, or between pieces) is given up on as a connection
  cut off is, since a connection gone quiet never ends of itself. A gated model's files are
  asked for with the user's token (`Authorization: Bearer`): kept across a redirection within
  the host, dropped for one to another (`RedirectAuthHeaders::SameHost`; Hugging Face's
  content servers take signed addresses), so that it goes to Hugging Face alone. A refusal
  (401: no token, or one not accepted; 403: not let in) is `NotAllowed`, read rather than
  taken as an error: its status, what the server said of why (Hugging Face's
  `X-Error-Message`), and whether the host asked refused, or one a redirection led to (a
  content server or a proxy, sent no token); the app turns it into what to do. With `ureq` and the operating system's TLS (its certificates, and a
  proxy's that it trusts), as `OpalStudio/<version>`.
- **The store** (`store`): the models folder, which the app chooses; a model is there once
  its files are (how much a download left, `begun`, counts nothing then), and taking it away
  takes what a download of it left too. A model of several
  files keeps them in a folder of its own, each named as the file it is downloaded from (a
  graph names the file its weights are in). A download fetches its files one after another,
  those there already (whole and checked) not again.
- **Pictures** (`picture`): what a model is given, the picture (sRGB) stretched to its square
  (a triangle filter), normalized by ImageNet's means and deviations; and a square of values
  read between its points (each at its square's middle, held past the outer ones).
- **Select Subject** (`subject`): BiRefNet (or RMBG-2.0, BRIA's BiRefNet trained anew), given
  the picture at 1024 × 1024; its one output says for each pixel how likely it is to be the
  subject's: a logit, which the logistic function makes that (BiRefNet's), or that already
  (RMBG-2.0's, held within 0 to 1). `Found::at` reads that between the pixels for any point of the picture. A run
  is stopped as it goes once asked to (`runtime::stoppable`: ONNX Runtime's
  `RunOptions::terminate`, from a watch of its own that looks before the run begins and every
  20 ms after, woken as soon as the run ends), so that cancelling Select Subject does not wait
  out the model.
- **AI Object** (`object`): SAM 2.1, two graphs (onnx-community's fp16 exports, each with
  its weights in a file beside it). The image encoder runs once for a picture (at 1024 ×
  1024): `encode` keeps its three outputs (16 MB), the `Embedding`. The prompt decoder then
  answers what is pointed at (`Prompt`: points, each in the object or not, and a box, in the
  picture from 0 to 1, given to it in the square's pixels; none of either an empty tensor):
  of the three masks it gives (logits at 256 × 256), `decode` keeps the one it scores best.
  `Found::coverage` says how much of a pixel of the picture is in the object: where the edge
  (the logit's 0, read between the mask's points) crosses it, from the logit at its middle
  and how fast it changes across it, so the edge is smooth, a pixel wide, however far the mask
  is stretched. Measured on the dog photograph (December 2026, RTX 4090 and Ryzen 9 9950X):
  on the card every size encodes in 60 to 80 ms (0.26 to 0.38 s the first time) and answers a
  point in 11 ms; on the processor, 1.7 s (tiny, small), 3.3 s (base+) and 6.4 s (large),
  answering in 73 ms; at most 0.5 GB in use on the card (1.4 to 2.4 GB committed), 0.8 to
  2.2 GB on the processor. fp32 encodes faster on the processor (0.85 s for tiny) but is twice
  the download; its masks and fp16's on the card are the same.
- **Tests** need no download: `tests/fixtures/subject-fixture.onnx` is a stand-in of 240
  bytes with BiRefNet's input and output, which finds white (made by `make_fixture.py`, with
  the onnx package); `object-encoder.onnx` and `object-decoder.onnx` stand in for SAM's two
  graphs, with their inputs and outputs (the decoder's weights in a file beside it, as SAM's
  are), finding what is brighter than mid grey whatever is pointed at, the second of its
  three masks scored best (made by `make_object_fixture.py`); fetching is tested against a
  server on a local port (a gated one too: the token asked with, 401 and 403 told apart, a
  redirection to another host not given it).
- **Measuring** a model: the examples `measure_subject` and `measure_object` load and run one
  as the editor does, saying how long each takes and the most memory in use and committed
  (`measure_object` writes the mask it found over the picture beside it, and the mask alone,
  too; it takes a box, `box=`, and a clean-up, `clean=`, beside the points).

### Select Subject

Select › Select Subject (keytip U) selects the main subject of what the image shows, soft at
its edges, as a step of the recipe (`Step::Mask`, `of: subject`, *The subject, found by a
model*), one history state, *Select subject*: an edit off the interface thread, which the
status bar shows under way and can cancel (`ai::run_subject`). With something selected, the
model looks within the selection's bounds and keeps only what is in both (as the makers that
look at the pixels do); else it looks at the whole canvas, and replaces. Scripts call
`select_subject` (`combine`; unless told, as the button chooses: keeping what is in both,
within the selection's bounds, when something is selected, else replacing; its help says
the model sees only those bounds then, at its full input size).

- **What the model sees:** what the layers show within the rectangle it looks at,
  composited a row of tiles at a time and averaged down in linear light to 2048 pixels on
  its longer side at most (`composite::downscaled`: a huge image is never composited whole),
  then over white, in sRGB (what is transparent shows as on a white page).
- **What it selects:** each pixel of the rectangle as likely as the model found its middle
  to be the subject's (`Found::at`, read between the model's 1024² levels;
  `Mask::of_levels_within`, its tiles kept as compactly as they may be, within the memory
  free), a likelihood nearer 0 or 1 than 1/256 taken as certain (`ai::SURE`: else a
  background found unlikely but not impossible would be selected faintly everywhere, the
  selection's bounds the whole rectangle). Nothing found, or nothing left in both, is refused
  ("found no subject", "Nothing would be left selected"), the selection kept.
- **Memory:** what the model takes to load and run (its catalog figure, where it will run;
  less what loading holds if it is loaded) and the picture must be free before it begins, or
  it is refused (`Measure::check`: checked, not set aside, since once the model has it the
  system counts it, and the mask made after would count it twice). Loaded on the processor
  though the card was asked for (the card did not take it), it runs only if the processor's
  figure is free too. Models run on the card on Windows only (`ai::on_card`); elsewhere every
  check is the processor's.
- **The model** is the one chosen in Preferences › AI models (*Select Subject's model*:
  BiRefNet, its lite version or its portrait one, or RMBG-2.0), run where *Run models on* says (the
  graphics card if it can, else the processor). It stays loaded once run (loading takes
  seconds), until it has not run for three minutes, another model or device is chosen, it is
  deleted, or the editor ends (let go of between runs only: a run holds it, and the interface
  only ever tries for it; deleted during a run, once it ends). Run on the processor though
  the card was asked for, the reason is said once (at the first run that succeeds). A frame is
  asked for when it is due to be let go of, as nothing else may draw one.
- **First use:** a model not downloaded is offered first, in a dialog that says what it is
  and what it is for, its size, what its license allows (a link to its text), where it will
  be kept and where it comes from; nothing is downloaded until the user agrees. The download
  runs on a thread of its own, shown in the status bar with how much has come and a way to
  stop it (what came is kept, and the next goes on from it; asked to stop, it says so until
  the piece of the file it waits for comes, and another download waits till then). Begun
  from the offer, it is watched in a window of its own too (`ai::Watch`): how much has come
  (a bar, and megabytes), how fast and about how long is left, Stop, and Hide (the status bar
  shows it still), counting what came before (a download gone on with) as there already;
  then, no download of it under way and the model in place, that it is downloaded and ready
  (and that Select Subject runs, if it waits to), till OK; not in place, the window goes (a
  message says why, unless it was stopped). Refused (a download stopped still ending), it is
  not watched. Once in
  place, Select Subject runs on the image it was chosen for, if still open, as soon as that
  image is free for it (`AppState::waits_for`, as a paste waits: no edit of it under way, no
  dialog open, no box opened since; and the pointer not held), with what is selected then;
  each image's in turn, if several wait. Asked for again while its model downloads (from the
  preferences, say), it waits for that download rather than offering it again (once for each
  image, however often asked). How a download ends is told to the user if they asked for it
  (from the preferences, Select Subject, or the AI Object tool's offer), whoever else did. A call is
  refused instead, saying how to download it: a script never downloads 490 MB unasked, but
  may ask for it (`download_model`, answered once the model is in place; `delete_model`;
  the `models` query lists them, as the preferences do).
- **Preferences › AI models** lists every model of the catalog: what it is for, its size,
  its license, what a gated one takes (its page, to be let in), and whether it is downloaded
  (to delete), begun (how much came, to go on with or delete) or not (to download: a gated
  one once a token is kept); where they are kept: `%LOCALAPPDATA%\Opal Studio\data\models`
  (`OPAL_STUDIO_MODELS` names another); and the user's Hugging Face token.
- **The Hugging Face token** (`secret`): a gated model is downloaded with a token of the
  user's Hugging Face account, once that account has accepted the model's terms on its page.
  The user pastes it in Preferences › AI models, or in the offer of such a model (whose
  Download keeps it first). It is kept by Windows, in Credential Manager (*Opal
  Studio/Hugging Face token*, persisted on this computer alone, not roaming), never in the
  preferences file nor anywhere else the editor writes, and never shown again: *Forget it*
  takes it away. It is read when such a download begins and sent to Hugging Face alone (see
  *Models*, *Fetching*), read once for a download (what is read is what is sent). Without
  one, the download is refused, saying what to do (accept the terms, make a token of the Read
  type, keep it). Refused by Hugging Face itself, its own words are shown: a token not
  accepted (401) is forgotten, if it is still the one kept (another may have been kept while
  the download was out), so that another can be kept, and the user is told so whoever asked
  for the download (a script's too); a 403 is the account not let in yet, or a fine-grained
  token not allowed to read gated repositories, and both are said. Refused by another host,
  nothing is done to the token. A token typed but not kept is wiped from memory once its
  dialog closes, as are the token a download sent once it ends and what is read to learn
  whether one is kept (`zeroize`). Only what begins `hf_` is kept: another service's key, pasted by
  mistake, is refused at once. Whether one is kept is looked at again, while shown, once two
  seconds have passed (`Ai::token_kept`), since it may be kept or forgotten elsewhere (in
  Credential Manager itself, or by another editor); a token that cannot be read says why.
  Scripts can neither see nor set it:
  `download_model` of a gated model is refused without one, and the `models` query says which
  models are gated (`gated`: their page) and which licenses allow commercial use. Elsewhere
  than Windows, and in tests, it is kept only while the editor runs.
- A saved selection holding such a step is format version 7.

### AI Object

The AI Object tool (W; `object_tool`) selects what is clicked, as SAM 2.1 finds it (the
model chosen in Preferences › AI models, *AI Object's model*: base+ unless another size is
chosen), as a step of the recipe (`Step::Mask`, `of: object`, *An object pointed at, found by
a model*). Built so far of *AI object and paint-the-area selection*: the clicks, in and out,
and the box; the brushes, matting and decontamination are to come.

- **Pointing:** a click on an object points at it (`Pointing`, an image's, not part of its
  history): the object found is selected at once, one history state *Select object*,
  combined with what was selected before it as the tool's *Combine* says, or keys held as it
  began (Shift adds, Alt takes away, both keep what is in both). While what is selected is
  still what it made (`Pointing::live`), more clicks refine the same object, each changing
  the selection again from what was selected before it began: a click adds a point in it,
  Alt+click a point out of it, a drag draws a box round it (one box; another replaces it).
  Shift+click begins another object, added (once the one pointed at has been found, if it is
  still being looked for, so that it adds to that; what is pointed with meanwhile is for the
  one waiting to begin, and Backspace takes that back first). Enter or Esc ends it (what it
  selected stays), and so does choosing another tool; Backspace takes back what was pointed
  with last, the box among the points in the order they came (`Pointing::frame_after`), and
  once none is left puts back what was selected before it began. A point in the object
  outside the box (the model looks inside the box alone, and the two at odds make it guess)
  is told at once in the status bar (`Pointing::at_odds`).
  Anything else changing the selection meanwhile ends it (the keys are then no longer its):
  the next click begins anew. Each change to what is pointed at, in any image, has a number
  of its own, so that what is found for one is never taken for another's. Only what is on the
  canvas is pointed at: a point off it is not taken, a box is cut to it (`on_canvas`). A drag
  shorter than 12 points (a hand's shake, past what egui still counts a click) is a click
  where it began. Esc while a box is dragged gives the box up (the object kept: the keys
  above are not the object's while the button is held), and so does the drag ending while
  something else has the canvas (Space, a box opened). Points in it are drawn as filled dots,
  points out of it as white dots with a bar, the box as a rectangle (`draw`). While it points,
  what is selected is shaded as View › Selection Overlay shades it, whatever that preference
  (`canvas::overlay_shown`): the ants alone show badly an edge as ragged as an unsure model's.
- **What the model looks at** (`look`): a square of the canvas round the box and the points
  (`picture_for`), with a quarter of their longer side as a margin on each side and 256
  pixels across at least (the mask's cells across: a smaller square would show no more of
  the edge), moved onto the canvas and cut to it where it is narrower; so a small object in
  a large picture is seen at the model's full input size (its mask's 256 cells over the
  square, not over the canvas: on a 4032 × 3024 photograph a figure 160 × 490 has cells of
  under 3 pixels rather than 16 × 12), and unstretched, the model's picture being square.
  Points alone say nothing of how far the object goes: it is found over the whole canvas
  first, and the square is round the points and what that found; the model is given the box
  round what that found too (a cell of that mask wider each way), since looked at closely,
  points alone are taken among more of what surrounds them (measured: two points on a hiker,
  without it, took in the bushes behind him, 43% sure). Where the square would not
  be smaller than the canvas's longer side by a third, the canvas is looked at instead (with
  points alone, what was found over it is the answer). Specks and holes are cleaned by their
  share of the picture looked at, the square's.
- **The finder** (`Finder`): the model runs on a thread of its own, begun when the tool is
  first used, which keeps the model loaded and what its encoder made of the three pictures
  last looked at (`Seen`: the image's layers, held weakly, so that a closed image's pixels
  are not kept, and compared by where they are; its canvas; and the rectangle of the canvas
  looked at, the canvas or a square; looked at again once any changes, so a selection's change
  costs nothing). A square looked at before that still holds what is wanted (the box, points
  and object, with half the margin, but none past the canvas's edge) and is at most twice the
  size wanted is looked at again rather than a new one, so that clicks refining an object need
  no encoding; each object looked at closely costs an encoding of its own, as the first look
  at the canvas does. Each image's latest ask is answered, older ones
  dropped; a script's are all answered, a panic too (as an error, the model let go of). What
  it answers is the selection made (the mask built over the picture looked at, nothing
  selected outside it, from the decoder's best
  mask, its specks and pinholes taken away first, each pixel as much as `Found::coverage`
  gives it, within the memory free, and combined with what was selected before) and how sure
  the model is of it (its own score), used between frames (`poll_objects`): only if it
  is for what is pointed at now and what is selected is still what it was (else dropped), and
  it was found in the image as it is (its layers and canvas; else asked again: an undo, a
  turn of the image, since); kept while the image is not free for it as the user had it when
  it was asked (`AppState::waits_for`, as a paste waits: an edit under way, a dialog open, a
  box opened since) or the pointer is held (a script's answer too: an edit in progress would
  be committed under it). Selecting nothing, the status bar says so (`select_made`). While it
  finds, that is work under way (`AppState::work_under_way`), so that a windowless editor
  looks for the answer at once. Idle for three minutes (`ai::KEEP_LOADED`), the thread lets
  go of the model and what it saw; so it does once another model or device is chosen, or the
  model is deleted (`Finder::let_go`). The model is loaded and run as Select Subject's is
  (`ai::run_kept`, which both share): its memory checked before it is loaded, a run the card
  fails tried once more on the processor, and why the card was not used said once.
- **First use:** the model not downloaded, the click is kept and the model offered (as Select
  Subject's is); once it is in place, what was pointed at is found. Declined, the pointing
  ends. Already downloading (a script asked for it), the click waits for that download, which
  is then the user's too: how it ends is told.
- **Specks and pinholes:** where the model is unsure (a flat area with faint traces in it, a
  black background with things painted out of it), its logits hover round 0 in a fine grid of
  its own (its mask is a quarter of its picture's side), which the edge would follow speck by
  speck. Each part of the object and each hole in it smaller than *Clean up* (advanced; 0.1%
  of the picture looked at by default, 66 of the mask's 256 × 256 cells; cells joined by a side or a
  corner, as SAM 2 joins them) is made the other side of its edge, on the mask itself before
  its edge is smoothed (`Found::cleaned`), as SAM 2's own predictor does
  (`max_sprinkle_area`, `fill_hole_area`); but never what is pointed at, however small: a
  part under a point in it, a hole under a point out of it, and the parts reaching into its
  box while none of them is as large as *Clean up* (a small object boxed; once the object in
  the box is larger, a speck beside it there is taken away, as seen close up between a
  figure's legs). Given a box and points (the user's, or with points alone the box round what
  the canvas showed), the box alone is decoded too, and where the two answers differ the
  box's is taken, unless a point the answer for both agrees with is in that part: what a point
  added or took away (`decode`, `Found::agreeing`). (Not a point beside it: one on the object
  near its edge would keep specks that edge touches. A part a point changed that reaches it
  only through what both answers hold, a stick's end past the hand holding it, goes back to
  the box's; a point on it brings it back.) Seen close up, an
  area the model is unsure of could come out speckled for the two together where the box
  alone left it clean, the specks joined to the object by their corners, which the clean-up
  keeps (measured on a hiker 160 × 490 in a 4032 × 3024 photograph, dark bushes between his
  jeans: six specks, of 102, 47 and 12 pixels and less, now none; with points alone, the
  bushes between the legs no longer taken in; a point on a child's stick still adds it).
  Joining the object's parts by their sides alone, the other way to have it, was measured and
  left: it kept a bush joined to a leg by a side, and cut a fishing rod (a thin diagonal) off
  half way.
- **Doubt:** below 50% sure (its score: a click on a thing, 99%; a box at odds with points
  clicked, 15%), the status bar says the model is unsure and what confuses it, after what is
  said already (nothing selected); not when a point outside the box is why, which was told
  once, as the point and the box came to be at odds.
- The tool settings say how to end an object and which model runs; once finding has taken
  150 ms (the first look at an image, or on the processor), a spinner says so: on the card a
  click is answered sooner, and would only flash it.
- Scripts call `select_object` (`points` in it, `outside`, `box` as two corners, in pixels
  from the canvas's corner; `combine`; `clean`, else the tool's Clean up), answered once
  found, with how sure the model is (`sure`), refused if the model is not
  downloaded (`download_model` downloads it). Its history state joins the call's groups (a
  script run, a step), as an edit's does; if the image changed meanwhile, the user's change
  stays and the call is refused.
- A saved selection holding such a step is format version 8.

### Magic Wand

The Magic Wand tool (U; `wand_tool`) selects, at a click, the pixels alike in colour to the one
clicked, matched as *Color match* says (`opal_core::likeness`). Its settings: Tolerance and
Softness (each in percent of the way from black to white), Contiguous, Look at (the active
layer as it would show alone, whatever its objects, visibility or opacity, a pasted image kept
whole too; or the image as it shows), Combine, and, advanced, Sample (the pixel, or the mean
of the 3 × 3, 5 × 5 or 11 × 11 round it).

- Each click is a step of the recipe, a mask (`MaskOf::Wand`, *Pixels like the one clicked*),
  combined as the keys held say (Shift adds, Alt takes away, both keep what is in both) or
  else as Combine does (Replace by default): an edit off the interface thread (the pixels
  looked at, composited; how much each matches; the mask), one history state, *Magic wand*.
  Refused before it begins, saying why, off the canvas, with no layer to look at, or if the
  memory it takes (about 23 bytes a canvas pixel) is not there.
- Scripts call `magic_wand` (`x`, `y`, `tolerance`, `softness`, `contiguous`, `sample`,
  `sample_size`, `combine`), answered with what is selected then.
- A saved selection holding such a step is format version 9.

### Extracting objects

Because an AI selection is an ordinary selection (a soft mask), everything works on what it
selects. The selection panel and the Select tab add the commands extraction needs:

- **Copy to new layer** (Ctrl+J with a selection) and **Cut to new layer**
  (Ctrl+Shift+J): the object, soft edges included, becomes its own layer, positioned where
  it was. From there it can be moved, transformed, adjusted, hidden or copied into another
  image, where it arrives in the paste box.
- **Lift out:** cut to a new layer *and* fill the hole it leaves, so the object can be moved
  or resized and the scene behind it still looks whole. The fill is painted by **LaMa**
  (Apache-2.0) onto a layer of its own between the two, so it can be inspected, touched
  up or deleted, and the original pixels stay underneath.
- **Remove object:** the fill alone, for making something disappear.

Adjustable: how far the hole is grown before filling (so no fringe of the object survives
around it), the fill's working resolution (LaMa sees a 512×512 crop around the hole, scaled),
and whether the fill goes on its own layer (default) or into the original.

### Color-range selection

Each channel `c` of a chosen color model gets a curve, in the channel curve editor, giving a
membership `m_c` from 0 to 1. The memberships combine by a
weighted power mean whose exponent `p` is the "strictness" slider:

```
S = ( Σ w_c · m_c^p  /  Σ w_c )^(1/p)
p = +∞ → max (OR);  p = 1 → weighted average;  p → 0 → weighted geometric mean;  p = −∞ → min (AND)
```

The weights `w_c` are adjustable. Curves start from eyedropper samples and are then adjusted.
Because curves per channel can only select box-shaped regions of color space, a second mode
selects by distance from the sampled colors in OKLab, with an editable falloff curve. The
same machinery drives *Color match* (see *Painting and retouching tools*).

## Interface layout

Commands (one-shot actions such as Crop, Feather or Merge Down) are on a ribbon; tools (what
the pointer does on the canvas) are in a group pinned to the ribbon; the active tool's
settings are in a panel.

### Command registry

Every command is defined once: name, icon, one-line description, longer help text, keyboard
shortcut, and the condition under which it is available, with the reason shown when it is
not. The ribbon, command search, context menus, keyboard shortcuts, keytips and the help
pages are all generated from it, so a command looks and behaves the same everywhere.

**Keys during a drag.** While a mouse button pressed on an image is held, or a drag on it is
under way (one may outlive the button, Space making the tool the hand meanwhile), keys that
would change it do nothing, as in Photoshop. This covers commands' shortcuts, tool keys, the
editing keys (arrows, Enter, Delete, Backspace) and the clipboard's events. The status bar
says so for a key that would have done something; not for a key's repeats (R held for
R+drag) nor a key bound to nothing. A drag works its edit out again from where it began, so
it would carry on past an undo or a deselect and leave states nobody meant.

- What still acts:
  - Esc, which gives up what is under way: a paste being read, first, as the status bar
    promises; then the drag. Every kind gives itself up, the Move tool's (the layers back)
    included; the crop box goes, and egui itself ends the drag on it.
  - Space, the hand, to scroll.
  - Tab during a redrawing (*Reshaping an outline*).
  - The view's commands, which change nothing a drag works out its edit from: zoom, turning
    the view, the rulers, off-canvas content, the selection overlay
    (`app::acts_during_drag`). Not the
    screen modes: they draw the canvas elsewhere, which would no longer know the button
    held on it.
- The canvas notes whether a button pressed on it is held (`AppState::canvas_held_now`).
  The keys, handled before the canvas is drawn, go by the frame before's (`canvas_held`)
  and by `DocState::dragging`, and take the rest out of the frame's input
  (`app::keys_held_back`).
- Scripts likewise wait while a button is held (`AppState::scripts_wait`).
- An image has at most one drag under way, whatever the tool (`DocState::drag`, a
  `doc::Drag`: the Move tool's, on the crop box, the Select tool's, on the box round the
  last shape, on the outline edited, redrawing it, on its symmetry). `give_up_drag` gives
  up any of them, as Esc does, discarding the edit it has pending (and a drag of the
  symmetry puts the image's center and axis back where they were). It is used for an image
  no longer drawn (`AppState::leave_undrawn`), and by each tool when it is no longer the
  one chosen. A new kind of drag is a variant, and its pending edit is discarded in that
  one place.

### Ribbon

- Tabs of grouped command buttons, each with an icon and a short label: File, Home, Image,
  Layer, Select, Adjust and View to begin with; Filter, Vector, Photo (shortcuts made of
  ordinary layers: *Photographs*) and others as features arrive.
- **Tabs, not menus:** the tabs bear a menu bar's names (File, Home, View), and a click on
  one that opened no menu left testers wondering what they were. So they are drawn as
  tabs: each a shape of its own, the one shown taller, with the accent along its top and
  open into the ribbon below, a line running under the others. They begin over the groups
  they change, after the tools, which no tab changes, and whose block fills the tab row's
  height as well (unless the tabs would not fit there beside the search box, when they
  begin at the left). A tab's tooltip says that clicking it shows its commands below, and
  which groups those are. And Alt with a tab's letter, which elsewhere opens a menu, opens
  the tab with its buttons' keytips shown, as in Office (see *Keytips*).
- **Tabs that apply only to some objects** (Text, Shape, and later others) are always
  present. They are dimmed while nothing they apply to is selected, and light up when
  something is. A dimmed tab can still be opened to browse its commands, which are disabled
  and say what to select first. Tabs never switch on their own.
- **Tooltips**, not text on the ribbon, carry the details: name, shortcut, the one-line
  description, and for a disabled command the reason. The hover delay is adjustable, and
  tooltips can be turned off.
- **Help:** F1 while hovering a command anywhere (ribbon, panel, menu) opens the built-in
  help page for its group, at that button; over a tool, the Tools page. A small ? appears while the pointer is over a group's label and opens the same
  page. Help pages ship with the application and work offline.
- **Keytips:** pressing Alt shows a letter on every tab and button, so everything can be
  reached from the keyboard without memorized shortcuts. A button's is fixed, tab by tab
  (`ribbon::KEYTIPS`), so that a command added to a tab never moves those already learned:
  mostly an initial of its name or another of its letters, Office's where there is one
  (Cut's X, so that Copy keeps C), a digit where the tab has run out of letters; a command
  added later takes a letter left free. A test holds every button on the table, and each
  unique on its tab. Tools get none: their own single keys (H, Z) already work without Alt.
  Alt held with a tab's letter (Alt+H) opens that tab with its buttons' keytips shown, as
  its letter does after Alt alone; not while a field has the keyboard (where Alt alone does
  nothing either), and not while a tab's buttons show theirs, whose letters they are then
  (Alt still held); and while they show, a key's repeats are not letters (Alt+L held a little
  long would run the Layer tab's L). No key bound without Alt answers to it with Alt held
  (`app::key_matches`): egui matches a key whatever Alt is doing, so Alt+H chose the Hand
  tool and Alt+Delete cleared (it fills, in other editors). Alt and a letter belong to the
  ribbon.
- **Command search:** a search box at the ribbon's right end finds any command by name.
- **Sizes:** full (icons and labels) or a single line. As the window narrows, groups shrink
  in steps, from the right: large buttons become small ones, small ones their icons alone
  (three to a column), then a whole group collapses into a dropdown. A group of many
  commands whose icons say what they do (Align) shows its icons alone however wide the
  window (`Group::icons`), so that it does not crowd out the groups beside it.

### Tools

- The tool buttons sit in a group pinned at the left end of the ribbon, the same on every
  tab and styled so it reads as separate from the tabs: its block fills the ribbon's whole
  height, the tab row's too, and the tabs begin after it. A single-line ribbon still shows
  them, and when the window narrows the command groups collapse first.
- The group can be moved to a vertical strip at either side of the window, for narrow
  screens or by preference.
- Tool buttons are icons, named by their tooltips. At about 34 px per button in two rows,
  the twenty or so tools planned take about 375 px: comfortable on a screen 1920 px wide,
  but on a laptop showing 1280–1536 px it leaves the command groups noticeably less room.
  That is what the side strip is for.

### Rotating the view

The view, not the image, can be turned (`View::angle`, degrees clockwise, each image its
own), as a drawing is turned on a desk; painting needs it most.

- **The Rotate View tool** (R): dragging turns the view about its middle by the angle the
  pointer sweeps round it (a drag of its own, `Drag::TurnView`, which ends with its button);
  Esc gives it up, putting the angle back, before anything else Esc would end (a box the
  turn is over: `OpalApp::editing_keys`), and what is left of the drag then does nothing
  (`TurnDrag::given_up`), rather than fall to the tool chosen. Shift makes the angle a
  multiple of its step (15°, a setting), the nearest within half a turn either way (past
  it, going round, it would be none). Its settings show the angle, typed in as any field
  takes it, any angle (past ±180° it goes round: 270 is -90, 450 is 90; one past what a
  number holds turns nothing), and the commands below; Esc, while it is chosen and nothing
  is dragged, puts the view straight. The angle is set only with its cosine and sine
  (`View::turn_to`; read by `View::angle`).
- **R, as in Photoshop** (`OpalApp::rotate_key`): tapped (let go within half a second,
  nothing else pressed meanwhile, no drag under way), it chooses the tool, once let go; held,
  it chooses nothing, and a drag begun on the image while it is held turns the view with
  whichever tool is chosen (as Space scrolls it), the tool staying, a box open (a paste's,
  the crop box) left where it is; but the outline tool's R+drag still redraws the outline.
  Whether a drag turns is decided as its button goes down: R pressed during another drag
  leaves that drag going, and R let go during a turn does not end it. A tap of a button
  with R held (pressed and let go within one frame, as touchpads tap) turns nothing and is
  no click of the tool chosen, and R let go after it is no tap of R. So R alone among the
  tools' keys acts when let go, and a press of it during a drag is held back without a
  word.
- **The View tab's commands** (its Rotate group): Rotate View Left and Right (a step at a
  time) and Reset Rotation, which puts it straight again. While the view is turned, the
  status bar shows its angle, which can be typed into or dragged there too (and stays while
  it is, so a drag through straight goes on).
- **What turns with it:** everything drawn on the canvas, the image (the shader turns its
  tiles about the viewport's middle, and works out the checkerboard and what lies past the
  canvas in the canvas's own axes, so neither turns with the screen), the selection's
  outline and overlay (drawn as meshes cut to the canvas in its own pixels, so cut along its
  edge however it is turned, and with no seams between them), the boxes, the guides, which
  reach across the view through their two canvas points, a symmetry's seams and the handle
  turning its axis (whose angle is the canvas's, however the view turns); and every tool
  takes the pointer through the turned view. A paste or a placed file is centred on what the
  view shows of the canvas (`View::shown_middle`: the centroid of the viewport cut to the
  canvas, inside it however the view is turned; the canvas's middle if it shows none). Zooming keeps the point under the pointer where
  it is; scrolling moves the image on the screen as the pointer moves; fitting fits the
  turned canvas. Its
  pixels are lined up with the screen's at whole zooms only while it is straight (and again
  once it is put straight).
- **The rulers** count the canvas's own axes, so they show them while the view is turned
  by a multiple of 90° (either axis along either ruler, counting either way); turned by
  another angle, no axis runs along them, and they show only where the pointer is.
- **Comparing:** Match Zoom and Location, and Lock Views, give the other images the
  active one's angle too. Asked for before the active image is shown (a script naming one
  behind a tab), matching waits until it is.
- Not kept in the file, nor between sessions: it is how the image is looked at.

### Measuring

- **The Measure tool** (N; `measure_tool`): a drag across the image measures between two
  points, at the corners between pixels (where the edges measured between lie), Shift
  keeping the line to a multiple of 45° in the image's own axes. A press on an end moves it,
  on the line all of it (an end first, where they meet); Alt+drag from an end draws a
  protractor's second arm from it (from the end, the line is turned round, so that end is
  its start, the vertex). A drag that measures nothing (a click) leaves what was measured;
  Esc gives a drag up, as the tool changing does (Space making it the hand). With Ctrl, a
  press is the layer picker's, whatever the tool, and measures nothing. Drawn only while
  the tool is chosen: the line and the arm, light over dark so as to show on any image, a
  handle at each point, the arc between the arms, and labels beyond each end (its length,
  and the line's angle) and outside the arc (the angle between), clear of the handles.
- **What it measures** (`Measure`): the length; the angle, in degrees counterclockwise from
  the right, as a protractor reads it (-180 to 180); the width and height (how far the end is
  from the start, across and down); and a protractor's second arm's length and the angle
  between the arms (0 to 180). The tool settings show them in the unit sizes are shown in
  (its menu there changes it everywhere), the ends' positions from the canvas's corner in
  fields that take what is typed (a length typed moves the end along the line; an angle,
  round the start; what would leave a line of no length, or of no number, is not taken, as
  the canvas and scripts refuse it), and Straighten, Straighten Layers and Clear Measurement.
  Esc with the tool removes what is measured, unless a menu is open, whose Esc it is: a menu
  open takes Esc and the editing keys from the image, whatever the tool.
- **Kept** on the image (`DocState::measure`) until the next measure, Esc with the tool, or
  Clear Measurement; not part of its history, nor kept in its file. Its points are kept with
  the `Document::carried` they were measured in, so it goes with the image turned, flipped or
  resized since, and back with that undone (`Measure::now`).
- **Straighten** (Image › Rotate): the image turned about its canvas's middle by the least
  that makes the line level or plumb (`Measure::straightening`: -45° to 45°; one too small
  for the crop to turn content by, under a billionth of a radian, is none), as the Crop
  tool's straightening does it (one history state, "Crop and straighten", off the interface
  thread, the layers keeping their pixels), the canvas then the largest rectangle of its shape
  within what was there (`inscribed`: its sides differing from the canvas's by even numbers
  of pixels, so it lies on the grid about the same middle), so no corner is empty. Without
  the tool's *Crop when straightening*, Rotate by Angle's turn instead, the canvas grown to
  hold all of it. The line, carried, is level (or plumb) after it, and Straighten then
  unavailable, saying so. Refused while a layer is locked.
- **Straighten Layers**: the selected layers turned about the line's middle by the same
  least turn, through a box applied at once (one history state, "Straighten layers"), the
  canvas as it is; the measure turned with them, as it lies on what they hold (so a second
  press does not turn them again; undone, the line stays as turned). Refused for a locked
  layer, or with the transform box open (its to apply or cancel).
- Scripts: `measure(points)` (two, or three for a protractor, from the canvas's corner), the
  `measurement` query (null if nothing is measured), `straighten(crop)`,
  `straighten_layers(layers)` and `clear_measurement()`.

### Color samplers

- **The Color Sampler tool** (I; `color_sampler`): a click on the canvas pins a sampler on
  the pixel clicked (ten at most: the eleventh is refused, saying so); a press on one drags it,
  by where it was taken (no jump to the pointer), kept on the canvas (Esc gives the drag up,
  as the tool changing does); Alt+click removes it, and Clear Color Samplers (the tool
  settings, scripts) removes them all. With Ctrl, a press is the layer picker's and pins
  nothing. Each is drawn,
  whatever the tool, as a ring about its pixel with its number beside it, light over dark.
- **The Info panel** (a tab beside Layers, brought to the front as the tool is chosen): the
  colour under the pointer, in whichever image it is over (named, if not the active one, as
  the status bar's pointer position is that image's too: `AppState::cursor_shown`), its two
  lines kept as the pointer leaves the image so that nothing below moves; then each sampler: its number, the pixel from the canvas's corner
  (said if off the canvas, a crop having left it there), a swatch, its colour in a way chosen
  for it (a menu: any of `opal_color`'s models, sRGB by default, or sRGB's hex code; values in
  the model's units, rounded as its range wants), and its opacity where there is transparency.
  While an edit in progress changes what a sampler reads (a box dragged, an adjustment
  previewed: whatever `DocState::pending` holds), each value shows as it was, then as it is
  (`before → now`). The tool's *Sample size* averages a square about each pixel (3 × 3 to
  101 × 101), of premultiplied colour, made straight after; *New samplers show* is how one
  placed shows its colour.
- **Read** as the canvas composites the image, off the image as it shows and, while it
  differs, off its history's state (`Readings`): each tile composited once
  (`composite::composite_tile`), and what is read kept, until those layers change, so a colour
  is composited once, not each frame or each pixel crossed. The layers are held weakly, so
  nothing read keeps a state alive. While the image changes from frame to frame (a box
  dragged), the panel keeps what it read for up to 100 ms (`FRESH`) before compositing again,
  and asks for a frame then; scripts are always told the colours as they are.
- **Kept** with the image (`DocState::samplers`), not in its history: their placing is not
  an edit, and undoing an edit does not move them. They go with the image turned, flipped or
  resized, as the measure does (each kept with the `Document::carried` it was placed in). The
  image's file keeps them (`samplers` in `document.json`, version 5; see `native`), so a change
  to them is a change to save (`DocState::samplers_saved`, which `is_dirty` compares).
- Scripts: `add_color_sampler(x, y, shown_as)`, `move_color_sampler(number, x, y, shown_as)`,
  `delete_color_sampler(number)` (only where one is moved to need be on the canvas: one a crop
  left off it may be shown otherwise there), `clear_color_samplers()`, and the `color_samplers` query
  (each sampler's pixel and colour, and before, while an edit in progress changes it); the
  `color_at` query reads any pixel's colour (a square averaged, in any model) without a
  sampler. A colour is told as its linear sRGB (the image's own, unclamped), alpha, 8-bit
  sRGB, hex code, and values in the model asked for.

### Tool settings panel

A docked panel: the active tool's variant picker at the top, then its basic settings, then
its Advanced section. It is a panel rather than a bar because the Advanced settings include
curve editors.

- **The heading is one row**, so that in a short panel the settings start high: the tool's
  name, which says what the tool does on hover, and a **Presets** menu beside it (save the
  settings under a name, typed in a row that shows below the heading only meanwhile, which
  takes the keyboard once, when asked, and not back from a field the user goes to; apply a
  saved one; delete one, from a submenu of its own so that a slip applies rather than
  deletes). What the tool does is said by the status bar too, which, while a transform box
  is open, says instead how the box is used (`transform_ui::HINT`), the canvas being the
  box's then (see *Status bar*).
- It scrolls, its scroll area as wide as the pane whatever it holds, so that the scroll bar
  is at the pane's edge.

### The window

- It starts 1440 × 900 logical pixels (`app::START_SIZE`), in the middle of its monitor.
  Once its place is known (from its second frame, the first measuring it before the
  interface's zoom applies; not while it is minimized), what shows of it (its frame, less
  the borders Windows keeps unseen at its sides and bottom) is put all where windows go
  there (what the taskbar and other docks leave, as Windows reports it): moved there if it
  fits, maximized if not, as on a full-HD screen at 125% (864 logical pixels tall).
  Elsewhere, where the system does not say, it is maximized if it does not fit the monitor
  with 48 logical pixels for a taskbar; where it does not say where the window is either
  (Wayland), nothing is done. (`app::fit_to_monitor`, once.)
- The starting layout's split gives the tool settings half the right column, which shows
  the crop box's numbers without scrolling in a window maximized on such a screen.
- Screen modes (View › Screen Mode, F): standard; full screen (the window's title bar and the
  taskbar gone); and the image alone, full screen with only the active image in it, no
  ribbon, panels, tool strip or status bar, its tools and keys working as ever (while no
  image is open, the window is shown as usual); what the status bar would show, a recent
  notice and an edit under way with Cancel, shows over the image's foot. A notice says how
  to go on or back. A window that leaves full screen another way (the system's key) is
  shown as usual again. Not kept between sessions (`AppState::screen`).
- Files dropped on it open as images, in the order dropped, but not while a dialog is open
  (one opened behind it would become the image the dialog acts on): they wait for it to
  close (`AppState::open_dropped`), in the frame its closing brings.
- Closing it asks about unsaved images first, and waits for edits and writes under way
  (`OpalApp::handle_exit`); minimized, when eframe runs no frame and would close it unless
  the app's logic says not to, that logic asks (`App::logic`), bringing the window up to ask.

### Comparing

The View tab's Compare group (`compare`):

- **Tile All** puts each open image in a pane of its own, in a grid where the images' tabs
  were, of as many columns as shows the most of them, each fitted in a cell, given their
  shapes and the room (`compare::columns`: three photographs in a wide window, two rows;
  three tall ones, one row); **Consolidate to Tabs** puts them back in one set of tabs.
  Images' tabs can also be dragged apart into panes, as any panel's. The images' region is
  the smallest container holding them all and nothing else; or, where egui_tiles has joined
  a row of them into a row that holds panels too (as it joins a row put in a row: a pinned
  reference's, in the starting layout), their run of that row's children, gathered into a
  row of their own (`compare::region_of`). Where they are spread among the panels, both
  start from the starting layout. Images opened in the same frame get their panes first,
  so that they are arranged with the rest.
- Wherever images' tabs are (tiled, dragged apart, pinned), an image opened goes into the
  tabs of the active one (`app::find_docs_container`).
- An image made active (opened, shown again, asked about by a save run) is brought on screen:
  its tab to the front of its tabs, and those to the front of theirs, and so on up, where
  tabs dragged apart have ended up within tabs (`app::show_pane`, egui_tiles'
  `Tree::make_active`). The images shown are those on screen so: an image whose tab is in
  front of tabs behind another tab is not (`app::shown_docs`, `Tree::active_tiles`), and the
  active image follows the tabs to one that is. They are known each frame, whatever the
  screen mode (`AppState::shown`). Images shown one after another in a frame bring the last
  to the front alone (one made active, then the user given back the one they were on, as a
  refused call does).
- A view resized (a pane's border dragged, the panes tiled) keeps the point in its middle
  there (`canvas_ui`); the offset moves by whole pixels, half of each size, so as not to
  drift.
- Panels rearranged by a command (tiled, put back, pinned, reset) are drawn as they were in
  that frame, as commands run at its end: another is asked for. Lock Views and Match Zoom
  and Location are in the frame's signature, for the same reason, as is whether a dialog
  is open (one a command opens shows in the next frame, not at the next input).
- **Match Zoom and Location** gives every other image shown the active one's zoom, and
  shows in the middle of its view the same place of its image (counted from the canvas's
  corner) the active one shows in the middle of its own. **Lock Views** (a toggle) keeps
  doing so while the images are zoomed or scrolled, so that versions of a photograph are
  gone over together: the others follow the active one when it moves (or becomes active),
  else whichever shown one moved (the wheel scrolls the image under the pointer, active or
  not); an image shown since takes the active one's view (`OpalApp::sync_views`). Not kept
  between sessions.
- **Open Reference** opens an image file beside the images being edited, in a pane of its
  own at the right of their tabs (a third of their room), there whichever of them is
  chosen: to match its look by eye. The image active once it is read stays active, in
  front; what opening it has to say is told as Open tells it. It is an image like any other
  (it can be edited, and closed).
- **Before and After** (a toggle, on the active image) splits its view by a line: left of
  it, the image as it was at a state of its history (the one it was opened or made as,
  unless Compare with This State, on a state's right-click menu in the History panel, chose
  another), right of it, as it
  is now. Both are drawn as the canvas draws (the state by a projector of its own,
  `DocState::compare`), clipped to their sides; the line is dragged by its handle, and a
  label on each side says which is which. Off with the toggle, or Esc (not during a drag,
  which Esc gives up); gone if the state is dropped from the history. The "Drawing…" sign
  shows while either side is drawn.

### Status bar

- At its left, what the canvas does (the tool's description, or the transform box's hint),
  or a notice, long enough to read it (`state::notice_shown`: six seconds, or two and a third
  of one a word, half a minute at most); at its right, parts from its end: scripts connected, an
  edit under way (see below), a save or export under way, tiles on disk, GPU memory, and the
  active image's zoom, size, resolution and the pointer's place.
- The text is laid out first, so that it is read out first, in the room the parts took
  when last shown (another pass at once where they grew), and cut short, whole on hover,
  where it does not fit. What other threads change (scripts connected, tiles on disk) is
  read once a frame, the parts chosen and drawn by it. Where the parts would leave it less
  than 160 points,
  the least needed are left out (tiles on disk, GPU memory, the pointer's place, and so
  on, a save under way last); the scripts' open steps and the file's name are cut short
  past 260 points (`app::StatusPart`).
- A notice cut short is shown whole above the bar too, wrapped, until it fades
  (`notice_whole`); it lies over the canvas, so it takes no clicks (they go through it to the
  image). The list's button follows the text, its room kept with the text's. The notes given are kept (the last 30, each with its time of day; the same
  note again, once), listed newest first behind a button after the bar's text, *Recent
  notices*, for one missed or gone before it was read (`AppState::notices`). A note of
  progress taken down (a paste's, a file reading's) leaves the list with the bar.

### Edits that take long

Merging (Merge Down, Selected, Visible and Group), Stamp Visible, Flatten, Rasterize, Rotate
and Flip, Rotate by Angle, Resize Image, Crop and straighten (Straighten's too), Trim, the
matting commands, and a script's `grow_selection` and `feather_selection` are worked out
off the interface thread
(`edits`), from the image as it was (an edit in progress committed first, and a rename left
open in it finished), their parallel parts on threads of their own (`edits::pool`), so that
they neither wait behind the background threads' work (the images' views, saves and exports)
nor keep it waiting, and applied as one history state once done (none, if they changed
nothing). Their memory is checked before they begin, or, where what they take cannot be
known until they run (the matting commands, which make new only the tiles they change), as
they go: refused then, saying so, the image as it was.

- **The image stays as it was meanwhile, and nothing may change it** (`DocState::busy`):
  its commands are unavailable, saying why ("Merge down is under way: wait for it to
  finish, or cancel it in the status bar"), and so are undo and redo, saving and exporting
  it; its tools are the hand (and the zoom), its keys change nothing, and its Layers and
  History panels are greyed. Looking at it, copying from it, closing it (the edit given up
  as it goes, not when closing is asked, so that answering Cancel to the question keeps it)
  and every other image stay free; a paste into it waits for the edit, and so do scripts'
  calls, the next call in the same pass too (`Server::serve` asks again after each).
  Quitting waits for it, as it waits for files being written, and then asks about the
  image's changes. Changing the image would make the edit's result wrong, and refusing the
  result then would throw away work the user asked for. Whatever would change it anyway
  (a path the interface does not guard) is refused where history is changed
  (`DocState::apply`, `edit_pending`, undo, redo, going to a state, taking one back), the
  status bar saying why; should the image change all the same, the result is not applied,
  and the user is told.
- **Shown only if it takes a while.** The interface waits 60 ms for an edit as it begins:
  one done by then is applied at once, as if it had been worked out there (the image never
  busy, a script answered at once). One still under way after 300 ms shows in the status
  bar, with how far it has got (the merges count tiles, the others objects; a spinner where
  it cannot tell) and Cancel, which frees the image at once and leaves it as it was (the
  work stops as soon as it next looks); its tab is marked, and the greyed panels say why.
- **A script's call** that begins one is answered once it is applied, with what it would
  have been answered with at once, of the image the edit was of (whichever is active by
  then), and what applying it said as its notes or its failure. If the edit fails then,
  the user is put back on the image the call found active, unless another has been made
  active since (`AppState::back_to`), and the layers chosen in the image edited as the call
  found them (the call may have chosen others, and the user, the image busy, could not);
  not those of other images, which the user may have chosen since (a call refused at once
  puts those back too). Its failure is named by the call however soon
  it comes (`grow_selection: ...`), a refusal told as one (not memory enough, nothing
  selected to copy), a panic as an error; a notification's, which no answer carries, is
  told to the user (`api::Calling`, known to the edit as it begins).
- Edits that read as long but are not stay where they are asked for: measured on 67
  megapixels, a quarter turn applied by the transform box takes 50 ms, Clear 8 to 14 ms,
  and a paste turned and drawn into the active layer 0.3 s.
- A failure, or a panic, in the work is told, the image left as it was.

### Look

- egui restyled. Three choices of color scheme: **Dark** (the default: neutral gray, so the
  interface does not skew judgment of the image's colors, as in most image editors),
  **Light**, and **Follow the system** (switches along with the operating system's light
  or dark mode).
- One accent color, slightly rounded corners, subtle hover and press animations.
- Scroll bars are always shown, thin until the pointer is on them, with room kept for
  them beside what scrolls, so that a panel cut short shows there is more of it (egui's
  own appear only under the pointer).
- Fluent UI System Icons (Microsoft's, MIT), rendered sharp at any display scaling.
- The system font: Segoe UI on Windows; a bundled open font elsewhere.
- **Rulers** (`rulers.rs`) along the top and left of each image's view, outside it, which
  is that much smaller (View › Rulers, Ctrl+R; a preference, shown by default). They count
  from the canvas's top-left corner in the unit sizes are shown in, at the image's
  resolution, labeled at 1, 2 or 5 times a power of ten of the unit (of pixels, at least
  one) far enough apart for the labels (64 points), divided in tens, quarters or fifths
  (fewer where those would crowd); the corner names the unit, and the pointer's place is
  marked on both.

## Layers UI

- **Click to select a layer**: with the Move tool, or Ctrl+click with any other tool. It
  picks the topmost layer that visibly contributes at that point (how opaque counts as
  visible is adjustable); right-click lists every layer under the cursor. Clicking selects
  layers, never groups; Alt+click selects the group around the layer instead.
- The active layer is highlighted, and scrolled into view, in the layers panel, and has a
  faint outline on the canvas (around its content; the transformed outline for an image
  object).
- **Several layers can be selected:** Ctrl+click in the layers panel adds or removes one,
  Shift+click selects a range. The active layer is the one last clicked. Commands that act
  on layers (Delete, Duplicate, Group, Merge Selected, Copy, Rasterize, Move, Transform)
  act on all of them.
- **The Move tool** drags the selected layers by whole pixels; Shift keeps the move
  horizontal, vertical or diagonal. It snaps as the transform box does (*Paste and
  transform*): the edges and centers of what moves stick to the lines they cross (not to
  those of the layers it moves, a group's own included), and the move stays whole pixels;
  Alt turns snapping off, or on. The arrow keys nudge by one pixel, and with Shift by ten
  (adjustable), with any tool. Clicking first selects the layer under the pointer (a
  setting turns that off, to drag the selected layers from anywhere).
- **Align and distribute** the selected layers (Layer › Align, and the Move tool's
  settings), each by the bounds of what it shows (a group by all inside it), and moved by
  whole pixels, as the Move tool moves them. Each is one history state.
  - **Align** puts their left edges, horizontal centers, right edges, top edges, vertical
    centers or bottom edges on those of the target. The target is the Move tool's *Align
    to* setting:
    - *Selected layers*, the box round them all. With one layer selected, the canvas, as in
      Photoshop.
    - *Canvas*.
    - *Selection*, the box round what is selected.
    - *Active layer*, which stays where it is, the key the others line up to (the layer
      last clicked; a script names it first).
  - **Distribute** spaces them evenly: their horizontal or vertical centers, or the gaps
    between them, horizontally or vertically, in the order they lie along the line.
    - Among themselves (*Selected layers* or *Active layer*), the outermost two stay, and
      three or more are needed.
    - Across the canvas or the selection, the first's leading edge goes to its start and
      the last's trailing edge to its end, and two are enough.
  - While the transform box is open, Layer › Align's commands move the box instead, along
    their axis, as the box's own Align grid does (`box_fields::aligning`: by the bounds round
    it, on whole pixels where they are whole), with what the box's own *Align to* says
    (`arrange::To::Own`, which `To::chosen` gives while the box is open); a script's call
    naming the canvas or the selection aligns with that. Distribute waits for the box to be
    applied. In the tool settings, the box's own fields align it (see *Exact numbers by the
    box*), so the Move tool's Align section is not shown beside them: two menus called
    Align to, aligning the same box, would only confuse.
  - Refused, saying why, when a layer to move is locked (or in a locked group), when too
    few layers show anything, or when there is no selection to align to. When nothing would
    move, the status bar says they are aligned (or spaced) already.
  - Scripts: `align_left` … `distribute_vertical_space`, each taking the layers (the first
    the key) and `to`.
- **Arrange** (Layer › Arrange):
  - Move Up and Move Down: the active layer one place (Ctrl+] and Ctrl+[).
  - Bring to Front and Send to Back (Ctrl+Shift+] and Ctrl+Shift+[): the selected layers to
    the top or the bottom of the group each is in, keeping the order they had.
  - Reverse: the selected layers' order turned round, in the places they hold, which must
    be in one group.
  - Each is one history state. Each is refused, saying why, when the group they would move
    in is locked, or when they are where it would put them already.
- **Select All Layers** (Ctrl+Alt+A) selects every layer at the top level (a group as a
  whole), the topmost made active. **Deselect Layers** selects none. Neither is a history
  state, as no layer selection is.
- **What the panel sets, scripts set too:** a layer's name, opacity, visibility and lock
  (`set_layers`, any of them for several layers at once, one state) and its place in the
  stack (`move_layer`, as a drag), neither changing which layers are selected.
- **Sample from** (which layers a tool reads): current layer, layers below, all visible, or a
  chosen set (checkboxes in the layers panel; sets can be named and reused). Present on every
  tool that reads pixels: Clone, Heal, Mix, Detail, the eyedropper, the magic wand, color
  match, color range and AI selection.
- **Apply to** (which layers an operation writes) is a separate control, for moving,
  transforming or adjusting several layers at once. Until it is built, operations apply to
  the selected layers.

### Merging and rasterizing

- **Merge Down** and **Flatten Image** bake layers into one pixel layer (built).
- **Locks:** a locked layer cannot be changed, merged or deleted, and neither can a group
  with a locked layer inside, nor a layer inside a locked group (what a group holds is part
  of it: `commands::locked_for`). What a locked group holds is not grouped, faded, moved in
  or out, or moved up and down in it; new layers, pastes and copies of a layer in one go above
  it, not into it, in their order (`layer_ops::above`). A locked layer itself can still be
  moved up and down the stack.
- **Merge Selected** merges the selected layers into one, where the topmost of them was.
  Selected layers that do not show (hidden, at 0% opacity, or in a hidden group) are left
  as they are, and hidden layers inside a selected group stay, just below the result.
- **Merge Visible** merges every visible layer into one, where the topmost of them was;
  hidden layers stay, and keep their order among themselves.
- **Merge Group** turns a group into one pixel layer with the group's name, opacity and
  visibility.
- **Stamp Visible** adds a layer holding everything visible merged, above the active layer
  (outside any group), the originals kept, for retouching on a flat copy.
- **Rasterize Layer** turns the selected layers' editable content (image objects, and later
  shapes, text and effects) into pixel objects at the document's resolution. It is never
  required: no tool refuses to work on editable content. It exists for when pixels are
  wanted, to make a file smaller, or to make a heavy layer cost nothing; like everything,
  it can be undone.
- Merging and rasterizing keep the look exactly: the result composites like what it
  replaces. Tiles made from the same stored tiles in the same way (the same tiles, phase
  and opacities, with no image object, whose pixels depend on where the tile is) are
  composited once and shared, and a tile showing one stored tile unchanged is that tile,
  uncopied: a uniform background costs a few tiles however large. A new white image is
  likewise four tiles at most (inside, right edge, bottom edge, corner).
- **Size limits.** An image object enlarged far past the canvas could ask for more memory
  than the computer has when drawn into pixels. Merging and rasterizing refuse, with the
  reason, a result needing more than 2 GiB beyond four canvases' worth; baking a paste
  into a layer, or resampling on Resize Image, keeps only the part around the canvas then,
  and says so. Within those limits, nothing is drawn into pixels that would need more
  memory than is free when the work begins, since a failed allocation ends the program
  (`opal_io::memory`, measured by the app's `memory.rs`). Work needs memory two ways: what
  it takes in one go (a decoded file and the file's own bytes, an `.opal` file's tile
  places as read, the bitmaps of a copy, an export's bands), which must fit in the memory
  free (the available physical memory, on Windows and Linux, less a twentieth of all
  memory kept back for what estimates leave out and for the system) together with what
  tiles in memory going to disk could make room for, as far as the disk holds them (the
  work holds a cap on tiles, which sends them there before it is taken); and the
  tiles it makes as it goes, which may also take the disk's room (known on Windows only;
  none is counted elsewhere), since past the cap they go there as they come. Merging counts
  exactly the tiles it would make (none for those it shares), drawing into pixels exactly
  the tiles it draws (`render_cost`), summed over everything one command draws; Rasterize
  counts every image object it draws, hidden or not, and no pixel object. A transform box
  that leaves pixel layers turned or flipped draws them back into pixels only if that
  fits; otherwise they stay images, drawn as exactly, and the status bar says why. The command is refused with
  how much it needs and how much is free; a paste that cannot be baked stays an image in
  the layer. Exports and copies are checked the same way: an export takes its bands in
  flight and, at another size, the image it is drawn from with its copied edges
  (`export_memory`); a copy takes
  about 64 bytes a pixel on Windows while it goes onto the clipboard (the pixels, the
  16-bit PNG, the bitmaps, the system's copies of them, and the copy kept for pasting
  back; 24 elsewhere), and on
  Windows no more than the 4 GB a clipboard bitmap holds. Opening a PNG or JPEG (or
  pasting one) is checked before it is decoded: in one go the file's bytes, the decoder's
  buffer and a turned copy if its orientation turns it; and its tiles, made straight from
  the decoder's samples whatever their channels, in parallel, a tile at a time (4 bytes a
  pixel, kept at 8 bits, or 8), with flat areas one tile for each value;
  opening an `.opal` file before its tiles are read, which are then read 64 at a time and
  may go to disk as they come, so a document larger than memory opens again; and, on
  Windows, pasting a system bitmap from its header before it is read (in one go the
  bitmap and 4 bytes a pixel, and 4 of tiles). (Merging layers that are not adjacent moves the lower ones above whatever lay
  between them, which can change the look where those overlap; the status bar says so.)

### Matting

The edge colours of something cut out of one background and put on another, set right (the
Layer tab's Matting group; `opal_core::matting`). Each works on the selected layers (those in
a group selected too), their pixel objects and the bitmaps their placed images are drawn
from (not the placing: the colours were wrong in the file), as one history state, off the
interface thread (*Edits that take long*: cancelled from the status bar); a locked layer
stops it, and says so. Only the tiles it changes are made anew, as it goes, a batch at a
time (whose memory, which may go to disk, is taken as it goes: `layer_ops::matted`); the
rest are kept as they were, shared where they were, and one that changes nothing makes no
state.

- **Defringe…** (a width, 1 to 200 pixels; 1 by default): each pixel that shows and lies
  within that many steps of a transparent one (diagonals one step) is given the colour of
  the pixels further in, its alpha kept: ring by ring outwards from those, each pixel the
  mean of its neighbours already given one, as many rings as the width. A halo of the old
  background round a cut-out goes. Content no wider than twice the width has nothing further
  in, and is left as it is, but for what lies within the width's rings of content that has
  (a strand's root: a long thin strand keeps its own colours beyond). Worked tile by tile,
  each read with a margin of twice the width and two pixels round it, which is all its
  pixels' colours can come from, so the result is the same as the whole bitmap's at once.
- **Remove Black Matte** and **Remove White Matte**: the colour a partly transparent pixel
  was blended with (black or white) taken back out of it, as if it had been laid over that
  at its alpha: in sRGB terms, as images are blended where mattes come from,
  `true = (seen − matte × (1 − alpha)) / alpha`. Opaque and transparent pixels are left as
  they are. An anti-aliased edge cut from black (white) then shows no dark (light) rim.
- Scripts: `defringe(width, layers)`, `remove_black_matte(layers)`,
  `remove_white_matte(layers)`.

### Performance with many layers

Editable content does not mean recomputing everything on each change.

- **Only what changed is recomputed.** Every cached tile of the projection knows the
  source tiles that produced it (see *Compositing*), so an edit recomputes the tiles it
  touches and nothing else. A tile also remembers the set of layers it was last checked
  against, and where image objects draw is worked out once for each set (pixel objects
  are asked of their own tiles), so panning an unchanged document checks only the tiles
  newly in view.
- **Editable objects are cached as pixels.** Shapes, text, effects and image objects are
  drawn per tile and redrawn only when they or what they are composited with change; for
  display they cost what a pixel layer costs. Editability costs memory more than time.
  Image objects are cheap enough to redraw as part of the projection tiles they touch;
  objects that are expensive to draw (text, shapes, effects) get a cache of their own.
- **Intermediate caches:** the composite of each group, and of everything below the active
  layer, so painting recombines only the active layer and what is above it, over a stored
  picture of the rest.
- **Previews first:** while something is dragged (the transform box, the Move tool), the
  tiles it changes are drawn at the resolution on screen, so the drag costs what the
  screen holds rather than what the image does. Pixel layers are reduced only under those
  tiles (kept at the level shown for the drag's length, as it comes back over them, while
  they fit the cache's budget beside its own tiles, and none beneath), and where a layer
  repeats one tile its reduced tile is that tile halved, made
  once a level, with nothing beneath it reduced (a drag over a 300,000-pixel white canvas
  shown whole: 23 ms a frame); image objects are drawn through their transform with their
  own resampling (Nearest by area, as above). Tiles the drag leaves alone stay exact,
  and the full-resolution result follows on release (but for the tiles of image objects
  too costly to reduce, which stay drawn at the level: see *Compositing*). A tile over a
  uniform block is made exactly even during a drag, costing no more than a preview. A
  24-megapixel image dragged at 25% takes about 13 ms a frame this way, against about
  90 ms. Heavy effects will preview the same way while their settings are dragged.
- **Saying what is slow:** a performance view lists the layers that cost the most time and
  memory, and offers Rasterize Layer or Stamp Visible for them.

### Diagnostics

When an action changes nothing visible, the editor says why: painting outside the active
selection; on a hidden layer, a locked one, or one whose transparency is locked; at 0%
opacity; where a layer above completely covers the spot; on the layer's mask instead of the
layer; or off the canvas (kept, but not exported).

Built so far, for the commands that erase or copy within the selection:

- **Refused, with the reason as the command's disabled tooltip:** Clear, Cut and Layer via Cut
  with no selection, no layer selected, a selected layer (or a group it is in) hidden or at
  0% opacity, one locked, or one holding a placed image. Inside a selected group, the layers
  hidden or at 0% opacity are left alone, as nothing of them is seen.
- **Nothing erased:** Clear says the layer (or the selected layers) has no pixels within the
  selection, or that nothing in the selected groups is shown.
- **Erased, but nothing that shows changed:** the composite is compared before and after,
  only at the tiles whose content changed (`composite::tiles_changed`, told from the
  compositor's tile keys, nothing composited; then `composite::shows_alike`, composited there,
  stopping at the first that differs, so a change that shows costs a tile or two). If
  nothing shows, the reason is found the same way: the layer above those it changed which,
  hidden, would let it show is named (each tried only at the changed tiles it lies over,
  which are all hiding it can change); failing one, the layers above together; failing them,
  a layer it changed, or a group it is in, too faint (with nothing above, at full opacity it
  would show); failing that, what lies beneath looks the same (a copy of a layer cleared over
  it, say). Layers beneath are not tried as covers: hiding one can let a faint change show by
  taking away what it was drawn over. Only the layers whose pixels changed count, not every
  layer selected.
- **Copy and Layer via Copy** that find the selected layers show nothing add that one of
  them is at 0% opacity, if one is.

## Paste and transform

Pasting opens the **transform box** instead of placing the pixels. The same box transforms
existing layers: Transform (Ctrl+T) opens it on the selected layers; Transform Selection, on
the selection itself (see *Transform Selection*).

- **Transform Again** (Ctrl+Shift+T) does to the selected layers what the last box applied to
  layers did. That is the same map of the image (`DocState::last_transform`, the box's
  `Session::delta`), so a turn about a point turns as far again about the same point. It is
  applied through a box as Transform's is, its pixels kept as pixels where they end on the
  grid. A paste's placing, Transform Selection and Re-apply Placement do not count
  (`Session::repeatable`, chosen when the box opens: `begin_transform_as`). An undo leaves
  it, as in Photoshop. What turns or resizes the whole image carries its coordinates
  (`image_ops::transform_all`), and the image keeps how, since it was opened
  (`Document::carried`, not saved, but compared by `same_as`, so that a flip of an image
  whose layers it leaves alike is still a state of its own); the last transform is kept with the
  image's `carried` when it was made, and done again through the change since (conjugated),
  so a move made before Resize Image 50% moves half as far after it, and a turn turns about
  the same place on the image, whatever has been undone since. Cropping and resizing the
  canvas move the canvas, not the image's coordinates, so change nothing. While a box is
  open, it is refused: apply or cancel the box first, as Photoshop has it.
- **Transform Again as a Copy** (Ctrl+Shift+Alt+T) copies the selected layers first, each just
  above its layer, and transforms the copies, which become the selected ones. Pressed again,
  the next copies go on from them: a few presses make a row, or a ring. The copies are made
  in the box's own pending state (`begin_transform_of`), so the copying and the transform are
  one history state, and a transform refused (one that would put an object past what a file
  can hold) leaves no copies.

- **Where a paste goes:** onto a new layer above the active one, as an image object. A
  button on the box puts it into the active layer instead, baked into that layer's pixels
  when committed. Pasting with no document open makes a new image of the clipboard.
- **Where it starts:** centered on the view at its own size, or shrunk to fit the canvas
  when larger (a setting). Paste in Place (Ctrl+Shift+V) puts a copy made in Opal Studio
  back where it was copied from, and anything else at the canvas's top-left corner. A
  script's paste or place, which cannot see the view, starts centered on the canvas at its
  own size (a placed file's print size, if asked), whatever the setting, so that what it
  says it gets: its `fit` fits it to the canvas when asked (`inside`, `cover`, or `shrink`,
  inside only if larger), and its answer says where the box ended.
- **Handles:** drag inside the box to move; corners scale, edges scale one side, and a
  handle above the box rotates around its center. The aspect ratio is locked by default;
  Shift, or the lock button on the box, frees it. Ctrl scales from the center. Shift while
  rotating steps by 15° (adjustable). Dragging outside the box rotates too.
- **Snapping** (`snap.rs`), the same wherever something snaps: this box (a paste's, a
  transform's, Transform Selection's), the Move tool, and the Select tool's shapes and their
  box. The lines: the canvas's edges and center; the edges and centers of the other visible
  layers (of what each holds: the box round its pixels, or round an image object's frame
  as it is transformed); and those of the box round what is selected
  (`arrange::selection_box`), but not when it is the selection that moves. Snapping is
  **sticky**: what snaps is never pulled onto a line as it comes near; once it reaches or
  crosses one, between one pointer position and the next however far apart (a fast drag
  does not jump past it), it stops on it and stays there while the pointer goes on, until
  the pointer is the snapping distance past the line, either way (crossed in one jump that
  already went that far, until the pointer next moves; a frame drawn again with the pointer
  still changes nothing); then it follows the pointer again, exactly, nothing gathered.
  What begins a drag on a line (a box fitted to the canvas, or left on a line by an earlier
  drag) stays on it the same way. Of several lines crossed at once, the first along the way
  holds it; let go, it stops on the next it meets, or on one
  the pointer crossed while it was held and is not yet the snapping distance past; going
  back over the line it left is a crossing like any other. While something is stuck, a
  thin magenta line runs across the view along each line it is on. Alt toggles snapping
  during a drag, a button on the box toggles it until clicked again, and the snapping
  distance (on screen, 8 points by default) is adjustable. Moving, the box's edges and
  center snap, each axis on its own (moving kept horizontal, vertical or diagonal with
  Shift, it stops where that line of motion crosses a snap line); scaling, the corner or
  edge dragged does, the corner's two coordinates each on its own. A corner with the
  aspect kept, and an edge, can only move along one line (the diagonal, or across the
  edge): it stops where that line crosses a snap line, and the snapping distance is
  measured along it. No snap is made that would squash the box (`snap::squashes`): make a
  side shorter than the pointer has it and shorter than the snapping distance (or, for a
  side that began shorter than that, than it began), as onto a line through the corner held
  still. A box the pointer has made thin, or that was thin already, still snaps.
- **On the box:** Fit (into the canvas), Fill (cover the canvas), the aspect lock, snapping,
  Into active layer, and Commit and Cancel, also on Enter and Esc, so the box never
  lingers like GIMP's floating selection. While dragging, the box shows the size and angle.
- **Settings:** the resampling method (*Resampling*), and the numbers: position, size in
  the user's unit and in percent, and angle, each editable.
- **Exact numbers by the box:** a button on the box opens the same numbers beside it
  (`box_fields`), beside the box and its toolbar (to the right, else the left, else the
  view's corner), so a paste can be put in a rectangle typed in any unit without leaving
  the canvas. The crop box has the same fields and button, and so has the box round the
  selection's last shape. The fields give the numbers first (position, size, scale, angle)
  and the unit; then a line saying in words what the position measures ("x, y: box's top
  left, from canvas's top left"), which opened shows the two grids that choose it; then
  the Align grid. So the tool settings, which have half the right column in the starting
  layout, show a paste's numbers without scrolling (the crop box's come after the crop
  tool's own settings, and show so in a window maximized on a full-HD screen at 125%: the
  line saying what the position measures goes after the numbers for that reason). The
  panel by the box has a header naming the box ("Paste", "Crop box", "Selection's box"),
  a help button and a close button (×, "Close the numbers. The box stays as it is.":
  testers took the numbers button pressed again to be the only way out, and feared it
  would undo the box); the numbers button's own tooltip says the same while they are
  open. The fields report what they were asked (`box_fields::Done`, `PanelAsked`) rather
  than reach into the app's state, and the caller answers (`box_fields::answer`).
- **Help:** the line saying what the position measures has a help button of its own, and
  its opened body starts by saying that its choices move nothing, only what x and y
  measure (testers chose a point, saw the box stay, and took the marks for where it should
  have gone). Both open the help page *A box's numbers* (`HelpTopic::BoxNumbers`), which
  says what every number, the grids and the marks do. The line's toggle, its stop for Tab,
  is read out as the line, open or not. The line wraps only where it does not fit (in the
  tool settings), and the panel's header is as wide as the fields under it.
- **Align:** a 3 × 3 grid of buttons, each drawn as a frame with a small box in its place,
  and a menu of what to align with (**Align to**: the canvas; the box round what is
  selected, but not for the selection's own box (the Select tool's, or Transform
  Selection's), which would move what it is aligned with; or what a layer holds; kept per
  image as `DocState::align_to`, located as the position's origin is, the canvas shown in
  its stead while it cannot be, and the user's choice kept until another is picked from the
  menu, the canvas too). The box round what is selected is worked out once for each
  selection (`arrange::selection_box`, shared with Layer › Align): walking a mask can take a
  while, and the fields and marks ask for it many times a frame. A button puts the bounds
  round the box against that point (`box_fields::aligning`): their corner in the corner,
  the middle of a side on the middle of the side, their center on the center, so a click
  centers the box or puts it in a corner, turned, flipped or sheared as it may be, and
  whatever the position measures. A box whose sides run along the axes goes on whole
  pixels along each axis it is a whole number of pixels across (to the nearest, ties
  toward the top left, as a paste is centered; worked out from the whole size, not the
  bounds' difference, whose rounding would tip a tie from frame to frame), so that a
  picture of odd size centered stays sharp, flipped or turned a quarter as well, and a
  selection's edges whole. Aligning a box that places layers (the transform box) with a
  layer enters its x and y as if typed, from that layer's point, where the box's own point
  (as a placement reads it back, where its name says) is on it (an upright box, as near as
  a pixel), so that its placement keeps it aligned with that layer, for Re-apply to follow
  (`box_fields::align_entries`). Aligned with the canvas or the selection, which a
  placement does not keep, or a turned box by its bounds, nothing is entered: it would only
  take the place of a number typed before, which the placement keeps while the box is still
  where it says and drops once the box has moved. The button whose placing holds already is
  shown chosen; pressing it moves nothing, but aligned with a layer enters its x and y all
  the same (a paste aligned with a layer it lies on already is aligned with it as much), as
  its tooltip says. The one under the pointer, or else with the focus, shows on the canvas
  where it would put the box, as an outline faintly filled. Like the grids of points, it is
  one stop for Tab (a button whose placing holds, else the center's), and the arrow keys
  move the focus within it. The dots of the measuring grids looked like the places to put
  the box, and choosing one moved nothing: this grid is what moves it. Under *Placed by*, a
  position kept from a layer says which ("x = 0, from the center of “Logo”"): a plain 0
  would read as no place at all.
- **What the position measures** (the line "x, y: …", opened): the position is that of the
  box's point (**Box point**, a 3 × 3 grid, a preference: its top-left corner unless
  another is chosen), turned with it; a size typed scales along the box's own sides about
  that point, and an angle turns about it, so the numbers typed stay as typed. **Measured
  from**: the position counts from a point (one of the same nine) of the canvas or of a
  layer (the bounds of what it holds), kept per image (`box_fields::Origin`), located in
  the image as it was before the box opened, so a layer the box moves counts from where it
  was (its numbers then are how far it has moved); a layer gone or emptied shows the
  canvas's corner, without forgetting the choice. The menus list the layers only while
  open. Vector paths' nodes, text boxes' corners and guides are to join the layers as
  things to count from and align with (`box_fields::Base`) when they come. Scripts name
  it as `from_layer` and `from_anchor` (place, paste, transform, crop), located when the
  call is made (a paste read later counts from where the layer was then). Choosing either
  point moves nothing: it changes what the numbers measure, as a unit chosen does (and as
  other editors' reference points do), so that choosing the point to scale or turn about
  never moves the box; another unit, point or origin chosen shows the numbers measured so
  in the same frame (egui is asked for another pass). Each grid of points is one stop for
  Tab, the point chosen, and the arrow keys move the choice, as in a group of radio
  buttons. While the pointer or the focus is on the position (or a fit rectangle's
  fields), or on the line saying what it measures (opened or not), the canvas marks it,
  in a colour of its own so as not to be taken for the box or the selection: a cross at
  the point measured from, a ring round the box's point (round, not over, the handle
  there), and between them a line along the image's x and then its y, each named with its
  value as the fields show it, in their unit and to their places ("x = 200.5 px";
  `box_fields::*_PX_DECIMALS`), so the marks read as a measurement and not as
  where the box ought to go; drawn only where in view.
- **What the fields show on the canvas** is painted after the panels: the canvas is drawn
  before the tool settings, so it queues its box (`box_fields::mark`), and the app paints
  over it (`box_fields::paint_marks`) what the fields have said, in the same pass, they
  are doing for that image: measuring, or a point of the Align grid under the pointer.
- **Fit into a rectangle:** the transform box's fields also hold a rectangle, kept per
  image (the canvas, whatever it is then, until one is typed; at the same reference
  point), with *Fit inside* and *Fill*, which keep the box's proportions and its turn and
  fit it, as it lies, inside the rectangle or over it, centered (the same fitting as the
  box's Fit and Fill buttons do with the canvas: `transform::fitted`), and *Stretch*, which
  makes the box exactly the rectangle, upright. Scripts' `fit` goes through the same code
  (`api::place_box`), with `shrink` besides (inside, but never enlarged:
  `transform::fitted_by`), and given no sides, fits the box to the canvas, as Fit and Fill
  do. A mirrored box's points are where their names say (its height runs the other way
  from its frame's).
- **Place** (File, Ctrl+Alt+O) opens the transform box on an image file, as a paste of it
  (onto a new layer named after the file; the history state is "Place"), by default at
  the file's **print size**, as most image editors place (scaled by its resolution against
  the image's, across and down, so a file whose pixels are not square keeps its shape: a
  2-inch logo at 300 ppi is 144 pixels in a 72 ppi image), before the fit to the canvas a
  large one gets. A file that does not say its resolution is placed pixel for pixel
  (taking it for 72 ppi, as some editors do, would make a screenshot tiny in a 300 ppi
  image), and so, with a warning, is one whose resolution is too far from the image's
  for its box to stay within what an image's placing may scale by (`MAX_SCALE`). A
  preference (Transform › Place at the file's print size) chooses; a button on the box,
  shown when the file's resolution is not the image's, switches one placing between the
  two and becomes the preference, as the box's other switches do. The session's
  `PasteInto.print` records the scale each placing gives (fit included), so the switch
  gives exactly the other one's size, scaled along the box's own sides about its center
  (a size or turn given meanwhile stays, relative to it), and lands on whole pixels when
  that is the file's own size, upright. Scripts: `place(print_size=…)`, the preference
  unless given.
- **Open as Layers** (File) opens several image files at once, a layer each, named after
  its file (`AppState::open_as_layers`). No box: each goes in pixel for pixel, centered on
  the canvas (by whole pixels, rounding toward the top left), above the active layer, the
  first file lowest, all as one history state ("Open as layers"); the new layers are
  selected and the topmost made active, ready to align or arrange. With no image open, a
  new untitled one is made the size of the first file, at its resolution if it says one
  (the default resolution if not), as Open and a paste make one (`AppState::image_for`,
  which says too when the file's pixels are not square). A file that cannot be read is left
  out and said, with what reading the others warned of, refused or not; if none can be read
  nothing is opened. Files are read as Open and Place read them, in the background (below).
  Place remains the way to bring in one file to position and size.
  Scripts: `open_as_layers(paths)`, a parameter of the kind `paths` (a list of absolute
  paths, at least one; the Python package takes any sequence, or one path alone, and makes
  each absolute against its own folder, as it does a `path`; MCP's schema is an array of
  strings), returning `{document, layers}` and `notes` if there is anything to say.
- **Reading files in the background** (`opening`): Open (from its dialog, or files dropped on
  the window), Place and Open as Layers, and scripts' calls of them, read and decode their
  files on a worker thread, so the window keeps answering while a large one is read; the
  status bar says what is being read and that Esc gives it up. What was read is used as a
  paste is (`read_then`, `poll_files`): in the order asked for, into the image that was
  active then (dropped, and said, if it was closed meanwhile; Open as Layers asked for with
  none open makes a new one, whatever is active by then), once nothing the user is in the
  middle of would be ended by it (`AppState::waits_for`, which a paste waits by too: a
  dialog, a drag, an edit under way on that image, a box opened there since); meanwhile the
  status bar says what it waits for. What was read is used between frames, never inside
  whatever asks for another file (a script's call would take what it tells the user as its
  own). A script's call is answered once it has been used; refused then, the user is left
  where they were: on the image they were on when it was made, if they stayed on the one it
  named (as for a call refused at once), else on the one they went to; their layers not put
  back, which they may have chosen since. A notification's failure, which no one hears, goes
  to the user, as what opening, placing or Open as Layers has to say does, and its
  connection is answered still (it reads its next request only then); so does what an edit
  a notification began tells. A file asked for again while it is read
  opens once. A reader that fails unexpectedly (a decoder's panic) says so of its file; the
  others are read still. Files named on the command line are read before the window opens,
  there being nothing to keep answering yet. Only the first argument can choose a mode
  other than the window (`--mcp`, `--headless`, `--serve`: `command_line::launch`, which the
  console launcher shares, see *Scripting*); the window's arguments are files, but for an
  option (an argument beginning with `-`, or `/?` on Windows): `--help` (`-h`, `/?`) prints
  the usage, every mode and option a line each (`command_line::help`), and `--version`
  `Opal Studio <version>`, wherever they are (and where a mode takes its first argument,
  whatever follows: `--headless --version` is never Python's, `--serve --version` never a
  connection file), and the program ends with exit code 0; any other (a mode's anywhere but
  first, `--python` without `--headless`, or one it does not know) is refused, naming it,
  saying how to open a file of that name, and pointing to `--help`, with exit code 2, rather
  than opened as a file. The modes' own arguments are checked there too, and refused alike:
  `--mcp` takes none, `--headless` a script (given to Python as given, `-c` and `-` too)
  after an optional `--python PATH` (`command_line::Script`), `--serve` one connection file,
  which is not an option (`command_line::serve`: one it knows is named as such, `--serve
  takes a connection file, not --python`, any other as unknown). What the arguments only ask
  to be told (`command_line::Answer`: the help, the version, what is wrong) both binaries
  say through `command_line::start` (see *Scripting*). After a `--` every argument is a
  file, whatever it begins with.
- **One history state:** the whole session in the box, from paste to commit, is one entry
  ("Paste" or "Transform"). Cancel leaves the document as it was.
- **The clipboard:** PNG first (keeping 16-bit color and transparency), then the other
  image formats the clipboard offers, then copied image files. Reading and decoding run on
  a worker thread, so a large image never holds up the interface; the box opens when it
  is ready, on the image that was active. What the user started in the meantime comes
  first: the paste waits for a dialog to close, a drag to end, or a box opened (or crop
  box changed) on that image to be finished, and is dropped if the image was closed.
  Esc cancels a paste being read, unless a box on screen takes Esc first (the status bar
  says Esc cancels only while it does); a paste waiting for a dialog or box to close is
  placed in a box of its own, where Esc cancels it.
  Copy (Ctrl+C) copies the selected layers within the canvas; Copy Merged (Ctrl+Shift+C)
  everything visible within the canvas. Copies are encoded and written on a worker
  thread too, in the order made, and a paste waits for one still being written. On
  Windows a copy goes on the clipboard as a 16-bit PNG (for programs that read PNG), an
  8-bit bitmap with transparency (`CF_DIBV5`: bit fields, with the colour masks repeated
  after the header, where Windows writes them and Paint.NET and the `image` crate read past
  them), and a plain bitmap over white as `CF_DIB` and as the system's `CF_BITMAP` (given
  rather than left to Windows, which makes both from the `CF_DIBV5` and, missing its
  masks, garbles them), in one go; elsewhere as an 8-bit image. A copy made in Opal Studio keeps
  its full precision for pasting back into Opal Studio.

## Image size, crop and rotation

- **Crop tool** (C): a box over the canvas with handles, starting as the whole canvas;
  dragging outside it draws a new one, and so does dragging inside it while it is untouched,
  as other editors' crop tools draw one across the image (that drag is far likelier meant to
  mark what to keep than to slide the whole canvas over what lies beyond it, which the
  box's edges and numbers still do); inside a box of the user's own, a drag moves it. A drag
  draws a new box only once the pointer has gone a few points both across and down the
  image (measured before the box is given a pixel's side at least, or the ratio): less is a
  click, a slip, or a press held still (which egui counts as a drag), and leaves the box as
  it was; so does a drag on the untouched box that leaves it cropping nothing (a handle
  pressed and let go). Each drag keeps the box as it was before it (`crop::CropDrag`) to
  go back to. The box of the user's own (`DocState::held_crop`; private, read through it)
  is kept with the history state and canvas it was made on, and holds no more once either
  changes (an edit, an undo or a redo: Resize Image or Trim, and a flip too, which leaves
  the canvas as it was but not what the box framed); until there is one, the box is the
  canvas, whatever it is then (`DocState::crop_box`). Shift, with the ratio free, keeps a
  box's proportions as it is resized, and draws a new one square. Aspect ratio free, the
  original, or a preset (1:1,
  4:3, 3:2, 16:9, 5:4) or custom one, either way round; guides (rule of thirds, grid, or
  none); what is cropped away is darkened (adjustable). **Straighten:** dragging outside
  the box's corners rotates it; the content is turned to match when committed. Enter
  crops; Esc puts back a box of the user's own, and with the box untouched goes on to
  whatever else takes it (a paste being read, Before and After). Cropping only moves the canvas, so nothing is lost, unless *Delete
  cropped pixels* is set. A crop box larger than the canvas enlarges it. Straightening and
  deleting cropped pixels change every layer, so they wait while a layer is locked.
- **Crop to Content** shrinks the canvas to the visible content.
- **Trim** (Image › Trim…, as Photoshop's): the canvas cut in to the image's content, by
  what its borders are: transparent pixels (as Crop to Content does at once), or the colour
  of its top-left or bottom-right corner, within a tolerance (0 to 255, the largest
  difference of a channel, in the image's 8-bit sRGB terms: a scan's slightly uneven white
  margin is trimmed with 10 or so); and from which sides (top, bottom, left, right; all, by
  default). Worked out off the interface thread, on the image as it shows (its visible layers
  composited a strip at a time from each side inwards, each strip a row or column of whole
  tiles, as the image is composited, so that each is composited once: only what borders is
  read), cancelled from the status bar: a row or column goes while every pixel of it is the
  border's (`image_ops::trimmed`). One history state ("Trim"); nothing to trim is said (no
  failure: a script's call is answered, with the note), and nothing but border refused,
  saying so. The dialog starts as it was last left. Scripts: `trim(based_on,
  tolerance, top, bottom, left, right)`, answered with the canvas.
- **Reveal All** (Image): the canvas grown to hold all there is, every layer's content,
  hidden layers too, as well as what it holds now (it never shrinks): what a move or a
  paste left past its edges comes back into view. One history state; already all shown,
  says so; refused, saying so, if all of it spans more than a canvas's largest side (which
  would leave some out). Scripts: `reveal_all()`, answered with the canvas (as
  `crop_to_content` is).
- **Resize Image:** a size in any unit or in percent (aspect ratio locked by default), a
  resolution, and a resampling method. A new resolution keeps the pixels and changes how
  large they print (one history state, "Change resolution", and no pixel touched, so it
  may be given while a layer is locked, which a new size may not), or, with *Keep the
  print size*, changes the pixel size with it; the size the fields show is
  at the new resolution, and the dialog says how large the image will print. Image objects are scaled with the canvas. Pixel objects too become
  image objects, keeping their pixels (enlarging again later loses nothing), unless
  *Resample pixels* is set, which resamples them now for a smaller file; the dialog says
  which happens.
- **Resize Canvas:** a size, with an anchor (one of nine points) for where the old canvas
  sits in the new, or the margins to add on each side, in any unit. Only the canvas
  changes.
- **New Image:** a size in any unit at a resolution, with presets for screens, paper (A
  sizes, Letter, Legal, Tabloid) and photos, the paper and photo ones at 300 ppi. Changing
  the resolution keeps a size shown in a unit of length (the pixels follow), and one shown
  in pixels; rounding to whole pixels is done from the size the resolution change began
  at, so dragging the resolution does not drift.
- **Rotate:** quarter turns either way, half a turn, flip horizontally or vertically
  (exact for pixel objects), and Rotate by an angle, which can grow the canvas to fit.
- **The largest canvas** is 300,000 pixels a side (Photoshop's limit, for its
  large-document format; zooming out reaches 1/1024 so that it fits a window). A layer
  filling it would take 720 GB, so a canvas that large is for content that leaves most of
  it empty or uniform: those tiles cost nothing (a new white canvas is four tiles), and
  work needing more memory than is free is refused (see *Size limits*). Shown whole, it
  costs the view about what the screen shows (see *Compositing*).

## Export

Export writes PNG (8 or 16 bits) or JPEG (with quality, and the background that
transparency is flattened onto), at the canvas's size or a chosen one: any unit or
percent, aspect ratio locked by default, with a resampling method. Export never changes
the document. The file records the document's resolution (PNG `pHYs` in pixels per
meter; JPEG JFIF density in whole pixels per inch or per centimeter, whichever is nearer),
unchanged when exporting at another size, so a size typed in inches is the size the file
prints at. The image is made and encoded a band of rows (a tile's height) at a time and
streamed into the PNG or JPEG encoder, so exporting at the canvas's size holds one band,
never the whole image; at another size it holds the canvas once more (averaged in blocks
first when shrinking by 2 or more; otherwise composited as one, tiles alike made once,
cancellable between batches of tiles), with its edge pixels copied outward as far as the
filter reaches, which the bands are drawn from. A PNG holds alpha only if a pixel written
is not opaque at its depth (8-bit alpha 255, 16-bit 65535), so that an opaque picture
comes out RGB, as it most likely went in, and a quarter smaller: it is written without
alpha first and, once a pixel needs it, written again from the top with it
(`image_files::png_of`), the bands made again from what they are drawn from
(`Exported::rewind`; a transparent picture usually shows it in its first band), the
progress counting each pixel once; the bands' maker makes a round in the pool and waits
for the next ask out of it (`Maker`), so that no pool thread sleeps through the encoder's
tail. So too the PNGs the `image` query answers with, and the 16-bit PNG a copy puts on the
clipboard. A
JPEG is at most
65,535 pixels a side (the format's limit): the dialog says so and offers no export past
it.

## Metadata

What a photograph's file says about it besides its pixels: the camera's EXIF, the IPTC
fields news and stock agencies fill in, and XMP, which carries both and anything else.
Opal Studio keeps all of it from opening to export, shows and edits what matters, and lets
export leave out what gives away more than the user means to.

- **Kept as it was read.** Opening a JPEG or PNG keeps its EXIF (the TIFF structure, maker
  notes and all), its XMP packet (a JPEG's Extended XMP joined to it), and its IPTC IIM (in
  a JPEG, from Photoshop's APP13 block, with whether the block's digest says a program
  unaware of XMP changed it since; in a PNG, ImageMagick's "Raw profile type iptc" text)
  whole, as bytes (`opal_core::document::Metadata`, the document's `metadata`), and the
  native file keeps them (`metadata/exif.bin`, `metadata/xmp.xml`, `metadata/iptc.bin`;
  format version 4, written only by a file that has some). A new image has none. Open as
  Layers and Place take a file's pixels, not its metadata, as Photoshop does. Each part is
  parsed once as it is read, to keep only what reads as what it should be (`Raw::into_metadata`),
  and then kept as bytes, parsed again only when it is shown, edited or exported; what Opal
  Studio does not understand
  goes out as it came in.
- **Read and written by code of our own** (`opal_io::metadata`): the JPEG segments and PNG
  chunks (`container`); EXIF's IFDs (`exif`, with the standard tags' names in `tags`);
  IIM's datasets and Photoshop's block (`iptc`); and XMP (`xmp`): RDF/XML read (with
  roxmltree, which refuses DTDs and is held to a million nodes, and read 64 levels deep at
  most, past which a crafted packet would overflow the stack) into XMP's data model, every shorthand RDF allows, and
  written back from it, so that a property edited is written alone and every other kept,
  Lightroom's develop settings and a file's history included. No crate kept maker notes
  intact through an edit, which is the crux.
- **EXIF is edited in place.** The bytes are kept as they are and only grow: a value that
  fits where it was is written there; one that does not goes at the end, its entry pointed
  there; an IFD that gains an entry is written anew at the end and pointed to; what an edit
  leaves unreferenced is zeroed, so nothing removed for privacy survives as bytes no one
  points at. Offsets counting from the start of the structure (a Canon's or a Sony's maker
  note's) therefore stay right. Zeros left at the end (a thumbnail removed usually lies
  last) are trimmed. A JPEG's APP1 holds at most 64 KB; EXIF past that after trimming is
  left out of the JPEG, and export says so (with a script's answer, or once the file is
  written). A fraction is written as near as a RATIONAL can hold it (1/8000 stays 1/8000:
  continued fractions, `Value::rational`). EXIF with no tag left is not written at all.
- **What export makes true.** The pixels are exported upright, so the orientation is
  written as 1; the size is the exported one (EXIF's ImageWidth and ImageLength,
  PixelXDimension and PixelYDimension, and their XMP copies, where present); the resolution
  the image's; the modification date now (EXIF DateTime, with OffsetTime its zone and the
  camera's SubSecTime gone, as they qualify it; `xmp:ModifyDate`, `xmp:MetadataDate`), and
  EXIF's Software Opal Studio. A thumbnail's offset is taken at its word only where an image
  can lie (past the header, clear of every IFD), so a damaged one zeroes nothing else. The embedded thumbnails (EXIF's IFD1,
  XMP's `xmp:Thumbnails`) are dropped, as they show the image as it was, cropped-away parts
  included. Of Photoshop's APP13 block only the IIM goes out, with its digest worked out
  again; an IIM whose digest said it was newer than the XMP is first carried to the XMP (and
  EXIF), as the guidelines would have it, so that the new digest's saying they agree is true
  (`metadata::sync::reconciled`: every dataset XMP holds too, where the IIM has it).
  XMP too large for a JPEG's segment is split into Extended XMP, its largest
  properties moved, as XMP's part 3 says.
- **Export chooses what goes out** (the `export.metadata` preference, shown in the Export
  dialog; scripts `export(metadata=…)`):
  - *All* of it.
  - *All but the place and serial numbers* (the default): no GPS (EXIF's GPS IFD, and any
    XMP property whose name speaks of GPS, latitude, longitude or altitude, in any schema: a
    drone's own as well as EXIF's), no named place (IIM's location shown, sublocation, city,
    state and country; their XMP), no
    serial numbers or owner (EXIF's BodySerialNumber, LensSerialNumber and CameraOwnerName;
    XMP's `aux:` and `exifEX:` ones), and no maker note, which holds serial numbers in most
    cameras' and cannot be told apart from the rest of it without a decoder per maker. What
    makes a photograph worth sharing (camera, lens, exposure, date, description) stays; where
    someone lives does not leave by accident.
  - *Copyright and contact only*: the creator, the copyright notice, its status and web page,
    the creator's email and website, credit and source; EXIF's Artist and Copyright alone.
  - *None*.
- **File Info** (Image tab, Ctrl+Shift+Alt+I, as in Photoshop) shows the capture and edits
  what describes the image:
  - *Capture*, read only (`metadata::capture`): camera (make and model), lens, shutter,
    aperture, ISO, exposure compensation, focal length and its 35 mm equivalent, flash,
    program, metering, white balance, when it was taken (with its fraction of a second and
    time zone, if known), where (latitude, longitude, altitude), and the software it went
    through.
  - *Description*, edited (`metadata::Description`): title, caption, creators, the
    creator's email and website, copyright notice, copyright status (copyrighted, public
    domain, not said), copyright web page, keywords. Each is read as the Metadata Working
    Group's guidelines say: XMP first, then IIM (first, if its digest says a program unaware
    of XMP changed it since), then EXIF. Written, it goes to XMP (made if there is none), to
    the IIM if there is one, and to EXIF's ImageDescription, Artist and Copyright where it
    has them, so that whichever a program reads, it reads the same.
  - The edit is one history state ("File info"), undone like any other.
- **Templates:** the creators, contact and copyright fields saved by name (Preferences keep
  them), applied in File Info in one click, filling what they hold and leaving the rest.
- **Scripts read and write all of it** (`metadata::json`): `metadata()` gives the
  description as File Info edits it, the capture as it shows it, every EXIF tag (IFD by IFD,
  by name, or `0xNNNN` if unknown; whole numbers as integers, fractions worked out), every
  IIM dataset (by `record:number`, a list of texts) and every XMP property (by
  `prefix:name`, or `{namespace}name`; an alternative as `{language: text}`, a structure
  as an object). `set_metadata(changes)` changes any of them, in that same shape, as one
  history state ("Set metadata"), `null` removing what it names, the description written
  as File Info writes it. `file_metadata(path)` reads a JPEG's, PNG's or Opal Studio file's
  without opening its image (`metadata::file::of_file`, `native::metadata_of`), and
  `set_file_metadata(path, changes)` rewrites a JPEG's or PNG's in place
  (`metadata::file::rewrite`): its image data untouched, neither decoded nor encoded again,
  written as given (the image is the file's own, so nothing is made true of it as export
  does). Only the parts the changes changed are written; the others stay as the file has
  them, what Opal Studio could not read among them, and an IIM's digest saying it is newer;
  in a JPEG, Photoshop's other resources stay too (a clipping path, say). Replaced
  atomically. Reading a file's metadata reads only what comes before and between its image
  data. A tag set keeps the type it has (or EXIF gives it), so what the query gave goes
  back as it was; a comment (EXIF's UserComment, GPS's processing method and area) is
  read and given as text, written with its character code (ASCII, or Unicode in the
  structure's byte order); a key that is no XML name (XML 1.0's characters) is refused.
  A part a change leaves as it was keeps its bytes, so it is neither a history state nor
  written. That is how a folder of photographs has its capture times shifted, or is
  renamed by them.
- **What more than one part holds is kept in step** (`metadata::sync`): IIM's datasets that
  XMP holds too (IPTC Core's mapping: title, caption, its writer, headline, keywords,
  creators and their title, credit, source, copyright, instructions, job id, the place's
  city, sublocation, state, country and its code, urgency, categories, the date and time
  created as one property, genre and subject codes taken from IIM's "source:number:name"),
  and EXIF's ImageDescription, Artist and Copyright. A script's change to one is carried to
  the others (a removal too, though it emptied its part), unless it changed them as well
  (then each keeps what it was given: XMP's, then IIM's, read first); what a change names
  but leaves as it was is carried nowhere (the query's EXIF given back carries no camera's
  caption over the user's). EXIF is given only tags it has, an IIM is not made where there
  is none, and genre and subject codes are not carried back to IIM, its numbers and names
  not being known there. The date created goes from XMP only with IIM's date (a time set
  alone has nowhere to go), and IIM's date and time, changed, must be as IIM writes them
  (CCYYMMDD; HHMMSS and the zone; a file's own given back unchanged is taken as it is,
  `sync::is_iim_date`, `is_iim_time`). A time not as IIM writes it is left off XMP's
  date. An IIM a program unaware of XMP changed is carried to
  the XMP first, by whatever writes them (File Info's `with_description` included, which
  the description is written through: XMP's fields set, and carried as a script's change
  to them is). So the digest written with the IIM, which says the two agree, is true.
- **Rewriting a file** keeps its parts in their places: written alone, XMP and IIM go after
  the EXIF kept, which readers look for right after SOI (JFIF aside); in a PNG, an IIM among
  ImageMagick's "Raw profile type 8bim" (Photoshop's resources) is taken out of them when the
  IIM is written (in its own chunk) or removed, the other resources kept. A change to a part
  the file has but Opal Studio could not read (XMP no XML reader takes, say, or Extended XMP
  that did not join: segments of the GUID the standard packet names, not those of another a
  program left behind, rewriting the packet) is refused rather than written over it, as is XMP made that would not
  read back. A JPEG's fill bytes
  before a marker are skipped in reading only its head, as in reading it all.

## Thumbnails

Each layer in the layers panel shows a thumbnail of its content within the canvas
(small, large, or off), and hovering a state in the history panel shows a thumbnail of
the image at that state. A thumbnail averages a few point samples of the composite per
thumbnail pixel, which costs a millisecond or two however large the image, so it is made
when first shown and remade only when what it shows changes.

## Text

Text objects stay editable permanently, including when placed into an existing layer.
**Area text**: dragging the box reflows the text. **Point text**: dragging scales it. Full
Unicode: shaping, bidirectional text, line breaking, font fallback (emoji, CJK).

## Adjustments

Levels, curves, hue/saturation, gradient map, and the channel matrix. Each adjustment can be
used three ways:

- as an **adjustment layer**, which changes the layers beneath it and stays editable;
- **applied once** to the selection, or to the whole layer when nothing is selected;
- **painted** with the Adjust brush (see *Painting and retouching tools*), optionally limited
  to matching colors by *Color match*.

### The adjustments and their settings

What each adjustment of milestone 5 offers. Throughout:

- **Channels are a chosen color model's** where an adjustment works on channels (Levels and
  Curves on RGB, on Lab's or OKLab's lightness, on any channel of any model), and colors are
  judged in OKLCh by default (hue ranges, vibrance, saturation), where equal steps look
  equal; the RGB-based way stays a choice.
- **Samplers** (black, gray and white points) and **on-image adjustment** (dragging on the
  image changes the setting for the color under the pointer) wherever they apply; the
  histogram is shown beside settings that read it; every adjustment's settings can be saved
  as named presets.
- **No legacy algorithms** are carried (Photoshop's legacy Brightness/Contrast, its legacy
  sharpening, Variations): one way each, done well.

The adjustments, in the order milestone 5 builds them:

- **Levels:** channel (composite or each); input black, white and midtone (gamma); output
  black and white; the three samplers; Auto, with its options (the method: contrast per
  channel, monochromatic contrast, finding dark and light colors, brightness and contrast;
  clipping fractions for shadows and highlights; target colors for shadows, midtones and
  highlights; neutral midtones snapped); clipping shown while a point is dragged with Alt.
- **Curves** (the curve editor of milestone 0): channel; points added, moved, deleted and
  typed (input and output); each point smooth or a corner; a curve drawn by hand, and
  smoothed; on-image adjustment; the samplers; Auto with Levels' options; the display (grid
  4×4 or 10×10, histogram, each channel's curve over the others, baseline, intersection
  lines, values as light 0-255 or as ink 0-100%).
- **Hue/Saturation:** range (all, or a hue family with its boundaries and fall-off widths
  dragged on the hue bar); hue, saturation, lightness; colorize (one hue, its saturation and
  lightness); on-image adjustment (a drag picks the range and changes saturation; with Ctrl,
  hue).
- **Gradient Map:** the gradient (color and opacity stops, midpoints), reversed, dithered;
  the color model it interpolates in (OKLab by default, sRGB as Photoshop does, or smooth
  through the stops).
- **Channel Matrix** (the Channel Mixer, and more): see *Channel matrix*.
- **Brightness/Contrast:** brightness and contrast, worked on perceptual lightness so that
  extremes roll off rather than clip.
- **Exposure:** exposure in stops, offset, gamma; in linear light.
- **Black & White:** a weight for each of reds, yellows, greens, cyans, blues and magentas,
  or finer, a curve over hue; tint (hue, saturation); on-image adjustment; Auto (weights
  from the image's colors); presets.
- **Vibrance:** vibrance (muted colors more, skin tones protected) and saturation.
- **Color Balance:** the tonal range (shadows, midtones, highlights, where they split
  adjustable); cyan-red, magenta-green and yellow-blue; preserve luminosity.
- **Shadows/Highlights:** for shadows and for highlights each, amount, tonal width and
  radius; color correction; midtone contrast; black and white clipping.
- **Color Lookup:** 3D lookup tables (`.cube`, `.3dl`), abstract and device-link ICC
  profiles (through the color management of milestone 5); the order of the table's data
  where a format needs it; trilinear or tetrahedral interpolation; the files loaded kept in
  the image, so that it looks the same on another computer.
- **Photo Filter:** a preset (warming and cooling filters, and colors), or any color;
  density; preserve luminosity.
- **Invert** (all channels, or lightness only), **Threshold** (the level, on the histogram;
  by luminance or a chosen channel; an edge width, so that the edge can be smooth),
  **Posterize** (levels per channel; even steps in a perceptual space, or in RGB), and
  **Desaturate** (to lightness, in linear light).
- **Auto Tone, Auto Contrast and Auto Color:** Levels' Auto, each with its method, as
  commands.
- **Clarity:** local contrast at a chosen scale (amount, radius), with halos held back.
- **Equalize:** brightness spread evenly; from the selection's histogram, applied to the
  selection or to all.
- **Solarize:** a threshold above which tones are inverted, and how softly.
- **Selective Color:** the range (reds, yellows, greens, cyans, blues, magentas, whites,
  neutrals, blacks); cyan, magenta, yellow and black; relative or absolute.
- **Develop:** see milestone 5 in `roadmap.md`; its settings are the raw developer's.
- **Replace Color** comes with color-range selection (milestone 8), whose sampling it uses:
  the sampled colors (added to and taken from), fuzziness, localized clusters and their
  range, the replacement (hue, saturation and lightness, or a color), and the mask shown.
- Not carried: Variations (live previews make it pointless); HDR Toning and Match Color come
  later (*Later* in `roadmap.md`).

### Channel matrix

Each pixel's color, in a color model the user picks, is multiplied by a 3×3 matrix of
weights, and an offset is added:

```
out = M · in + k          M: 3×3 weights;  k: one offset per channel
column j of M: where input channel j goes (into itself and into the other two)
row i of M:    what output channel i is made of
```

- **Two views of the same matrix:** by source ("where does this channel go", the columns)
  and by output ("what is this channel made of", the rows, as in Photoshop's Channel Mixer,
  which works only in RGB and CMYK).
- **Channels are normalized** before mixing (to 0..1, or −1..1 for signed channels such as
  Lab's a and b), so weights mean the same thing for channels whose units differ.
- **Hue angles cannot be mixed.** In models with a hue angle (HSL, HSB, LCh, OKLCh) a
  weighted sum of angles means nothing: 359° and 1° are neighbors but far apart as numbers.
  In those models the hue channel takes only an offset, which rotates hue. To mix hue with
  other channels, use a rectangular model such as Lab or OKLab (the rectangular forms of LCh
  and OKLCh), where rotating a and b shifts hue and scaling them changes saturation.
- The sum of each row is shown, and a *preserve lightness* option keeps lightness unchanged.
- **Out-of-range results** are clipped per channel, or brought into gamut by reducing chroma
  while keeping hue and lightness (setting). In RGB models the matrix acts on linear or on
  encoded values (setting).
- **Advanced:** any weight can be replaced by a curve, giving `out_i = Σ_j f_ij(in_j) + k_i`.
  With curves only on the diagonal this is the Curves adjustment.
- **Presets:** identity, channel swaps, grayscale conversions, sepia, color vision
  deficiency simulation (Viénot's matrices, which the colorpicker already uses), and the
  colorpicker's Channel Mix presets.

### Expression layers

An **expression layer** fills its pixels by expressions (*Expressions*), worked out for each
pixel: one for each component of a color model the user picks (any opal-color has: sRGB and
linear sRGB, HSL, HSB, Lab, LCh, OKLab, OKLCh), in that model's display units, and one for
alpha. It keeps its expressions, not its pixels, so it stays editable: it is worked out again
when they change, when the canvas changes, and when what it reads beneath it changes, as an
adjustment layer is. Select › Fill with Expression makes one within the selection, through
its mask (a soft edge blends), or over the canvas when nothing is selected; it can be
rasterized as any layer can.

- **What its expressions may use:**
  - `x`, `y`: the pixel's middle, from the canvas's corner, a length (so `x < 2in` works);
  - `u`, `v`: 0 to 1 across the selection's bounds (the canvas's, if nothing was selected);
  - `r`, `a`: the distance and angle from the selection's center (radial and conic fills);
  - `below`: the pixel of the layers beneath it, in the model chosen, as an adjustment layer
    reads it (`below.L * 1.1`, `below.h + 30`, `below.alpha`), so that it is a custom
    adjustment too;
  - `noise(x, y)` (smooth, with a seed) and `random(seed)`, the same for a pixel each time it
    is worked out;
  - what other expressions may: the canvas's and layers' bounds (`Logo.right`), units.
  - `let` bindings and `if … then … else`, added to the language for it, so that a value is
    worked out once for every component, and stripes, rings and thresholds can be written.
- **Fast enough for millions of pixels:** each expression is compiled once (its units and
  names resolved, its kinds checked) into a flat program over plain numbers, worked out a
  tile at a time on the background threads, with progress and Cancel (*Edits that take
  long*); later on the GPU, for a live preview at full size. The dialog previews on the
  screen's resolution first.
- **Out of gamut:** clipped per component, or brought into gamut in OKLCh (hue and lightness
  kept, chroma given up), the channel matrix's setting.
- **Errors** are marked in the expression where they are, as the box's fields mark them; a
  pixel an expression has no value for (a division by zero) is left transparent, and the
  dialog says how many there were.
- **Scripts:** `fill_expression` (the model, an expression per component, `alpha`), and the
  layer's expressions read and set as its other settings are.

## Filters

Filters (milestone F) are layers acting on what lies beneath them, or attached to one layer,
editable as adjustment layers are; or applied once to the selection. Several stacked make a
chain (the Filter Gallery's: chosen, stacked, reordered, turned off, deleted, previewed,
zoomed, saved as presets). Throughout:

- Radii and distances are lengths, in any unit and as expressions; centers and points are
  dragged on the canvas, not only typed.
- What a filter does where it reads past the image is a setting where it matters: wrap
  round, repeat the edge's pixels, or transparent.
- A randomized filter has a seed, so that it comes out the same each time it is worked out
  again, and a button for another.
- Previews at screen resolution first; the full render off the interface thread (*Edits that
  take long*). Repeat Last Filter applies it again with its settings (Ctrl+F), or showing
  them.
- Fixed versions of others (Blur, Blur More, Sharpen, Sharpen More, Sharpen Edges) are not
  carried: their adjustable forms do their work.

**Blur:**
- Gaussian: radius. Box: radius (across and down apart, if wanted). Average (no settings).
- Shape: a kernel of any shape from the shape library (milestone 4), its radius.
- Motion: angle and distance. Radial: amount, spin or zoom, the center.
- Surface: radius and threshold (edges kept). Smart: radius, threshold, and its mode
  (normal, edges only, edges over the image).
- Lens: the depth source (none, a layer's transparency or mask, a layer as a depth map; a
  depth estimated from the photograph later), the focal distance (clicked on the image),
  inverted; the iris (shape by its blades, radius, blade curvature, rotation); specular
  highlights (brightness, threshold); noise (amount, uniform or Gaussian, monochromatic).
- The blur gallery's, each placed on the canvas: field blur (pins, each with an amount,
  between them interpolated); iris blur (the focus's center, shape and roundness, the inner
  boundary that stays sharp, the outer where full blur begins); tilt-shift (the focus band,
  its transitions, rotation, distortion, symmetric or not); spin blur (center, ellipse,
  angle, feather; several); path blur (paths from milestone 4, speed, taper, centered, the
  ends' speed and shape; several). Shared: bokeh (amount, color, the range of light that
  makes it) and grain (uniform, Gaussian or grain; amount, size, roughness, color, kept out
  of highlights).

**Sharpen:**
- Unsharp Mask: amount, radius, threshold; on lightness only, or every channel.
- Smart Sharpen: amount, radius, noise held back; what it removes (Gaussian blur, lens
  blur, or motion blur at an angle); fading in shadows and in highlights (amount, tonal
  width, radius each).
- High Pass: radius (under Other in Photoshop).

**Noise:**
- Add Noise: amount, uniform or Gaussian, monochromatic; film grain (size, roughness, color).
- Reduce Noise: strength, details kept, color noise, details sharpened again, JPEG
  artifacts; per channel (strength and details kept for each).
- Dust & Scratches: radius, threshold. Median: radius. Despeckle (no settings).

**Distort** (centers dragged on the canvas):
- Twirl: angle. Pinch: amount. Spherize: amount; both ways, across or down. Zigzag: amount,
  ridges, style (around the center, out from it, pond ripples).
- Ripple: amount, size. Ocean Ripple: size, magnitude. Wave: generators, wavelength and
  amplitude (least and most), scale across and down, sine, triangle or square, randomized.
- Polar Coordinates: rectangular to polar, or back. Shear: a curve (the curve editor) the
  rows follow. Displace: scale across and down, the map (a layer or a file) stretched or
  tiled. Glass: distortion, smoothness, texture (frosted, blocks, canvas, tiny lens, or an
  image), scaling, inverted. Diffuse Glow: graininess, glow, clear amount (with the secondary
  color).
- Lens correction (geometric distortion, chromatic aberration, vignetting) is under
  *Photographic*, below.

**Pixelate:** Mosaic (cell size); Crystallize (cell size); Pointillize (cell size, the
secondary color behind); Color Halftone (largest dot, a screen angle for each channel);
Facet and Fragment (no settings); Mezzotint (dots, lines or strokes, fine to coarse).

**Stylize:** Emboss (angle, height, amount); Find Edges and Glowing Edges (edge width,
brightness, smoothness); Oil Paint (stylization, cleanliness, scale, bristle detail;
lighting on or off, its angle and shine); Diffuse (normal, darken only, lighten only,
anisotropic); Wind (wind, blast or stagger; left or right); Tiles (how many, how far they
shift, what fills the gaps: the secondary color, the primary, the image inverted, or as it
was); Trace Contour (level, the edge above or below it); Solarize (see Adjustments).

**Render:** Clouds and Difference Clouds (the primary and secondary colors; scale, detail
and seed added); Fibers (variance, strength, seed). Lighting Effects and Lens Flare come
later; flames, trees and picture frames are not planned.

**Photographic:** Vignette (amount, midpoint, roundness, feather, highlights kept; its center
the canvas's center by default, an expression, so that it stays centered when the image is
cropped); Glow (the Orton effect: a blurred, brightened copy blended over; amount, size,
brightness); Lens Correction (barrel and pincushion, chromatic aberration, vignetting; purple
and green fringes, each by its range of hues and an amount; by hand, or from lens profiles,
milestone P's: *Photographs*).

**Other:** Custom (a convolution matrix, 5×5 or larger, its scale and offset, saved and
loaded); Minimum and Maximum (radius, keeping squareness or roundness); Offset (across,
down, and what fills: wrapped round, the edge repeated, or transparent).

**The artistic gallery** (later, `roadmap.md`): the chosen few, each with its settings as
Photoshop has them: Watercolor (brush detail, shadow intensity, texture), Colored Pencil
(width, pressure, paper brightness), Charcoal (thickness, detail, balance), Ink Outlines
(stroke length, dark and light intensity), Sumi-e (stroke width, pressure, contrast), Cutout
(levels, edge simplicity and fidelity), Poster Edges (thickness, intensity, posterization),
Graphic Pen (stroke length, balance, direction), Halftone Pattern (size, contrast; dots,
lines or circles), Bas Relief (detail, smoothness, light direction), Stained Glass (cell
size, border, light), Mosaic Tiles (tile size, grout width and lightness), Craquelure
(spacing, depth, brightness), Grain (intensity, contrast, and its kinds), Texturizer
(texture, scaling, relief, light direction, inverted). The others (Chrome, Plastic Wrap,
Note Paper, Plaster, Reticulation, Stamp, Torn Edges, Water Paper, Conte Crayon, Chalk &
Charcoal, the remaining Brush Strokes and Artistic ones, Patchwork, Extrude) are not
carried, nor the video filters (de-interlacing, NTSC colors).

## Photographs

What a raw developer such as Lightroom offers, built as Opal Studio's own pieces rather than as
a second application inside it: milestone P in `roadmap.md`, and items of N, 5, F, 6, T and
*Later* (metadata, comparing, Develop's sections, masks that keep their recipe, looks, spots,
versions, Upright, the Browse panel). Decided so far; the rest is settled when P begins.

- **Not a catalog.** Opal Studio edits images and keeps no database of photographs. Choosing
  among many, rating them and finding them again is a catalog's work (digiKam, darktable,
  Lightroom), and Opal Studio works beside one: the Browse panel (*Later*) shows folders as
  they are, keeps ratings and labels in XMP where those programs read them, and Opal Studio
  can be the external editor they open a photograph in.
- **The Photo tab's commands are made of ordinary things.** Brighten Subject, Whiten Teeth,
  Darken Sky and the rest are shortcuts: each adds what could be made by hand, an adjustment
  or filter layer named for the command, its settings the command's defaults, masked by a
  recipe whose maker step finds what it acts on (the subject, the sky, a person's teeth).
  Nothing is hidden (Principle 2): what a command made is edited as any layer is, and the
  defaults it uses are a preset to change (Principle 5). They have a tab of their own so that
  they read as shortcuts and leave Adjust, Select and Filter to the regular commands; command
  search and scripts find them as they find any other. A user's own are made the same way:
  layers whose masks keep their recipes, saved as a command.
- **Masks that keep their recipe.** A mask made from a selection keeps the recipe it came
  from beside its pixels. When asked, and when its layer is copied into another image, it is
  worked out again: an AI step finds the new image's subject (or sky, or teeth), a color or
  lightness step reads the new pixels, and a shape is carried to the new canvas. This is what
  lets a look, copied adjustments or a Photo-tab command work on a second photograph as they
  did on the first (Lightroom's adaptive presets). What a painted step (Quick Mask's,
  milestone 3) becomes in another image is **TBD**.
- **Raw objects.** A raw file opens as a raw object: an image object whose pixels are
  developed from the raw data it keeps, in the native file too (the file grows by the raw
  file's tens of megabytes). What needs the sensor's own data belongs to the object and stays
  editable at any time (Principle 1): demosaicing, white balance on the sensor's channels,
  highlights rebuilt, the camera's color and profile, the lens profile. Everything after it
  (tone, color, detail, effects) is a Develop layer clipped to it, the same Develop that works
  on any layer, so that a JPEG and a raw file are edited alike. The object gives linear
  floating point in the working space, nothing clipped. Settings a camera or an ISO range
  starts with: Preferences.
- **Develop is one adjustment layer**, Lightroom's sections in one panel, each of which can be
  turned off; its presets keep all of them or the ones chosen. A look's amount moves each
  setting from its neutral value toward the look's, or past it.
- **Metadata** is kept as it was read, shown and edited, and written on export as export's
  choice says: see *Metadata*.
- **Lens profiles:** lensfun's library is LGPL-3.0 and needs GLib, so its database (XML,
  CC-BY-SA 3.0) is read by code of our own. Its models are few and documented (distortion:
  poly3, poly5, PTLens; chromatic aberration: linear, poly3; vignetting: pa). The database
  ships as data, credited with the licenses.
- **Demosaicing** methods are ported from darktable and RawTherapee (GPL-3.0, as Opal Studio
  is); rawler (LGPL-2.1) reads the files.
- **Models**, downloaded and shown as milestone A's are (*AI object and paint-the-area
  selection*): Depth Anything V2 Small (Apache-2.0); MediaPipe's multiclass selfie segmenter
  (background, hair, body skin, face skin, clothes, accessories) and Face Landmarker (478
  points, the irises included), Apache-2.0 by their model cards, converted from TFLite to
  ONNX; a person detector (RT-DETR and D-FINE are candidates); SAM 3, optional, for a
  landscape's parts. Better ones offered beside them under non-commercial terms (as that
  paragraph says): Depth Anything V2 Base and Large (CC-BY-NC-4.0); a face parser trained on
  CelebAMask-HQ (19 parts at 512 pixels: skin, brows, eyes, lips, the mouth's inside, hair,
  ears, neck, clothes), finer than the landmarks' outlines; SegFormer trained on ADE20K
  (NVIDIA's non-commercial license), which finds water, mountains, trees, grass, ground and
  buildings without SAM 3. Each license, and its training data's terms, checked when P
  begins.

## Painting and retouching tools

### Built so far

Milestone 3 is under way. What paints now:

- **The engine** (`opal_core::paint`): a stroke (`Stroke`) lays dabs of a round tip along its
  path, as far apart as its spacing (a share of its size; the path's leftover carried to the
  next move, so dabs are evenly spaced however the pointer moves). Each dab adds to how much
  of every pixel the stroke covers: `c ← c + a(1 − c)`, `a` the tip's coverage there times
  the flow, so paint builds up as the stroke passes again. What the stroke paints is that
  coverage at its opacity, as much as the selection lets it, over the bitmap as the stroke
  found it: passing again never covers more than the opacity. The tip's hardness is how much
  of it, from its middle, is wholly paint, the rest falling off smoothly (smoothstep); its
  edge is smoothed over a pixel, or not (the Pencil: each pixel by its middle, a pixel at
  least). It paints a color (laid over in linear light, premultiplied) or erases (to
  transparency). Only the tiles a dab touches are made anew, in parallel; the rest stay shared.
  `lay` puts paint over what a fill covers; `flood` finds what a fill from a pixel reaches
  (every channel, opacity too, within a tolerance of the seed's, 8-bit sRGB; joined to it by
  a side, scanline by scanline, or anywhere).
- **Where it paints:** the active layer's one pixel object (`paint_tool::target`), as a
  script's pixels go (`api::pixels_go_into`); a layer with no objects gets one, at the
  document's corner, made by its first stroke. Refused, the status bar (or the script's call)
  saying why: a group; a layer locked, or in a group that is; hidden, or in a group that is; or
  one that holds an image kept whole (placed or transformed) or several objects: rasterize it
  first. A bitmap painting leaves as it was is kept as it was: a tile no paint reaches, or
  that paint does not change, is the very tile it was (shared with the state before, 8-bit
  tiles staying 8-bit). A script's stroke is laid at once, one history state, and refused if
  its dabs would be more than a million.
- **The Brush** (B; variants Paint and Pencil) and **the Eraser** (E): size, hardness,
  opacity, flow, spacing (advanced). A drag is a stroke: an edit pending (`Drag::Paint`),
  carried on each frame and committed when the button is let go, one history state (*Brush
  stroke*, *Erase*); Esc, or the tool changing under it (Space, a box), gives it up.
  Shift+click strokes a straight line from where the last ended (`DocState::painted_to`).
  [ and ] make the tip smaller and larger (by a quarter, a pixel at least). The tip's outline follows the pointer.
- **The Fill tool** (G): a click fills what is like the pixel clicked, as the Magic Wand
  matches (*Color match*: within the tolerance wholly, across the softness in part, so that
  its edge is soft where colours blend; joined to it or anywhere; by the active layer as it
  would show alone, a pasted image kept whole too, or by the image as it shows), with the
  primary color at its opacity, each pixel as much as it matches, on the active layer, on the
  canvas and within the selection: an edit off the interface thread, one history state,
  refused if the memory it takes (about 21 bytes a canvas pixel) is not there.
- While a box is open, a drag is the box's (it moves, sizes or turns it), and a click by any
  tool but the view's (Hand, Zoom, Rotate View) does nothing: the status bar says so (Enter
  applies the box, Esc cancels it).
- **Select › Fill with Primary Color** (Alt+Backspace) and **with Secondary Color**
  (Ctrl+Backspace): what is selected on the active layer (the canvas, if nothing is), as much
  of each pixel as it is selected.
- **Colors:** the primary and secondary (`AppState::colors`, linear, not premultiplied; black
  and white to begin with), shown as two swatches after the tools in the Tools group and in
  the Brush's and Fill tool's settings. D resets them, X swaps them; Alt+click with a painting
  tool picks the color the image shows there, opaque, as the primary. A click on a swatch
  opens the picker, version 1 (`color_picker`): a square of saturation and value for the hue,
  a hue strip, an opacity slider, and the sRGB values as numbers and hex, all in sRGB-encoded
  HSV; it changes the color as it goes, and keeps the hue through greys. A color changed
  elsewhere while it is open (swapped, reset, picked, by a script) it follows; the hex field
  keeps what is typed until it is six digits.
- **Scripts:** `paint` (points, erase, and the tip's size, hardness, opacity, flow, pencil;
  else the tool's settings), `bucket_fill` (x, y, tolerance, contiguous, sample, opacity),
  `fill_primary`, `fill_secondary`, `reset_colors`, `swap_colors`, `set_colors` and the
  `colors` query.
- To come of milestone 3: pen pressure and dynamics, smoothing, blend modes, patterns and
  gradients, Quick Mask, symmetry, the rest of the brush settings and tools.

### One engine; tools are presets of it

Every painting and retouching tool is a preset of one brush engine, so every brush setting
(dynamics, blend mode, *Sample from*, the selection limit) works in every tool it applies
to. A stroke is defined by:

- **what it paints with:** a color, a gradient, a pattern, a clone source, or an earlier
  history state;
- **how it combines** with the layer: a blend mode, erasing, replacing channels, an
  adjustment, blur/sharpen, or paint mixing;
- **where it may act:** always within the selection mask, and optionally only where colors
  match (*Color match*, below);
- **how it responds** to the pen: dynamics.

### No hidden tool groups

Photoshop hides three or four tools behind each toolbar button and its shortcut, so pressing
B can leave you on the Pencil when you expected the Brush. In Opal Studio:

- Each tool button shows what it will do: its icon reflects the active variant, and its
  tooltip names it. A tool's variants are a visible control at the top of the *Tool
  settings* panel, never a flyout.
- A shortcut selects a tool; it never cycles through hidden variants.
- A tool's variants are one of its settings, a choice (`ToolInfo::variants` names it, with
  an icon for each option), so presets keep the variant too. The Tool settings panel shows
  it as a row of buttons above the other settings, and leaves it out of their list; the
  tool's button, the panel's heading and the status bar show the variant's icon.
- The cursor shows the active variant.

| Tool | Variants | Covers Photoshop's |
|---|---|---|
| Brush | Paint · Pencil (antialiasing off) · Replace color | Brush, Pencil, Color Replacement; Pattern Stamp, through "paints with: pattern" |
| Mix | Wet paint · Smudge | Mixer Brush, Smudge |
| Adjust | Lighten · Darken · Saturate · Desaturate · Any adjustment | Dodge, Burn, Sponge |
| Detail | one amount, from blur to sharpen | Blur, Sharpen |
| Clone | | Clone Stamp |
| Heal | Picked source · Automatic | Healing Brush, Spot Healing Brush |
| History brush | | History Brush |
| Eraser | Brush · Background · Click | Eraser, Background Eraser, Magic Eraser |

### Brush settings

Basic: size, opacity, flow, hardness, tip shape, what it paints with.

Advanced:
- **Tip falloff:** a curve of opacity against distance from the tip's center. The hardness
  slider is a preset of this curve. Roundness, angle, and image tips.
- **Spacing** between dabs (as a percentage of size), scatter, jitter.
- **Dynamics:** pressure, tilt and speed each drive size, opacity, flow, hardness or angle
  through an editable response curve with its own minimum and maximum.
- **Smoothing** (stroke stabilization): method and strength. Not the same as antialiasing.
- **Antialiasing:** amount; 0 is the Pencil. A pixel-perfect option removes the doubled
  corner pixels of 1-pixel lines.
- **Build-up** (airbrush): how fast paint accumulates while the pen holds still.
- **Color dynamics:** variation per dab of each channel of a chosen color model, each with
  its own range and distribution; and foreground-to-background color along the stroke,
  interpolated in a chosen color model.
- **Compositing space:** linear light, OKLab, or sRGB-encoded (how Photoshop blends by
  default, for matching its results).
- **Patterns:** scale, rotation, offset, anchored to the canvas or to the stroke's start. A
  pattern can be made from the selection.

### Blend modes

Brushes and layers share one set: Normal, Dissolve; Darken, Multiply, Color Burn, Linear
Burn, Darker Color; Lighten, Screen, Color Dodge, Linear Dodge (Add), Lighter Color; Overlay,
Soft Light, Hard Light, Vivid Light, Linear Light, Pin Light, Hard Mix; Difference,
Exclusion, Subtract, Divide; Hue, Saturation, Color, Luminosity; Channels (below). Brushes
add Behind (paints only where the layer is transparent) and Clear.

The picker describes each mode in a line, in terms of what it is for (Multiply: "darkens;
for painting shadows"; Soft Light: "gently lightens or darkens; for shading"), and previews
it live on the canvas while hovered.

Advanced:
- **Blending space:** linear light, sRGB-encoded (what PSD files expect), or OKLab.
- **Hue, Saturation, Color and Luminosity** work in a chosen color model. The default is
  OKLCh, where Luminosity shifts no hues. The W3C/PDF definition, with its fixed luma weights
  0.30, 0.59 and 0.11 (themselves adjustable), is an option for matching PSD files.
- **Soft Light formula:** Photoshop's, Pegtop's, or W3C's.
- **Channels:** pick a color model; each channel of the result comes from the base, from the
  blend, or from a mix of the two weighted by a curve. Hue, Saturation, Color and Luminosity
  are special cases of it.

**Blend If** (layers): curves over channels of a chosen color model, applied to this layer's
pixels and to the pixels beneath it, scale the layer's opacity per pixel. It is Photoshop's
Blend If, generalized from two-point ranges to curves in any color model, and it uses the
channel curve editor.

### Color match

A limit shared by Replace color, the Background and Click erasers, and the magic wand:

- **Sampling:** continuously under the brush center, once at the start of the stroke, or
  fixed colors.
- **Extent:** contiguous, anywhere, or contiguous but stopping at edges (edge threshold and
  color model adjustable).
- **Matching:** curves per channel around the sampled color in a chosen color model,
  combined by the strictness slider (the machinery of color-range selection); or distance
  from the sample in OKLab, with an editable falloff curve.
- **Protected colors,** each with its own tolerance.
- Matches are fractional, so edges are soft, instead of a yes/no match smoothed by
  antialiasing.

**Built so far** (December 2026, ahead of milestone 8; `opal_core::likeness`): colours are
compared in OKLab with Ottosson's corrected lightness, Lr (`opal_color::linear_srgb_to_oklrab`:
OKLab's own L, a cube root, sets near-blacks far apart, sRGB's 2/255 grey 8.5% of the way to
white, where Lr puts it at 2%, as the eye sees it), straight, weighted by the less opaque of
the two pixels, their opacities compared too (black is 1 from white, and 1 from transparency).
A colour matches wholly within the tolerance, then less and less across the softness beyond it
(a smoothstep). The colour matched is the pixel clicked's, or the mean of the pixels round it
(premultiplied, linear). The extent is anywhere, or contiguous: joined by a side, from the
pixels of the sample that match wholly (the one clicked, if it does), through pixels that
match wholly (a run of a row at a time); then, from what that reached, the soft edge round
it, the pixels matching in part joined to it through such pixels, but never on into a region
the first did not reach, so that the softness softens an edge without carrying past it. Each
piece of the work hears a cancel, and the composite looked at shows its progress. The Magic
Wand and the Fill tool use it (`color_match`: what they share). To come: stopping at edges, curves per channel, protected colours, continuous sampling,
an editable falloff.

### Each tool

- **Replace color:** color match, plus the Channels blend replacing chosen channels of a
  chosen model. Replacing OKLCh hue and chroma while keeping lightness keeps the texture and
  shading.
- **Mix** (wet paint, smudge): wet (how much canvas color the brush picks up), load (how much
  paint the brush holds), mix (the ratio of the two), flow. Advanced: the mixing model, which
  is linear RGB, OKLab, or pigment (Kubelka–Munk spectral mixing, where blue and yellow make
  green; spectral.js, MIT, is a reference implementation); pickup and depletion rates;
  cleaning or reloading the brush after each stroke; for Smudge, how far color is dragged
  and how it fades along the way (a curve).
- **Adjust:** paints an adjustment where the brush goes. Lighten, Darken, Saturate and
  Desaturate (Photoshop's Dodge, Burn and Sponge) are presets; *Any adjustment* paints any
  of the *Adjustments*, the channel matrix included. Settings: strength and tonal range.
  Advanced: the tonal range is a curve over the lightness channel of a chosen model, with
  Photoshop's fixed shadows, midtones and highlights ranges as presets; which channels count
  as lightness and as saturation; how Lighten and Darken apply (exposure-style
  multiplication in linear light, or addition to the channel); protect tones (a
  soft-clipping curve, and a hue lock); for Saturate, a curve of how strongly
  already-saturated colors are affected (vibrance). Option: paint into an adjustment layer's
  mask instead of the pixels, so the effect stays editable.
- **Detail:** one amount, from blur to sharpen. Advanced: blur kernel (Gaussian, box, lens)
  and radius; sharpening radius, amount and threshold (unsharp mask); the channels it acts
  on in a chosen model (by default lightness only, which avoids color fringes); halo
  suppression.
- **Clone:** two initial points define the source offset; adjustable brush size; aligned or
  non-aligned source; a ghost preview of the source under the cursor; source rotation, scale
  and flip; overlay opacity; *Sample from*.
- **Heal:** like Clone, but blends the copied texture into its surroundings (gradient-domain
  blending). Advanced: width of the blending border; diffusion; which channels of a chosen
  model are matched to the surroundings. The Automatic variant (spot healing) needs no
  source: paint over a blemish. Its method (nearby texture, PatchMatch, later the LaMa
  inpainting model), search radius and patch size are adjustable.
- **History brush:** paints from any history state on any branch, picked in the history
  panel, or from a named snapshot. It can bring back part of the image from a branch you
  abandoned. The source is the same layer in that state (matched by the layer's ID) or that
  state's whole image.
- **Eraser:** erases to transparency, or optionally into the layer's mask, which keeps the
  pixels. *Background* uses color match sampled continuously, and decontaminates the color
  of partially erased edge pixels, as hair matting does. *Click* erases the region that a
  click matches, contiguous or anywhere: the magic wand and Delete in one step, with soft
  edges.

**Content-aware fill** (later): PatchMatch, or LaMa.

**Auto-stroke brush** (later, low priority): repaints from a source state with automatically
generated strokes, like Photoshop's Art History Brush; style, area, tolerance and stroke
length adjustable.

## Vector shapes

Milestone 4 in `roadmap.md`, with the vector items of T, 11 and *Later*. Decided so far; the
rest is settled when milestone 4 begins.

- **What is made from shapes stays editable** (Principle 1). Boolean operations make a
  compound shape whose parts stay where they were, editable, combined in their order (added,
  subtracted, intersected, excluded); a contour (a shape grown or shrunk) and an envelope
  warp are settings of the shape they act on; a vector brush keeps the stroke's path and
  its brush. Each can be expanded into plain paths when wanted, never by itself.
- **Nodes:** sharp, smooth (handles in line), symmetric (in line and as long), or smart
  (handles worked out from the neighbors); every node's place and handles can be typed, in
  any unit and as expressions, and named, as milestone 4's nodes are. Curvature combs show
  where a path bends unevenly.
- **The Shape builder and Region fill** work on the regions the paths divide the plane
  into, found by the same kernel as the Boolean operations: a drag across regions merges
  them into one shape (Alt deletes them); a click inside an enclosed area makes it a shape.
- **QuickShape** recognizes a stroke held still at its end by fitting the primitives (a line,
  an arc, an ellipse, a rectangle, a polygon of corners found along it) and keeping the
  closest within a tolerance (a setting): no learned model.
- **Painting into a shape** keeps the pixels as the shape's texture, clipped to it and
  carried with it as it moves or is reshaped (a brush on the shape itself still makes an
  editable stroke, as Principle 1 says; painting into it is the choice of the brush's
  *Paint into shapes* setting).
- **Geometry:** curves, offsets and stroke expansion from kurbo (MIT or Apache-2.0); Boolean
  operations on curves from linesweeper or i_overlay (MIT or Apache-2.0), to be chosen by
  their robustness on overlapping and touching curves when milestone 4 begins.
- **Views:** wireframe (every path a thin line, nothing filled) and X-ray (fills faint,
  paths over them), per pane, as screen modes are.

## Calligraphy

A **Calligraphy** tool draws strokes the way a nib does: the stroke's width comes from the
nib's shape and angle relative to the direction of travel, and from pressure.

- **Each stroke is an editable vector object**: its centerline, plus the nib and its
  settings. The outline is the area the nib sweeps along the centerline, so the stroke is
  sharp at any zoom, and afterwards the centerline can be reshaped (as selection outlines
  are), and the nib, angle or width changed, with the stroke redrawn. On a raster layer it
  can also be painted into the pixels.
- **Variants** (the tool's visible variant control):
  - *Broad-edge*: a flat nib at a fixed angle (italic, blackletter, uncial). The thick and
    thin strokes come from direction alone, so it works fully with a mouse.
  - *Pointed*: width from pressure (copperplate, Spencerian), from speed with a mouse.
  - *Brush*: a round, soft tip that spreads with pressure (brush lettering).
  - *Ink brush*: a Chinese calligraphy brush (see below).
- **Settings:** nib width; nib angle; *fixation* (how firmly the nib keeps its angle rather
  than turning with the stroke, from 1, fixed, to 0, always across it); thinning by speed;
  pressure-to-width curve; mass (inertia that steadies the hand) and smoothing; tremor;
  stroke ends (square, round, tapered). Advanced: the nib's own shape (flat, elliptical, or
  an image), its thickness, and the response curves.
- **Pen input:** tilt and barrel rotation can set the nib angle (pens that report them).
- **Guide sheet:** a non-printing overlay of the lines calligraphers rule: baseline, x-height,
  ascender and descender lines and slant lines, sized in nib widths (italic's x-height is
  about five nib widths), with the nib-width ladder drawn at the margin. The slant angle, the
  proportions and the spacing are settings, with presets for common hands. For Chinese
  calligraphy, the practice grids: 田字格 (four squares), 米字格 (with diagonals) and 九宫格
  (nine squares), in columns for vertical writing.

### The ink brush

Chinese calligraphy depends on the ink in the brush as much as on the stroke. Its four
qualities of ink, 浓淡干湿 (dense, light, dry, wet), are each part of the brush:

- **Bristles.** The brush is a bundle of bristles: pressing spreads the tip from a point to
  the full belly, tilt moves between center-tip (中锋) and side-tip (侧锋) strokes, and the
  bristles splay and gather as the stroke turns. Without pressure (a mouse), speed stands in.
- **Ink load and running dry.** Each bristle carries ink that the stroke uses up, faster
  under pressure and at speed. As bristles run dry they leave paper showing through in
  streaks: 飞白, "flying white", the dry-brush texture prized in calligraphy.
- **Adding ink.** The brush is reloaded by dipping (a key or button), or automatically at
  the start of each stroke, or every few strokes (setting); how much it takes up is a
  setting.
- **The ink can.** Ink also comes from pots on a small dish at the edge of the canvas, which
  is never printed or exported: dense ink (浓墨), light ink (淡墨) and clear water. Moving the
  brush into a pot and lifting it out dips it, as with a real brush: ink loads it at that
  pot's density, and water thins what the brush holds. A small gauge beside the cursor shows
  how much ink is left in the brush, so a dry stroke can be planned for. More pots, each with
  its own density, can be added; the dish can be moved or hidden. (The idea, and its name,
  come from a friend's pun: "dry is good, add ink can too".)
- **Density and wetness.** Ink density (浓/淡, from thick black to pale gray) and wetness
  (湿/干) are separate settings: wetness is how much water the brush holds, which governs
  how far ink spreads into the paper.
- **Paper.** Absorbent raw rice paper (生宣) lets wet ink bleed into the fibers with soft,
  feathered edges; sized paper (熟宣) keeps strokes crisp. The paper's absorbency and
  grain texture are settings (bleeding follows a diffusion model in the spirit of MoXi,
  Chu and Tai's ink dispersion in absorbent paper).
- **Still editable.** A stroke is recorded as its centerline with the pressure, tilt and
  speed at each point, the brush and ink settings, and the random seed of its bristles, so
  it renders the same way every time and can be re-rendered with other ink, density or
  wetness afterwards.


## Undo history tree

- History is a tree: a new action after an undo starts a branch instead of discarding the
  redo states.
- Ctrl+Z and Ctrl+Y walk the current branch; at a fork, redo follows the branch last visited.
  The history panel shows the whole tree, with an automatic description per entry and a
  thumbnail on hover.
- Selections are part of history; zoom and pan are not. A slider drag is one entry: while
  it lasts the change is *pending* (shown live, not yet in the history) and it is committed
  as one state on release, or as none if it came back to where it began (`Document::same_as`:
  its layers each the same layer, or alike in every setting with the very same bitmaps).
- Which layer is active is not part of history. After an action or a move through history,
  a layer that appeared (one the action added, or one undo restored) becomes active; if the
  active layer disappeared, the layer now in its place does.
- The tile store makes branches cheap. History is saved in the file, every state on every
  branch (see *Native file format*), unless chosen otherwise: each image has its own choice,
  *Save in file*, a checkbox atop the History panel (the command Save History, which command
  search finds too; the File tab, in its single line, had no room for it beside Preferences
  and Exit, and the History panel is where history is looked at), which new and imported
  images, and files that say nothing, take from a preference (*Save history in files*, Preferences ›
  History, on by default); a file saved without its history says so, and opens with the
  choice off, so that an image kept without its history (to share it, say) stays so;
  changing the choice for an image with a file leaves it unsaved until saved, or changed
  back. Prior art: Affinity Photo's *Save History with Document*, off by default there; on
  here, as undo surviving a save and reopen is what users expect, and the file grows only
  by what the earlier states hold that the image no longer does. Opened again, the image has
  the history it was saved with, as far as the memory limit below lets it (the oldest
  states, by the rules below, are never read), is saved at its current state, and Undo, Redo
  (each fork's branch last visited), the History panel and Before and After go on as before
  the save; thumbnails are made again as asked for. How much
  memory history may use is a setting (4 GB by default): what the other states hold that
  the current one does not, counted once per tile, with the reduced copies their images
  keep. Tiles are counted by the chunks images keep them in, so committing an edit walks
  the tiles of the chunks it changed, not every tile of the layer (a pixel of a
  300,000-pixel canvas: under a millisecond). Past it, the oldest states are dropped first: the root when it has one child
  (which becomes the root), otherwise the oldest state with no children, so the history
  stays one tree. The current state, the one before it and every state redo leads to from
  it always stay, so the last action can be undone however large it is, and undoing to
  look back never loses the newest work. Moving through history trims as committing does
  (the state left behind may put the others over the limit), from the oldest states and
  abandoned branches only; past the limit with nothing else to drop, history waits for
  the next action. The History panel shows what history holds, and the first drop is
  announced, once the status bar is free (it neither hides another notice nor is hidden).
- Every state on every branch stays usable as a source for the History brush.

## Vectorization (raster to vector)

Heuristic, not ML. Parameters: how different colors must be to start a new region (measured
in a chosen color model), speckle filter, corner threshold, curve-fitting error tolerance
(how far a curve may deviate before it is split into more detailed curves), and minimum
segment length. VTracer (MIT) is the model for color images; Potrace (GPL) is usable for
two-color images. Works within the selection like any other operation.

## Color picker

A port of the author's colorpicker (`D:\visual studio projects\colorpicker`, MIT): its color
engine and shaders translate to Rust and WGSL, and its panels are rebuilt in egui. OKLab and
OKLCh are added. The color engine is ported first, in the foundation milestone, because the
channel curve editor and every setting defined in a chosen color model depend on it. Its
palette editor becomes the gradient editor, used by the gradient tool, a gradient-map
adjustment and indexed-color export.

## Symmetry

One setting, shared by vector shapes, the brushes and the outline tool: symmetry of
**order n** (n copies around a center; 1 for none), with or without a **mirror**, about a
**center** and an **axis angle**. Order 1 with a mirror is one mirror axis; order 2 with a
mirror, both axes; order n alone, rotational symmetry of order n; order n with a mirror, a
kaleidoscope of 2n parts.

- **Vector shapes (milestone 4).** A shape given symmetry is edited as one slice (1/n of it,
  or 1/2n with a mirror); the rest is made from it and joined into one closed path, so it
  stays exactly symmetric without a solver (as Inkscape's mirror and rotate-copies path
  effects keep theirs).
  - The center is a point kept with the shape, where its middle was when symmetry was
    turned on, not its bounding box's middle, which moves as it is edited and would make it
    drift. The center and the axis are moved by handles on the canvas.
  - A node on a seam (an axis) stays on it, its handles mirrored so that the joined curve
    is smooth there, unless it is made a corner.
  - The slice is clipped to its part, so that the copies do not overlap; an option lets it
    cross, the fill rule deciding what the overlap fills.
  - *Expand symmetry* makes it an ordinary path: how symmetry is broken, and what is
    exported to SVG, which has no such thing.
  - A calligraphic stroke reflected has its nib's angle reflected; an option keeps the
    angle as drawn.
  - Symmetry between separate objects is the constraint solver's (*Constraints*:
    symmetric).
  - Expressions can name the center (`Badge.symmetry.center`).
- **Painting (milestone 3).** A stroke is repeated as the symmetry says while it is
  painted, about a center and an axis shown on the canvas and moved by dragging them. Every
  tool built on the brush engine takes it, the retouching tools too.
- **The outline tool (milestone 2, built).** *Symmetry* (the order, 1 for none) and *Mirror*
  are its settings; the center and the axis are the image's (`DocState::symmetry_center`,
  `symmetry_angle`: the canvas's middle and straight up until moved; not part of its history,
  nor kept in its file). The canvas shows a symmetry (`shown_symmetry`, `draw_symmetry`): the
  one an outline being drawn began with (shown only); else the outline edited's, if it is a
  slice (dragging its handles changes that outline, *Move symmetry*, as a history state, and
  the image's center and axis follow); else the one an outline drawn now would have. Each
  seam is a faint ray from the center (the axis turned round, and with a mirror the mirror
  lines between), the axis stronger, a handle at the center to drag it and one on the axis to
  turn it (Shift: by 15 degrees); a press on a point of the outline edited, or a picked
  point's handle, is the point's, not the center's. *Center on canvas* in Tool settings puts
  what is shown back in the canvas's middle (not while an outline is drawn). An outline
  drawn then is one slice (`opal_core::symmetry`, `Outline::symmetry`): not closed, two points
  enough; the whole outline (`Outline::whole`) is the slice and its copies, one after another,
  each joined to the next by a straight side where it does not end where the next begins
  (within a millionth of a pixel: draw from seam to seam, and none is needed), the last end
  put on the start; with a mirror, the slice and its mirror image run back are joined first at
  whichever end of the slice is nearer its own image (the end drawn on the axis, either way);
  the copies turned the way that puts the next one's start nearest where the last ends. A
  closed slice's copies stay apart: each reached from the first and left back along one
  straight side, which, gone both ways, encloses nothing. It shows whole as it is drawn, and
  drawing it stops where its whole outline would pass a million segments (its copies, and
  the sides joining them, counted). The slice is what is edited (its points, sides and handles
  as any outline's, its ends with one side each; an outline left with fewer than two points
  goes), the copies following. It may be edited on any copy: every copy's points are shown
  (where they crowd closer than 6 screen points, those not picked only that far apart, so
  that the squares stay few), those picked on each. A press on a copy's point, handle or side
  is on the slice's, the slice moved as that copy is: `part_at` tries each of
  `Symmetry::maps` that can be carried back, the slice first, so that it wins where a copy
  lies on it (to within a hundredth of a screen point, as rounding leaves them). A drag
  carries the pointer's move back through the copy's map. Alt+drag moves the whole outline as dragged, from any copy. An end made smooth gets its handle at right angles to the
  mirror line it lies on, or, turned without a mirror, in line with the handle of the copy
  it meets, so that the whole passes smoothly through the seam; moving it whole moves its
  center too. A symmetry making no copies (order 1, no mirror) is as none, and refused where
  it is kept (a file, a script's call). A transform
  that keeps shapes alike (turns, moves, flips, scales alike both ways) carries the slice
  and its center and axis; one that stretches one way more than another makes it the
  ordinary outline of the whole, carried. The selection panel calls it a slice ("Slice of 2
  points, turned 4 times round"). Scripts give it as an outline's `symmetry` (order, mirror,
  center, angle), the selection query tells it so, and a file keeps it; an order past
  `MOST_ORDER` (32), or a whole outline of more than a million segments, is refused
  (`Outline::refused`, which a file's steps and a script's outlines are both checked by). A
  tool's or a script's new selection that selects nothing (an outline enclosing nothing, two
  points from the center out, say) leaves nothing selected, and the status bar says so.

## Expressions

One small language for every number and length the editor takes, typed into a field or
given to the API, and later for the constraints between objects (*Constraints*). It
extends the lengths the API takes now (*Scripting*), and the fields of the boxes'
numbers (*Paste and transform*): a length such as `8.5in` is the simplest expression.

- **What it has:**
  - Numbers with units of their own, mixed (`2in + 3mm`). A bare number added to a length
    is in the field's or the call's unit; one multiplying or dividing it is a plain factor.
    A length times a length is an error, as is any other mismatch of kinds (length, angle,
    plain number). Angles are in degrees unless given in `rad`.
  - Arithmetic (`+ - * /`, `^` or `**` for powers, parentheses; `×`, `÷` and `−` too), and
    functions: `min`, `max`, `abs`, `round`, `floor`, `ceil` (to whole pixels or degrees,
    or to a multiple of a second argument: `round(x, 1mm)`), `sqrt`, `sin`, `cos`, `tan`,
    `asin`, `acos`, `atan`, `atan2`, and `pi`.
  - References:
    - the canvas, and any layer by name, as bounds: their edges `left`, `right`, `top`,
      `bottom` (`x` and `y` are the left and top), `width` and `height`, and their points
      `top_left`, `top_right`, `bottom_left`, `bottom_right` and `center` (`Logo.right`,
      `canvas.center.x`). An edge's middle is `point(Logo.center.x, Logo.top)`: `top` is the
      edge's coordinate, as `-` in `bottom-left` would be a minus. A name with spaces, or
      one that clashes with a word of the language, is quoted, `layer("Back ground").top`,
      and a layer may be named by its id, `layer(12)`; a name in another case is found if
      only one layer has it, and two layers of one name are an error, never a guess;
    - the box being placed as it was before this change (`x`, `y`, `width`, `height`,
      `angle`);
    - the image's resolution (`ppi`);
    - later, paths' nodes and text boxes' corners (milestones 4 and 7);
    - points as values, with `mid(A, B)`, `lerp(A, B, t)` (of lengths too), `dist(A, B)`
      and `point(x, y)`, so "halfway between two nodes" is `mid(A, B).x`.
  - Positions are measured as the field's are: from the point its box counts from (the
    canvas's top-left corner unless *From* says), so `Logo.right + 5mm` in the x field puts
    the box 5 mm right of the logo however it is counted. Lengths (`Logo.width`) are the
    same from anywhere.
  - Limits, for text from scripts and files: at most 4096 bytes, nesting 64 deep, and
    lengths and angles to powers of at most 64; anything past them is refused, never taken
    down the stack.
- **Its own language, not Python.** The constraint solver must differentiate each
  expression to solve with it, so expressions are parsed into a tree the editor
  understands. That also makes them instant, safe, and independent of any Python install.
- **Names resolve to stable ids.** A reference is resolved to the object's id when the
  expression is entered, and displayed by its name. Renaming a layer renames it in a
  remembered expression. A reference to something deleted makes the expression an error
  that names what is missing; it is never silently redirected to something else.
- **Worked out once, or kept.**
  - In a field or a call, an expression is worked out once against the document as it is
    then (when Enter is pressed, or when the call runs), and the result is a plain number.
  - A field being typed in keeps its size, so that nothing beside it moves: a longer
    expression scrolls in it, and the preview below it shows the expression whole, with
    what it comes to, as you type (a plain number says that itself). An error says where it
    is, the part at fault marked. What was typed is entered by Enter, Tab, or leaving the
    field another way; Enter on what cannot be worked out keeps it, to be put right, and Esc
    leaves the value as it was. Left with nothing typed, the value stays exactly as it is,
    not as it shows rounded. As nothing changes until then, the preview says so ("Enter
    applies it; Esc leaves it as it was"), for a plain number too, and a box's fields show
    on the canvas the box as it will be once entered (`NumberField::show_entered` gives what
    is typed; `box_fields::typed_box`), outlined as the
    Align grid shows where it would put the box: a number typed and not entered once looked
    as if it had been taken wrongly. The outline is made by the same code as entering makes
    the box: the fields' own (a side keeping the other in proportion, a scale), then the
    caller's (`Fields::made`: a sheared transform box stays sheared).
  - Each field remembers its last 20 entries (Up and Down). One given a name
    (`NumberField::remember`: `box.x`, `size.width`, a preference's key) shares them with
    every field of that name, so the tool settings' x and the numbers panel's x share
    theirs, and keeps them between sessions, with the settings (`AppState::field_entries`,
    read in through egui's memory at start and saved when they change); one without keeps
    them for the session. A length's are kept apart in each unit (`box.x.px`, `box.x.in`),
    and a resolution's in each of its units, as a bare number in them is in the unit it was
    typed in: brought back in another, it would mean another length. The rule of "the
    latest first, each once, so many at most" is `recent::latest_first`, which the recent
    scripts keep to as well.
  - The fields are `number_field::NumberField`, dragged as egui's `DragValue` is (and with
    its accessibility), on every number the interface takes: lengths (`lengths::length_field`),
    angles, percentages, resolutions, the zoom and the layer's opacity, and the
    preferences' numbers beside their sliders. Each is given an `expr::Scope`: a box's
    fields the image as it was before the box opened, positions from what it counts from,
    and the box; a dialog's the image it is about; one with no image, units alone.
  - Keys pressed while a field has the keyboard are the field's: Esc there leaves the
    field, not the box the field is about (egui lets go of the focus on Esc before the
    frame's keys are read, so the app remembers who had them last frame). Likewise Enter
    on a button or link that has the keyboard is a click on it, not a dialog's OK
    (`ok_cancel`): Enter is OK only while nothing has the keyboard, as once a one-line
    field, Enter pressed in it, has let it go.
  - A placement remembers the expressions it came from (`Layer::placed`, a `Placement`).
    The box's session keeps each of its numbers given as an expression, typed into its
    fields or given by a script, with how it was measured (`transform::Given`: the unit, the
    box's point, what it counts from, and for a side whether the other kept its
    proportion). When the box is applied, those that name the image (the canvas, a layer)
    and still give what the box has then (a drag since has not moved it) are kept with the
    layers it places (`Session::placed`: a paste's new layer, or the layers selected to
    transform, a group as itself), their layers by id (`Placed`), the last of each number.
    Not kept, as working it out again would move the box again: a number naming the box
    (`x + 1cm`), naming a layer that moves with it (one it places, in one, or holding one),
    or counting from such a layer. Nor one naming nothing of the image, which would come
    out the same, unless it is a position counted from a layer (a plain 0 from a layer's
    center, as aligning with it gives, is the layer's center wherever it has gone: kept;
    a script's plain x and y are given to the box too, in pixels, for this rule alone to
    decide). One counted from the canvas plainly is not kept: centering a paste on the
    canvas is a one-off, and kept, it would put the layer back, however it had been moved
    since, at every Re-apply All Placements. Nor the sides and position of a rectangle the
    box was fitted into (`fit` inside or cover: they are the rectangle's), nor a number
    whose kept form would not read back. A box left where it was but given a placement its layers have not is
    applied all the same. Placed by a box again (moved, or new), the layers keep what that
    box was given, or nothing; only drawn another way where they are, moved otherwise (the
    Move tool), renamed, saved and opened, they keep it; a copy has none. A file's
    placement is refused if it names the box itself, which none ever kept does.
  - *Re-apply Placement* (Home › Transform, and `reapply_placement` for scripts) opens the
    box on the layers placed together with the active one (`transform::placement_group`),
    gives it the numbers again, each as it was measured and worked out now, and applies it
    as one history state. It is refused, changing nothing and leaving the selection as it
    was, if one of those layers has gone or been placed again since (the box they made is
    no more), is locked, or a layer it names or counts from is gone. With the box open on
    exactly the layers placed together, its numbers list how (*Placed by*, the layers by
    their names now) with a Re-apply that does the same in the open box.
  - *Re-apply All Placements* (Home › Transform, `reapply_all_placements`) re-applies every
    set of layers placed together, as one history state, each after the sets it is placed
    relative to (those the layers it names or counts from move with): the sets ordered by
    their strongly connected components (`transform::components`, Tarjan's), so a layer
    placed by another that is placed by a third follows both. A component of more than one
    set is a loop: placed again, each would move the other, and no order places them all
    as they say, so its layers are left as they are and told (placing one of them with
    the box again breaks it); a set placed relative to one of them is placed by it as it
    is. A set whose layers are in, or hold, another's counts as placed relative to it both
    ways (placing either moves the other), so the two are such a loop too. Sets that cannot
    be placed again, or are locked, are left and told too, as are sets naming, or counting
    from, a layer that moves with them now (one since put into a group they place:
    `placement_group` refuses them, for Re-apply too, as placing them again would move them
    again). The state it began from is held from history's trimming
    (`History::hold`) until the states each set made are joined, so undoing it gets back
    there; what placing the sets said (that some stay images, say) is told with the rest,
    and the selection is left as it was. Once constraints exist, *keep linked* turns a
    placement into a constraint without retyping, and a loop of them becomes something to
    solve.
- **The same from scripts.** Every number and length parameter of the API (Python and MCP)
  also takes an expression as text (*Scripting* has how).
  - The editor works it out when the call runs, with the same parser as the fields, so a
    script and the window give the same answer.
  - Because it is worked out inside the call, nothing can move between a query and the
    call that uses its answer, and an AI client needs one call rather than a query, its
    own arithmetic, and a call.
  - The Python package builds expressions with operators:
    `opal.layer(logo).right + opal.mm(5)` gives the text of one, naming the layer by its
    id. The editor's parser checks it; there is no copy of the parser in Python.
  - Live constraints will be made from scripts with the same expressions.

## Constraints

For mathematically exact vector design, and later for layouts that adapt to their size.

- A **unit** is a group with exactly one solver, decided by the kind of constraints placed in
  it and shown on the unit:
  - **Geometry solver** (nonlinear): coincident, tangent, parallel, perpendicular, symmetric,
    equal, distances and angles given by expressions (*Expressions*) such as
    `width = 2*r + gap`. It shows how many degrees of freedom remain, colors fully
    constrained geometry, and flags conflicts. Soft "spring" constraints are opt-in, each
    with an adjustable stiffness, and how far each is stretched is shown. The solver's
    tolerance is adjustable.
  - **Layout solver** (linear constraints with priorities, Cassowary-style): even spacing,
    grow to fit content, keep proportions, adapt to another aspect ratio.
- To mix solvers, nest units, to any depth. Between levels, limits go down, sizes come up,
  and the parent places the child.
- Constraints connect only objects within one unit, or anchor points a child unit exposes.
- **Kept expressions:** *keep linked*, by a field or as `linked` in a call, makes an
  expression a constraint that stays true as what it refers to moves. Like every
  constraint, it relates only objects within one unit. It uses the same
  syntax and parser as an expression worked out once. A placement's remembered expression
  can be made one too.
- **Arrange › Relax**, a command rather than a third kind of unit, for what springs cannot
  say: that things must not overlap. Packing shapes, untangling a pile of them, laying out
  a diagram by its connections (force-directed), and scattering things organically all need
  repulsion and inequalities, which neither solver handles.
  - It moves the selected objects to an equilibrium. None overlaps another (they are kept a
    gap apart, an expression). The springs among them (their unit's, and a connector
    between two counts as one) are stretched least. Each is also pulled back toward where
    it was, by a stiffness the command sets. Their unit's hard constraints still hold.
  - Objects are moved only; turning them, or scaling them alike, is an option. They are
    taken by their outlines (a shape's, or a layer's pixels') or by their boxes, as chosen.
    They are kept within the canvas or a chosen boundary, or not held at all.
  - Scatter starts each from a random place (a seed, so it can be repeated) rather than
    from where it is.
  - It is shown settling as it runs, and can be stopped there. It makes one history state,
    and scripts call it with the same options (`relax`).
- The geometry solver comes first.

## Scripting

Opal Studio is scriptable, from Python first, and drivable by AI assistants through an MCP
server. Both rest on one language-neutral API.

- **One API, generated from the command registry.** Every command gets a parameterized
  form (Open takes a path, Export a path and options); the interface is one way of
  supplying the parameters, a script another. The registry's names, descriptions and
  parameter types generate the API's documentation, its Python stubs and the MCP tool list,
  so they cannot drift apart. Document queries (layers, history, pixels, later selections)
  join the commands.
- **Out of process.** The API is a JSON-RPC protocol over a local connection (a named pipe
  on Windows, a Unix socket elsewhere). Scripts run in the user's own Python with its own
  packages (numpy, Pillow, OpenCV, scikit-image, ML libraries), so nothing has to be
  embedded or bundled, any Python version works, and a crashing script cannot take the
  editor down. Pixel data travels through shared memory and arrives as numpy arrays without
  copying.
- **The protocol.** JSON-RPC 2.0, a request or response a line, over the pipe named in
  `api.json` in the user's settings folder, beside a random token (32 bytes from the
  system's generator) made at each start; the file goes when the editor closes. A
  connection's first request is `hello` with the token, within 5 seconds; anything else
  first, or the wrong token, is refused and the connection dropped. A command's method is
  its name in the registry in snake case (`save_as`, `merge_down`), its parameters each
  with a kind (a whole number, a number, a length, an angle, a whole number of pixels, one
  of some words, text that is not blank, a path, an image's or layers' ids, any value),
  and either a default or what the editor holds now (`document`: the active image;
  `layers`: the selected ones); `methods` lists them all, which is what the stubs and
  tools are made from. Each of the numeric kinds takes an expression (*Expressions*) as
  text too; that it reads is checked with the rest, and it is worked out
  (`Args::worked_out`) before the call is carried out, in the image the call acts on (else
  the active one), positions from its canvas's corner: the `resolution` first, as lengths
  are converted at it. A **length** (a size, a position, a margin) is a number in the
  call's `unit` (pixels by default), or an expression (`"8.5in"` is one), converted at the
  resolution the call gives (`new`, `resize_image`), else its image's, else 72 ppi; its
  range is checked in pixels, and a refusal says what the length came to (and what it was
  given as). An **angle** is in degrees; a whole number of **pixels** (a region's corner, a
  thumbnail's side) may be given as a length, and is rounded. A call that places a box
  (`paste`, `place`, `transform`, `crop`: those counting from `from_anchor`) leaves its
  `x`, `y`, `width`, `height` and `angle` expressions for the box (`api::Typed`): they are
  worked out once it is open (`BoxArgs::worked_out`), naming the box as it is then
  (`transform(x="x + 1cm")`), in the image as it was before it opened, from the point the
  call counts from. The Python package's `opal.expr` builds the same text with operators,
  parenthesized only where the editor's parser needs it, and sends an `Expr` as its
  text; the stubs type each numeric parameter as a number, text or an `Expr`, and the MCP
  tools as a number or a string. The
  commands that open the transform box take where to put it and apply it at once:
  `paste` and `paste_in_place` (answered once the clipboard is read and the paste placed;
  a paste asked for again, or cancelled, before then is told so), `place` (an image file),
  and `transform`, each with the box's `x`, `y` (its top-left corner from the canvas's),
  `width`, `height` (one alone keeps the proportions; both stretch the box's own sides to
  them, or, with `fit`, fit the box, turned as it is, inside or over the rectangle they
  make on the canvas, centered, or inside it only if larger; given neither, `fit` takes the
  canvas), the `anchor` (which point of the box, and of the rectangle, `x` and `y` give, and what a size
  or angle scales and turns about: the reference point's names), `angle`, and for a paste
  `into_active`; a paste or place starts centered on the canvas at its own size (never
  fitted to the canvas by the preference that fits the window's), a paste in place where
  its copy came from. They answer with the layer and the box (at that point; its size and
  angle), which their help says (`api::api_help`, added to a command's description where
  a call differs from the window's command or answers something worth saying). What a box applies is made in the call's groups, as any change is (a script run, a
  step), the asynchronous paste's too. Changes the API alone makes: `put_pixels`, `crop` (a
  rectangle of the canvas, which may be turned), `set_preference` (any but those of
  scripting, which would let a script or assistant choose what runs scripts or open the
  editor to HTTP clients; given no value, the default; applied at once, as the Preferences
  window applies it), `set_layers` (what the Layers panel sets of layers: their name, one
  layer's at a time, opacity, from 0 to 1 as `layers` tells it, visibility and lock, any of
  them, as one state; a locked layer's opacity refused as the panel's slider is, unless the
  call unlocks what locks it) and `move_layer` (what a drag in the panel does: just above or
  below a layer, into its group, or into a group on top, `AppState::move_layer_to`'s refusals
  its own). Queries so far: `documents`,
  `preferences`, `layers` (each layer's settings, the bounds of what it holds as
  expressions and aligning measure them, `Layer::bounds`, and for one holding a single image
  object its box as a box's calls answer it, `transform::box_params`), `image` (of
  the image as shown or of one layer alone, all of the canvas or a rectangle of it, shown at
  its own `max_side` so that a small rectangle shows detail: the document with its canvas
  moved to the rectangle, made as an export is; made in memory on a thread of its own, out
  of the user's sight, unlike an export; with what is selected shown if asked, its outline
  in black and white dashes over the picture, the window's red overlay, or the selection
  alone as a grey mask (`api_image`), each worked out at the picture's size, a mask's pixel
  the mean of the levels it covers, an outline traced only near the picture; encoded as an
  export is, `image_files::encode_png8`; answered with the rectangle and the scale across
  and down, its sides being rounded each on its own, which map a pixel of it back to the
  canvas; its rectangle given as `pixels` takes one, `api::region_of`, to the canvas's
  edges unless its sides are given), `pixels`, and `history` (an image's history as a
  tree: each state kept, with its id, its label, when it was made, the state before it,
  those after and the one redo goes to; the state the image is in, the one last saved, and
  how many were dropped).
- **Pixels.** `pixels` reads a rectangle of the canvas (the whole of it by default; from
  its `x` and `y`, to the canvas's edges unless its sides are given), of the
  image as shown or of one layer alone (as if shown, at full opacity), as `srgb8` (bytes),
  `srgb16` (16-bit values) or `linear` (32-bit floats in linear light), always red, green,
  blue and alpha, straight, little-endian, row by row. It composites and converts on a
  thread of its own (its parallel work in the background pool), into a named section of
  shared memory (the user's own, named `Local\opal-pixels-<pid>-<random>`) that the answer
  names, kept until the caller releases it (`release_pixels`, which asks nothing of a
  section already gone) or for a minute; or, with `shared` false (and always on systems
  without shared memory yet), into the answer in base64. `put_pixels` takes them back the
  same two ways (shared memory the caller made, opened for reading and checked to hold what
  is said, or base64, within a request's 1 MB), read and made into tiles on a thread of its
  own (8-bit ones kept at 8 bits, for a new layer), then put in on the interface thread when
  the user is not busy, as a call waits (refused once they have asked to quit), as the call's
  script run if it was one: as a new layer above the active one, placed at `x`, `y` of the
  canvas, or into a layer holding nothing yet or pixels alone in one object, replacing them
  there (refused for a locked layer, a group, or one holding an image or several objects),
  as one history state. Linear values that are not numbers are taken as 0, and those past a
  half float's range as its largest (as infinity, compositing would make them NaN). The
  Python package wraps both as numpy arrays (`editor.pixels()`, `editor.put_pixels(array)`,
  the format from the array's type, by kind and size whatever its byte order: `uint8`,
  `uint16` or floats; three channels taken as opaque). It opens the editor's memory by
  `OpenFileMapping`, so that memory it cannot see (another Windows session's) is an error,
  not an empty section of its own, before releasing it. Where there is no shared memory, it
  sends a band of rows a request, each within the 1 MB, the first making the layer. These
  and `release_pixels` are left out of the generated stubs (written by hand) and of the MCP
  tools (an assistant sees an image through `image`).
- **Carrying out a call.** Between frames, as the interface would, without a dialog (a
  frame goes on with the calls that follow one another for a few milliseconds, looking for
  the next rather than sleeping, since a sleep shorter than the timer's tick lasts the
  tick; so a script makes thousands of calls a second, not one a frame). Calls, and what
  the window does between frames (the work under way looked after, the settings saved), are
  the app's logic (`App::logic`), which eframe runs before each frame and, for a window
  minimized, on its own: it draws no frame for one, nor runs `ui`, only that logic when a
  frame is asked for (the call's connection asks for one), at most every 100 ms. So calls
  are served whatever the window's state, shown, covered or minimized; and, minimized, a
  call woken goes on with those that follow it and the work they wait for, waiting for the
  next rather than looking, for up to 100 ms (`headless::serve_while_hidden`: nothing is
  drawn meanwhile, and only the window's own messages wait), so that a script is not held
  to a call every 100 ms. No button is taken to be held on a minimized window; one let go
  in the frame is (the frame has yet to end the stroke it held), and so is a drag on an
  image not yet ended. A dialog opened while the window is minimized (a warning, a
  question), which holds calls up till it is answered, brings the window up and asks for the
  user's attention, once for each dialog. What a dialog
  would have said comes back with the call: an error or a refusal (which the interface
  tells as information) as its failure, a warning or a status-bar notice as its `notes`;
  for a notification, which no one answers, it is told in a dialog after all. A refused
  call leaves the user's active image and selection as they were; one that would change
  nothing (hiding a hidden layer) records nothing. Layers a call names (`layers`, `layer`,
  and `above`, the one a new layer goes just above) are what it acts on, not a choice of the
  user's: every command that would act on the active layer takes one in its place (`paint`,
  `bucket_fill`, `magic_wand`'s layer judged by, the fills, `copy`'s `layers`; a paste's or a
  placed file's `layer` drawn into with `into_active`, else its `above`; `above` for
  `new_layer`, `new_group`, `stamp_visible`, `open_as_layers` and `put_pixels`). They are
  selected for the command to act on them (`AppState::target`); what is put in once read, after
  the call has returned (a paste, a file placed or opened as layers, pixels), takes the layer
  with it and has it stand in for the active one only as it is put in (`AppState::standing_in`,
  refused if it has gone meanwhile). Once its change is made (an edit it began, once
  applied) the layers the user had selected in that image are selected again, its active
  layer active again (`AppState::layers_back`; those it removed left out, the topmost left
  made active; if it removed all of them, as a merge of them does, what it selected
  stays). An edit it began that comes to nothing (refused, or cancelled) gives the layers
  back too (`AppState::view_back`). It answers with the layers it acted on or made, taken before. A call naming none
  acts on the user's selection and leaves it as the command does in the window (a copy
  made selected). A script chooses the user's selection itself with `select_layers` (the
  layers, and which is active: what the commands go by when the call names no layer), as
  clicking in the panel does. A save, export or copy is answered once
  written. Paths must be absolute (the Python package makes them so against the current
  folder, as Python's `open` would); a save or export over a file already there needs
  `overwrite`, Save As adds `.opal` as its dialog does, and an export given one side gets
  the other in proportion, refused past the largest side allowed. While the user has a
  dialog open, a button held or a transform box open (an edit a command would commit
  under them), calls wait; once they have asked to quit, they are refused. A box a call
  opens is applied within the call (or cancelled, with the reason, if it cannot be), so
  none is left open for the user.
- **Script runs.** A `hello` may name a `script` (the Python package names the script
  running, but not an interactive session): the connection is then a script run, and once
  it closes, the states it made in each image one after another are joined into one,
  labeled `Script: <name>` (`History::join`: a line of them becomes its last state, in its
  first's place; what the script undid goes with it; a state the user made, or made
  something from, ends a line). The states stay separate while it runs, so a script's own
  undo takes back one step.
- **Steps.** `begin_step` (with a `name`) and `end_step`, which the connection's thread
  answers itself (their arguments checked as any method's), make what the calls between
  them change in each image one state, called as named. A call is recorded for each group
  it is in, its step and its connection's script run: a step's states are joined when it
  ends, and kept apart when the run's are (`History::join`'s `apart`), so a script's
  history reads as its run before a step, the step, and its run after (each line named for
  its group, even a line of one state); what a group undid goes, wherever it hangs off the
  way to the current state (beside a step too), so a step the script undid goes with the
  run. A step begun inside another is part of it; one left open ends with the connection,
  or, on a connection that is no script run (an assistant's, lasting its whole session),
  before the next call once it has gone 10 minutes without one, counted from when the last
  was answered (a forgotten `end_step` would otherwise take in all it does after; a
  script's ends with it, however long it thinks), an `end_step` coming after it told so in
  its notes; the status bar names the steps open, and a disconnect forgets them. The
  Python package wraps them as `with editor.step(name):` (ended even when the body fails,
  its error not hidden; a `begin_step` refused begins nothing, so ends nothing); an
  assistant has them as tools, to make several of its calls one undo.
- **Who is connected.** Disconnecting (the status bar) drops every client, refuses what
  they asked that is still waiting, makes a new token, and shuts scripts out until the user
  lets them in again (a client that rereads `api.json`, as the MCP shim does, cannot come
  straight back). A line from a client is at most 1 MB (4 KB before `hello`), and at most
  16 connections wait to say hello at once. Scripts reach the first editor started: a
  second one serves none until the first has gone (it looks every 2 seconds whether
  `api.json` is, and every 15 asks the first, which may have ended without removing it),
  and one started with files hands them to the first, over a `hello` with `files` (which
  may only open them, each named by its absolute path, and is let in even while scripts
  are shut out; files whose names are not Unicode, which a JSON string cannot hold, it
  opens itself), lets it come to the
  front, and quits; an editor that is quitting refuses every hello, so the new one opens
  them itself. Files handed on before the user asked to quit, and not opened yet (waiting
  for a dialog, say), are kept rather than refused (`AppState::handed_on`): opened if the
  quit does not go ahead, once the user is free (as any file handed on is); else, with any
  still waiting as the editor ends (`Server::take_handed`), handed to an editor it starts
  for them (`app::hand_on`, after `--`, so that no name, which whoever handed it on chose,
  is read as an option: `--headless --python PROGRAM` would run a program), which opens
  them itself (and if none can be started, a message names them). A connection handing on files passes on one at a time, the next once the
  last is answered, so the editor ending gives up the answers it will no longer give (to a
  file handed on still being read, which is the editor's, as one opened with Open is) and
  waits for those still open to pass on the rest and go (another editor writes them all at
  once, and goes), for at most 2 seconds; a hello is
  refused or counted among them under one lock (`Clients::quitting`, `Clients::handing`),
  so that the files of one let in just before the end are taken too. A file handed on is no
  script's: disconnecting scripts does not refuse it.
  A file whose opening has begun is the editor's, as one opened with Open is: quitting
  before it is read leaves it, as it leaves that. Commands of the view, the panels and the windows are not callable: all a
  script needs to make and change images is, so none needs the window.
- **Python package** `opal-studio` (module `opal`): connects to the running editor or starts
  a headless one (`opal-studio --headless script.py` for batch work). *Built:* with no
  editor running (no connection file, or one whose pipe has gone), `connect()` starts one
  with no window, `opal-studio --serve FILE`, on a connection file of its own in the
  temporary folder, waits (up to a minute) for it to print `serving`, and connects; it ends
  when its standard input does, which the script's process holds, so it ends with the
  script however that ends (a crash, `os._exit`), once the files asked of it are written,
  and `disconnect` waits for that. `connect(windowless=True)` starts one even when the
  editor is running (batch work that leaves the user's images alone); `windowless=False`,
  or a connection file named, only connects. The program is `OPAL_STUDIO_EXE`, else the
  one in the folder the package is in (as built and shipped), else the one last started
  as a window, which notes its path in `program.json` beside the settings, else
  `opal-studio` on the `PATH` (`editor_program()`). *Built:* headless mode
  runs the editor's state and its server with no window, the user's preferences loaded
  (not saved back) and applied as the window applies them between frames (the history's
  memory, the tiles'), and runs the script (with `--python`, `OPAL_PYTHON` or the Python
  preference) with the package on its `PYTHONPATH` and a connection file of the run's own.
  It ends once the script has ended and every client of the run has gone (a worker the
  script started may go on calling), with the script's exit code, once the files asked for
  are written, printing what a dialog would have said. The script is given to Python as
  given, so `-c "code"` and `-` (standard input) work as they do for Python. What is done
  between frames is the window's (writes, copies, a paste whose clipboard has been read),
  so a script's paste is placed headless too; and with no window nothing waits for a
  dialog, which no one could close. Between calls it waits for the next (`Server::wait`)
  rather than looking for it again and again: every millisecond or so while work a call
  waits for is under way, every 50 ms otherwise (`headless::serve_windowless`, which the
  editor `--mcp` starts runs too). The editor being a windowed
  program, which a command prompt does not wait for, `opal-studio.com` beside it (the
  `opal-studio-console` binary, which a prompt finds first) runs it with the same
  arguments on the same console, waiting for `--headless`, `--mcp` and `--serve` and ending
  with their exit code. It reads the command line with the editor's own code
  (`command_line.rs`, a module of both binaries), so `--help`, `--version` and arguments the
  editor would refuse it answers itself, as the editor would, without starting it. Both say
  them (`command_line::start`, the one place either binary does) where their output (or
  errors) go if someone will see them there, or whoever started them chose where that is
  (`written`): a file or a pipe, a console another process shares (`GetConsoleProcessList`),
  which outlives them, or one made with no window (`GetConsoleWindow`: a program starting
  them so wants none). The editor, a windowed program with no console, is first attached to
  that of the program that started it, if it has one (`command_line::use_parent_console`,
  which `--headless` and `--serve` use too; a command prompt does not wait for a windowed
  program, so its prompt is back before the text). Else, in a message box: the editor
  started from Explorer, a shortcut or Run, or the launcher started so (Run finds the `.com`
  first too), whose console, made for it alone, would close with the text unread. But only
  if someone could answer it (`someone_to_answer`): never on a window station the user does
  not see (`WSF_VISIBLE` unset: a service's, a task run whether the user is logged on or
  not, where the box would wait for ever), nor in session 0 (the services', whose `WinSta0`
  counts as seen though nobody can see it), nor when started hidden (`SW_HIDE`); and never
  after a mode (`--headless`, `--serve`, `--mcp`), whose arguments are a program's, which
  wants an exit code and its standard error. Then it goes to their output all the same,
  which may be nowhere, and they end at once. (A program started on the user's own desktop
  with nothing redirected, by a task run only while the user is logged on, say, still shows
  the box, which waits for the user.)
- **In the editor:** a Run Script command, a console panel showing output and errors, and a
  preference for which Python interpreter to use. A script's changes are grouped into one
  history state, so one undo takes back a whole script run. *Built:* all of it. Run Script
  (File › Scripts) asks for a `.py` file and runs it in its own folder with the Python
  preference (Preferences › Scripting: a command on the `PATH`, with arguments if need be,
  such as `py -3.12`, or a `python.exe`'s path, quoted or not; never blank), with the
  package first on its `PYTHONPATH` (an empty entry dropped, which Python would read as
  the current folder), its output unbuffered and in UTF-8,
  and no console window of its own; one at a time, and only in the editor that serves
  scripts. Starting one lets scripts in again if the user had shut them out. The Console
  panel (a tab beside Layers and History, brought to the front when a script starts)
  shows what it prints as it comes, its errors in red, and how it ended (its exit code,
  how long it took); it can stop it, and every process it started (on Windows, all of them
  are in a job object; what they did stays), run the last one again, copy everything
  shown, and clear; it keeps the last 5000 lines. Its Recent menu holds the last
  ten scripts run (each once, the last first, kept in `settings.json`, but for a path that
  is not Unicode, which JSON cannot hold), two of one name told apart by their folder, one
  no longer there shown but not offered (whether each is there looked at off the interface
  thread, every few seconds while the panel shows: a share that does not answer cannot hold
  the window up), and a way to forget them. A script still running when the editor
  closes is stopped the same way (one that ended by itself leaves what it started running). The grouping (see *Script runs*, above) holds for every
  script run, whoever started it.
- **MCP server.** The editor serves MCP (streamable HTTP on localhost) to clients that
  connect to it, and `opal-studio --mcp` is a stdio shim for clients that launch their
  servers. Its tools are the command registry; it can return the canvas, or a layer, as an
  image, so an assistant can see what it is doing. *Built:* the stdio shim, which opens no
  window: its tools are the API's methods (but those clients give in their own way:
  `methods`, which the tool list is, and the pixels methods), each with a JSON Schema of its
  parameters, made from the registry; each call goes to the editor running on this
  computer through its pipe and token, as a script's would, and a refusal (or no editor
  running) comes back as the tool's error text. With no editor running, the shim starts
  one of its own on the first call (an editor's state and server with no window, on a
  thread, with a connection file of its own, as `--headless` runs them, stopped with the
  shim, which waits for it to have taken its connection file away) and connects to that; that call's answer says so in a text of its own, since what
  it makes lasts only as long as the shim. The `image` query (the canvas, or a layer
  alone, or a rectangle of either, as a PNG scaled to fit a size) comes back as an image,
  with a text saying its size, the rectangle it shows, its scale, and its notes. And MCP over HTTP
  (`mcp_http.rs`), off unless the preference turns it on (Preferences › Scripting, with its
  port, 47860 by default), served only by the editor that serves scripts: on 127.0.0.1
  alone, at `/mcp`, the streamable HTTP transport answering every request in JSON (`POST`;
  `DELETE` ends a session; nothing is streamed, so `GET` is refused). An `initialize` makes
  a session (`Mcp-Session-Id`), each with a connection of its own to the editor's pipe, as
  the shim has; one unused for 30 minutes goes (its client gone without ending it, as one
  restarted is), and at most 32 are kept, the one used longest ago going first. The HTTP is read
  strictly, by code of its own (the small crates were found to have open CVEs for request
  smuggling and header injection): request and header lines ended by CR LF, with no control
  characters, at most 8 KB and 64 of them; bodies framed by `Content-Length` alone, at most
  1 MB (`Transfer-Encoding` is refused, and so is a framing header given twice; a client
  sending `Expect: 100-continue` is told to go on, any other expectation refused); at most 16
  connections at once, each given 30 seconds to send a request, every byte of it (however
  they trickle in), and closed past that. A request is refused unless its
  `Host` is `127.0.0.1` or `localhost` at the port, its `Origin` (if any) the same, and it
  gives `Authorization: Bearer` (the scheme's name in any case) with the token from `mcp-http-token.txt` beside `api.json`:
  made the first time and kept from one start to the next, so a client is set up once
  (Connect an Assistant can make a new one, which refuses clients given the old). A port
  that cannot be opened is said so there, with a Try again. Connect an
  Assistant (File › Scripts) shows what to put in a client's settings for either: the
  shim's command and JSON, or the HTTP address, header and Claude Code command, each with a
  Copy button.
- **Safety.** Local connections only; clients authenticate with a random token kept in a
  file only the user can read; MCP requests with a foreign `Origin` are refused (against
  DNS rebinding). While a script or assistant is connected, the status bar says so and can
  disconnect it, keeping them out until the user lets them in again.
- **Other languages** (JavaScript, Lua) can be thin clients of the same protocol later.

## Native file format

`.opal`, version 11 (each file written as the lowest version what it holds needs, which the
versions before read: 2 without saved selections, 3 with them, 4 with metadata, 5 with color
samplers, 6 with a saved selection feathered along a curve of the user's own, which a step's
falloff names as `{"custom": {"points", "interpolation", "periodic"}}`, 7 with one of the
subject a model found, a mask step `"of": "subject"`, 8 with one of an object pointed at,
`"of": "object"`, 9 with one of the pixels like one clicked, `"of": "wand"`, 10 with
something selected, 11 with the image's history (below); a version before refuses a later
one, saying a newer Opal Studio saved it): a zip archive holding `mimetype` (stored first, uncompressed:
`application/x-opal-studio`), `document.json` (the canvas rectangle, the resolution, the
layer tree and the next free identifier; a file without a resolution, as files before it
are, has 72 ppi, and versions before it ignore it, so it needed no new version; a layer's
`placed`, its placement, is read the same way, and refused if it could not have been made:
a point past the nine, a number given twice, or an expression that does not read; and,
version 3, `selections`, the selections saved in the image: each one's name, its steps as the
API's `selection` query tells them, a mask step naming its mask's number, the number of the
mask its steps come to, and how the image has changed since, if it has, `[a, b, c, d, e, f]`;
and, version 10, `selected`, what is selected, kept as a saved selection is but without a
name or a change since (it is carried as the image changes, not once brought back), so read
with the same checks; one selecting nothing is written and read as nothing selected (a
version 10 entry rather than one the versions before would pass over, as saved selections,
metadata and samplers each had a version: a version before refuses the file rather than open
it and lose what is selected at its next save; and a kind of step counts toward a file's
version wherever it keeps one, saved or selected, so that a step a later version brings,
held by what is selected alone, still makes the versions before refuse it);
and, version 5, `samplers`, the color samplers pinned on the image, each the pixel it samples
and how it shows its colour, the editor's identifier for it (a colour model's, or `hex`: one
not known is read as sRGB); one past the coordinates a canvas may have (a damaged file's, or
one carried far off by many resizes) is left out, not the image, and so is any past the
first thousand, the editor keeping the first ten),
`tiles/<n>.bin` or `tiles/<n>.srgb8`, one tile each, and `masks/<n>.bin`, the masks of the
saved selections and of what is selected, each once, however many name it (a selection saved
as it is shares them all), and read once (`Mask::write_to`, written as made: a magic, the level outside
its rows, and its rows of runs, each tile one level, a level a column or a row, or a level a
pixel). The steps are kept in the form the `selection` query tells them but in document
coordinates, and the mask the steps but the last come to is kept too. Opening counts the
masks (as read, and as made) with the tiles against what memory is free, and reads each no
larger than the archive says it is; it refuses a damaged or hostile file rather than trust
it: a mask whose rows and runs are out of order, reach past `MASK_REACH` tiles, or hold more
or less than its bytes; a name empty or given twice; a step unknown, or one the editor would
not make (a shape or outline with a place or size that is not a number, an outline of more
than a million points, a modifier's distance past `MAX_DISTANCE`; a shape however far off is
read, since its mask is worked out only within `MASK_REACH`); a mask missing; a change since
that the editor's own changes would not reach (`ImageObject::transform_ok`; a selection kept
whose change since would pass that is carried at once instead, as an image object past it is
drawn into pixels). A file holding
no saved selections, and nothing selected, is written as version 2, which the versions before
them read. Objects are
pixel objects (their tiles and whole-pixel offset) or image objects (their tiles, frame,
transform and sampling). A tile shared by several layers is stored once. A `.bin` tile is
the tile's half floats byte-shuffled (all low bytes, then all high bytes), which lets
deflate compress photos far better; a `.srgb8` tile (version 2) one kept at 8 bits, its
reds, then greens, blues and alphas. Versions 1 (no `.srgb8` tiles) and 2 (no saved
selections) are read as well. Saving compresses the tiles in parallel, a batch at a time, so it holds
a batch of them beyond the document rather than a copy of every tile. Numbers are written
so they read back exactly. `document.json` is written compactly (about 12 bytes a tile
place) and read without serde's buffering of tagged enums (`LayerRead`, `ObjectRead`), as
large as 256 MB or a tenth of the memory free (reading takes up to ten times the text).
Version 0 (pixel objects
only, a canvas at the origin) is still read; a newer version is refused with a message
rather than misread, and so are values out of range (a transform that cannot be inverted,
say). The editor never makes a transform a file could not hold: the transform box stops
at those limits, and a resize that would pass them draws the image into pixels. Later versions add text.

**History** (version 11; see *Undo history tree* for when a file keeps it). `document.json`
holds the image as it is, as always, and says whether the image keeps its history whenever
the editor saves it without `history.json` (`"history": false`, or `true` for an image
choosing to keep it whose history has no state yet besides the current one), so that it
opens choosing as the image did (a file that does not say takes the preference); versions
before ignore it, losing nothing, so it needs no version of its own. Whether a file has a
history is told by `history.json` being there, not by the version, which a later feature
may raise. `history.json` holds every state of its history, each thing they hold once, however many
states hold it, by number: `chunks` (an image's chunk of tiles, 16 × 16 places, as images
share them: each its tiles, `[tile x, tile y, tile number]`), `images` (each its chunks),
`layers` (each as `document.json` keeps one, but its objects naming their images, and a group
its layers, always written before it), `selections` (each as `selected` is kept, its masks
among `masks/<n>.bin`), the number of `history/metadata/<n>.bin` entries (a state's EXIF, XMP
or IPTC, each once), and `states`, in the order they were made (each made after the one it
was made from), each its action's description, when it was made (milliseconds since 1970),
the states made from it in their order and the one redo follows from it, its canvas,
resolution, layers, what is selected, what Reselect would bring back, the selections saved
(each with its name and change since), its metadata, and how its coordinates were carried
from the current state's (`Document::carried`, so that the current state opens carried by
nothing, as a file opened always has; `[a, b, c, d, e, f]`, none if by nothing), `current`,
and how many states had been dropped to keep within history's memory limit (so that the
History panel goes on saying so). Tiles and masks are numbered on after the document's, so that a state's tile the
image still holds is written once: the file grows only by what the other states hold that
the current one does not, as history's memory counts it, and saving's progress counts those
tiles too. Opened, the states share chunks, images, layers and selections as those saved did,
in memory and in history's account of it (`RasterImage::from_chunks`, `History::from_tree`):
history takes the memory it took when saved. Opening first checks that every number names
something there, and refuses a damaged or hostile history as it does the rest, but opens the
image all the same from `document.json`, which holds it whole, saying why its history was
left out (its next save keeps the history made from then on): a number
naming nothing (a state, layer, image, chunk, selection, tile, mask or metadata entry not
there); a state made from no state or from two, or from one made after it (which could make
a loop), redo going to a state not made from it, no current state, more than a million
states; a chunk of no tiles, of tiles of two chunks, or two tiles at one place; an image of
two chunks at one place; a layer holding a layer written after it, groups nested more than
64 deep (deeper than `document.json` can hold), more than a million layers and objects to
walk in a layer or a state (a group holding another twice counts it twice: shared groups
could make a few bytes name ever more), a hundred million in all the states, or more than
fifty million chunks gathered in planning (what each layer and state holds is gathered once
for each distinct layer, image and chunk, never expanded before), both objects and layers or neither, an
identifier used twice in a state or out of range, any value a layer, object, selection,
canvas or resolution may not have in `document.json`; coordinates carried by no usable
transform (not finite, not invertible, or past 10³⁰); a state made after the year 10000.
Then it plans which states to make before reading a tile (`history::plan`): the states
history's own trimming would leave of them all under its memory limit (the setting, passed
in by the editor; the oldest first, never the current state, the one before it, nor one
redo leads to), counting their tiles, by chunk, once however many hold them, beyond the
current state's (its selections' masks, whose size once made the file does not give, are
left to that trimming once the history is made, so the plan never leaves out a state the
trimming would keep); and, the memory free known, no more than the room the document
leaves (its masks and metadata counted with its tiles), the document itself refused, as
without history, if it does not fit; past what memory holds after all (what the states take
at once beyond their tiles), a quarter of that each time down to as few states as history
keeps, or the current one alone, saying how many were left out for want of memory. Placing a
file, or opening it as layers, reads no history at all. The states left out are never read, the others'
tiles are read once each, a batch at a time, and the history made is trimmed to the limit by
its own rules (`History::set_budget`) and counts them as dropped, so the History panel says
so.

Every write, `.opal` and exports alike, goes to a temporary file beside the target that
replaces it only when complete, so a failed save never damages the existing file; its errors
name the target, never the temporary file (`.photo.opal.<process>.tmp`, the target's name cut
short in it where it would pass the 255 units a name may have: `opal_io::temporary_name`).
Writes
run on a thread of their own, one after another in the order asked (so two writes to one
file never overlap), with the document as it was when the write was asked for: the
interface stays live, and the status bar says what is being written, how far it has got,
and offers to cancel it. Progress is shared through an `opal_io::Progress` (work done of a
total, and a cancel flag): an export counts pixels (the canvas's as they are composited,
when exporting at another size, then the result's as the encoder takes them), a save
counts tiles. Once cancelled, the temporary file takes no more writes, so an encoder or
archive stops at its next one; compositing the source of a resized export checks between
tile rows; and the rename is skipped. Any failure after a cancel counts as the cancel. The
image takes the file chosen at once (so a save asked for before the first is written goes
there too; a failure or cancel gives it back the file it had, unless the next save of it,
asked for while it had the file that failed, is still to come: that one may yet write it, or
the file the image was given since, and failing too, gives back the file it had in its turn;
`writer::pass_on`), and once written it is
marked saved at the history state written, so an edit made meanwhile leaves it unsaved.
An image with a file saves to it without asking (Save, the close question's Save, the quit
question's Save all); only Save As, and an image without one, ask. A file is never open as
two images, which would each save over the other's changes: opening a file open already,
named so or otherwise (another case, a relative path, a link: `state::same_file`), shows the
image it is open as, and saving an image to a file another open image has is refused (once
that one is closed, it may be saved over). A new image is "Untitled n", n counting up past
any name an open image has, so the file name its save suggests (its name and `.opal`) is
never that of an image open: an image opened from "Untitled 1.opal", the name suggested
last time, makes the next new image "Untitled 2"; and the name Save As suggests, if it is
the file name of another image open (one opened after the image was made), takes the first
number after it that is free ("Untitled 1 2.opal"). The dialog's title names the image it
asks about (`Save "Untitled 2" As`). "Save" in the close question and "Save all" in the quit
question save the images with a file at once, then ask about those without one in turn (a
save run, `AppState::save_all`, `go_on_saving`, `save_run_answered`): each is made the active
image as its dialog opens, and the window, drawing on behind the dialog, shows it; over it, a
note, as the dialog's title, names the image and its place among them (`Save "photo.png" As
(2 of 3)`: two images imported from one file have one name), above the image, near the top
of the highest canvas shown (`dialogs::save_run_note_top`; above the window's middle for
the frame an image never drawn is brought to the front): never over the ribbon, nor down
where the dialog opens, over the window's middle (an image's pane, tiled, may be there). A
message shown over the run (a
write failing) is answered before the next image is asked about. The run counts as a dialog
open (keys, the canvas, scripts' calls and close questions wait for it, and a quit asked
during the close question's run waits as for the question). A Cancel, or a save refused,
ends it there, and the quit with it; a write that fails or is cancelled meanwhile ends the
quit, not the run. However it ends, the images that were in front when it began are put in
front again and the one the user was on is the active image again (`end_save_run`), so a
dialog left open under the quit question (Resize Image, say) acts on the image it was opened
on, and an outline being drawn point by point on one of them is there still (see the Outline
tool).
The quit question offers "Save all to folder…" as well when two or more of its images have
no file (`dialogs::FOLDER_FOR`; for one, the folder would be asked for once, as Save all asks
once, and Save As names the file too). The images with a file save to it, as for Save all;
then a run into a folder (`SaveRun::into_folder`) asks once for a folder (`Picks::Folder`,
rfd's `pick_folder`, by the same non-blocking machinery, titled and noted over the canvases
`Save 3 Images to Folder`), and each image without a file is saved there as Save As would
save it (it takes the file at once, so its tab takes the file's name), under its name and
`.opal` (`AppState::files_in_folder`). The name is made one Windows takes, on every system
(`valid_stem`: the characters it refuses made `_`, spaces at either end and dots at the end
dropped, at most 200 UTF-16 units, a device name such as `CON` or `com1` given `_` after it,
nothing left `Untitled`); if it is taken, by anything in the folder, by an image before it in
the run, or by another open image's file (which would be refused), names alike but for case
(as Windows' file systems take them, `names_alike`) being one on Windows, it takes the first number after it that is free, as Save As suggests
(`free_name`: "Untitled 1 2.opal"). Nothing is ever saved over: such a write may not replace
a file (`opal_io::Replace::No`). A file there already fails it before anything is written;
and its last step, the temporary file taking the file's name, is a rename that fails if
something has made a file of that name meanwhile (`MoveFileExW` without
`MOVEFILE_REPLACE_EXISTING`, given a long path as `std` gives one, with the `\\?\` prefix,
the program declaring no long-path awareness: `wide_path`; elsewhere `renameat2` with
`RENAME_NOREPLACE` or `renamex_np` with `RENAME_EXCL`, else a hard link, else, on a file
system with neither, an empty file made new at the path first, which the rename replaces:
the one way in two steps; untried, see `known-issues.md`), so nothing is at the path until the
file is complete; the error names the file. A save of the image to
that file (named so or otherwise: `same_file`) asked for while such a write is still to be
written (Save, the close question's, in the window that stays usable while the quit waits, a
script's `save_as`) follows it: it replaces the file only if that write wrote it, else it may
not replace one either (`Written::Save`'s `claim`, `Writer::claim`; set before the write to
whether the file is the image's own already, so that a write that panics leaves it so, and
once written to yes: `staked`).
Once every one of the run's writes is done, a notice says how many were saved, and in which
folder (`Saved 3 images to "D:\Pictures".`, or `2 of 3`: `FolderSave`, counted by
`Then::IntoFolder`), which is seen when the quit stops, and one message says why any were
not (`Could not save 2 of 3 images`, a line each, a write cancelled among them: a folder that
cannot be written fails them all, and is said of once). Cancel in the folder dialog ends the run there, and the quit with
it, as in Save all; a write that fails or is cancelled stops the quit, as any does. There is
no File › Save All outside the quit question yet.
The system's file dialogs (Open, Save As, Export and the rest; `file_dialog`) are asked for
where the need arises, with what their answer is for (`AppState::ask_file`,
`file_dialog::Purpose`), opened at the end of the frame, owned by the main window (the
frame's, `eframe::Frame`), and run off the interface thread (rfd's `AsyncFileDialog`, on
Windows on a thread of its own): the window goes on drawing behind the dialog. On Windows a
dialog owned by a window is modal to it: the system keeps it in front of the window and
disables the window while it is open. Its answer is taken in a later frame
(`poll_file_dialog`, from `logic`, which the dialog's end wakes) and acted on as its purpose
says (an export as the Export dialog was left; Place and Open as Layers into the image they
were asked from, which their purpose carries to the read (`place_later`,
`open_as_layers_later`), made the active one again once the file is read should anything
have changed it, the user told if it was closed meanwhile; Open as Layers asked with no
image open, into a new one, whatever is active by then). One is open at a
time: commands queued in a frame after one that opened a dialog of any kind (a file dialog,
Resize Image, a message saying why a command could not run) wait for it to close, as what
they do could change what it acts on (Close, the image the dialog resizes) or ask for a
second file dialog. It counts as a dialog open: keys, the
canvas, scripts' calls, files being read or dropped, close questions and quitting wait for
it (a quit asked meanwhile is held, as for a close question), and the window's input is
dropped while it is open on any system (`OpalApp::raw_input_hook`), as Windows drops it; a
button held as it opened, let go unseen, is let go of once it closes, where egui last knew
the pointer as it opened (the pointer may since have gone from the window, egui then
knowing it nowhere), so that what it dragged stays where it was left. A file there and a
name that is not are two files (the system would have found the one by the other's name: in
a folder that tells case apart, say). Files not yet there (a save still to be written) are
told apart by their folder, resolved, and name, alike but for case on Windows as its file
systems take names (`state::names_alike`: `CompareStringOrdinal`, ignoring case, by the
system's table of capitals, one letter for one: `ß` is not `SS`, the ligature `ﬁ` not `FI`,
and a final `ς` neither `σ` nor `Σ`, as NTFS has it). A
failed save that would give an image back a file another image has opened since gives it
none.
A save writes the image as it shows: an edit in progress is applied first (`AppState::save_to`),
and so is an open box, unless the edit changes nothing a file keeps, or is what a dialog
still open shows (a modifier's preview, `Pending::preview`), which its OK or Cancel decides:
those stay in progress, the file keeping what was before them. What a save would write is
`DocState::to_save`, which both the save and the unsaved-changes test below go by.
It has unsaved changes while that differs from that state's (`DocState::is_dirty`: its
layers not the very same, its canvas or resolution changed, its saved selections not the same
ones, what is selected otherwise: `Document::saves_as`, which tells the selection the very
same at once and compares it steps and mask only when all else is alike, a selection of
nothing counting as none, `Document::selected`, as an edit in progress keeps one for its box).
What is selected counts only once the image has a file (`.opal`), which keeps it: an image
made or imported, with none, has no selection to lose, and closing it after selecting (to
copy, say) asks nothing. With a file, selecting is a change to save, undoing it back to the
state saved leaves none, and a Transform Selection box moved counts too (it changes the
selection once applied, as a save applies it). Selections alike but not the very same (one
made again) are compared once, not on every frame the tab's title asks, the two last compared
held weakly with the answer (`DocState::selections_compared`). What Reselect would bring back
is no such change: files do not keep it.
"Save" in the close and quit questions closes or quits once the writes are done, asking
again about an image changed meanwhile; quitting otherwise waits for writes still under
way; any failed or cancelled write stops quitting (and a close waiting for it), so that it
is seen: a quit waiting for writes, for a save run, or held while a question or dialog is
answered first. While the user has asked to quit (`AppState::quitting`, which counts each of
those), files another instance would hand on are refused, for it to open them itself, and
scripts' calls too. A close question never replaces another on screen: it
waits its turn (and for a free moment: no dialog, no box open on the image, the button
not held), and one about an image that closes goes with it. Quitting likewise waits for
a close question on screen to be answered.

## Settings storage

Preferences, tool settings and tool presets (and the last New Image's size, background and
resolution, the scripts run lately, and what was entered lately in each named number
field) are kept in `settings.json` in the per-user
configuration folder (`%APPDATA%\Opal Studio\config` on Windows), or in the folder
`OPAL_STUDIO_SETTINGS` names (`config::settings_dir`): a second editor's, kept apart from the
user's, beside which go what the settings folder holds besides (the scripting connection's
`api.json`, the MCP token, `program.json`); the Python package looks there too, and so the
MCP shim, which Connect an Assistant's commands then set it for. Those files are written as
the user's own, readable by them alone where the system lets a program say so: on Windows
that is the folder's doing (a profile's is private), so such a folder should be one only the
user can read. Only values changed from
their defaults are written, so a default changed in a later version reaches everyone who
never changed it. Loading reads entry by entry: an unknown or unreadable entry (one written
by a newer version, say) is skipped and the rest still load. A file that cannot be read at
all is kept aside as `settings.json.unreadable` rather than overwritten. Changes are written
a second after the last one, and on exit if any are still unwritten, by the same
replace-when-complete write as documents.

## Out of scope

Multi-page desktop publishing: pages and spreads, master pages, text flowing between linked
frames, footnotes, preflight, and importing InDesign's and Publisher's documents. Opal
Studio makes single images (and, later, artboards), with text in them; paragraph and
character styles come with milestone 7's text. A photo catalog (*Photographs*; what it would
hold is listed under *Not planned* in `roadmap.md`).

## Prior art

Affinity (unified, but with studios), Graphite (Rust, node-based, raster still experimental),
GIMP, Krita and Inkscape (GPL: code can be borrowed), Photopea.

## Basic-tasks checklist

Each must be doable by a first-time user without documentation. It is the intuitiveness test
for every milestone that touches these tasks.

- Open an image; crop, resize, rotate and straighten it.
- Paste one image into another, then place and size it.
- Cut out an object, hair included, and put it on another background.
- Remove a blemish or an unwanted object.
- Brighten or recolor part of an image.
- Add text, and edit it later.
- Draw a shape and change its color.
- Undo back to an earlier branch of history.
- Export PNG or JPEG at a chosen size.
