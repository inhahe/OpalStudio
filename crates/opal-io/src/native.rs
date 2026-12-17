//! The native `.opal` format, version 11 (see [`FORMAT_VERSION`]: each file is written as the
//! lowest version what it holds needs).
//!
//! A zip archive holding:
//!
//! - `mimetype`, stored first and uncompressed: `application/x-opal-studio`.
//! - `document.json`: the canvas (a rectangle), the resolution (pixels per inch; 72 if a
//!   file has none, as files before it do), the layer tree, and the next free identifier. Objects are `pixels` (tiles and a whole-pixel offset) or `image` (tiles,
//!   the frame, the transform as `[a, b, c, d, e, f]`, and the sampling).
//! - `tiles/<n>.bin`: one tile each, numbered from 0. A tile shared by several layers or
//!   objects (after duplicating a layer, say) is stored once and referenced from each.
//! - `masks/<n>.bin`: the masks of the selections saved in the image, and of what is selected
//!   (`selected`, below), each once (`selections` in
//!   `document.json`: each one's name; its steps in the form the API's `selection` query tells
//!   them, but in document coordinates, not from the canvas's corner, a mask step naming its
//!   mask's number; the number of the mask they come to, and of the one the steps but the last
//!   come to, if kept; and how the image has been turned, flipped, resized or cropped since, if
//!   it has), each as `Mask::to_bytes` makes it. A file holding none is written as version 2,
//!   which versions before saved selections read.
//! - `metadata/exif.bin`, `metadata/xmp.xml`, `metadata/iptc.bin`: what the file the image
//!   came from said of it besides its pixels (EXIF's TIFF structure, the XMP packet, the IPTC
//!   IIM), as bytes, kept as they were read (see `metadata`); `metadata` in `document.json`
//!   says which there are, and whether the IIM's digest said it had changed since the XMP was
//!   written. A file holding any is version 4.
//! - `samplers` in `document.json`: the color samplers pinned on the image, each the pixel
//!   it samples (document coordinates) and how it shows its colour (the application's
//!   identifier). A file holding any is version 5.
//! - A saved selection's feather step whose falloff is a curve of the user's own, written
//!   `{"custom": {"points", "interpolation", "periodic"}}` (`Falloff::Custom`): a file holding
//!   one is version 6, which the versions before refuse rather than misread.
//! - A saved selection's mask step of the subject a model found (`"of": "subject"`, Select
//!   Subject): a file holding one is version 7.
//! - A saved selection's mask step of an object pointed at, as a model found it (`"of":
//!   "object"`, the AI Object tool): a file holding one is version 8.
//! - A saved selection's mask step of the pixels alike in colour to one clicked (`"of":
//!   "wand"`, the magic wand): a file holding one is version 9.
//! - `selected` in `document.json`: what is selected, kept as a saved selection is (its masks
//!   among `masks/<n>.bin`), without a name or a change since (what is selected is carried as
//!   the image changes). A file holding it is version 10.
//! - `history.json` and `history/metadata/<n>.bin`: the image's history, every state of it,
//!   each thing the states hold once (see [`FileHistory`], and design.md, *Native file
//!   format*), its tiles and masks among the document's, numbered after them. A file holding it
//!   is version 11; one saved without it says so in `document.json` (`"history": false`).
//!
//! Version 0 had only pixel objects, called `raster`, without offsets, and a canvas
//! without a position; it is still read.
//!
//! A tile file is the tile's 256×256 pixels × 4 channels of little-endian half floats,
//! **byte-shuffled**: all the low bytes first, then all the high bytes. The high bytes
//! (sign, exponent, top of the mantissa) of neighboring values are similar, so grouping them
//! lets deflate compress photos far better.

use crate::memory::{Free, Need};
use crate::{IoError, Progress, Replace, write_all, write_atomically_unless};
use opal_core::document::{
    Canvas, Document, IdGen, ImageObject, KeptSelection, Layer, LayerContent, LayerId, Metadata, Object, ObjectId,
    ObjectKind, PixelObject, Placement, SavedSelection,
};
use opal_core::geom::{Affine, IRect};
use opal_core::history::{History, Planned, Tree, TreeState, plan};
use opal_core::mask::Mask;
use opal_core::modify::Falloff;
use opal_core::raster::{Chunk, RasterImage};
use opal_core::resample::Sampling;
use opal_core::selection::{MaskOf, Selection, Step};
use opal_core::tile::{Pixel, TILE_PIXELS, Tile, TileCoord};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read, Seek, Write};
use std::path::Path;
use std::sync::Arc;
use zip::result::ZipResult;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

pub const MIME_TYPE: &str = "application/x-opal-studio";
/// Version 2 adds tiles kept at 8 bits (`tiles/<n>.srgb8`); version 3, selections saved in
/// the image (`selections`, `masks/<n>.bin`); version 4, metadata (`metadata/…`); version 5,
/// color samplers (`samplers`); version 6, a saved selection's feather of a custom falloff
/// (a curve); version 7, a saved selection's subject a model found (a mask step `of`
/// `subject`); version 8, a saved selection's object pointed at, as a model found it (`of`
/// `object`); version 9, a saved selection's pixels alike in colour to one clicked (`of`
/// `wand`); version 10, what is selected (`selected`); version 11, the image's history
/// (`history.json`): each which the versions before cannot read.
pub const FORMAT_VERSION: u32 = 11;
/// The version a file keeping the image's history is.
const HISTORY_VERSION: u32 = 11;
/// The most history states a file is read with: more are a damaged or hostile file's.
const MOST_STATES: usize = 1_000_000;
/// The deepest groups in a file's history may nest (deeper than `document.json` can hold).
const DEEPEST_GROUPS: usize = 64;
/// The latest a history state may have been made, in milliseconds since 1970: the year 10000.
const LATEST_MADE: u64 = 253_402_300_800_000;
/// The most layers and objects walking one history state may visit, and all its states
/// together, and the most chunks of tiles planning may gather of what they hold: more are a
/// hostile file's (groups shared make a few bytes of it name ever more), refused before they
/// are walked.
const MOST_IN_STATE: u64 = 1_000_000;
const MOST_IN_STATES: u64 = 100_000_000;
const MOST_PLANNED: u64 = 50_000_000;
/// The most color samplers a file is read with (more are a damaged or hostile file's, and
/// left out).
const MOST_PINNED: usize = 1000;

/// A color sampler pinned on an image, as its file keeps it: the pixel it samples, in
/// document coordinates, and how it shows its colour (an identifier the application gives,
/// as a colour model's).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pinned {
    pub at: [i64; 2],
    pub shown: String,
}
const TILE_BYTES: usize = TILE_PIXELS * 4 * 2;
/// The bytes of a tile kept at 8 bits.
const SRGB8_BYTES: usize = TILE_PIXELS * 4;
/// How many tiles saving compresses (in parallel) before writing them: what it holds at
/// once beyond the document.
const TILES_AT_ONCE: usize = 256;
/// How many tiles one worker compresses into an archive of its own.
const TILES_PER_PART: usize = 8;
/// How many tiles opening reads before making them (in parallel): what it holds at once of
/// the file's bytes.
const BATCH: usize = 64;
/// The largest `document.json` always accepted (see [`json_limit`]).
const MAX_JSON: usize = 256 << 20;

/// The largest `document.json` accepted, given the memory `free`: [`MAX_JSON`], or a tenth
/// of the memory free if more. Reading it takes up to about ten times its bytes (`[0,0,0],`
/// is 8 bytes of text and 24 read, in a list that may be twice that while it grows, beside
/// the text), so large documents open and a damaged or hostile file still cannot take more
/// than there is.
fn json_limit(free: Option<Free>) -> usize {
    free.map_or(MAX_JSON, |f| MAX_JSON.max(usize::try_from(f.memory / 10).unwrap_or(usize::MAX)))
}

#[derive(Serialize, Deserialize)]
struct FileDoc {
    format: String,
    version: u32,
    canvas: Canvas,
    /// Pixels per inch. Older files have none, and older versions ignore it.
    #[serde(default = "default_resolution")]
    resolution: f64,
    next_id: u64,
    layers: Vec<FileLayer>,
    /// The selections saved in the image. Older files have none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    selections: Vec<FileSelection>,
    /// What is selected, if anything. Older files have nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selected: Option<FileSteps>,
    /// Which metadata it holds. Older files have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    metadata: Option<FileMetadata>,
    /// The color samplers pinned on it. Older files have none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    samplers: Vec<Pinned>,
    /// Whether the image keeps its history in its file: written only when it does not (so
    /// that it opens choosing not to), which versions before ignore, losing nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    history: Option<bool>,
}

/// An image's history as its file keeps it, in `history.json` (see the module's notes): what
/// its states hold, each thing once however many hold it (chunks of tiles, images, layers,
/// selections, metadata), by number, and the states.
#[derive(Serialize, Deserialize, Default)]
struct FileHistory {
    /// Each chunk of tiles: its tiles, `[tile x, tile y, tile file number]`.
    chunks: Vec<Vec<[i64; 3]>>,
    /// Each image: its chunks.
    images: Vec<Vec<usize>>,
    /// Each layer, after those a group holds.
    layers: Vec<HistLayer>,
    /// Each selection, as `document.json` keeps what is selected.
    selections: Vec<FileSteps>,
    /// The number of entries `history/metadata/<n>.bin` there are.
    #[serde(default, skip_serializing_if = "is_zero")]
    metadata: usize,
    states: Vec<HistState>,
    current: usize,
    /// How many states had been dropped to keep within history's memory limit (the History
    /// panel says so).
    #[serde(default, skip_serializing_if = "is_zero")]
    dropped: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

/// A layer in a file's history: as `document.json` keeps one, but its objects naming their
/// images and a group its layers, by number.
#[derive(Serialize, Deserialize)]
struct HistLayer {
    id: LayerId,
    name: String,
    visible: bool,
    locked: bool,
    opacity: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    placed: Option<Placement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    objects: Option<Vec<HistObject>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    children: Option<Vec<usize>>,
}

/// An object in a file's history: as `document.json` keeps one, its image by number.
#[derive(Serialize, Deserialize)]
struct HistObject {
    id: ObjectId,
    kind: String,
    image: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    offset: Option<[i64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    frame: Option<IRect>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    transform: Option<Affine>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sampling: Option<Sampling>,
}

/// A history state as a file keeps it: what made it, when (milliseconds since 1970), the
/// states made from it and the one redo follows (by number), and the document then.
#[derive(Serialize, Deserialize)]
struct HistState {
    label: String,
    created: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    children: Vec<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    redo: Option<usize>,
    canvas: Canvas,
    resolution: f64,
    layers: Vec<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selection: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deselected: Option<HistKept>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    saved: Vec<HistKept>,
    /// How its coordinates were carried, from the current state's (`Document::carried`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    carried: Option<[f64; 6]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    metadata: Option<HistMetadata>,
}

/// A selection kept aside in a file's history: by number, with a saved one's name and how the
/// image has changed since, if it has.
#[derive(Serialize, Deserialize)]
struct HistKept {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    selection: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    since: Option<[f64; 6]>,
}

/// A state's metadata in a file's history, each entry by number.
#[derive(Serialize, Deserialize, Default)]
struct HistMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    exif: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    xmp: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    iptc: Option<usize>,
    #[serde(default)]
    iptc_changed: bool,
}

/// The entry `history.json` is kept in, and that of history's metadata number `n`.
const HISTORY_ENTRY: &str = "history.json";
fn history_metadata_entry(n: usize) -> String {
    format!("history/metadata/{n}.bin")
}

/// Which of the metadata entries a file holds, and whether the IIM's digest said it had
/// changed since the XMP was written.
#[derive(Serialize, Deserialize, Default)]
struct FileMetadata {
    #[serde(default)]
    exif: bool,
    #[serde(default)]
    xmp: bool,
    #[serde(default)]
    iptc: bool,
    #[serde(default)]
    iptc_changed: bool,
}

/// The entries metadata is kept in.
const EXIF_ENTRY: &str = "metadata/exif.bin";
const XMP_ENTRY: &str = "metadata/xmp.xml";
const IPTC_ENTRY: &str = "metadata/iptc.bin";
/// The most bytes a metadata entry is read to (an XMP packet with a long history runs to a
/// megabyte or two).
const METADATA_LIMIT: usize = 64 << 20;

/// A selection as the file keeps it: its steps, in the form the API's `selection` query tells
/// them but in document coordinates (a mask step's mask by its number, `mask`); the number of
/// the mask they come to; and of the one the steps but the last come to, if it is kept
/// (`before`). What is selected is kept as this alone; a saved selection, as this with a name
/// and a change since ([`FileSelection`]).
#[derive(Serialize, Deserialize)]
struct FileSteps {
    steps: Vec<serde_json::Value>,
    mask: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    before: Option<usize>,
}

impl FileSteps {
    /// The numbers of the masks it names: its own, the one before its last step, and its mask
    /// steps'.
    fn masks(&self) -> impl Iterator<Item = u64> + '_ {
        let steps = self.steps.iter().filter_map(|v| v.get("mask").and_then(serde_json::Value::as_u64));
        [self.mask as u64].into_iter().chain(self.before.map(|b| b as u64)).chain(steps)
    }
}

/// A selection saved in the image: its name, the selection (its fields beside the name), and
/// how the image has changed since (`[a, b, c, d, e, f]`), if it has. What is selected has
/// no such change: it is carried as the image changes, not once brought back.
#[derive(Serialize, Deserialize)]
struct FileSelection {
    name: String,
    #[serde(flatten)]
    kept: FileSteps,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    since: Option<[f64; 6]>,
}

fn default_resolution() -> f64 {
    opal_core::units::DEFAULT_PPI
}

/// Read through [`LayerRead`]: see there why.
#[derive(Serialize, Deserialize)]
#[serde(try_from = "LayerRead")]
struct FileLayer {
    id: LayerId,
    name: String,
    visible: bool,
    locked: bool,
    opacity: f32,
    /// Older files have none, and older versions ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    placed: Option<Placement>,
    #[serde(flatten)]
    content: FileContent,
}

/// Written as it is; read through [`LayerRead`].
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum FileContent {
    Objects { objects: Vec<FileObject> },
    Group { children: Vec<FileLayer> },
}

/// Read through [`ObjectRead`]: see there why.
#[derive(Serialize, Deserialize)]
#[serde(try_from = "ObjectRead")]
struct FileObject {
    id: ObjectId,
    #[serde(flatten)]
    kind: FileObjectKind,
}

/// A layer as read: the fields of either kind, read plainly. Read as the flattened, tagged
/// [`FileContent`], every layer would first be buffered whole in serde's untyped form,
/// lists of tiles and all (at many times the bytes of the text: hundreds of megabytes for
/// a canvas of a million tiles), to find its kind; read so, the tiles are read as they
/// come.
#[derive(Deserialize)]
struct LayerRead {
    id: LayerId,
    name: String,
    visible: bool,
    locked: bool,
    opacity: f32,
    #[serde(default)]
    placed: Option<Placement>,
    kind: String,
    objects: Option<Vec<FileObject>>,
    children: Option<Vec<FileLayer>>,
}

impl TryFrom<LayerRead> for FileLayer {
    type Error = String;

    fn try_from(l: LayerRead) -> Result<FileLayer, String> {
        let content = match (l.kind.as_str(), l.objects, l.children) {
            ("objects", Some(objects), _) => FileContent::Objects { objects },
            ("group", _, Some(children)) => FileContent::Group { children },
            (kind, ..) => return Err(format!("a layer of kind {kind:?} is unknown, or lacks what it holds")),
        };
        let (id, name, visible, locked, opacity, placed) = (l.id, l.name, l.visible, l.locked, l.opacity, l.placed);
        Ok(FileLayer { id, name, visible, locked, opacity, placed, content })
    }
}

/// An object as read: the fields of either kind, read plainly (see [`LayerRead`]).
#[derive(Deserialize)]
struct ObjectRead {
    id: ObjectId,
    kind: String,
    tiles: Vec<[i64; 3]>,
    #[serde(default)]
    offset: [i64; 2],
    frame: Option<IRect>,
    transform: Option<Affine>,
    sampling: Option<Sampling>,
}

impl TryFrom<ObjectRead> for FileObject {
    type Error = String;

    fn try_from(o: ObjectRead) -> Result<FileObject, String> {
        let kind = match o.kind.as_str() {
            // Version 0 called pixel objects `raster`, and had no offset.
            "pixels" | "raster" => FileObjectKind::Pixels { tiles: o.tiles, offset: o.offset },
            "image" => match (o.frame, o.transform, o.sampling) {
                (Some(frame), Some(transform), Some(sampling)) => {
                    FileObjectKind::Image { tiles: o.tiles, frame, transform, sampling }
                }
                _ => return Err("an image object lacks its frame, transform or sampling".into()),
            },
            kind => return Err(format!("an object of kind {kind:?} is unknown")),
        };
        Ok(FileObject { id: o.id, kind })
    }
}

/// In both kinds, each entry of `tiles` is `[tile x, tile y, tile file number]`. Written
/// as it is; read through [`ObjectRead`].
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum FileObjectKind {
    Pixels {
        tiles: Vec<[i64; 3]>,
        #[serde(default)]
        offset: [i64; 2],
    },
    Image {
        tiles: Vec<[i64; 3]>,
        frame: IRect,
        transform: Affine,
        sampling: Sampling,
    },
}

impl FileObjectKind {
    fn tiles(&self) -> &[[i64; 3]] {
        match self {
            FileObjectKind::Pixels { tiles, .. } | FileObjectKind::Image { tiles, .. } => tiles,
        }
    }
}

use opal_core::document::MAX_COORD;

/// What a save keeps of the image's history (see [`save_keeping`]).
#[derive(Clone, Copy, Debug)]
pub enum KeepHistory<'a> {
    /// Its history, as it is now: written if it holds states besides the current one, which
    /// must be the document saved.
    Yes(&'a Tree),
    /// None: the file says so, and the image opens keeping none.
    No,
}

