//! The native `.opal` format, version 10 (see [`FORMAT_VERSION`]: each file is written as the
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
//!
//! Version 0 had only pixel objects, called `raster`, without offsets, and a canvas
//! without a position; it is still read.
//!
//! A tile file is the tile's 256×256 pixels × 4 channels of little-endian half floats,
//! **byte-shuffled**: all the low bytes first, then all the high bytes. The high bytes
//! (sign, exponent, top of the mantissa) of neighboring values are similar, so grouping them
//! lets deflate compress photos far better.

use crate::memory::{Free, Need};
use crate::{IoError, Progress, write_all, write_atomically};
use opal_core::document::{
    Canvas, Document, IdGen, ImageObject, KeptSelection, Layer, LayerContent, LayerId, Metadata, Object, ObjectId,
    ObjectKind, PixelObject, Placement, SavedSelection,
};
use opal_core::geom::{Affine, IRect};
use opal_core::mask::Mask;
use opal_core::modify::Falloff;
use opal_core::raster::RasterImage;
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
/// `wand`); version 10, what is selected (`selected`): each which the versions before cannot
/// read.
pub const FORMAT_VERSION: u32 = 10;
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
    selected: Option<FileSelected>,
    /// Which metadata it holds. Older files have none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    metadata: Option<FileMetadata>,
    /// The color samplers pinned on it. Older files have none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    samplers: Vec<Pinned>,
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

/// A selection saved in the image: its name; its steps, in the form the API's `selection`
/// query tells them but in document coordinates (a mask step's mask by its number, `mask`);
/// the number of the mask they come to, and of the one the steps but the last come to, if it
/// is kept (`before`); and how the image has changed since (`[a, b, c, d, e, f]`), if it has.
#[derive(Serialize, Deserialize)]
struct FileSelection {
    name: String,
    steps: Vec<serde_json::Value>,
    mask: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    before: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    since: Option<[f64; 6]>,
}

/// What is selected, kept as a saved selection is ([`FileSelection`]) but without a name, or a
/// change since: what is selected is carried as the image changes, not once brought back.
#[derive(Serialize, Deserialize)]
struct FileSelected {
    steps: Vec<serde_json::Value>,
    mask: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    before: Option<usize>,
}

/// The numbers of the masks a selection the file keeps names (its `steps`, the `mask` they
/// come to, and the one they but the last come to, if kept, `before`): its own, the one
/// before its last step, and its mask steps'.
fn masks_named(steps: &[serde_json::Value], mask: usize, before: Option<usize>) -> impl Iterator<Item = u64> + '_ {
    let steps = steps.iter().filter_map(|v| v.get("mask").and_then(serde_json::Value::as_u64));
    [mask as u64].into_iter().chain(before.map(|b| b as u64)).chain(steps)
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