/// Saves `doc` with the identifier generator's state to `path` (atomically), telling
/// `progress` how far it has got in tiles written, and stopping if it is cancelled; without
/// its history, the file saying nothing of whether it keeps one (see [`save_keeping`]).
pub fn save(doc: &Document, ids: &IdGen, pinned: &[Pinned], path: &Path, progress: &Progress) -> Result<(), IoError> {
    write(doc, ids, pinned, None, path, Replace::Yes, progress)
}

/// [`save`], keeping the image's history or not (`history`): kept, the file is version 11,
/// which versions before refuse, and its tiles count those its other states hold beyond the
/// document's, toward `progress` too. A file already at `path` is replaced only as `replace`
/// says.
pub fn save_keeping(
    doc: &Document,
    ids: &IdGen,
    pinned: &[Pinned],
    history: KeepHistory,
    path: &Path,
    replace: Replace,
    progress: &Progress,
) -> Result<(), IoError> {
    write(doc, ids, pinned, Some(history), path, replace, progress)
}

fn write(
    doc: &Document,
    ids: &IdGen,
    pinned: &[Pinned],
    history: Option<KeepHistory>,
    path: &Path,
    replace: Replace,
    progress: &Progress,
) -> Result<(), IoError> {
    // Number the distinct tiles, keeping their order of first appearance.
    let mut numbers: HashMap<*const Tile, usize> = HashMap::new();
    let mut tiles: Vec<Arc<Tile>> = Vec::new();
    let layers = doc.layers.iter().map(|l| file_layer(l, &mut numbers, &mut tiles)).collect();
    // The masks of the saved selections and of what is selected, each once (they often share
    // them), numbered as they first appear.
    let mut masks: Vec<Arc<Mask>> = Vec::new();
    let mut mask_numbers: HashMap<*const Mask, usize> = HashMap::new();
    let selections: Vec<FileSelection> =
        doc.saved.iter().map(|s| file_selection(s, &mut mask_numbers, &mut masks)).collect();
    let selected = doc.selected().map(|s| file_steps(s, &mut mask_numbers, &mut masks));
    let m = &doc.metadata;
    let metadata = (!m.is_empty()).then(|| FileMetadata {
        exif: m.exif.is_some(),
        xmp: m.xmp.is_some(),
        iptc: m.iptc.is_some(),
        iptc_changed: m.iptc_changed,
    });
    // A file holds nothing a version before it did not, and is written as that version: the
    // versions before what it holds open it. A kind of step counts wherever the file keeps
    // one: in a saved selection, or in what is selected.
    let kept_step = |is: &dyn Fn(&Step) -> bool| {
        doc.saved.iter().map(|s| &s.kept.selection).chain(doc.selected()).any(|s| s.steps().iter().any(is))
    };
    let version = if selected.is_some() {
        10
    } else if kept_step(&|s| matches!(s, Step::Mask { of: MaskOf::Wand, .. })) {
        9
    } else if kept_step(&|s| matches!(s, Step::Mask { of: MaskOf::Object, .. })) {
        8
    } else if kept_step(&|s| matches!(s, Step::Mask { of: MaskOf::Subject, .. })) {
        7
    } else if kept_step(&|s| matches!(s, Step::Feather { falloff: Falloff::Custom(_), .. })) {
        6
    } else if !pinned.is_empty() {
        5
    } else if metadata.is_some() {
        4
    } else if !selections.is_empty() {
        3
    } else {
        2
    };
    // Its history, if it keeps one beyond the state it is in: what that adds numbered after
    // what the document holds, so that what they share is written once.
    let tree = match history {
        Some(KeepHistory::Yes(tree)) if tree.states.len() > 1 => Some(tree),
        _ => None,
    };
    let mut blobs: Vec<Arc<[u8]>> = Vec::new();
    let history_json = tree.map(|tree| {
        debug_assert!(tree.states[tree.current].doc.same_as(doc), "the history's current state is the document saved");
        let mut w = HistoryWriter {
            tile_numbers: &mut numbers,
            tiles: &mut tiles,
            mask_numbers: &mut mask_numbers,
            masks: &mut masks,
            blobs: &mut blobs,
            chunks: HashMap::new(),
            images: HashMap::new(),
            layers: HashMap::new(),
            selections: HashMap::new(),
            blob_numbers: HashMap::new(),
            file: FileHistory::default(),
        };
        // Coordinates carried from the current state's, which opens carried by nothing.
        let back = tree.states[tree.current].doc.carried.inverse();
        let states: Vec<HistState> = tree
            .states
            .iter()
            .enumerate()
            .map(|(i, s)| w.state(s, (i != tree.current).then_some(back).flatten()))
            .collect();
        w.file.states = states;
        w.file.current = tree.current;
        w.file.dropped = tree.dropped;
        w.file.metadata = w.blobs.len();
        serde_json::to_vec(&w.file).expect("the history serializes")
    });
    let file = FileDoc {
        format: "opal-studio".into(),
        version: if history_json.is_some() { HISTORY_VERSION } else { version },
        canvas: doc.canvas,
        resolution: doc.resolution,
        next_id: ids.peek(),
        layers,
        selections,
        selected,
        metadata,
        samplers: pinned.to_vec(),
        // Whether it keeps its history, said whenever the save says (a file keeping one is
        // version 11), so that it opens choosing as the image did.
        history: match history {
            Some(KeepHistory::No) => Some(false),
            Some(KeepHistory::Yes(_)) if history_json.is_none() => Some(true),
            _ => None,
        },
    };
    // Compact: pretty, each number of a million tile places would take a line of its own.
    let json = serde_json::to_vec(&file).expect("the document serializes");
    progress.begin(tiles.len() as u64);

    write_atomically_unless(path, replace, Some(progress), |out| {
        let zip_err = |e: zip::result::ZipError| IoError::io(path, std::io::Error::other(e));
        let mut zip = ZipWriter::new(out);
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let deflated =
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).compression_level(Some(3));
        zip.start_file("mimetype", stored).map_err(zip_err)?;
        write_all(&mut zip, MIME_TYPE.as_bytes(), path)?;
        zip.start_file("document.json", deflated).map_err(zip_err)?;
        write_all(&mut zip, &json, path)?;
        if let Some(history) = &history_json {
            zip.start_file(HISTORY_ENTRY, deflated).map_err(zip_err)?;
            write_all(&mut zip, history, path)?;
        }
        write_tiles(&mut zip, &tiles, deflated, TILES_AT_ONCE, progress).map_err(zip_err)?;
        for (n, m) in masks.iter().enumerate() {
            zip.start_file(format!("masks/{n}.bin"), deflated).map_err(zip_err)?;
            m.write_to(&mut zip).map_err(|e| IoError::io(path, e))?;
        }
        let m = &doc.metadata;
        for (name, bytes) in [(EXIF_ENTRY, &m.exif), (XMP_ENTRY, &m.xmp), (IPTC_ENTRY, &m.iptc)] {
            if let Some(bytes) = bytes {
                zip.start_file(name, deflated).map_err(zip_err)?;
                write_all(&mut zip, bytes, path)?;
            }
        }
        for (n, bytes) in blobs.iter().enumerate() {
            zip.start_file(history_metadata_entry(n), deflated).map_err(zip_err)?;
            write_all(&mut zip, bytes, path)?;
        }
        zip.finish().map_err(zip_err)?;
        Ok(())
    })
}

/// Numbers what an image's history holds as its file keeps it (see [`FileHistory`]), each
/// thing once however many states hold it, by where it is: tiles and masks among the
/// document's (`tile_numbers` and `tiles`, `mask_numbers` and `masks`, after what the document
/// holds), the rest in `file`'s lists, the metadata in `blobs`.
struct HistoryWriter<'a> {
    tile_numbers: &'a mut HashMap<*const Tile, usize>,
    tiles: &'a mut Vec<Arc<Tile>>,
    mask_numbers: &'a mut HashMap<*const Mask, usize>,
    masks: &'a mut Vec<Arc<Mask>>,
    blobs: &'a mut Vec<Arc<[u8]>>,
    chunks: HashMap<usize, usize>,
    images: HashMap<*const RasterImage, usize>,
    layers: HashMap<*const Layer, usize>,
    selections: HashMap<*const Selection, usize>,
    blob_numbers: HashMap<*const u8, usize>,
    file: FileHistory,
}

impl HistoryWriter<'_> {
    /// History state `s` as the file keeps it, its coordinates carried from the current
    /// state's through `back` (the current state's carried, undone), if given.
    fn state(&mut self, s: &TreeState, back: Option<Affine>) -> HistState {
        let doc = &s.doc;
        let created = s.created.duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_millis() as u64);
        let carried = back.map(|b| b.then(doc.carried)).filter(|m| *m != Affine::IDENTITY).map(|m| m.to_array());
        let kept = |w: &mut Self, name: Option<&str>, k: &KeptSelection| HistKept {
            name: name.map(str::to_owned),
            selection: w.selection(&k.selection),
            since: (k.since != Affine::IDENTITY).then(|| k.since.to_array()),
        };
        let m = &doc.metadata;
        let metadata = (!m.is_empty()).then(|| HistMetadata {
            exif: m.exif.as_ref().map(|b| self.blob(b)),
            xmp: m.xmp.as_ref().map(|b| self.blob(b)),
            iptc: m.iptc.as_ref().map(|b| self.blob(b)),
            iptc_changed: m.iptc_changed,
        });
        HistState {
            label: s.label.clone(),
            created,
            children: s.children.clone(),
            redo: s.redo,
            canvas: doc.canvas,
            resolution: doc.resolution,
            layers: doc.layers.iter().map(|l| self.layer(l)).collect(),
            selection: doc.selection.as_ref().map(|sel| self.selection(sel)),
            deselected: doc.deselected.as_ref().map(|k| kept(self, None, k)),
            saved: doc.saved.iter().map(|s| kept(self, Some(&s.name), &s.kept)).collect(),
            carried,
            metadata,
        }
    }

    /// The number of layer `l`, written (after what a group of it holds) if it is new.
    fn layer(&mut self, l: &Arc<Layer>) -> usize {
        if let Some(&n) = self.layers.get(&Arc::as_ptr(l)) {
            return n;
        }
        let (objects, children) = match &l.content {
            LayerContent::Group(children) => (None, Some(children.iter().map(|c| self.layer(c)).collect())),
            LayerContent::Objects(objects) => {
                let objects = objects
                    .iter()
                    .map(|o| match &o.kind {
                        ObjectKind::Pixels(p) => HistObject {
                            id: o.id,
                            kind: "pixels".into(),
                            image: self.image(&p.image),
                            offset: Some(p.offset),
                            frame: None,
                            transform: None,
                            sampling: None,
                        },
                        ObjectKind::Image(i) => HistObject {
                            id: o.id,
                            kind: "image".into(),
                            image: self.image(&i.image),
                            offset: None,
                            frame: Some(i.frame),
                            transform: Some(i.transform),
                            sampling: Some(i.sampling),
                        },
                    })
                    .collect();
                (Some(objects), None)
            }
        };
        self.file.layers.push(HistLayer {
            id: l.id,
            name: l.name.clone(),
            visible: l.visible,
            locked: l.locked,
            opacity: l.opacity,
            placed: l.placed.clone(),
            objects,
            children,
        });
        let n = self.file.layers.len() - 1;
        self.layers.insert(Arc::as_ptr(l), n);
        n
    }

    /// The number of image `image`, written if it is new.
    fn image(&mut self, image: &Arc<RasterImage>) -> usize {
        if let Some(&n) = self.images.get(&Arc::as_ptr(image)) {
            return n;
        }
        let mut chunks: Vec<usize> = image.shared_chunks().map(|c| self.chunk(&c)).collect();
        chunks.sort_unstable();
        self.file.images.push(chunks);
        let n = self.file.images.len() - 1;
        self.images.insert(Arc::as_ptr(image), n);
        n
    }

    /// The number of chunk `c`, written (and its tiles numbered) if it is new.
    fn chunk(&mut self, c: &Chunk) -> usize {
        if let Some(&n) = self.chunks.get(&c.address()) {
            return n;
        }
        let mut places: Vec<[i64; 3]> = c
            .tiles()
            .map(|(at, t)| {
                let n = *self.tile_numbers.entry(Arc::as_ptr(t)).or_insert_with(|| {
                    self.tiles.push(t.clone());
                    self.tiles.len() - 1
                });
                [i64::from(at.x), i64::from(at.y), n as i64]
            })
            .collect();
        places.sort_unstable();
        self.file.chunks.push(places);
        let n = self.file.chunks.len() - 1;
        self.chunks.insert(c.address(), n);
        n
    }

    /// The number of selection `s`, written (and its masks numbered) if it is new.
    fn selection(&mut self, s: &Arc<Selection>) -> usize {
        if let Some(&n) = self.selections.get(&Arc::as_ptr(s)) {
            return n;
        }
        let steps = file_steps(s, self.mask_numbers, self.masks);
        self.file.selections.push(steps);
        let n = self.file.selections.len() - 1;
        self.selections.insert(Arc::as_ptr(s), n);
        n
    }

    /// The number of metadata entry `bytes`, kept if it is new.
    fn blob(&mut self, bytes: &Arc<[u8]>) -> usize {
        let at = Arc::as_ptr(bytes).cast::<u8>();
        *self.blob_numbers.entry(at).or_insert_with(|| {
            self.blobs.push(bytes.clone());
            self.blobs.len() - 1
        })
    }
}

/// Writes `tiles` to `zip` as `tiles/<n>.bin`, numbered and stored in order, compressing
/// `at_once` of them at a time in parallel: each worker compresses a few into an archive of
/// its own, which is then copied in whole, without compressing again. Each batch written
/// advances `progress` by its tiles.
fn write_tiles<W: Write + Seek>(
    zip: &mut ZipWriter<W>,
    tiles: &[Arc<Tile>],
    options: SimpleFileOptions,
    at_once: usize,
    progress: &Progress,
) -> ZipResult<()> {
    for (b, batch) in tiles.chunks(at_once).enumerate() {
        let parts: Vec<Vec<u8>> = batch
            .par_chunks(TILES_PER_PART)
            .enumerate()
            .map(|(k, part)| {
                let mut w = ZipWriter::new(Cursor::new(Vec::new()));
                for (n, t) in part.iter().enumerate() {
                    let n = b * at_once + k * TILES_PER_PART + n;
                    let r = t.reader();
                    match (r.srgb8(), r.wide()) {
                        (Some(px), _) => {
                            w.start_file(format!("tiles/{n}.srgb8"), options)?;
                            w.write_all(&planes(px))?;
                        }
                        (None, px) => {
                            w.start_file(format!("tiles/{n}.bin"), options)?;
                            w.write_all(&shuffle(px.expect("a tile is 8-bit or working pixels")))?;
                        }
                    }
                }
                Ok(w.finish()?.into_inner())
            })
            .collect::<ZipResult<_>>()?;
        for part in parts {
            zip.merge_archive(ZipArchive::new(Cursor::new(part))?)?;
        }
        progress.advance(batch.len() as u64);
    }
    Ok(())
}

/// `saved` as the file keeps it, its masks (and its mask steps') numbered among `masks` by
/// where each is (`numbers`).
fn file_selection(
    saved: &SavedSelection,
    numbers: &mut HashMap<*const Mask, usize>,
    masks: &mut Vec<Arc<Mask>>,
) -> FileSelection {
    let kept = file_steps(&saved.kept.selection, numbers, masks);
    let m = saved.kept.since;
    let since = (m != Affine::IDENTITY).then_some([m.a, m.b, m.c, m.d, m.e, m.f]);
    FileSelection { name: saved.name.clone(), kept, since }
}

/// Selection `s` as the file keeps it, each mask numbered among `masks` by where it is
/// (`numbers`), so that one shared is written once.
fn file_steps(s: &Selection, numbers: &mut HashMap<*const Mask, usize>, masks: &mut Vec<Arc<Mask>>) -> FileSteps {
    let mut number = |m: &Arc<Mask>| {
        *numbers.entry(Arc::as_ptr(m)).or_insert_with(|| {
            masks.push(m.clone());
            masks.len() - 1
        })
    };
    let steps = s
        .steps()
        .iter()
        .map(|step| {
            let mut v = serde_json::to_value(step).expect("a step serializes");
            if let Step::Mask { mask, .. } = step {
                v["mask"] = number(mask).into();
            }
            v
        })
        .collect();
    FileSteps { steps, mask: number(s.mask()), before: s.kept_before().map(&mut number) }
}

/// The bytes each mask the selections `kept` name takes, as `zip` says (each once): what
/// opening counts before reading them, and the most each may be read as.
fn mask_sizes<'a, R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    kept: impl Iterator<Item = &'a FileSteps>,
    path: &Path,
) -> Result<HashMap<u64, usize>, IoError> {
    let mut sizes = HashMap::new();
    for n in kept.flat_map(FileSteps::masks) {
        if sizes.contains_key(&n) {
            continue;
        }
        let name = format!("masks/{n}.bin");
        let size = zip
            .by_name(&name)
            .map_err(|_| IoError::Format { path: path.to_owned(), message: format!("{name} is missing") })?
            .size();
        sizes.insert(n, usize::try_from(size).unwrap_or(usize::MAX));
    }
    Ok(sizes)
}

/// The bytes the masks of `sizes` (see `mask_sizes`) take together: the archive's word, so
/// summed without wrapping round.
fn all_bytes(sizes: &HashMap<u64, usize>) -> u64 {
    sizes.values().fold(0u64, |all, &b| all.saturating_add(b as u64))
}

/// The masks a file's selections name, read from its archive as they are first asked for, each
/// once (several selections, and several steps, may share one), and no larger than `sizes`
/// says (see [`mask_sizes`], which counted them before).
struct FileMasks<'a> {
    sizes: &'a HashMap<u64, usize>,
    read: HashMap<usize, Arc<Mask>>,
    path: &'a Path,
}