/// Saves `doc` with the identifier generator's state to `path` (atomically), telling
/// `progress` how far it has got in tiles written, and stopping if it is cancelled.
pub fn save(doc: &Document, ids: &IdGen, pinned: &[Pinned], path: &Path, progress: &Progress) -> Result<(), IoError> {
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
    let selected = doc.selection.as_ref().map(|s| {
        let (steps, mask, before) = file_steps(s, &mut mask_numbers, &mut masks);
        FileSelected { steps, mask, before }
    });
    let m = &doc.metadata;
    let metadata = (!m.is_empty()).then(|| FileMetadata {
        exif: m.exif.is_some(),
        xmp: m.xmp.is_some(),
        iptc: m.iptc.is_some(),
        iptc_changed: m.iptc_changed,
    });
    // A file holds nothing a version before it did not, and is written as that version: the
    // versions before what it holds open it.
    let saved_step = |is: &dyn Fn(&Step) -> bool| doc.saved.iter().any(|s| s.kept.selection.steps().iter().any(is));
    let version = if selected.is_some() {
        FORMAT_VERSION
    } else if saved_step(&|s| matches!(s, Step::Mask { of: MaskOf::Wand, .. })) {
        9
    } else if saved_step(&|s| matches!(s, Step::Mask { of: MaskOf::Object, .. })) {
        8
    } else if saved_step(&|s| matches!(s, Step::Mask { of: MaskOf::Subject, .. })) {
        7
    } else if saved_step(&|s| matches!(s, Step::Feather { falloff: Falloff::Custom(_), .. })) {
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
    let file = FileDoc {
        format: "opal-studio".into(),
        version,
        canvas: doc.canvas,
        resolution: doc.resolution,
        next_id: ids.peek(),
        layers,
        selections,
        selected,
        metadata,
        samplers: pinned.to_vec(),
    };
    // Compact: pretty, each number of a million tile places would take a line of its own.
    let json = serde_json::to_vec(&file).expect("the document serializes");
    progress.begin(tiles.len() as u64);

    write_atomically(path, Some(progress), |out| {
        let zip_err = |e: zip::result::ZipError| IoError::io(path, std::io::Error::other(e));
        let mut zip = ZipWriter::new(out);
        let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        let deflated =
            SimpleFileOptions::default().compression_method(CompressionMethod::Deflated).compression_level(Some(3));
        zip.start_file("mimetype", stored).map_err(zip_err)?;
        write_all(&mut zip, MIME_TYPE.as_bytes(), path)?;
        zip.start_file("document.json", deflated).map_err(zip_err)?;
        write_all(&mut zip, &json, path)?;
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
        zip.finish().map_err(zip_err)?;
        Ok(())
    })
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
    let (steps, mask, before) = file_steps(&saved.kept.selection, numbers, masks);
    let m = saved.kept.since;
    let since = (m != Affine::IDENTITY).then_some([m.a, m.b, m.c, m.d, m.e, m.f]);
    FileSelection { name: saved.name.clone(), steps, mask, before, since }
}

/// Selection `s` as the file keeps it: its steps (a mask step naming its mask's number), the
/// number of the mask they come to, and of the one they but the last come to, if `s` keeps
/// it; each mask numbered among `masks` by where it is (`numbers`), so that one shared is
/// written once.
fn file_steps(
    s: &Selection,
    numbers: &mut HashMap<*const Mask, usize>,
    masks: &mut Vec<Arc<Mask>>,
) -> (Vec<serde_json::Value>, usize, Option<usize>) {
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
    (steps, number(s.mask()), s.kept_before().map(&mut number))
}

/// The bytes each mask the selections a file keeps name (those `saved`, and what is
/// `selected`) takes, as `zip` says (each once): what opening counts before reading them, and
/// the most each may be read as.
fn mask_sizes<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    saved: &[FileSelection],
    selected: Option<&FileSelected>,
    path: &Path,
) -> Result<HashMap<u64, usize>, IoError> {
    let mut sizes = HashMap::new();
    let saved = saved.iter().flat_map(|s| masks_named(&s.steps, s.mask, s.before));
    let selected = selected.into_iter().flat_map(|s| masks_named(&s.steps, s.mask, s.before));
    for n in saved.chain(selected) {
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
        if SavedSelection::name_of(&s.name).is_none() || out.iter().any(|o| o.named(&s.name)) {
            return Err(bad(format!("a saved selection's name, {:?}, is empty or given twice", s.name)));
        }
        let whose = format!("{:?}", s.name);
        let since = match s.since {
            None => Affine::IDENTITY,
            Some([a, b, c, d, e, f]) => {
                let m = Affine { a, b, c, d, e, f };
                // As far as an image's placing may go: what the editor's changes stay within.
                if !ImageObject::transform_ok(&m) {
                    return Err(bad(format!("{whose}: what has changed since is past what the editor makes")));
                }
                m
            }
        };
        let selection = Arc::new(read_steps(zip, s.steps, s.mask, s.before, masks, &whose, path)?);
        out.push(SavedSelection { name: s.name, kept: KeptSelection { selection, since } });
    }
    Ok(out)
}