impl FileMasks<'_> {
    /// Mask `n`, or why it cannot be had: missing, larger than counted, or damaged (its rows
    /// and runs out of order, reaching too far, or holding more or less than its bytes).
    fn get<R: Read + Seek>(&mut self, zip: &mut ZipArchive<R>, n: usize) -> Result<Arc<Mask>, IoError> {
        if let Some(m) = self.read.get(&n) {
            return Ok(m.clone());
        }
        let name = format!("masks/{n}.bin");
        let limit = self.sizes.get(&(n as u64)).copied().unwrap_or(0);
        let bytes = read_entry(zip, &name, limit, self.path)?;
        let m = Mask::from_bytes(&bytes)
            .map_err(|why| IoError::Format { path: self.path.to_owned(), message: format!("{name}: {why}") })?;
        let m = Arc::new(m);
        self.read.insert(n, m.clone());
        Ok(m)
    }
}

/// The selections a file saved, their masks read from `zip` through `masks`; or why they are
/// not: a name empty or given twice, a step the editor does not know or would not make, a
/// mask missing or damaged, a change since the image that the editor would not make.
fn read_selections<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    file: Vec<FileSelection>,
    masks: &mut FileMasks,
    path: &Path,
) -> Result<Vec<SavedSelection>, IoError> {
    let bad = |message: String| IoError::Format { path: path.to_owned(), message };
    let mut out: Vec<SavedSelection> = Vec::with_capacity(file.len());
    for s in file {
        check_saved_name(&s.name, &out).map_err(bad)?;
        let whose = format!("{:?}", s.name);
        let since = change_since(s.since).map_err(|why| bad(format!("{whose}: {why}")))?;
        let selection = Arc::new(read_steps(zip, s.kept, masks, &whose)?);
        out.push(SavedSelection { name: s.name, kept: KeptSelection { selection, since } });
    }
    Ok(out)
}

/// The selection `kept` keeps, its masks read from `zip` through `masks`; or why it is not,
/// `whose` (a saved selection's name, quoted, or what is selected) saying which it is (but for
/// a mask, which its own name says): a step the editor does not know or would not make, a
/// mask missing or damaged.
fn read_steps<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    kept: FileSteps,
    masks: &mut FileMasks,
    whose: &str,
) -> Result<Selection, IoError> {
    let path = masks.path;
    let bad = |message: String| IoError::Format { path: path.to_owned(), message };
    let mut read = Vec::with_capacity(kept.steps.len());
    for v in kept.steps {
        let step = if v.get("step").and_then(|k| k.as_str()) == Some("mask") {
            let of = |key: &str| v.get(key).cloned().ok_or_else(|| bad(format!("a mask step of {whose} has no {key}")));
            let combine = serde_json::from_value(of("combine")?).map_err(|e| bad(format!("{whose}: {e}")))?;
            let made_of = serde_json::from_value(of("of")?).map_err(|e| bad(format!("{whose}: {e}")))?;
            let n = of("mask")?.as_u64().ok_or_else(|| bad(format!("{whose}: a mask's number")))? as usize;
            Step::Mask { mask: masks.get(zip, n)?, combine, of: made_of }
        } else {
            serde_json::from_value(v).map_err(|e| bad(format!("a step of {whose}: {e}")))?
        };
        if let Some(why) = step.refused() {
            return Err(bad(format!("{whose}: {why}")));
        }
        read.push(step);
    }
    let before = kept.before.map(|b| masks.get(zip, b)).transpose()?;
    Ok(Selection::kept(read, masks.get(zip, kept.mask)?, before))
}

fn file_layer(layer: &Layer, numbers: &mut HashMap<*const Tile, usize>, tiles: &mut Vec<Arc<Tile>>) -> FileLayer {
    let content = match &layer.content {
        LayerContent::Group(children) => {
            FileContent::Group { children: children.iter().map(|c| file_layer(c, numbers, tiles)).collect() }
        }
        LayerContent::Objects(objects) => FileContent::Objects {
            objects: objects
                .iter()
                .map(|o| {
                    let img = o.image();
                    let mut refs: Vec<[i64; 3]> = img
                        .tiles()
                        .map(|(c, t)| {
                            let n = *numbers.entry(Arc::as_ptr(t)).or_insert_with(|| {
                                tiles.push(t.clone());
                                tiles.len() - 1
                            });
                            [i64::from(c.x), i64::from(c.y), n as i64]
                        })
                        .collect();
                    refs.sort_unstable();
                    let kind = match &o.kind {
                        ObjectKind::Pixels(p) => FileObjectKind::Pixels { tiles: refs, offset: p.offset },
                        ObjectKind::Image(i) => FileObjectKind::Image {
                            tiles: refs,
                            frame: i.frame,
                            transform: i.transform,
                            sampling: i.sampling,
                        },
                    };
                    FileObject { id: o.id, kind }
                })
                .collect(),
        },
    };
    FileLayer {
        id: layer.id,
        name: layer.name.clone(),
        visible: layer.visible,
        locked: layer.locked,
        opacity: layer.opacity,
        placed: layer.placed.clone(),
        content,
    }
}

/// A document loaded from a file, with the identifier generator to keep using with it.
pub struct Loaded {
    pub doc: Document,
    pub ids: IdGen,
    /// The color samplers pinned on it.
    pub samplers: Vec<Pinned>,
    /// Its history, if the file keeps one (as much of it as was read: see [`load_keeping`]),
    /// its current state `doc`.
    pub history: Option<History>,
    /// Whether the image keeps its history in its file, if the file says: yes if it keeps
    /// one, no if it says so (see [`KeepHistory::No`]).
    pub keeps_history: Option<bool>,
    /// What should be said of what was read: history left out for want of memory.
    pub notes: Vec<String>,
}

/// Loads an `.opal` file; refused before its tiles are read if they would need more memory
/// than `free` (if known) allows. Its history, if it keeps one, is read whole, as memory
/// allows (see [`load_keeping`]).
pub fn load(path: &Path, free: Option<Free>) -> Result<Loaded, IoError> {
    load_keeping(path, free, Some(u64::MAX))
}

/// [`load`], reading of the file's history, if it keeps one, the states that hold no more than
/// `budget` bytes beyond the current state, as history's memory limit has them (the oldest
/// left out first; never the current state, the one before it, or one redo leads to), and no
/// more than leave room in the memory `free` for the document, else as few as may be: the
/// others are never read (see `opal_core::history::plan`). With no budget, the history is not
/// read at all. A history that cannot be read (damaged, hostile, or a tile only it holds
/// missing) is left out, and the notes say why: the image is all in `document.json`.
pub fn load_keeping(path: &Path, free: Option<Free>, budget: Option<u64>) -> Result<Loaded, IoError> {
    let file = std::fs::File::open(path).map_err(|e| IoError::io(path, e))?;
    load_from(std::io::BufReader::new(file), path, free, budget)
}

/// [`load_keeping`] from a reader; `path` is used only in messages.
pub fn load_from(
    reader: impl Read + Seek,
    path: &Path,
    free: Option<Free>,
    budget: Option<u64>,
) -> Result<Loaded, IoError> {
    let bad = |message: String| IoError::Format { path: path.to_owned(), message };
    let mut zip = ZipArchive::new(reader).map_err(|e| bad(format!("not a zip archive ({e})")))?;

    let mime = read_entry(&mut zip, "mimetype", 256, path)?;
    if mime != MIME_TYPE.as_bytes() {
        return Err(bad("wrong mimetype".into()));
    }
    let json = read_entry(&mut zip, "document.json", json_limit(free), path)?;
    let file: FileDoc = serde_json::from_slice(&json).map_err(|e| bad(format!("document.json: {e}")))?;
    drop(json);
    if file.format != "opal-studio" {
        return Err(bad(format!("unknown format {:?}", file.format)));
    }
    if file.version > FORMAT_VERSION {
        return Err(IoError::Unsupported {
            path: path.to_owned(),
            message: format!(
                "saved by a newer Opal Studio (format version {}; this version reads up to {FORMAT_VERSION})",
                file.version
            ),
        });
    }

    check_ids(&file.layers, &mut HashSet::new(), path)?;
    check_canvas(&file.canvas, file.resolution).map_err(bad)?;
    // Samplers are no part of the image: one out of range (a damaged file's, or one far off
    // the canvas carried by many resizes) is left out, not the image.
    let samplers: Vec<Pinned> = file
        .samplers
        .into_iter()
        .filter(|p| p.at.iter().all(|&v| near(v)) && p.shown.len() <= 64)
        .take(MOST_PINNED)
        .collect();
    if file.next_id >= MAX_ID {
        return Err(bad(format!("next identifier {} is out of range", file.next_id)));
    }
    // A file keeping its history: its document is the history's current state, unless the
    // history cannot be read, when the image opens from `document.json` without it, saying why.
    let mut notes = Vec::new();
    let has_history = file.version >= HISTORY_VERSION && zip.index_for_name(HISTORY_ENTRY).is_some();
    if has_history && let Some(budget) = budget {
        let read = read_entry(&mut zip, HISTORY_ENTRY, json_limit(free), path).and_then(|json| {
            serde_json::from_slice::<FileHistory>(&json).map_err(|e| bad(format!("{HISTORY_ENTRY}: {e}")))
        });
        match read.and_then(|h| load_history(&mut zip, h, file.next_id, samplers.clone(), path, free, budget)) {
            Ok(loaded) => return Ok(loaded),
            // The document alone needs more memory than is free: without its history too.
            Err(e @ IoError::TooLarge { .. }) => return Err(e),
            Err(e) => notes.push(format!(
                "Its history could not be read, so it opened without it ({}). Saving it keeps the history made from \
                 now on.",
                match &e {
                    IoError::Format { message, .. } => message.clone(),
                    e => e.to_string(),
                }
            )),
        }
    }
    let keeps_history = if has_history { Some(true) } else { file.history };

    // Read every tile the document references, once each.
    let mut wanted: Vec<usize> = Vec::new();
    collect_tile_numbers(&file.layers, &mut wanted);
    let places = wanted.len() as u64;
    wanted.sort_unstable();
    wanted.dedup();
    let stored = stored_tiles(&zip, wanted);
    // Refused before any is read if they would need more than is free: the tiles, which
    // may go to disk as they are made; and in one go each place one goes (as read, and as an
    // entry in its image) and the batch being read.
    let tiles: u64 = stored.iter().map(|s| s.size as u64).sum();
    // The masks of the saved selections and of what is selected: as read, and as made of
    // what is read, at once.
    let kept = file.selections.iter().map(|s| &s.kept).chain(file.selected.as_ref());
    let mask_sizes = mask_sizes(&mut zip, kept, path)?;
    let masks = all_bytes(&mask_sizes);
    let need = Need {
        at_once: places
            .saturating_mul(24 + 64)
            .saturating_add(batch_bytes(&stored))
            .saturating_add(masks.saturating_mul(2)),
        tiles,
    };
    if let Some(free) = free {
        free.check(need).map_err(|short| IoError::TooLarge { path: path.to_owned(), short })?;
    }
    let _hold = free.map(|f| f.hold(need.at_once));
    let tiles = read_tiles(&mut zip, &stored, path)?;

    let mut layers = Vec::with_capacity(file.layers.len());
    for l in file.layers {
        layers.push(Arc::new(build_layer(l, &tiles, path)?));
    }
    // The selections saved in it, and what was selected.
    let mut masks = FileMasks { sizes: &mask_sizes, read: HashMap::new(), path };
    let saved = read_selections(&mut zip, file.selections, &mut masks, path)?;
    let selection = match file.selected {
        Some(s) => {
            let s = read_steps(&mut zip, s, &mut masks, "what is selected")?;
            // Nothing selected is no selection (as the editor keeps it), not one of nothing.
            (!s.is_empty()).then(|| Arc::new(s))
        }
        None => None,
    };
    let metadata = read_metadata(&mut zip, file.metadata.as_ref(), path)?;
    let doc = Document {
        canvas: file.canvas,
        resolution: file.resolution,
        layers,
        selection,
        deselected: None,
        saved,
        carried: opal_core::geom::Affine::IDENTITY,
        metadata,
    };
    let mut ids = IdGen::starting_at(file.next_id);
    ids.reserve_above(&doc);
    Ok(Loaded { doc, ids, samplers, history: None, keeps_history, notes })
}

/// A tile as a file stores it: its number, its entry, the bytes it holds, and whether it is
/// kept at 8 bits.
struct Stored {
    number: usize,
    entry: String,
    size: usize,
    srgb8: bool,
}

/// Tiles `numbers` as `zip` stores them: each at 8 bits, or as working pixels.
fn stored_tiles<R: Read + Seek>(zip: &ZipArchive<R>, numbers: Vec<usize>) -> Vec<Stored> {
    numbers
        .into_iter()
        .map(|number| {
            let at_8 = format!("tiles/{number}.srgb8");
            if zip.index_for_name(&at_8).is_some() {
                Stored { number, entry: at_8, size: SRGB8_BYTES, srgb8: true }
            } else {
                Stored { number, entry: format!("tiles/{number}.bin"), size: TILE_BYTES, srgb8: false }
            }
        })
        .collect()
}

/// The most bytes [`read_tiles`] holds at once of the file's: its largest batch.
fn batch_bytes(stored: &[Stored]) -> u64 {
    stored.chunks(BATCH).map(|b| b.iter().map(|s| s.size as u64).sum()).max().unwrap_or(0)
}

/// Reads tiles `stored` from `zip`, a batch at a time, each made into tiles in parallel: the
/// bytes read are held a batch at a time, and the tiles made can go to disk as they come.
fn read_tiles<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    stored: &[Stored],
    path: &Path,
) -> Result<HashMap<usize, Arc<Tile>>, IoError> {
    let mut tiles: HashMap<usize, Arc<Tile>> = HashMap::with_capacity(stored.len());
    for batch in stored.chunks(BATCH) {
        let mut raw = Vec::with_capacity(batch.len());
        for s in batch {
            let bytes = read_entry(zip, &s.entry, s.size, path)?;
            if bytes.len() != s.size {
                let message = format!("{} has {} bytes, not {}", s.entry, bytes.len(), s.size);
                return Err(IoError::Format { path: path.to_owned(), message });
            }
            raw.push((s.number, s.srgb8, bytes));
        }
        let made: Vec<(usize, Arc<Tile>)> = raw
            .into_par_iter()
            .map(|(n, srgb8, bytes)| (n, Arc::new(if srgb8 { from_planes(&bytes) } else { unshuffle(&bytes) })))
            .collect();
        tiles.extend(made);
    }
    Ok(tiles)
}