/// The selection a file keeps as `steps`, the number of the `mask` they come to, and of the
/// one they but the last come to, if kept (`before`), its masks read from `zip` through
/// `masks`; or why it is not, `whose` (a saved selection's name, quoted, or what is selected)
/// saying which it is: a step the editor does not know or would not make, a mask missing or
/// damaged.
fn read_steps<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    steps: Vec<serde_json::Value>,
    mask: usize,
    before: Option<usize>,
    masks: &mut FileMasks,
    whose: &str,
    path: &Path,
) -> Result<Selection, IoError> {
    let bad = |message: String| IoError::Format { path: path.to_owned(), message };
    let mut read = Vec::with_capacity(steps.len());
    for v in steps {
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
    let before = before.map(|b| masks.get(zip, b)).transpose()?;
    Ok(Selection::kept(read, masks.get(zip, mask)?, before))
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
}

/// Loads an `.opal` file; refused before its tiles are read if they would need more memory
/// than `free` (if known) allows.
pub fn load(path: &Path, free: Option<Free>) -> Result<Loaded, IoError> {
    let file = std::fs::File::open(path).map_err(|e| IoError::io(path, e))?;
    load_from(std::io::BufReader::new(file), path, free)
}

/// Loads an `.opal` file from a reader; `path` is used only in messages.
pub fn load_from(reader: impl Read + Seek, path: &Path, free: Option<Free>) -> Result<Loaded, IoError> {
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
    let c = &file.canvas;
    let near = |v: i64| (-MAX_COORD..=MAX_COORD).contains(&v);
    if !near(c.x) || !near(c.y) || c.width == 0 || c.height == 0 {
        return Err(bad(format!("the canvas is {}×{} at ({}, {}), out of range", c.width, c.height, c.x, c.y)));
    }
    if !opal_core::units::valid_ppi(file.resolution) {
        return Err(bad(format!("the resolution {} is out of range", file.resolution)));
    }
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

    // Read every tile the document references, once each.
    let mut wanted: Vec<usize> = Vec::new();
    collect_tile_numbers(&file.layers, &mut wanted);
    let places = wanted.len() as u64;
    wanted.sort_unstable();
    wanted.dedup();
    // Each as stored: at 8 bits, or as working pixels.
    let stored: Vec<(usize, String, usize, bool)> = wanted
        .into_iter()
        .map(|n| {
            let at_8 = format!("tiles/{n}.srgb8");
            if zip.index_for_name(&at_8).is_some() {
                (n, at_8, SRGB8_BYTES, true)
            } else {
                (n, format!("tiles/{n}.bin"), TILE_BYTES, false)
            }
        })
        .collect();
    // Refused before any is read if they would need more than is free: the tiles, which
    // may go to disk as they are made; and in one go each place one goes (as read, and as an
    // entry in its image) and the batch being read.
    let tiles: u64 = stored.iter().map(|s| s.2 as u64).sum();
    let batch = stored.chunks(BATCH).map(|b| b.iter().map(|s| s.2 as u64).sum()).max().unwrap_or(0);
    // The masks of the saved selections and of what is selected: as read, and as made of
    // what is read, at once.
    let mask_sizes = mask_sizes(&mut zip, &file.selections, file.selected.as_ref(), path)?;
    let masks = all_bytes(&mask_sizes);
    let need = Need {
        at_once: places.saturating_mul(24 + 64).saturating_add(batch).saturating_add(masks.saturating_mul(2)),
        tiles,
    };
    if let Some(free) = free {
        free.check(need).map_err(|short| IoError::TooLarge { path: path.to_owned(), short })?;
    }
    let _hold = free.map(|f| f.hold(need.at_once));
    // Read a batch at a time, each made into tiles in parallel: the bytes read are held a
    // batch at a time, and the tiles made can go to disk as they come.
    let mut tiles: HashMap<usize, Arc<Tile>> = HashMap::with_capacity(stored.len());
    for batch in stored.chunks(BATCH) {
        let mut raw = Vec::with_capacity(batch.len());
        for (n, name, size, srgb8) in batch {
            let bytes = read_entry(&mut zip, name, *size, path)?;
            if bytes.len() != *size {
                return Err(bad(format!("{name} has {} bytes, not {size}", bytes.len())));
            }
            raw.push((*n, *srgb8, bytes));
        }
        let made: Vec<(usize, Arc<Tile>)> = raw
            .into_par_iter()
            .map(|(n, srgb8, bytes)| (n, Arc::new(if srgb8 { from_planes(&bytes) } else { unshuffle(&bytes) })))
            .collect();
        tiles.extend(made);
    }

    let mut layers = Vec::with_capacity(file.layers.len());
    for l in file.layers {
        layers.push(Arc::new(build_layer(l, &tiles, path)?));
    }
    // The selections saved in it, and what was selected.
    let mut masks = FileMasks { sizes: &mask_sizes, read: HashMap::new(), path };
    let saved = read_selections(&mut zip, file.selections, &mut masks, path)?;
    let selection = match file.selected {
        Some(s) => {
            let s = read_steps(&mut zip, s.steps, s.mask, s.before, &mut masks, "what is selected", path)?;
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
    Ok(Loaded { doc, ids, samplers })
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
                    FileObjectKind::Pixels { offset, .. } => {
                        if offset.iter().any(|v| v.abs() > MAX_COORD) {
                            return Err(bad(format!("object {} has offset {offset:?}, out of range", o.id.0)));
                        }
                        ObjectKind::Pixels(PixelObject { image, offset })
                    }
                    FileObjectKind::Image { frame, transform, sampling, .. } => {
                        check_image(&frame, &transform, &sampling)
                            .map_err(|m| bad(format!("object {}: {m}", o.id.0)))?;
                        ObjectKind::Image(ImageObject { image, frame, transform, sampling })
                    }
                };
                out.push(Object { id: o.id, kind });
            }
            LayerContent::Objects(out)
        }
    };
    if !(0.0..=1.0).contains(&l.opacity) {
        return Err(bad(format!("layer {:?} has opacity {}", l.name, l.opacity)));
    }
    if let Some(p) = &l.placed {
        p.check().map_err(|m| bad(format!("layer {:?}'s placement is not usable: {m}", l.name)))?;
    }
    let (id, name, visible, locked, opacity, placed) = (l.id, l.name, l.visible, l.locked, l.opacity, l.placed);
    Ok(Layer { id, name, visible, locked, opacity, content, placed })
}

/// Why an image object's placement is unusable, if it is.
fn check_image(frame: &IRect, m: &Affine, sampling: &Sampling) -> Result<(), String> {
    let coords = [frame.x0, frame.y0, frame.x1, frame.y1];
    if frame.is_empty() || coords.iter().any(|v| v.abs() > MAX_COORD) {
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
        let mut zip = ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let mut json = String::new();
        zip.by_name("document.json").unwrap().read_to_string(&mut json).unwrap();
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
            if name == "document.json" {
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
        load_from(out, Path::new("rewritten.opal"), None)
    }

    /// The format version the file at `path` was written as.
    fn version_of(path: &Path) -> serde_json::Value {
        let mut zip = ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let mut json = String::new();
        zip.by_name("document.json").unwrap().read_to_string(&mut json).unwrap();
        serde_json::from_str::<serde_json::Value>(&json).unwrap()["version"].clone()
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
        assert_eq!(version_of(&path), serde_json::json!(10));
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

        // Damaged or hostile, refused as a saved selection is, saying which it is.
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
        // A mask whose bytes are not one.
        let damaged = refused(&|_| {}, &[("masks/0.bin", b"not a mask")]);
        assert!(damaged.contains("masks/0.bin"), "{damaged}");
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
        assert_eq!(version_of(&path), serde_json::json!(9));
        assert!(load(&path, None).unwrap().doc.selection.is_none());
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn what_is_selected_has_its_masks_counted_against_memory() {
        // About 8 MB of levels (see the test of saved selections), selected only.
        let (mut doc, ids) = sample();
        let px: Vec<_> = (0..2048 * 2048)
            .map(|i| pixel_from_f32([1.0, 1.0, 1.0, ((i % 2048 + i / 2048) % 1024) as f32 / 1023.0]))
            .collect();
        let mask = Arc::new(Mask::of_opacity(&RasterImage::from_pixels(2048, 2048, &px)));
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
        let file = {
            let mut zip = ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
            let mut json = String::new();
            zip.by_name("document.json").unwrap().read_to_string(&mut json).unwrap();
            serde_json::from_str::<serde_json::Value>(&json).unwrap()
        };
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
        let version = {
            let mut zip = ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
            let mut json = String::new();
            zip.by_name("document.json").unwrap().read_to_string(&mut json).unwrap();
            serde_json::from_str::<serde_json::Value>(&json).unwrap()["version"].clone()
        };
        let loaded = load(&path, None);
        std::fs::remove_file(&path).ok();
        assert_eq!(version, serde_json::json!(7));
        assert_eq!(*loaded.unwrap().doc.saved[0].kept.selection, subject);
        // An object pointed at, beside it: version 8.
        let found = subject.mask().clone();
        let object = Selection::new(Step::Mask { mask: found, combine: Combine::Replace, of: MaskOf::Object });
        doc.saved.push(SavedSelection { name: "Ball".into(), kept: KeptSelection::new(Arc::new(object.clone())) });
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        let version = {
            let mut zip = ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
            let mut json = String::new();
            zip.by_name("document.json").unwrap().read_to_string(&mut json).unwrap();
            serde_json::from_str::<serde_json::Value>(&json).unwrap()["version"].clone()
        };
        let loaded = load(&path, None);
        std::fs::remove_file(&path).ok();
        assert_eq!(version, serde_json::json!(8));
        assert_eq!(*loaded.unwrap().doc.saved[1].kept.selection, object);
        // Pixels alike in colour, beside them: version 9.
        let found = subject.mask().clone();
        let wand = Selection::new(Step::Mask { mask: found, combine: Combine::Replace, of: MaskOf::Wand });
        doc.saved.push(SavedSelection { name: "Sky".into(), kept: KeptSelection::new(Arc::new(wand.clone())) });
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        let version = {
            let mut zip = ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap();
            let mut json = String::new();
            zip.by_name("document.json").unwrap().read_to_string(&mut json).unwrap();
            serde_json::from_str::<serde_json::Value>(&json).unwrap()["version"].clone()
        };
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
        let version = |path: &Path| {
            let mut zip = ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
            let mut json = String::new();
            zip.by_name("document.json").unwrap().read_to_string(&mut json).unwrap();
            serde_json::from_str::<serde_json::Value>(&json).unwrap()["version"].clone()
        };
        assert_eq!(version(&path), serde_json::json!(2));
        // A saved selection of a layer's opacity: about 8 MB of levels, counted (as
        // read, and as made) against what memory is free, as the tiles are.
        // (Rising along both ways, each tile keeps a level a pixel: 64 tiles of 128 KB.)
        let px: Vec<_> = (0..2048 * 2048)
            .map(|i| pixel_from_f32([1.0, 1.0, 1.0, ((i % 2048 + i / 2048) % 1024) as f32 / 1023.0]))
            .collect();
        let mask = Arc::new(Mask::of_opacity(&RasterImage::from_pixels(2048, 2048, &px)));
        doc.saved = vec![SavedSelection {
            name: "Rising".into(),
            kept: KeptSelection::new(Arc::new(Selection::new(Step::Mask {
                mask,
                combine: opal_core::mask::Combine::Replace,
                of: opal_core::selection::MaskOf::LayerPixels,
            }))),
        }];
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        assert_eq!(version(&path), serde_json::json!(3));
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
        assert!(load_from(crafted(&ok, &[]), Path::new("ok.opal"), None).is_ok());
        // The last stretches by a million one way and squashes by far more the other.
        for bad in ["[0,0,0,0,0,0]", "[1e300,0,0,1,0,0]", "[1,0,0,1,1e30,0]", "[1,2,2,4,0,0]", "[1e6,0,0,2e-18,0,0]"] {
            let err = load_from(crafted(&doc(object(bad)), &[]), Path::new("bad.opal"), None).err();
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
        let d = load_from(crafted(&old, &[]), Path::new("old.opal"), None).unwrap().doc;
        assert_eq!(d.resolution, opal_core::units::DEFAULT_PPI);
        for bad in ["0", "-72", "1e7"] {
            let json = old.replace(r#""next_id""#, &format!(r#""resolution":{bad},"next_id""#));
            let err = load_from(crafted(&json, &[]), Path::new("bad.opal"), None).err();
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
        let err = load_from(std::io::Cursor::new(b"not a zip".to_vec()), path, None).err().unwrap();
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
        let err = load_from(buf, path, None).err().unwrap();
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
        let err = load_from(crafted(&json, &[]), Path::new("dup.opal"), None).err().expect("refused");
        assert!(err.to_string().contains("more than once"), "{err}");
        let json = doc_json(&[layer_json(3, 4), layer_json(5, 4)]);
        assert!(load_from(crafted(&json, &[]), Path::new("dup.opal"), None).is_err(), "a shared object id");
    }

    #[test]
    fn identifiers_too_large_to_continue_from_are_refused() {
        let json = doc_json(&[layer_json(u64::MAX, 4)]);
        let err = load_from(crafted(&json, &[]), Path::new("big.opal"), None).err().expect("refused");
        assert!(err.to_string().contains("identifier"), "{err}");
    }

    #[test]
    fn an_oversized_tile_entry_is_refused() {
        let json = r#"{"format":"opal-studio","version":0,"canvas":{"width":1,"height":1},"next_id":10,"layers":[{"id":1,"name":"l","visible":true,"locked":false,"opacity":1.0,"kind":"objects","objects":[{"id":2,"kind":"raster","tiles":[[0,0,0]]}]}]}"#;
        let big = vec![0u8; TILE_BYTES * 3];
        let err =
            load_from(crafted(json, &[("tiles/0.bin", &big)]), Path::new("bomb.opal"), None).err().expect("refused");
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
        let file = read_entry(
            &mut ZipArchive::new(std::fs::File::open(&path).unwrap()).unwrap(),
            "document.json",
            MAX_JSON,
            &path,
        )
        .unwrap();
        assert_eq!(serde_json::from_slice::<serde_json::Value>(&file).unwrap()["version"], serde_json::json!(5));
        assert_eq!(load(&path, None).unwrap().samplers, pinned);
        // None: not written, and an older version.
        save(&doc, &ids, &[], &path, &Progress::default()).unwrap();
        assert!(load(&path, None).unwrap().samplers.is_empty());
        // Out of range: refused.
        // Out of range (a damaged file's, or one carried far off): left out, the image opened.
        for far in [i64::MAX, i64::MIN] {
            let kept = [Pinned { at: [far, 0], shown: "srgb".into() }, Pinned { at: [1, 2], shown: "hex".into() }];
            save(&doc, &ids, &kept, &path, &Progress::default()).unwrap();
            assert_eq!(load(&path, None).unwrap().samplers, kept[1..], "{far} read");
        }
        std::fs::remove_dir_all(&dir).ok();
    }
}