/// What [`load_from`] gives for a file keeping the image's history (`h`, its `history.json`):
/// the states `budget` and the memory `free` let it make (see [`load_keeping`]), each thing
/// they hold made once, shared as it was when saved, and the rest never read; or why not: the
/// document alone does not fit in memory (`IoError::TooLarge`), or the history is damaged or
/// hostile (a number naming nothing, a loop, more than may be walked, a state the editor would
/// not make).
fn load_history<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    h: FileHistory,
    next_id: u64,
    samplers: Vec<Pinned>,
    path: &Path,
    free: Option<Free>,
    budget: u64,
) -> Result<Loaded, IoError> {
    let bad = |message: String| IoError::Format { path: path.to_owned(), message: format!("the history: {message}") };
    let n = h.states.len();
    if n == 0 || n > MOST_STATES {
        return Err(bad(format!("{n} states")));
    }
    // What each thing names is there, and no more is held than may be walked, checked before
    // anything is read.
    for (c, places) in h.chunks.iter().enumerate() {
        if places.is_empty() {
            return Err(bad(format!("chunk {c} holds no tiles")));
        }
        if let Some(p) =
            places.iter().find(|p| i32::try_from(p[0]).is_err() || i32::try_from(p[1]).is_err() || p[2] < 0)
        {
            return Err(bad(format!("chunk {c} holds tile {} at ({}, {}), out of range", p[2], p[0], p[1])));
        }
    }
    if let Some(i) = h.images.iter().position(|chunks| chunks.iter().any(|&c| c >= h.chunks.len())) {
        return Err(bad(format!("image {i} holds a chunk that is not there")));
    }
    // Each layer's depth of groups, and how many layers and objects walking it visits (a
    // layer a group holds twice, twice: what a few bytes of shared groups could make endless).
    let (mut depth, mut size) = (vec![0usize; h.layers.len()], vec![0u64; h.layers.len()]);
    for (i, l) in h.layers.iter().enumerate() {
        match (&l.objects, &l.children) {
            (Some(objects), None) => {
                if objects.iter().any(|o| o.image >= h.images.len()) {
                    return Err(bad(format!("layer {i} holds an image that is not there")));
                }
                size[i] = 1 + objects.len() as u64;
            }
            (None, Some(children)) => {
                if let Some(&c) = children.iter().find(|&&c| c >= i) {
                    return Err(bad(format!("layer {i} holds layer {c}, which is not written before it")));
                }
                depth[i] = 1 + children.iter().map(|&c| depth[c]).max().unwrap_or(0);
                if depth[i] > DEEPEST_GROUPS {
                    return Err(bad(format!("layer {i} has groups nested more than {DEEPEST_GROUPS} deep")));
                }
                size[i] = children.iter().fold(1u64, |all, &c| all.saturating_add(size[c]));
            }
            _ => return Err(bad(format!("layer {i} holds both objects and layers, or neither"))),
        }
        if size[i] > MOST_IN_STATE {
            return Err(bad(format!("layer {i} holds more than {MOST_IN_STATE} layers and objects")));
        }
    }
    let mut walked = 0u64;
    let mut blob_numbers: Vec<usize> = Vec::new();
    for (i, s) in h.states.iter().enumerate() {
        if s.layers.iter().any(|&l| l >= h.layers.len()) {
            return Err(bad(format!("state {i} holds a layer that is not there")));
        }
        if selections_of(s).any(|k| k >= h.selections.len()) {
            return Err(bad(format!("state {i} holds a selection that is not there")));
        }
        let held = s.layers.iter().fold(0u64, |all, &l| all.saturating_add(size[l]));
        if held > MOST_IN_STATE {
            return Err(bad(format!("state {i} holds more than {MOST_IN_STATE} layers and objects")));
        }
        walked = walked.saturating_add(held);
        blob_numbers.extend(s.metadata.iter().flat_map(|m| [m.exif, m.xmp, m.iptc]).flatten());
    }
    if walked > MOST_IN_STATES {
        return Err(bad(format!("its states hold more than {MOST_IN_STATES} layers and objects in all")));
    }
    let mask_sizes = mask_sizes(zip, h.selections.iter(), path)?;
    // Each metadata entry the states name, with the bytes the archive says it holds.
    blob_numbers.sort_unstable();
    blob_numbers.dedup();
    let mut blob_sizes: HashMap<usize, u64> = HashMap::with_capacity(blob_numbers.len());
    for e in blob_numbers {
        let name = history_metadata_entry(e);
        let size = zip.by_name(&name).map_err(|_| bad(format!("{name} is missing")))?.size();
        blob_sizes.insert(e, size.min(METADATA_LIMIT as u64 + 1));
    }

    // What each state holds, for planning which to make: each layer's chunks (a group's, those
    // of the layers it holds), each state's, each once, counted as they are gathered so that
    // a hostile file cannot make the gathering itself endless. Its selections' masks are left
    // to history's own trimming once it is made: counting what reading them takes, which is
    // not what they take once made, could leave out a state trimming would keep.
    let mut gathered = 0u64;
    let mut gather = |into: &mut Vec<usize>, from: &[usize]| -> Result<(), IoError> {
        gathered = gathered.saturating_add(from.len() as u64);
        if gathered > MOST_PLANNED {
            return Err(bad(format!("its states hold more than {MOST_PLANNED} chunks of tiles in all")));
        }
        into.extend_from_slice(from);
        Ok(())
    };
    let distinct = |mut v: Vec<usize>| {
        v.sort_unstable();
        v.dedup();
        v
    };
    let mut layer_chunks: Vec<Vec<usize>> = Vec::with_capacity(h.layers.len());
    for l in &h.layers {
        let mut chunks = Vec::new();
        match (&l.objects, &l.children) {
            (Some(objects), _) => {
                for image in distinct(objects.iter().map(|o| o.image).collect()) {
                    gather(&mut chunks, &h.images[image])?;
                }
            }
            (_, Some(children)) => {
                for c in distinct(children.clone()) {
                    gather(&mut chunks, &layer_chunks[c])?;
                }
            }
            (None, None) => unreachable!("checked above"),
        }
        layer_chunks.push(distinct(chunks));
    }
    let mut shape: Vec<Planned> = Vec::with_capacity(n);
    for s in &h.states {
        let mut chunks = Vec::new();
        for l in distinct(s.layers.clone()) {
            gather(&mut chunks, &layer_chunks[l])?;
        }
        let holds = distinct(chunks).into_iter().map(|c| c as u64).collect();
        shape.push(Planned { children: s.children.clone(), redo: s.redo, holds });
    }
    drop(layer_chunks);
    let parents = opal_core::history::check_shape(&shape, h.current).map_err(bad)?;
    // Each chunk's tiles, with the memory each takes.
    let mut wanted: Vec<usize> = h.chunks.iter().flatten().map(|p| p[2] as usize).collect();
    wanted.sort_unstable();
    wanted.dedup();
    let sizes: HashMap<usize, u64> = stored_tiles(zip, wanted).into_iter().map(|s| (s.number, s.size as u64)).collect();
    let mut groups: HashMap<u64, Vec<(u64, u64)>> = HashMap::with_capacity(h.chunks.len());
    for (c, places) in h.chunks.iter().enumerate() {
        let mut tiles: Vec<(u64, u64)> = places.iter().map(|p| (p[2] as u64, sizes[&(p[2] as usize)])).collect();
        tiles.sort_unstable();
        tiles.dedup();
        groups.insert(c as u64, tiles);
    }
    // What making the states `kept` takes: their tiles, which may go to disk; in one go each
    // place a tile goes, the largest batch read, their masks as read and as made, and their
    // metadata.
    let need_of = |kept: &[bool]| {
        let states = || h.states.iter().zip(&shape).zip(kept).filter(|(_, k)| **k).map(|(s, _)| s);
        let held: HashSet<u64> = states().flat_map(|(_, p)| p.holds.iter().copied()).collect();
        let named: HashSet<u64> =
            states().flat_map(|(s, _)| selections_of(s)).flat_map(|k| h.selections[k].masks()).collect();
        let masks: u64 = named.iter().map(|m| mask_sizes[m] as u64).fold(0, u64::saturating_add);
        let blobs: HashSet<usize> =
            states().flat_map(|(s, _)| s.metadata.iter().flat_map(|m| [m.exif, m.xmp, m.iptc]).flatten()).collect();
        let metadata: u64 = blobs.iter().map(|e| blob_sizes[e]).fold(0, u64::saturating_add);
        let (mut tiles, mut places) = (HashSet::new(), 0u64);
        for g in &held {
            places += h.chunks[*g as usize].len() as u64;
            tiles.extend(groups[g].iter().copied());
        }
        let batch = tiles.len().min(BATCH) as u64 * TILE_BYTES as u64;
        Need {
            at_once: places
                .saturating_mul(24 + 64)
                .saturating_add(batch)
                .saturating_add(masks.saturating_mul(2))
                .saturating_add(metadata),
            tiles: tiles.iter().map(|t| t.1).sum(),
        }
    };
    let current: Vec<bool> = (0..n).map(|i| i == h.current).collect();
    let alone = need_of(&current);
    if let Some(free) = free {
        free.check(alone).map_err(|short| IoError::TooLarge { path: path.to_owned(), short })?;
    }
    // History holds no more than its budget, nor than the room the document leaves in memory;
    // past what memory holds after all (masks or the places its tiles go taking more at once
    // than the tiles alone), less and less, down to the current state alone.
    let room = free.map_or(u64::MAX, |f| f.memory.saturating_add(f.disk).saturating_sub(alone.total()));
    let fits = |need: Need| free.is_none_or(|f| f.check(need).is_ok());
    let mut within = budget.min(room);
    let mut kept = plan(&shape, &parents, &groups, h.current, within);
    let mut need = need_of(&kept);
    while !fits(need) {
        if within == 0 {
            (kept, need) = (current.clone(), alone);
            break;
        }
        within /= 4;
        kept = plan(&shape, &parents, &groups, h.current, within);
        need = need_of(&kept);
    }
    let left_out = kept.iter().filter(|k| !**k).count();
    let mut notes = Vec::new();
    if free.is_some() && left_out > 0 {
        let by_budget = plan(&shape, &parents, &groups, h.current, budget).iter().filter(|k| !**k).count();
        if left_out > by_budget {
            notes.push(format!(
                "{} of its {n} history states were left out: there is not memory enough for them.",
                left_out - by_budget
            ));
        }
    }
    let _hold = free.map(|f| f.hold(need.at_once));

    // What the states kept hold, each made once: chunks, images, layers (after those a group
    // holds), selections, metadata.
    let mut need_layer = vec![false; h.layers.len()];
    for (s, _) in h.states.iter().zip(&kept).filter(|(_, k)| **k) {
        s.layers.iter().for_each(|&l| need_layer[l] = true);
    }
    for i in (0..h.layers.len()).rev() {
        if need_layer[i]
            && let Some(children) = &h.layers[i].children
        {
            children.iter().for_each(|&c| need_layer[c] = true);
        }
    }
    let mut need_image = vec![false; h.images.len()];
    for (l, _) in h.layers.iter().zip(&need_layer).filter(|(_, k)| **k) {
        l.objects.iter().flatten().for_each(|o| need_image[o.image] = true);
    }
    let mut need_chunk = vec![false; h.chunks.len()];
    for (img, _) in h.images.iter().zip(&need_image).filter(|(_, k)| **k) {
        img.iter().for_each(|&c| need_chunk[c] = true);
    }
    let mut wanted: Vec<usize> = h
        .chunks
        .iter()
        .zip(&need_chunk)
        .filter(|(_, k)| **k)
        .flat_map(|(places, _)| places.iter().map(|p| p[2] as usize))
        .collect();
    wanted.sort_unstable();
    wanted.dedup();
    let tiles = read_tiles(zip, &stored_tiles(zip, wanted), path)?;
    let mut chunks: Vec<Option<Chunk>> = Vec::with_capacity(h.chunks.len());
    for (c, places) in h.chunks.iter().enumerate() {
        chunks.push(if need_chunk[c] {
            let at = |p: &[i64; 3]| TileCoord::new(p[0] as i32, p[1] as i32);
            let held = places.iter().map(|p| (at(p), tiles[&(p[2] as usize)].clone())).collect();
            Some(Chunk::new(held).map_err(|e| bad(format!("chunk {c}: {e}")))?)
        } else {
            None
        });
    }
    drop(tiles);
    let mut images: Vec<Option<Arc<RasterImage>>> = Vec::with_capacity(h.images.len());
    for (i, img) in h.images.iter().enumerate() {
        images.push(if need_image[i] {
            let held = img.iter().map(|&c| chunks[c].clone().expect("made")).collect();
            Some(Arc::new(RasterImage::from_chunks(held).map_err(|e| bad(format!("image {i}: {e}")))?))
        } else {
            None
        });
    }
    drop(chunks);
    let mut layers: Vec<Option<Arc<Layer>>> = Vec::with_capacity(h.layers.len());
    for (i, l) in h.layers.into_iter().enumerate() {
        layers.push(if need_layer[i] {
            Some(Arc::new(history_layer(l, &images, &layers).map_err(|e| bad(format!("layer {i}: {e}")))?))
        } else {
            None
        });
    }
    let mut need_selection = vec![false; h.selections.len()];
    for (s, _) in h.states.iter().zip(&kept).filter(|(_, k)| **k) {
        selections_of(s).for_each(|k| need_selection[k] = true);
    }
    let mut masks = FileMasks { sizes: &mask_sizes, read: HashMap::new(), path };
    let mut selections: Vec<Option<Arc<Selection>>> = Vec::with_capacity(h.selections.len());
    for (k, steps) in h.selections.into_iter().enumerate() {
        selections.push(if need_selection[k] {
            Some(Arc::new(read_steps(zip, steps, &mut masks, &format!("selection {k} of the history"))?))
        } else {
            None
        });
    }
    let mut blobs: HashMap<usize, Arc<[u8]>> = HashMap::new();
    let mut tree = Vec::with_capacity(n - left_out);
    let mut index = vec![usize::MAX; n];
    for (i, s) in h.states.into_iter().enumerate() {
        if !kept[i] {
            continue;
        }
        index[i] = tree.len();
        let doc = history_doc(&s, &layers, &selections, |e| match blobs.get(&e) {
            Some(b) => Ok(b.clone()),
            None => {
                let b: Arc<[u8]> = Arc::from(read_entry(zip, &history_metadata_entry(e), METADATA_LIMIT, path)?);
                blobs.insert(e, b.clone());
                Ok(b)
            }
        })
        .map_err(|e| match e {
            HistoryError::Io(e) => e,
            HistoryError::Bad(why) => bad(format!("state {i}: {why}")),
        })?;
        let created = Some(s.created)
            .filter(|&ms| ms <= LATEST_MADE)
            .and_then(|ms| std::time::UNIX_EPOCH.checked_add(std::time::Duration::from_millis(ms)))
            .ok_or_else(|| bad(format!("state {i} was made at {}, out of range", s.created)))?;
        tree.push(TreeState { children: s.children, redo: s.redo, label: s.label, created, doc });
    }
    // Numbered among the states kept, those made from each that are.
    for s in &mut tree {
        s.children = s.children.iter().filter(|&&c| index[c] != usize::MAX).map(|&c| index[c]).collect();
        s.redo = s.redo.filter(|&r| index[r] != usize::MAX).map(|r| index[r]);
    }
    let mut ids = IdGen::starting_at(next_id);
    tree.iter().for_each(|s| ids.reserve_above(&s.doc));
    // The states dropped before it was saved, and those left out now, are said to have been.
    let dropped = h.dropped.saturating_add(left_out);
    let mut history = History::from_tree(Tree { states: tree, current: index[h.current], dropped }).map_err(bad)?;
    // Trimmed to the budget as history trims (the plan counted tiles alone).
    history.set_budget(budget);
    let doc = history.doc().clone();
    Ok(Loaded { doc, ids, samplers, history: Some(history), keeps_history: Some(true), notes })
}

/// The selections history state `s` holds, by number: what is selected, what Reselect would
/// bring back, and those saved.
fn selections_of(s: &HistState) -> impl Iterator<Item = usize> + '_ {
    s.selection.into_iter().chain(s.deselected.iter().chain(&s.saved).map(|k| k.selection))
}

/// Why a history state could not be made: the file could not be read, or it holds what the
/// editor would not make.
enum HistoryError {
    Io(IoError),
    Bad(String),
}

impl From<IoError> for HistoryError {
    fn from(e: IoError) -> HistoryError {
        HistoryError::Io(e)
    }
}

/// The layer `l` of a file's history describes, its images and the layers it holds among
/// those made (`images`, `layers`: by number, before it); or why the editor would not make it,
/// as [`build_layer`] would not make one of `document.json`.
fn history_layer(
    l: HistLayer,
    images: &[Option<Arc<RasterImage>>],
    layers: &[Option<Arc<Layer>>],
) -> Result<Layer, String> {
    check_id(l.id.0)?;
    let content = match (l.objects, l.children) {
        (None, Some(children)) => {
            LayerContent::Group(children.iter().map(|&c| layers[c].clone().expect("made")).collect())
        }
        (Some(objects), None) => {
            let mut out = Vec::with_capacity(objects.len());
            for o in objects {
                check_id(o.id.0)?;
                let image = images[o.image].clone().expect("made");
                let kind = match (o.kind.as_str(), o.offset, o.frame, o.transform, o.sampling) {
                    ("pixels", Some(offset), None, None, None) => pixel_kind(image, offset),
                    ("image", None, Some(frame), Some(transform), Some(sampling)) => {
                        image_kind(image, frame, transform, sampling)
                    }
                    (kind, ..) => Err(format!("of kind {kind:?} is unknown, or lacks its place")),
                };
                out.push(Object { id: o.id, kind: kind.map_err(|why| format!("object {}: {why}", o.id.0))? });
            }
            LayerContent::Objects(out)
        }
        _ => unreachable!("checked before: objects or layers"),
    };
    check_layer(l.opacity, l.placed.as_ref())?;
    Ok(Layer {
        id: l.id,
        name: l.name,
        visible: l.visible,
        locked: l.locked,
        opacity: l.opacity,
        content,
        placed: l.placed,
    })
}

/// The document of history state `s`, its layers and selections among those made (`layers`,
/// `selections`), its metadata got by number through `blob`; or why the editor would not make
/// it, as `document.json`'s would be refused (its canvas or resolution out of range, an
/// identifier used twice, a saved selection's name empty or given twice, a change since past
/// what the editor makes), or its coordinates carried by no usable transform.
fn history_doc(
    s: &HistState,
    layers: &[Option<Arc<Layer>>],
    selections: &[Option<Arc<Selection>>],
    mut blob: impl FnMut(usize) -> Result<Arc<[u8]>, IoError>,
) -> Result<Document, HistoryError> {
    check_canvas(&s.canvas, s.resolution).map_err(HistoryError::Bad)?;
    let kept = |k: &HistKept| -> Result<KeptSelection, HistoryError> {
        let since = change_since(k.since).map_err(HistoryError::Bad)?;
        Ok(KeptSelection { selection: selections[k.selection].clone().expect("made"), since })
    };
    let mut saved: Vec<SavedSelection> = Vec::with_capacity(s.saved.len());
    for k in &s.saved {
        let name = k.name.clone().unwrap_or_default();
        check_saved_name(&name, &saved).map_err(HistoryError::Bad)?;
        saved.push(SavedSelection { name, kept: kept(k)? });
    }
    let carried = match s.carried.map(Affine::from_array) {
        None => Affine::IDENTITY,
        Some(m) => {
            // Any transform the editor's turns and resizes could make: finite and invertible,
            // and nowhere near past what a number holds.
            let usable = |m: &Affine| m.to_array().iter().all(|v| v.is_finite() && v.abs() <= 1e30);
            match m.inverse() {
                Some(inv) if usable(&m) && usable(&inv) => m,
                _ => {
                    let why = format!("its coordinates are carried by {:?}, which is not usable", m.to_array());
                    return Err(HistoryError::Bad(why));
                }
            }
        }
    };
    let mut metadata = Metadata::default();
    if let Some(m) = &s.metadata {
        metadata.exif = m.exif.map(&mut blob).transpose()?;
        metadata.xmp = m.xmp.map(&mut blob).transpose()?;
        metadata.iptc = m.iptc.map(&mut blob).transpose()?;
        metadata.iptc_changed = m.iptc_changed;
    }
    let doc = Document {
        canvas: s.canvas,
        resolution: s.resolution,
        layers: s.layers.iter().map(|&l| layers[l].clone().expect("made")).collect(),
        selection: s.selection.map(|k| selections[k].clone().expect("made")),
        deselected: s.deselected.as_ref().map(kept).transpose()?,
        saved,
        carried,
        metadata,
    };
    // Each identifier once in the state, as in a document (how many it holds was bounded
    // before: see `MOST_IN_STATE`).
    let mut seen = HashSet::new();
    let mut twice = None;
    doc.for_each_layer(&mut |layer, _| {
        let objects = match &layer.content {
            LayerContent::Objects(objects) => objects.iter().map(|o| o.id.0).collect(),
            LayerContent::Group(_) => Vec::new(),
        };
        for id in std::iter::once(layer.id.0).chain(objects) {
            if !seen.insert(id) {
                twice.get_or_insert(id);
            }
        }
    });
    if let Some(id) = twice {
        return Err(HistoryError::Bad(format!("identifier {id} is used more than once")));
    }
    Ok(doc)
}

/// Why `id` cannot identify a layer or object, if it cannot: none, or past what can be counted
/// up from.
fn check_id(id: u64) -> Result<(), String> {
    if id == 0 || id >= MAX_ID { Err(format!("identifier {id} is out of range")) } else { Ok(()) }
}

/// Why a document's canvas `c` or `resolution` is out of what the editor makes, if it is.
fn check_canvas(c: &Canvas, resolution: f64) -> Result<(), String> {
    if !near(c.x) || !near(c.y) || c.width == 0 || c.height == 0 {
        return Err(format!("the canvas is {}×{} at ({}, {}), out of range", c.width, c.height, c.x, c.y));
    }
    if !opal_core::units::valid_ppi(resolution) {
        return Err(format!("the resolution {resolution} is out of range"));
    }
    Ok(())
}

/// Whether `v` is a coordinate a document may have.
fn near(v: i64) -> bool {
    (-MAX_COORD..=MAX_COORD).contains(&v)
}

/// A pixel object of `image` at `offset`; or why the editor would not make one there.
fn pixel_kind(image: Arc<RasterImage>, offset: [i64; 2]) -> Result<ObjectKind, String> {
    if !offset.iter().all(|&v| near(v)) {
        return Err(format!("offset {offset:?} is out of range"));
    }
    Ok(ObjectKind::Pixels(PixelObject { image, offset }))
}

/// An image object of `image` placed so; or why its placement is unusable.
fn image_kind(
    image: Arc<RasterImage>,
    frame: IRect,
    transform: Affine,
    sampling: Sampling,
) -> Result<ObjectKind, String> {
    check_image(&frame, &transform, &sampling)?;
    Ok(ObjectKind::Image(ImageObject { image, frame, transform, sampling }))
}

/// Why a layer's `opacity` or its placement (`placed`) is not one the editor makes, if it is not.
fn check_layer(opacity: f32, placed: Option<&Placement>) -> Result<(), String> {
    if !(0.0..=1.0).contains(&opacity) {
        return Err(format!("has opacity {opacity}"));
    }
    if let Some(p) = placed {
        p.check().map_err(|m| format!("its placement is not usable: {m}"))?;
    }
    Ok(())
}

/// How the image has changed since a selection was kept, as a file keeps it (`[a, b, c, d, e,
/// f]`, none for no change); or why that is past what the editor's changes reach
/// (`ImageObject::transform_ok`, as far as an image's placing may go).
fn change_since(since: Option<[f64; 6]>) -> Result<Affine, String> {
    match since.map(Affine::from_array) {
        None => Ok(Affine::IDENTITY),
        Some(m) if ImageObject::transform_ok(&m) => Ok(m),
        Some(_) => Err("what has changed since is past what the editor makes".into()),
    }
}

/// Why `name` cannot name a selection saved beside those `saved`: empty, or given twice.
fn check_saved_name(name: &str, saved: &[SavedSelection]) -> Result<(), String> {
    if SavedSelection::name_of(name).is_none() || saved.iter().any(|o| o.named(name)) {
        return Err(format!("a saved selection's name, {name:?}, is empty or given twice"));
    }
    Ok(())
}

/// The metadata a file keeps, as `which` (its `document.json`'s) says it has.
fn read_metadata<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    which: Option<&FileMetadata>,
    path: &Path,
) -> Result<Metadata, IoError> {
    let mut metadata = Metadata::default();
    if let Some(m) = which {
        let mut entry = |name: &str, there: bool| -> Result<Option<Arc<[u8]>>, IoError> {
            Ok(if there { Some(Arc::from(read_entry(zip, name, METADATA_LIMIT, path)?)) } else { None })
        };
        metadata.exif = entry(EXIF_ENTRY, m.exif)?;
        metadata.xmp = entry(XMP_ENTRY, m.xmp)?;
        metadata.iptc = entry(IPTC_ENTRY, m.iptc)?;
        metadata.iptc_changed = m.iptc_changed;
    }
    Ok(metadata)
}

/// The metadata the Opal Studio file at `path` keeps, read without its layers.
pub fn metadata_of(path: &Path) -> Result<Metadata, IoError> {
    let bad = |message: String| IoError::Format { path: path.to_owned(), message };
    let file = std::fs::File::open(path).map_err(|e| IoError::io(path, e))?;
    let mut zip =
        ZipArchive::new(std::io::BufReader::new(file)).map_err(|e| bad(format!("not a zip archive ({e})")))?;
    let json = read_entry(&mut zip, "document.json", json_limit(None), path)?;
    let doc: FileDoc = serde_json::from_slice(&json).map_err(|e| bad(format!("document.json: {e}")))?;
    if doc.format != "opal-studio" {
        return Err(bad(format!("unknown format {:?}", doc.format)));
    }
    read_metadata(&mut zip, doc.metadata.as_ref(), path)
}

/// Reads an entry of at most `limit` bytes. A larger one is refused after reading one byte
/// past the limit, so a damaged or hostile file cannot make the loader inflate gigabytes.
fn read_entry<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    name: &str,
    limit: usize,
    path: &Path,
) -> Result<Vec<u8>, IoError> {
    let entry = zip
        .by_name(name)
        .map_err(|_| IoError::Format { path: path.to_owned(), message: format!("{name} is missing") })?;
    let mut bytes = Vec::new();
    entry.take((limit as u64).saturating_add(1)).read_to_end(&mut bytes).map_err(|e| IoError::io(path, e))?;
    if bytes.len() > limit {
        return Err(IoError::Format { path: path.to_owned(), message: format!("{name} is larger than {limit} bytes") });
    }
    Ok(bytes)
}

/// Identifiers must stay below this, so the next free one can always be counted up to.
const MAX_ID: u64 = 1 << 53;

/// Checks that every layer and object identifier is in range and used once.
fn check_ids(layers: &[FileLayer], seen: &mut HashSet<u64>, path: &Path) -> Result<(), IoError> {
    fn take(id: u64, seen: &mut HashSet<u64>, path: &Path) -> Result<(), IoError> {
        let bad = |message: String| IoError::Format { path: path.to_owned(), message };
        if id == 0 || id >= MAX_ID {
            Err(bad(format!("identifier {id} is out of range")))
        } else if !seen.insert(id) {
            Err(bad(format!("identifier {id} is used more than once")))
        } else {
            Ok(())
        }
    }
    for l in layers {
        take(l.id.0, seen, path)?;
        match &l.content {
            FileContent::Group { children } => check_ids(children, seen, path)?,
            FileContent::Objects { objects } => {
                for o in objects {
                    take(o.id.0, seen, path)?;
                }
            }
        }
    }
    Ok(())
}

fn collect_tile_numbers(layers: &[FileLayer], out: &mut Vec<usize>) {
    for l in layers {
        match &l.content {
            FileContent::Group { children } => collect_tile_numbers(children, out),
            FileContent::Objects { objects } => {
                for o in objects {
                    out.extend(o.kind.tiles().iter().map(|t| t[2] as usize));
                }
            }
        }
    }
}

fn build_layer(l: FileLayer, tiles: &HashMap<usize, Arc<Tile>>, path: &Path) -> Result<Layer, IoError> {
    let bad = |message: String| IoError::Format { path: path.to_owned(), message };
    let content = match l.content {
        FileContent::Group { children } => {
            let mut c = Vec::with_capacity(children.len());
            for child in children {
                c.push(Arc::new(build_layer(child, tiles, path)?));
            }
            LayerContent::Group(c)
        }
        FileContent::Objects { objects } => {
            let mut out = Vec::with_capacity(objects.len());
            for o in objects {
                let mut img = RasterImage::new();
                for &[x, y, n] in o.kind.tiles() {
                    let coord = TileCoord::new(
                        i32::try_from(x).map_err(|_| bad(format!("tile x {x} out of range")))?,
                        i32::try_from(y).map_err(|_| bad(format!("tile y {y} out of range")))?,
                    );
                    let tile = tiles.get(&(n as usize)).ok_or_else(|| bad(format!("tile {n} missing")))?;
                    img.set_tile(coord, Some(tile.clone()));
                }
                let image = Arc::new(img);
                let kind = match o.kind {
                    FileObjectKind::Pixels { offset, .. } => pixel_kind(image, offset),
                    FileObjectKind::Image { frame, transform, sampling, .. } => {
                        image_kind(image, frame, transform, sampling)
                    }
                };
                out.push(Object { id: o.id, kind: kind.map_err(|m| bad(format!("object {}: {m}", o.id.0)))? });
            }
            LayerContent::Objects(out)
        }
    };
    check_layer(l.opacity, l.placed.as_ref()).map_err(|why| bad(format!("layer {:?} {why}", l.name)))?;
    let (id, name, visible, locked, opacity, placed) = (l.id, l.name, l.visible, l.locked, l.opacity, l.placed);
    Ok(Layer { id, name, visible, locked, opacity, content, placed })
}

/// Why an image object's placement is unusable, if it is.
fn check_image(frame: &IRect, m: &Affine, sampling: &Sampling) -> Result<(), String> {
    let coords = [frame.x0, frame.y0, frame.x1, frame.y1];
    if frame.is_empty() || !coords.iter().all(|&v| near(v)) {
        return Err(format!("frame {frame:?} is empty or out of range"));
    }
    if !ImageObject::transform_ok(m) {
        return Err(format!("transform {:?} is not usable", m.to_array()));
    }
    sampling.check()
}

/// The tile's half floats as bytes, low bytes first, then high bytes.
fn shuffle(px: &[Pixel]) -> Vec<u8> {
    let values: &[u16] = bytemuck::cast_slice(px);
    let mut out = vec![0u8; values.len() * 2];
    let (lo, hi) = out.split_at_mut(values.len());
    for (i, v) in values.iter().enumerate() {
        let [l, h] = v.to_le_bytes();
        lo[i] = l;
        hi[i] = h;
    }
    out
}

/// A tile's 8-bit pixels as stored: all the reds, then the greens, blues and alphas, which
/// deflate compresses far better than the pixels as they are.
fn planes(px: &[[u8; 4]]) -> Vec<u8> {
    (0..4).flat_map(|c| px.iter().map(move |p| p[c])).collect()
}

/// The tile kept at 8 bits from its planes ([`planes`]).
fn from_planes(bytes: &[u8]) -> Tile {
    let n = bytes.len() / 4;
    Tile::from_srgb8((0..n).map(|i| [bytes[i], bytes[n + i], bytes[2 * n + i], bytes[3 * n + i]]).collect())
}

/// The tile from its shuffled bytes. Values that are not numbers, or infinite, which only a
/// damaged file holds, are read as 0.
fn unshuffle(bytes: &[u8]) -> Tile {
    let n = bytes.len() / 2;
    let (lo, hi) = bytes.split_at(n);
    let mut px = vec![[half::f16::ZERO; 4]; TILE_PIXELS];
    let values: &mut [u16] = bytemuck::cast_slice_mut(&mut px);
    for i in 0..n {
        let v = u16::from_le_bytes([lo[i], hi[i]]);
        // Exponent all ones: infinity or not a number.
        values[i] = if v & 0x7c00 == 0x7c00 { 0 } else { v };
    }
    Tile::from_pixels(px)
}

#[cfg(test)]
mod tests {
    use super::*;
    use opal_core::document::Position;
    use opal_core::tile::pixel_from_f32;

    fn sample() -> (Document, IdGen) {
        let mut ids = IdGen::default();
        let mut d = Document::new(300, 200);
        let mut img = RasterImage::new();
        img.set_pixel(5, 5, pixel_from_f32([0.25, 0.5, 0.75, 1.0]));
        img.set_pixel(-700, 40, pixel_from_f32([-0.125, 1.5, 0.0, 0.5]));
        let a = ids.layer();
        let mut base = Layer::new_raster(a, ids.object(), "Base", img.clone());
        base.opacity = 0.75;
        d.insert(Position { parent: None, index: 0 }, base).unwrap();
        let g = ids.layer();
        let mut group = Layer::new_group(g, "Group");
        group.visible = false;
        d.insert(Position { parent: None, index: 1 }, group).unwrap();
        // A copy sharing every tile with the base layer.
        let mut copy = Layer::new_raster(ids.layer(), ids.object(), "Copy", img);
        copy.locked = true;
        d.insert(Position { parent: Some(g), index: 0 }, copy).unwrap();
        (d, ids)
    }

    #[test]
    fn selections_saved_in_the_image_are_kept_in_its_file_and_a_damaged_one_refused() {
        use opal_core::mask::{Combine, Shape, ShapeKind};
        use opal_core::modify::Reach;
        use opal_core::selection::MaskOf;
        let (mut doc, ids) = sample();
        let ellipse =
            Shape { kind: ShapeKind::Ellipse, center: [100.0, 80.0], size: [90.0, 60.0], angle: 15.0, smooth: true };
        let shapes = Selection::new(Step::Shape { shape: ellipse, combine: Combine::Replace })
            .then(Step::Grow { by: 6.0, corners: Reach::Square });
        // A mask step (a layer's opacity), its mask shared with the selection it comes to.
        let layer = Arc::new(Mask::of(&Shape { kind: ShapeKind::Rectangle, ..ellipse }));
        let masked =
            Selection::new(Step::Mask { mask: layer.clone(), combine: Combine::Replace, of: MaskOf::LayerPixels })
                .then(Step::Invert);
        let turned = Affine::rotate(std::f64::consts::FRAC_PI_2).then(Affine::translate(200.0, 0.0));
        doc.saved = vec![
            SavedSelection { name: "Shapes".into(), kept: KeptSelection::new(Arc::new(shapes.clone())) },
            SavedSelection {
                name: "Masked".into(),
                kept: KeptSelection { selection: Arc::new(masked.clone()), since: turned },
            },
        ];
        let path = std::env::temp_dir().join(format!("opal-native-saved-{}.opal", std::process::id()));
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        let loaded = load(&path, None).unwrap().doc;
        assert_eq!(loaded.saved.len(), 2);
        let [a, b] = [&loaded.saved[0], &loaded.saved[1]];
        assert_eq!((a.name.as_str(), a.kept.since), ("Shapes", Affine::IDENTITY));
        assert_eq!(*a.kept.selection, shapes);
        assert_eq!((b.name.as_str(), b.kept.since), ("Masked", turned));
        assert_eq!(*b.kept.selection, masked);
        assert!(matches!(b.kept.selection.steps()[0], Step::Mask { of: MaskOf::LayerPixels, .. }));
        // Damaged: a name given twice, a mask missing.
        let rewrite = |change: &dyn Fn(&mut serde_json::Value)| rewritten(&path, change, &[]).map(|_| ());
        let twice = rewrite(&|v| v["selections"][1]["name"] = " shapes ".into()).unwrap_err().to_string();
        assert!(twice.contains("given twice"), "{twice}");
        let missing = rewrite(&|v| v["selections"][0]["mask"] = 99.into()).unwrap_err().to_string();
        assert!(missing.contains("masks/99.bin"), "{missing}");
        // Past what the editor makes: a step growing it a billion pixels, a change since scaling
        // it ten-millionfold.
        let large =
            rewrite(&|v| v["selections"][0]["steps"][1]["by"] = serde_json::json!(1e9)).unwrap_err().to_string();
        assert!(large.contains("reaches farther"), "{large}");
        // A shape as far off as the document's coordinates go is not refused: what lies past a
        // mask's reach is simply not selected.
        assert!(
            rewrite(&|v| v["selections"][0]["steps"][0]["shape"]["center"] = serde_json::json!([1e12, 10.0])).is_ok()
        );
        let scaled = rewrite(&|v| v["selections"][1]["since"] = serde_json::json!([1e7, 0.0, 0.0, 1e7, 0.0, 0.0]))
            .unwrap_err()
            .to_string();
        assert!(scaled.contains("past what the editor makes"), "{scaled}");
        // The mask the steps but the last come to, kept: not worked out again.
        assert!(b.kept.selection.kept_before().is_some(), "the mask before the last step was not kept");
        std::fs::remove_file(&path).unwrap();
    }

    /// The file at `path` opened with its `document.json` changed by `change`, and the entries
    /// `put` (a name and its bytes) in place of any of their names, or added.
    fn rewritten(
        path: &Path,
        change: &dyn Fn(&mut serde_json::Value),
        put: &[(&str, &[u8])],
    ) -> Result<Loaded, IoError> {
        rewritten_in(path, "document.json", change, put)
    }

    /// [`rewritten`], `entry` (a JSON entry) changed by `change`.
    fn rewritten_in(
        path: &Path,
        entry: &str,
        change: &dyn Fn(&mut serde_json::Value),
        put: &[(&str, &[u8])],
    ) -> Result<Loaded, IoError> {
        let mut zip = ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let mut json = String::new();
        zip.by_name(entry).unwrap().read_to_string(&mut json).unwrap();
        let mut v: serde_json::Value = serde_json::from_str(&json).unwrap();
        change(&mut v);
        let mut w = ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..zip.len() {
            let mut e = zip.by_index(i).unwrap();
            let name = e.name().unwrap().into_owned();
            if put.iter().any(|(n, _)| *n == name) {
                continue;
            }
            w.start_file(name.clone(), SimpleFileOptions::default()).unwrap();
            if name == entry {
                w.write_all(v.to_string().as_bytes()).unwrap();
            } else {
                std::io::copy(&mut e, &mut w).unwrap();
            }
        }
        for (name, bytes) in put {
            w.start_file(*name, SimpleFileOptions::default()).unwrap();
            w.write_all(bytes).unwrap();
        }
        let mut out = w.finish().unwrap();
        out.set_position(0);
        load_from(out, Path::new("rewritten.opal"), None, Some(u64::MAX))
    }

    /// The `document.json` of the file at `path`, as JSON.
    fn document_json(path: &Path) -> serde_json::Value {
        let mut zip = ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let mut json = String::new();
        zip.by_name("document.json").unwrap().read_to_string(&mut json).unwrap();
        serde_json::from_str(&json).unwrap()
    }

    /// `doc` with pixel `(x, y)` of its first layer (Base) changed: a tile of its own there.
    fn painted(doc: &Document, x: i64, y: i64) -> Document {
        let mut d = doc.clone();
        let id = d.layers[0].id;
        let LayerContent::Objects(objects) = &mut d.layer_mut(id).unwrap().content else { panic!() };
        let ObjectKind::Pixels(p) = &mut objects[0].kind else { panic!() };
        Arc::make_mut(&mut p.image).set_pixel(x, y, pixel_from_f32([1.0, 0.0, (x % 7) as f32 / 7.0, 1.0]));
        d
    }

    /// An oval selection.
    fn oval() -> Arc<Selection> {
        use opal_core::mask::{Combine, Shape, ShapeKind};
        let shape =
            Shape { kind: ShapeKind::Ellipse, center: [60.0, 50.0], size: [40.0, 30.0], angle: 0.0, smooth: true };
        Arc::new(Selection::new(Step::Shape { shape, combine: Combine::Replace }))
    }

    /// A history to keep in a file: a layer painted (the others, and most of its tiles, shared
    /// between the states), a selection made, saved and taken away (Reselect would bring it
    /// back), metadata changed, coordinates carried by a turn; a branch, a joined line of
    /// states, and the current state one from which redo goes on.
    fn kept_history() -> (History, IdGen) {
        let (doc, ids) = sample();
        let mut h = History::new(doc, "Open");
        let d = painted(h.doc(), 10, 10);
        h.commit(d, "Paint");
        let mut d = h.doc().clone();
        d.selection = Some(oval());
        h.commit(d, "Select");
        let mut d = h.doc().clone();
        let kept = KeptSelection::new(d.selection.take().unwrap());
        d.saved.push(SavedSelection { name: "Oval".into(), kept: kept.clone() });
        d.deselected = Some(kept);
        h.commit(d, "Deselect");
        let mut d = h.doc().clone();
        d.metadata.xmp = Some(Arc::from(&b"<x:xmpmeta/>"[..]));
        h.commit(d, "File Info");
        // Back to the paint, and on along another branch: paint over it, and far off, then
        // turn. (The tile painted first is then held by the first branch alone.)
        h.undo();
        h.undo();
        h.undo();
        let d = painted(&painted(h.doc(), 20, 20), 600, 300);
        h.commit(d, "Paint far off");
        let mut d = h.doc().clone();
        d.carried = d.carried.then(Affine::rotate(std::f64::consts::FRAC_PI_2).then(Affine::translate(200.0, 0.0)));
        d.canvas = Canvas { width: 200, height: 300, ..d.canvas };
        h.commit(d, "Turn");
        h.undo();
        (h, ids)
    }

    fn alike_images(a: &RasterImage, b: &RasterImage) -> bool {
        a.tile_count() == b.tile_count() && a.tiles().all(|(c, t)| b.tile(c).is_some_and(|u| **u == **t))
    }

    fn alike_layers(a: &Layer, b: &Layer) -> bool {
        let objects = |x: &[Object], y: &[Object]| {
            x.len() == y.len()
                && x.iter().zip(y).all(|(p, q)| {
                    p.id == q.id
                        && match (&p.kind, &q.kind) {
                            (ObjectKind::Pixels(m), ObjectKind::Pixels(n)) => {
                                m.offset == n.offset && alike_images(&m.image, &n.image)
                            }
                            (ObjectKind::Image(m), ObjectKind::Image(n)) => {
                                m.frame == n.frame
                                    && m.transform == n.transform
                                    && m.sampling == n.sampling
                                    && alike_images(&m.image, &n.image)
                            }
                            _ => false,
                        }
                })
        };
        (a.id, &a.name, a.visible, a.locked, a.opacity, &a.placed)
            == (b.id, &b.name, b.visible, b.locked, b.opacity, &b.placed)
            && match (&a.content, &b.content) {
                (LayerContent::Group(x), LayerContent::Group(y)) => {
                    x.len() == y.len() && x.iter().zip(y).all(|(p, q)| alike_layers(p, q))
                }
                (LayerContent::Objects(x), LayerContent::Objects(y)) => objects(x, y),
                _ => false,
            }
    }

    /// Whether `a` and `b` are alike in all a history state holds, pixels compared, their
    /// coordinates carried alike from `a_now` and `b_now` (their current states' carried).
    fn alike(a: &Document, b: &Document, a_now: Affine, b_now: Affine) -> bool {
        let near = |m: Affine, n: Affine| m.to_array().iter().zip(n.to_array()).all(|(x, y)| (x - y).abs() < 1e-9);
        (a.canvas, a.resolution) == (b.canvas, b.resolution)
            && a.layers.len() == b.layers.len()
            && a.layers.iter().zip(&b.layers).all(|(p, q)| alike_layers(p, q))
            && (&a.selection, &a.deselected, &a.saved, &a.metadata)
                == (&b.selection, &b.deselected, &b.saved, &b.metadata)
            && near(a_now.inverse().unwrap().then(a.carried), b_now.inverse().unwrap().then(b.carried))
    }

    /// A state's label, with those of the states made from it and of the one redo follows.
    type StateShape = (String, Vec<String>, Option<String>);

    /// The states of `h`, each with the labels of those made from it and of the one redo
    /// follows, and the current state's label.
    fn shape_of(h: &History) -> (Vec<StateShape>, String) {
        let label = |id: &opal_core::history::NodeId| h.node(*id).label.clone();
        let states = h
            .nodes()
            .map(|(_, n)| (n.label.clone(), n.children.iter().map(label).collect(), n.last_child.as_ref().map(label)))
            .collect();
        (states, label(&h.current()))
    }

    fn entries(path: &Path, prefix: &str) -> usize {
        let zip = ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        zip.file_names().filter(|n| n.as_ref().is_ok_and(|n| n.starts_with(prefix))).count()
    }

    /// The distinct tiles every state of `h` holds.
    fn distinct_tiles(h: &History) -> usize {
        let mut seen = HashSet::new();
        for (_, n) in h.nodes() {
            n.doc().for_each_layer(&mut |l, _| {
                for o in l.objects() {
                    seen.extend(o.image().tiles().map(|(_, t)| Arc::as_ptr(t)));
                }
            });
        }
        seen.len()
    }

    #[test]
    fn a_history_kept_in_a_file_opens_as_it_was_saved() {
        let (h, ids) = kept_history();
        let path = std::env::temp_dir().join(format!("opal-native-history-{}.opal", std::process::id()));
        let tree = h.tree();
        let p = Progress::default();
        save_keeping(h.doc(), &ids, &[], KeepHistory::Yes(&tree), &path, Replace::Yes, &p).unwrap();
        assert_eq!(document_json(&path)["version"], HISTORY_VERSION);
        assert!(document_json(&path).get("history").is_none(), "says what it need not");
        // Each tile once, however many states hold it; the progress counting them all.
        assert_eq!(entries(&path, "tiles/"), distinct_tiles(&h));
        {
            use std::sync::atomic::Ordering::Relaxed;
            assert_eq!(
                (p.done.load(Relaxed), p.total.load(Relaxed)),
                (distinct_tiles(&h) as u64, distinct_tiles(&h) as u64)
            );
            let saved = std::fs::read(&path).unwrap();
            let cancelled = Progress::default();
            cancelled.cancel();
            let r = save_keeping(h.doc(), &ids, &[], KeepHistory::Yes(&tree), &path, Replace::Yes, &cancelled);
            assert!(matches!(r, Err(IoError::Cancelled { .. })), "{r:?}");
            assert!(std::fs::read(&path).unwrap() == saved, "the file saved before was changed");
        }
        let loaded = load(&path, None).unwrap();
        assert_eq!(loaded.keeps_history, Some(true));
        assert!(loaded.notes.is_empty(), "{:?}", loaded.notes);
        let mut back = loaded.history.expect("its history");
        assert_eq!(shape_of(&back), shape_of(&h));
        assert_eq!(back.dropped(), 0);
        let (a_now, b_now) = (h.doc().carried, back.doc().carried);
        for ((_, a), (_, b)) in h.nodes().zip(back.nodes()) {
            assert!(alike(a.doc(), b.doc(), a_now, b_now), "{}", a.label);
            assert_eq!(a.created.duration_since(std::time::UNIX_EPOCH).unwrap().as_millis(), {
                b.created.duration_since(std::time::UNIX_EPOCH).unwrap().as_millis()
            });
        }
        assert!(alike(&loaded.doc, h.doc(), b_now, a_now), "the document is not the current state");
        // What the states share, they share again: as much history memory, and an untouched
        // layer the very same in every state.
        assert_eq!(back.memory(), h.memory());
        let group = |doc: &Document| doc.layers[1].clone();
        assert!(back.nodes().all(|(_, n)| Arc::ptr_eq(&group(n.doc()), &group(back.doc()))));
        // Undo after opening goes back past where it was saved; redo goes on as it would have.
        let mut h = h;
        assert_eq!(back.redo_label(), Some("Turn"));
        while h.undo() {
            assert!(back.undo());
            assert!(alike(back.doc(), h.doc(), b_now, a_now));
        }
        assert!(!back.undo());
        let other = h.node(h.root()).children.clone();
        assert_eq!(other.len(), 1, "the root has one child here");
        for _ in 0..2 {
            assert!(h.redo() && back.redo());
        }
        assert_eq!(back.doc().saved.len(), 0, "redo did not follow the branch last visited");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_turned_image_opens_carried_by_nothing_its_history_alike() {
        let (mut h, ids) = kept_history();
        assert!(h.redo(), "to the turn");
        let path = std::env::temp_dir().join(format!("opal-native-turned-{}.opal", std::process::id()));
        let tree = h.tree();
        save_keeping(h.doc(), &ids, &[], KeepHistory::Yes(&tree), &path, Replace::Yes, &Progress::default()).unwrap();
        let back = load(&path, None).unwrap().history.unwrap();
        assert_eq!(back.doc().carried, Affine::IDENTITY);
        let (a_now, b_now) = (h.doc().carried, back.doc().carried);
        for ((_, a), (_, b)) in h.nodes().zip(back.nodes()) {
            assert!(alike(a.doc(), b.doc(), a_now, b_now), "{}", a.label);
        }
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn without_its_history_a_file_is_the_version_before_and_says_so() {
        let (h, ids) = kept_history();
        let path = std::env::temp_dir().join(format!("opal-native-no-history-{}.opal", std::process::id()));
        save_keeping(h.doc(), &ids, &[], KeepHistory::No, &path, Replace::Yes, &Progress::default()).unwrap();
        let json = document_json(&path);
        // What the current state holds needs version 2, no more.
        assert_eq!((json["version"].as_u64(), json["history"].as_bool()), (Some(2), Some(false)));
        assert_eq!(entries(&path, HISTORY_ENTRY), 0);
        let loaded = load(&path, None).unwrap();
        assert!(loaded.history.is_none());
        assert_eq!(loaded.keeps_history, Some(false));
        // An offset as far off as a number goes is refused, not taken for one near.
        let far = |v: &mut serde_json::Value| v["layers"][0]["objects"][0]["offset"] = serde_json::json!([i64::MIN, 0]);
        let refused = rewritten(&path, &far, &[]).err().unwrap().to_string();
        assert!(refused.contains("out of range"), "{refused}");
        // Kept, but with no state besides the current one: no history, but said to keep it.
        let single = History::new(h.doc().clone(), "Open").tree();
        save_keeping(h.doc(), &ids, &[], KeepHistory::Yes(&single), &path, Replace::Yes, &Progress::default()).unwrap();
        let json = document_json(&path);
        assert_eq!((json["version"].as_u64(), json["history"].as_bool()), (Some(2), Some(true)));
        let loaded = load(&path, None).unwrap();
        assert!(loaded.history.is_none() && loaded.keeps_history == Some(true));
        // Saved without a word of it, as other saves are: the file says nothing.
        save(h.doc(), &ids, &[], &path, &Progress::default()).unwrap();
        assert!(load(&path, None).unwrap().keeps_history.is_none());
        // A version past this one's is refused, as a version before refuses this one's.
        let tree = h.tree();
        save_keeping(h.doc(), &ids, &[], KeepHistory::Yes(&tree), &path, Replace::Yes, &Progress::default()).unwrap();
        let newer = rewritten(&path, &|v| v["version"] = (FORMAT_VERSION + 1).into(), &[]).err().unwrap();
        assert!(newer.to_string().contains("saved by a newer Opal Studio"), "{newer}");
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_damaged_or_hostile_history_is_refused_and_the_image_opens_without_it() {
        let (h, ids) = kept_history();
        let path = std::env::temp_dir().join(format!("opal-native-bad-history-{}.opal", std::process::id()));
        let tree = h.tree();
        save_keeping(h.doc(), &ids, &[], KeepHistory::Yes(&tree), &path, Replace::Yes, &Progress::default()).unwrap();
        // The history refused, the image opens all the same from document.json, saying why.
        let refused = |change: &dyn Fn(&mut serde_json::Value)| -> String {
            let opened = rewritten_in(&path, HISTORY_ENTRY, change, &[]).expect("the image itself refused");
            assert!(opened.history.is_none(), "a damaged history read");
            assert!(alike(&opened.doc, h.doc(), Affine::IDENTITY, h.doc().carried), "not the image");
            assert_eq!(opened.keeps_history, Some(true));
            assert_eq!(opened.notes.len(), 1, "{:?}", opened.notes);
            opened.notes[0].clone()
        };
        let says = |why: String, what: &str| {
            assert!(why.starts_with("Its history could not be read"), "{why}");
            assert!(why.contains(what), "{why} (not saying {what:?})");
        };
        let undamaged = rewritten_in(&path, HISTORY_ENTRY, &|_| (), &[]).unwrap();
        assert!(undamaged.history.is_some() && undamaged.notes.is_empty(), "refused undamaged");
        // The tree: a loop, a state made from two, a state made from none, redo astray, no
        // current state.
        says(refused(&|v| v["states"][2]["children"] = serde_json::json!([1])), "made before it");
        says(refused(&|v| v["states"][0]["children"].as_array_mut().unwrap().push(2.into())), "two states");
        let orphan = |v: &mut serde_json::Value| {
            v["states"][0]["children"] = serde_json::json!([]);
            v["states"][0].as_object_mut().unwrap().remove("redo");
        };
        says(refused(&orphan), "made from no state");
        says(refused(&|v| v["states"][0]["redo"] = 5.into()), "redo");
        says(refused(&|v| v["current"] = 99.into()), "not among");
        // Numbers naming nothing.
        says(refused(&|v| v["states"][1]["layers"] = serde_json::json!([999])), "layer that is not there");
        says(refused(&|v| v["layers"][0]["objects"][0]["image"] = 999.into()), "image that is not there");
        says(refused(&|v| v["images"][0] = serde_json::json!([999])), "chunk that is not there");
        says(refused(&|v| v["states"][2]["selection"] = 999.into()), "selection that is not there");
        says(refused(&|v| v["selections"][0]["mask"] = 999.into()), "masks/999.bin");
        says(refused(&|v| v["chunks"][0][0][2] = 99_999.into()), "tiles/99999.bin");
        // Things the editor would not make.
        says(
            refused(&|v| v["chunks"][0].as_array_mut().unwrap().push(serde_json::json!([4000, 0, 0]))),
            "not of one chunk",
        );
        says(refused(&|v| v["chunks"][0] = serde_json::json!([])), "holds no tiles");
        says(refused(&|v| v["layers"][0]["children"] = serde_json::json!([])), "both objects and layers");
        says(refused(&|v| v["states"][3]["saved"][0]["name"] = " ".into()), "empty or given twice");
        says(refused(&|v| v["states"][1]["carried"] = serde_json::json!([0.0, 0.0, 0.0, 0.0, 0.0, 0.0])), "not usable");
        says(refused(&|v| v["states"][1]["canvas"]["width"] = 0.into()), "canvas");
        says(refused(&|v| v["states"][1]["created"] = u64::MAX.into()), "out of range");
        let twice = |v: &mut serde_json::Value| {
            let layers = v["states"][1]["layers"].clone();
            v["states"][1]["layers"].as_array_mut().unwrap().extend(layers.as_array().unwrap().clone());
        };
        says(refused(&twice), "used more than once");
        // Groups each holding the one before, deeper than any document.
        let deep = |v: &mut serde_json::Value| {
            let layers = v["layers"].as_array_mut().unwrap();
            let first = layers.len();
            for i in 0..=DEEPEST_GROUPS {
                let children = if i == 0 { serde_json::json!([0]) } else { serde_json::json!([first + i - 1]) };
                let id = 1000 + i;
                layers.push(serde_json::json!({"id": id, "name": "g", "visible": true, "locked": false, "opacity": 1.0, "children": children}));
            }
            v["states"][0]["layers"] = serde_json::json!([first + DEEPEST_GROUPS]);
        };
        says(refused(&deep), "nested more than");
        // Shared groups naming ever more: each layer holding the one before twice, a few bytes
        // making 2^40 layers to walk; a state naming one layer a million times over.
        let doubling = |v: &mut serde_json::Value| {
            let layers = v["layers"].as_array_mut().unwrap();
            let first = layers.len();
            for i in 0..40 {
                let child = if i == 0 { 0 } else { first + i - 1 };
                let g = serde_json::json!({"id": 2000 + i, "name": "g", "visible": true, "locked": false, "opacity": 1.0, "children": [child, child]});
                layers.push(g);
            }
            v["states"][0]["layers"] = serde_json::json!([first + 39]);
        };
        says(refused(&doubling), "more than 1000000 layers and objects");
        says(refused(&|v| v["states"][0]["layers"] = serde_json::json!(vec![0; 1_000_001])), "more than 1000000");
        says(refused(&|v| v["layers"][0]["objects"][0]["offset"] = serde_json::json!([i64::MIN, 0])), "out of range");
        // A metadata entry not there.
        says(refused(&|v| v["states"][4]["metadata"]["xmp"] = 7.into()), "history/metadata/7.bin is missing");
        // A version 11 file without its history opens without it, saying nothing: whether it
        // has one is told by its entry.
        let path_gone = |name: &str| name == HISTORY_ENTRY;
        let mut zip = ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let mut w = ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..zip.len() {
            let mut e = zip.by_index(i).unwrap();
            let name = e.name().unwrap().into_owned();
            if !path_gone(&name) {
                w.start_file(name, SimpleFileOptions::default()).unwrap();
                std::io::copy(&mut e, &mut w).unwrap();
            }
        }
        let mut out = w.finish().unwrap();
        out.set_position(0);
        let gone = load_from(out, Path::new("gone.opal"), None, Some(u64::MAX)).unwrap();
        assert!(gone.history.is_none() && gone.notes.is_empty() && gone.keeps_history.is_none());
        // Its history not wanted (to place it, say): not read at all.
        let plain = load_keeping(&path, None, None).unwrap();
        assert!(plain.history.is_none() && plain.notes.is_empty() && plain.keeps_history == Some(true));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_history_opens_within_its_memory_limit_and_what_memory_is_free() {
        let (h, ids) = kept_history();
        let path = std::env::temp_dir().join(format!("opal-native-limited-{}.opal", std::process::id()));
        let tree = h.tree();
        save_keeping(h.doc(), &ids, &[], KeepHistory::Yes(&tree), &path, Replace::Yes, &Progress::default()).unwrap();
        // No history memory at all: the current state, the one before it and the one redo
        // goes to, as trimming leaves them; the rest never read.
        let loaded = load_keeping(&path, None, Some(0)).unwrap();
        let back = loaded.history.unwrap();
        let mut trimmed = h.clone();
        trimmed.set_budget(0);
        assert_eq!(shape_of(&back), shape_of(&trimmed));
        assert!(back.nodes().count() < h.nodes().count(), "nothing left out");
        assert_eq!(back.dropped(), h.nodes().count() - back.nodes().count());
        // Saved again, it says so still.
        let again = std::env::temp_dir().join(format!("opal-native-limited-again-{}.opal", std::process::id()));
        let tree = back.tree();
        save_keeping(back.doc(), &ids, &[], KeepHistory::Yes(&tree), &again, Replace::Yes, &Progress::default())
            .unwrap();
        assert_eq!(load(&again, None).unwrap().history.unwrap().dropped(), back.dropped());
        std::fs::remove_file(&again).unwrap();
        assert!(loaded.notes.is_empty(), "the limit is no want of memory");
        // As much as one painted tile beyond the current state's.
        let one = load_keeping(&path, None, Some(TILE_BYTES as u64)).unwrap().history.unwrap();
        let mut within = h.clone();
        within.set_budget(TILE_BYTES as u64);
        assert_eq!(shape_of(&one), shape_of(&within));
        assert!(one.memory() <= TILE_BYTES as u64);
        // The least memory it opens in: the document, and of its history what that leaves
        // room for, said; a byte less, refused, as a file without history is.
        let opens = |m: u64| load_keeping(&path, Some(Free::memory(m)), Some(u64::MAX));
        let (mut short, mut enough) = (0u64, 64 << 20);
        assert!(opens(enough).unwrap().notes.is_empty(), "left out with memory to spare");
        while enough - short > 1 {
            let m = short + (enough - short) / 2;
            if opens(m).is_ok() { enough = m } else { short = m }
        }
        let squeezed = opens(enough).unwrap();
        let kept = squeezed.history.as_ref().unwrap().nodes().count();
        assert!(kept < h.nodes().count(), "all {kept} states read in the least memory");
        assert_eq!(squeezed.notes.len(), 1, "{:?}", squeezed.notes);
        assert!(squeezed.notes[0].contains("not memory enough"), "{:?}", squeezed.notes);
        assert!(alike(&squeezed.doc, h.doc(), Affine::IDENTITY, h.doc().carried), "not the document");
        let refused = opens(short).err().unwrap();
        assert!(matches!(refused, IoError::TooLarge { .. }), "{refused}");
        std::fs::remove_file(&path).unwrap();
    }

    /// A 2048-pixel square mask rising along both ways, so that each of its 64 tiles keeps a
    /// level a pixel (128 KB each): about 8 MB of levels.
    fn rising_mask() -> Arc<Mask> {
        let px: Vec<_> = (0..2048 * 2048)
            .map(|i| pixel_from_f32([1.0, 1.0, 1.0, ((i % 2048 + i / 2048) % 1024) as f32 / 1023.0]))
            .collect();
        Arc::new(Mask::of_opacity(&RasterImage::from_pixels(2048, 2048, &px)))
    }

    #[test]
    fn what_is_selected_is_kept_in_a_version_10_file_and_read_back_as_it_was() {
        use opal_core::curve::{Curve, Interpolation};
        use opal_core::mask::{Combine, Shape, ShapeKind};
        use opal_core::modify::{Reach, Side};
        let (mut doc, ids) = sample();
        let ellipse =
            Shape { kind: ShapeKind::Ellipse, center: [100.0, 80.0], size: [90.0, 60.0], angle: 15.0, smooth: true };
        let square =
            Shape { kind: ShapeKind::Rectangle, center: [200.0, 60.0], size: [40.0, 40.0], angle: 0.0, smooth: false };
        let alike = Arc::new(Mask::of(&Shape {
            kind: ShapeKind::Ellipse,
            center: [40.0, 150.0],
            size: [30.0, 20.0],
            angle: 0.0,
            smooth: true,
        }));
        let curve = Curve::new(&[[0.0, 0.0], [0.3, 0.7], [1.0, 1.0]], Interpolation::Smooth, false);
        // A turned rectangle stretched, carried pixel by pixel (as the image was resized); a
        // turned ellipse added, a square taken away; a feather along a curve; the magic wand's
        // pixels added; a shrink.
        let turned = Shape { kind: ShapeKind::Rectangle, angle: 30.0, ..ellipse };
        let selected = Selection::new(Step::Shape { shape: turned, combine: Combine::Replace })
            .transformed(&Affine::scale(2.0, 1.0))
            .then(Step::Shape { shape: ellipse, combine: Combine::Add })
            .then(Step::Shape { shape: square, combine: Combine::Subtract })
            .then(Step::Feather { width: 6.0, side: Side::Outward, falloff: Falloff::Custom(curve) })
            .then(Step::Mask { mask: alike, combine: Combine::Add, of: MaskOf::Wand })
            .then(Step::Grow { by: -2.0, corners: Reach::Diamond });
        assert!(matches!(selected.steps()[0], Step::Mask { of: MaskOf::Carried, .. }), "{:?}", selected.steps());
        assert_eq!(selected.steps().len(), 6);
        let selected = Arc::new(selected);
        doc.selection = Some(selected.clone());
        // A selection saved as it is shares its masks: each written once, and read so.
        doc.saved = vec![SavedSelection { name: "Same".into(), kept: KeptSelection::new(selected.clone()) }];
        let path = std::env::temp_dir().join(format!("opal-native-selected-{}.opal", std::process::id()));
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        assert_eq!(document_json(&path)["version"], serde_json::json!(10));
        let loaded = load(&path, None).unwrap().doc;
        let back = loaded.selection.clone().expect("what is selected was not kept");
        assert_eq!(*back, *selected);
        assert_eq!(back.kept_before(), selected.kept_before(), "the mask before the last step");
        let masks = ZipArchive::new(std::fs::File::open(&path).unwrap())
            .unwrap()
            .file_names()
            .filter(|n| n.as_ref().is_ok_and(|n| n.starts_with("masks/")))
            .count();
        // Its own, the one before its last step, and its two mask steps' (the carried one's and
        // the magic wand's).
        assert_eq!(masks, 4);
        assert!(Arc::ptr_eq(back.mask(), loaded.saved[0].kept.selection.mask()), "read twice");
        assert!(loaded.deselected.is_none());

        // Damaged or hostile: refused as a saved selection is, a step saying whose it is (a mask
        // names itself).
        let refused = |change: &dyn Fn(&mut serde_json::Value), put: &[(&str, &[u8])]| {
            rewritten(&path, change, put).err().map(|e| e.to_string()).unwrap_or_default()
        };
        let missing = refused(&|v| v["selected"]["mask"] = 99.into(), &[]);
        assert!(missing.contains("masks/99.bin"), "{missing}");
        let before = refused(&|v| v["selected"]["before"] = 77.into(), &[]);
        assert!(before.contains("masks/77.bin"), "{before}");
        let far = refused(&|v| v["selected"]["steps"][5]["by"] = serde_json::json!(1e9), &[]);
        assert!(far.contains("what is selected") && far.contains("reaches farther"), "{far}");
        let unknown = refused(&|v| v["selected"]["steps"][3]["step"] = "lasso".into(), &[]);
        assert!(unknown.contains("a step of what is selected"), "{unknown}");
        let unmade = refused(&|v| v["selected"]["steps"][4]["of"] = "guess".into(), &[]);
        assert!(unmade.contains("what is selected"), "{unmade}");
        let of = refused(&|v| _ = v["selected"]["steps"][4].as_object_mut().unwrap().remove("of"), &[]);
        assert!(of.contains("a mask step of what is selected has no of"), "{of}");
        let numbered = refused(&|v| v["selected"]["steps"][4]["mask"] = "x".into(), &[]);
        assert!(numbered.contains("a mask's number"), "{numbered}");
        // A mask whose bytes are not one, which only what is selected names (one the saved
        // selection shares would be found damaged reading that).
        let damaged = refused(&|v| v["selected"]["mask"] = 60.into(), &[("masks/60.bin", b"not a mask")]);
        assert!(damaged.contains("masks/60.bin"), "{damaged}");
        // The whole file read is still the one saved, untouched.
        assert_eq!(*rewritten(&path, &|_| {}, &[]).unwrap().doc.selection.unwrap(), *selected);
        // Nothing selected is none.
        let mut none = Vec::new();
        Mask::none().write_to(&mut none).unwrap();
        let empty = rewritten(
            &path,
            &|v| v["selected"] = serde_json::json!({ "steps": [{ "step": "invert" }], "mask": 50 }),
            &[("masks/50.bin", &none)],
        )
        .unwrap();
        assert!(empty.doc.selection.is_none(), "a selection of nothing");

        // Nothing selected: the version what else it holds needs (a saved selection of the
        // magic wand's, 9), no `selected`.
        doc.selection = None;
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        assert_eq!(document_json(&path)["version"], serde_json::json!(9));
        assert!(load(&path, None).unwrap().doc.selection.is_none());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn what_is_selected_has_its_masks_counted_against_memory() {
        // About 8 MB of levels, selected only.
        let (mut doc, ids) = sample();
        let mask = rising_mask();
        let of = MaskOf::LayerPixels;
        doc.selection =
            Some(Arc::new(Selection::new(Step::Mask { mask, combine: opal_core::mask::Combine::Replace, of })));
        let path = std::env::temp_dir().join(format!("opal-native-selected-memory-{}.opal", std::process::id()));
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        let short = load(&path, Some(Free::memory(12 << 20)));
        let enough = load(&path, Some(Free::memory(1 << 30)));
        std::fs::remove_file(&path).unwrap();
        assert!(matches!(short, Err(IoError::TooLarge { .. })), "{:?}", short.err());
        assert!(enough.is_ok_and(|l| l.doc.selection.is_some()));
    }

    #[test]
    fn sizes_an_archive_claims_neither_wrap_round_nor_overflow_a_limit() {
        // Two masks each claiming as many bytes as there can be: as many as there can be.
        assert_eq!(all_bytes(&HashMap::from([(0, usize::MAX), (1, usize::MAX)])), u64::MAX);
        // An entry read with no limit to speak of.
        let mut zip = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file("masks/0.bin", SimpleFileOptions::default()).unwrap();
        zip.write_all(b"levels").unwrap();
        let mut zip = ZipArchive::new(zip.finish().unwrap()).unwrap();
        assert_eq!(read_entry(&mut zip, "masks/0.bin", usize::MAX, Path::new("x.opal")).unwrap(), b"levels");
    }

    #[test]
    fn a_saved_selection_feathered_along_a_curve_is_kept_in_a_version_6_file() {
        use opal_core::curve::{Curve, Interpolation};
        use opal_core::mask::{Combine, Shape, ShapeKind};
        use opal_core::modify::Side;
        let (mut doc, ids) = sample();
        let square =
            Shape { kind: ShapeKind::Rectangle, center: [60.0, 60.0], size: [80.0, 80.0], angle: 0.0, smooth: true };
        let curve = Curve::new(&[[0.0, 0.0], [0.3, 0.7], [1.0, 1.0]], Interpolation::Smooth, false);
        let feathered = Selection::new(Step::Shape { shape: square, combine: Combine::Replace }).then(Step::Feather {
            width: 12.0,
            side: Side::Inward,
            falloff: Falloff::Custom(curve),
        });
        doc.saved = vec![SavedSelection { name: "Soft".into(), kept: KeptSelection::new(Arc::new(feathered.clone())) }];
        let path = std::env::temp_dir().join(format!("opal-native-curve-{}.opal", std::process::id()));
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        let file = document_json(&path);
        let loaded = load(&path, None);
        std::fs::remove_file(&path).ok();
        // Version 6, which the versions before refuse rather than misread; its curve read back.
        assert_eq!(file["version"], serde_json::json!(6));
        assert_eq!(*loaded.unwrap().doc.saved[0].kept.selection, feathered);
    }

    #[test]
    fn a_saved_selection_of_the_subject_a_model_found_is_kept_in_a_version_7_file_and_of_an_object_in_8() {
        use opal_core::mask::{Combine, Shape, ShapeKind};
        let (mut doc, ids) = sample();
        let found = Arc::new(Mask::of(&Shape {
            kind: ShapeKind::Ellipse,
            center: [60.0, 60.0],
            size: [80.0, 50.0],
            angle: 0.0,
            smooth: true,
        }));
        let subject = Selection::new(Step::Mask { mask: found, combine: Combine::Replace, of: MaskOf::Subject });
        doc.saved = vec![SavedSelection { name: "Dog".into(), kept: KeptSelection::new(Arc::new(subject.clone())) }];
        let path = std::env::temp_dir().join(format!("opal-native-subject-{}.opal", std::process::id()));
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        let version = document_json(&path)["version"].clone();
        let loaded = load(&path, None);
        std::fs::remove_file(&path).ok();
        assert_eq!(version, serde_json::json!(7));
        assert_eq!(*loaded.unwrap().doc.saved[0].kept.selection, subject);
        // An object pointed at, beside it: version 8.
        let found = subject.mask().clone();
        let object = Selection::new(Step::Mask { mask: found, combine: Combine::Replace, of: MaskOf::Object });
        doc.saved.push(SavedSelection { name: "Ball".into(), kept: KeptSelection::new(Arc::new(object.clone())) });
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        let version = document_json(&path)["version"].clone();
        let loaded = load(&path, None);
        std::fs::remove_file(&path).ok();
        assert_eq!(version, serde_json::json!(8));
        assert_eq!(*loaded.unwrap().doc.saved[1].kept.selection, object);
        // Pixels alike in colour, beside them: version 9.
        let found = subject.mask().clone();
        let wand = Selection::new(Step::Mask { mask: found, combine: Combine::Replace, of: MaskOf::Wand });
        doc.saved.push(SavedSelection { name: "Sky".into(), kept: KeptSelection::new(Arc::new(wand.clone())) });
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        let version = document_json(&path)["version"].clone();
        let loaded = load(&path, None);
        std::fs::remove_file(&path).ok();
        assert_eq!(version, serde_json::json!(9));
        assert_eq!(*loaded.unwrap().doc.saved[2].kept.selection, wand);
    }

    #[test]
    fn a_file_without_saved_selections_is_version_2_and_masks_count_against_memory() {
        // None saved: version 2, which the versions before saved selections open.
        let (mut doc, ids) = sample();
        let path = std::env::temp_dir().join(format!("opal-native-v2-{}.opal", std::process::id()));
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        assert_eq!(document_json(&path)["version"], serde_json::json!(2));
        // A saved selection of a layer's opacity: about 8 MB of levels, counted (as
        // read, and as made) against what memory is free, as the tiles are.
        let mask = rising_mask();
        doc.saved = vec![SavedSelection {
            name: "Rising".into(),
            kept: KeptSelection::new(Arc::new(Selection::new(Step::Mask {
                mask,
                combine: opal_core::mask::Combine::Replace,
                of: opal_core::selection::MaskOf::LayerPixels,
            }))),
        }];
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        assert_eq!(document_json(&path)["version"], serde_json::json!(3));
        // A selection of one step keeps no mask before it: one mask in the file, not two.
        let zip = ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        assert_eq!(zip.file_names().filter(|n| n.as_ref().is_ok_and(|n| n.starts_with("masks/"))).count(), 1);
        assert!(matches!(load(&path, Some(Free::memory(12 << 20))), Err(IoError::TooLarge { .. })));
        assert!(load(&path, Some(Free::memory(1 << 30))).is_ok());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn tiles_kept_at_eight_bits_are_saved_and_read_back_so() {
        let (mut doc, mut ids) = sample();
        let rgba: Vec<[u8; 4]> =
            (0..300 * 200).map(|i| [(i % 300) as u8, (i / 300) as u8, 40, (i % 5 * 60) as u8]).collect();
        let eight = RasterImage::from_srgb8(300, 200, &rgba);
        doc.insert(
            Position { parent: None, index: 2 },
            Layer::new_raster(ids.layer(), ids.object(), "8", eight.clone()),
        )
        .unwrap();
        let path = std::env::temp_dir().join(format!("opal-native-8-{}.opal", std::process::id()));
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        let loaded = load(&path, None).unwrap();
        std::fs::remove_file(&path).unwrap();
        let back = loaded.doc.layers[2].objects()[0].image().clone();
        assert!(back.tiles().all(|(_, t)| t.is_srgb8()), "read back as working pixels");
        let whole = IRect::from_size(300, 200);
        assert_eq!(back.read_rect_srgb8(&whole), eight.read_rect_srgb8(&whole));
        // The working pixels beside them come back as they were.
        let base = loaded.doc.layers[0].objects()[0].image().clone();
        assert!(base.tiles().all(|(_, t)| !t.is_srgb8()));
        assert_eq!(base.pixel(-700, 40), pixel_from_f32([-0.125, 1.5, 0.0, 0.5]));
    }

    #[test]
    fn a_save_counts_its_tiles_and_stops_once_cancelled() {
        use std::sync::atomic::Ordering::Relaxed;
        let (doc, ids) = sample();
        let path = std::env::temp_dir().join(format!("opal-native-progress-{}.opal", std::process::id()));
        let p = Progress::default();
        save(&doc, &ids, &[], &path, &p).unwrap();
        let (done, total) = (p.done.load(Relaxed), p.total.load(Relaxed));
        let saved = std::fs::read(&path).unwrap();
        let cancelled = Progress::default();
        cancelled.cancel();
        let r = save(&doc, &ids, &[], &path, &cancelled);
        let back = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(total > 0 && done == total, "{done} of {total}");
        assert!(matches!(r, Err(IoError::Cancelled { .. })), "{r:?}");
        assert!(back == saved, "the file saved before was changed");
    }

    #[test]
    fn a_document_needing_more_memory_than_is_free_is_refused_before_its_tiles_are_read() {
        let (doc, ids) = sample();
        let path = std::env::temp_dir().join(format!("opal-native-free-{}.opal", std::process::id()));
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        let refused = load(&path, Some(Free::memory(1_000_000)));
        let opened = load(&path, Some(Free::memory(1 << 30)));
        std::fs::remove_file(&path).unwrap();
        assert!(
            matches!(refused, Err(IoError::TooLarge { short, .. }) if short.have == 1_000_000),
            "{:?}",
            refused.err()
        );
        assert!(opened.is_ok());
    }

    #[test]
    fn a_document_larger_than_memory_opens_reading_its_tiles_a_batch_at_a_time() {
        // A hundred tiles, each its own.
        let mut ids = IdGen::default();
        let mut doc = Document::new(2560, 2560);
        let mut img = RasterImage::new();
        for c in TileCoord::covering(&IRect::from_size(2560, 2560), 0) {
            let colour = pixel_from_f32([c.x as f32 / 10.0, c.y as f32 / 10.0, 0.5, 1.0]);
            img.set_tile(c, Some(Arc::new(Tile::filled(colour))));
        }
        let layer = Layer::new_raster(ids.layer(), ids.object(), "l", img);
        doc.insert(Position { parent: None, index: 0 }, layer).unwrap();
        let path = std::env::temp_dir().join(format!("opal-native-batches-{}.opal", std::process::id()));
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        // Memory for a batch, and the tiles on disk.
        let (batch, tiles) = ((BATCH * TILE_BYTES) as u64, (100 * TILE_BYTES) as u64);
        let opened = load(&path, Some(Free { memory: batch + 100_000, reclaimable: 0, disk: tiles, resident: 0 }));
        let refused = load(&path, Some(Free { memory: batch - 1, reclaimable: 0, disk: 1 << 40, resident: 0 }));
        // In one go: the batch, and each of the hundred places as read and as an entry.
        let at_once = batch + 100 * (24 + 64);
        let tight = load(&path, Some(Free { memory: at_once - 1, reclaimable: 0, disk: 1 << 40, resident: 0 }));
        std::fs::remove_file(&path).unwrap();
        assert!(opened.is_ok(), "{:?}", opened.err());
        assert!(matches!(refused, Err(IoError::TooLarge { short, .. }) if !short.disk), "{:?}", refused.err());
        assert!(matches!(tight, Err(IoError::TooLarge { short, .. }) if short.need == at_once), "{:?}", tight.err());
    }

    #[test]
    fn the_document_is_written_compactly_and_may_be_as_large_as_memory_allows() {
        // Ten thousand places, of a few tiles.
        let mut ids = IdGen::default();
        let mut doc = Document::new(25_600, 25_600);
        let white = RasterImage::filled(&IRect::from_size(25_600, 25_600), pixel_from_f32([1.0; 4]));
        let layer = Layer::new_raster(ids.layer(), ids.object(), "white", white);
        doc.insert(Position { parent: None, index: 0 }, layer).unwrap();
        let path = std::env::temp_dir().join(format!("opal-native-compact-{}.opal", std::process::id()));
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        let mut zip = ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
        let size = zip.by_name("document.json").unwrap().size();
        drop(zip);
        assert!(load(&path, None).is_ok());
        std::fs::remove_file(&path).unwrap();
        assert!(size < 16 * 10_000, "{size} bytes for 10,000 places");
        assert_eq!(json_limit(None), MAX_JSON);
        assert_eq!(json_limit(Some(Free::memory(1 << 30))), MAX_JSON);
        assert_eq!(json_limit(Some(Free::memory(20 << 30))), 2 << 30);
    }

    #[test]
    fn save_and_load_round_trip() {
        let (doc, ids) = sample();
        let path = std::env::temp_dir().join(format!("opal-native-{}.opal", std::process::id()));
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        let loaded = load(&path, None).unwrap();
        std::fs::remove_file(&path).unwrap();

        let d = loaded.doc;
        assert_eq!(d.canvas, doc.canvas);
        assert_eq!(d.layer_ids(), doc.layer_ids());
        let base = d.layers[0].clone();
        assert_eq!((base.name.as_str(), base.opacity), ("Base", 0.75));
        let group = &d.layers[1];
        assert!(!group.visible);
        let copy = &group.children().unwrap()[0];
        assert!(copy.locked);
        let img = base.objects()[0].image();
        assert_eq!(img.pixel(5, 5), pixel_from_f32([0.25, 0.5, 0.75, 1.0]));
        assert_eq!(img.pixel(-700, 40), pixel_from_f32([-0.125, 1.5, 0.0, 0.5]));
        // Shared tiles stay shared after loading.
        let copy_img = copy.objects()[0].image();
        let c = TileCoord::containing(5, 5);
        assert!(Arc::ptr_eq(img.tile(c).unwrap(), copy_img.tile(c).unwrap()));
        // New identifiers do not collide with loaded ones.
        let mut ids2 = loaded.ids;
        assert!(!d.layer_ids().contains(&ids2.layer()));
    }

    #[test]
    fn image_objects_offsets_and_the_canvas_position_round_trip() {
        use opal_core::resample::Method;
        let (mut doc, mut ids) = sample();
        doc.canvas.x = -12;
        doc.canvas.y = 34;
        let LayerContent::Objects(objects) = &mut doc.layer_mut(doc.layers[0].id).unwrap().content else { panic!() };
        let ObjectKind::Pixels(p) = &mut objects[0].kind else { panic!() };
        p.offset = [7, -300];
        let mut pixels = RasterImage::new();
        pixels.set_pixel(1, 1, pixel_from_f32([1.0; 4]));
        let image = ImageObject {
            image: Arc::new(pixels),
            frame: IRect::from_size(3, 2),
            transform: Affine::rotate(0.25).then(Affine::scale(2.5, 0.5)).then(Affine::translate(-1.5, 9.0)),
            sampling: Sampling { method: Method::Lanczos { lobes: 4 }, anti_ringing: false },
        };
        let layer = Layer::with_objects(
            ids.layer(),
            "Pasted",
            vec![Object { id: ids.object(), kind: ObjectKind::Image(image.clone()) }],
        );
        doc.insert(Position { parent: None, index: 2 }, layer).unwrap();

        let path = std::env::temp_dir().join(format!("opal-native-v1-{}.opal", std::process::id()));
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        let loaded = load(&path, None).unwrap();
        std::fs::remove_file(&path).unwrap();
        let d = loaded.doc;
        assert_eq!(d.canvas, doc.canvas);
        let ObjectKind::Pixels(p) = &d.layers[0].objects()[0].kind else { panic!("pixels") };
        assert_eq!(p.offset, [7, -300]);
        let ObjectKind::Image(i) = &d.layers[2].objects()[0].kind else { panic!("an image") };
        assert_eq!((i.frame, i.transform, i.sampling), (image.frame, image.transform, image.sampling));
        assert_eq!(i.image.pixel(1, 1), pixel_from_f32([1.0; 4]));
    }

    #[test]
    fn unusable_image_placements_are_refused() {
        let object = |transform: &str| {
            format!(
                r#"{{"id":1,"name":"l","visible":true,"locked":false,"opacity":1.0,"kind":"objects","objects":[{{"id":2,"kind":"image","tiles":[],"frame":{{"x0":0,"y0":0,"x1":4,"y1":4}},"transform":{transform},"sampling":{{"method":{{"kind":"bilinear"}},"anti_ringing":false}}}}]}}"#
            )
        };
        let doc = |layer: String| {
            format!(
                r#"{{"format":"opal-studio","version":1,"canvas":{{"width":1,"height":1}},"next_id":10,"layers":[{layer}]}}"#
            )
        };
        let ok = doc(object("[1,0,0,1,5,5]"));
        assert!(load_from(crafted(&ok, &[]), Path::new("ok.opal"), None, Some(u64::MAX)).is_ok());
        // The last stretches by a million one way and squashes by far more the other.
        for bad in ["[0,0,0,0,0,0]", "[1e300,0,0,1,0,0]", "[1,0,0,1,1e30,0]", "[1,2,2,4,0,0]", "[1e6,0,0,2e-18,0,0]"] {
            let err = load_from(crafted(&doc(object(bad)), &[]), Path::new("bad.opal"), None, Some(u64::MAX)).err();
            assert!(err.is_some_and(|e| e.to_string().contains("transform")), "{bad} accepted");
        }
    }

    #[test]
    fn the_resolution_round_trips_and_older_files_get_the_default() {
        let (mut doc, ids) = sample();
        doc.resolution = 299.5;
        let path = std::env::temp_dir().join(format!("opal-native-ppi-{}.opal", std::process::id()));
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        let loaded = load(&path, None).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(loaded.doc.resolution, 299.5);

        let old = doc_json(&[]);
        let d = load_from(crafted(&old, &[]), Path::new("old.opal"), None, Some(u64::MAX)).unwrap().doc;
        assert_eq!(d.resolution, opal_core::units::DEFAULT_PPI);
        for bad in ["0", "-72", "1e7"] {
            let json = old.replace(r#""next_id""#, &format!(r#""resolution":{bad},"next_id""#));
            let err = load_from(crafted(&json, &[]), Path::new("bad.opal"), None, Some(u64::MAX)).err();
            assert!(err.is_some_and(|e| e.to_string().contains("resolution")), "{bad} accepted");
        }
    }

    #[test]
    fn shuffling_round_trips() {
        let mut t = Tile::transparent();
        t.set(1, 2, pixel_from_f32([1.0, -2.0, 0.001, 0.5]));
        assert_eq!(unshuffle(&shuffle(&t.pixels())), t);
        // A value that is not a number comes back as 0.
        t.set(3, 3, [half::f16::NAN, half::f16::INFINITY, half::f16::ONE, half::f16::ONE]);
        let back = unshuffle(&shuffle(&t.pixels()));
        assert_eq!(back.get(3, 3), [half::f16::ZERO, half::f16::ZERO, half::f16::ONE, half::f16::ONE]);
    }

    #[test]
    fn damaged_files_are_refused_with_a_reason() {
        let path = Path::new("broken.opal");
        let err = load_from(std::io::Cursor::new(b"not a zip".to_vec()), path, None, Some(u64::MAX)).err().unwrap();
        assert!(err.to_string().contains("not a zip"), "{err}");

        // A newer format version is refused rather than misread.
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut buf);
            let o = SimpleFileOptions::default();
            zip.start_file("mimetype", o).unwrap();
            std::io::Write::write_all(&mut zip, MIME_TYPE.as_bytes()).unwrap();
            zip.start_file("document.json", o).unwrap();
            let json =
                r#"{"format":"opal-studio","version":99,"canvas":{"width":1,"height":1},"next_id":1,"layers":[]}"#;
            std::io::Write::write_all(&mut zip, json.as_bytes()).unwrap();
            zip.finish().unwrap();
        }
        buf.set_position(0);
        let err = load_from(buf, path, None, Some(u64::MAX)).err().unwrap();
        assert!(err.to_string().contains("newer Opal Studio"), "{err}");
    }

    /// A zip with the given `document.json` and tile files.
    fn crafted(json: &str, tiles: &[(&str, &[u8])]) -> std::io::Cursor<Vec<u8>> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut zip = ZipWriter::new(&mut buf);
            let o = SimpleFileOptions::default();
            zip.start_file("mimetype", o).unwrap();
            std::io::Write::write_all(&mut zip, MIME_TYPE.as_bytes()).unwrap();
            zip.start_file("document.json", o).unwrap();
            std::io::Write::write_all(&mut zip, json.as_bytes()).unwrap();
            for (name, bytes) in tiles {
                zip.start_file(*name, o).unwrap();
                std::io::Write::write_all(&mut zip, bytes).unwrap();
            }
            zip.finish().unwrap();
        }
        buf.set_position(0);
        buf
    }

    fn layer_json(id: u64, object: u64) -> String {
        format!(
            r#"{{"id":{id},"name":"l","visible":true,"locked":false,"opacity":1.0,"kind":"objects","objects":[{{"id":{object},"kind":"raster","tiles":[]}}]}}"#
        )
    }

    fn doc_json(layers: &[String]) -> String {
        format!(
            r#"{{"format":"opal-studio","version":0,"canvas":{{"width":1,"height":1}},"next_id":10,"layers":[{}]}}"#,
            layers.join(",")
        )
    }

    #[test]
    fn duplicate_identifiers_are_refused() {
        let json = doc_json(&[layer_json(3, 4), layer_json(3, 5)]);
        let err = load_from(crafted(&json, &[]), Path::new("dup.opal"), None, Some(u64::MAX)).err().expect("refused");
        assert!(err.to_string().contains("more than once"), "{err}");
        let json = doc_json(&[layer_json(3, 4), layer_json(5, 4)]);
        assert!(
            load_from(crafted(&json, &[]), Path::new("dup.opal"), None, Some(u64::MAX)).is_err(),
            "a shared object id"
        );
    }

    #[test]
    fn identifiers_too_large_to_continue_from_are_refused() {
        let json = doc_json(&[layer_json(u64::MAX, 4)]);
        let err = load_from(crafted(&json, &[]), Path::new("big.opal"), None, Some(u64::MAX)).err().expect("refused");
        assert!(err.to_string().contains("identifier"), "{err}");
    }

    #[test]
    fn an_oversized_tile_entry_is_refused() {
        let json = r#"{"format":"opal-studio","version":0,"canvas":{"width":1,"height":1},"next_id":10,"layers":[{"id":1,"name":"l","visible":true,"locked":false,"opacity":1.0,"kind":"objects","objects":[{"id":2,"kind":"raster","tiles":[[0,0,0]]}]}]}"#;
        let big = vec![0u8; TILE_BYTES * 3];
        let err = load_from(crafted(json, &[("tiles/0.bin", &big)]), Path::new("bomb.opal"), None, Some(u64::MAX))
            .err()
            .expect("refused");
        assert!(err.to_string().contains("tiles/0.bin"), "{err}");
    }

    #[test]
    fn tiles_compressed_in_batches_are_stored_in_order() {
        let tiles: Vec<Arc<Tile>> = (0..23)
            .map(|i| {
                let mut t = Tile::transparent();
                t.set(i, 7, opal_core::tile::pixel_from_f32([i as f32 / 23.0, 0.5, 0.25, 1.0]));
                Arc::new(t)
            })
            .collect();
        // Batches of one part, and batches of several (parts of 8, 8 and 4).
        for at_once in [5, 20] {
            let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
            let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            write_tiles(&mut zip, &tiles, options, at_once, &Progress::default()).unwrap();
            let mut back = ZipArchive::new(Cursor::new(zip.finish().unwrap().into_inner())).unwrap();
            assert_eq!(back.len(), 23);
            for (i, t) in tiles.iter().enumerate() {
                let mut entry = back.by_index(i).unwrap();
                assert_eq!(entry.name().unwrap(), format!("tiles/{i}.bin"), "batches of {at_once}");
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes).unwrap();
                assert!(unshuffle(&bytes) == **t, "tile {i}, batches of {at_once}");
            }
        }
    }

    #[test]
    fn color_samplers_are_kept_in_a_version_5_file_and_read_back() {
        let dir = std::env::temp_dir().join(format!("opal-samplers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pinned.opal");
        let doc = Document::new(30, 20);
        let ids = IdGen::default();
        let pinned = vec![Pinned { at: [3, 4], shown: "lab".into() }, Pinned { at: [-5, 99], shown: "hex".into() }];
        save(&doc, &ids, &pinned, &path, &Progress::default()).unwrap();
        assert_eq!(document_json(&path)["version"], serde_json::json!(5));
        assert_eq!(load(&path, None).unwrap().samplers, pinned);
        // None: not written, and an older version.
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        assert!(load(&path, None).unwrap().samplers.is_empty());
        // Out of range (a damaged file's, or one carried far off): left out, the image opened.
        for far in [i64::MAX, i64::MIN] {
            let kept = [Pinned { at: [far, 0], shown: "srgb".into() }, Pinned { at: [1, 2], shown: "hex".into() }];
            save(&doc, &ids, &kept, &path, &Progress::default()).unwrap();
            assert_eq!(load(&path, None).unwrap().samplers, kept[1..], "{far} read");
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
