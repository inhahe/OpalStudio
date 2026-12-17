//! The parameterized forms of the registry's commands, and the queries beside them: what
//! scripts and assistants call (see design.md, *Scripting*). The API's documentation, its
//! Python stubs and the MCP tools are generated from [`methods`], so they cannot drift from
//! what [`AppState::call_from`] accepts.
//!
//! A command called this way does what it does from the interface, but with its parameters
//! given instead of asked for: nothing opens a dialog, and what would have been told in one
//! comes back with the reply (an error as the call's failure, anything else as a note).

use crate::commands::{Cmd, availability};
use crate::dialogs::MAX_SIDE;
use crate::doc::DocId;
use crate::image_ops::{ResizeCanvas, ResizeImage, RotateBy, Turn};
use crate::state::{AppState, Background, MessageKind, NewImage};
use crate::writer::Then;
use eframe::egui;
use opal_core::document::{BoxNumber, Layer, LayerContent, LayerId, ObjectKind};
use opal_core::expr::{Expr, Own, Scope, Want};
use opal_core::geom::IRect;
use opal_core::raster::RasterImage;
use opal_core::tile::Pixel;
use opal_core::units::{DEFAULT_PPI, MAX_PPI, MIN_PPI, Unit, parse_length};
use opal_io::image_files::ExportSize;
use opal_io::metadata::Keep;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// What a parameter takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Bool,
    /// A whole number, or an expression that comes to one.
    Int {
        min: i64,
        max: i64,
    },
    /// A number, or an expression that comes to one.
    Number {
        min: f64,
        max: f64,
    },
    /// A length: a number in the call's `unit` (pixels unless it says), or an expression
    /// (`opal_core::expr`: "8.5in", "Logo.right + 5mm"), worked out at the image's
    /// resolution; in pixels, from `min` to `max`.
    Length {
        min: f64,
        max: f64,
    },
    /// An angle: a number of degrees, or an expression ("90deg - angle", "1rad").
    Angle {
        min: f64,
        max: f64,
    },
    /// A whole number of pixels: a number, or an expression that comes to a number or a
    /// length (worked out in pixels, and rounded to whole ones).
    Pixels {
        min: i64,
        max: i64,
    },
    Text,
    /// A file's path.
    Path,
    /// Files' paths, one at least.
    Paths,
    /// One of these words.
    Choice(&'static [&'static str]),
    /// An image open in the editor, by id.
    Document,
    /// A layer of the image, by id.
    Layer,
    /// Layers of the image, by id.
    Layers,
    /// Points, each `[x, y]` in pixels: `min` of them at least.
    Points {
        min: usize,
    },
    /// An outline, as the `selection` query tells an outline step (see [`given_outline`]).
    Outline,
    /// A feather's falloff: one of its names, or a curve of the caller's own, as the
    /// `selection` query tells a feather's (`opal_core::modify::Falloff`).
    Falloff,
    /// Any value: one a preference takes.
    Any,
}

/// The help on a falloff given to a call, what a curve of its own is included.
const FALLOFF_HELP: &str = "\"gaussian\" (as a Gaussian blur's edge), \"linear\" (straight), or a curve of its own, \
                            {\"custom\": {\"points\": [[x, y], ...]}}: x across the falloff from its outer edge (0) to \
                            its inner (1), y how selected a pixel there is (0 to 1), joined smoothly \
                            unless \"interpolation\" says \"linear\" or \"spline\".";

/// The falloff given as `falloff` (checked: see [`Kind::Falloff`]), if one is.
fn given_falloff(args: &Args) -> Option<opal_core::modify::Falloff> {
    use serde::Deserialize;
    args.get("falloff").map(|v| opal_core::modify::Falloff::deserialize(v).expect("checked as a falloff"))
}

/// What a parameter left out stands for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Otherwise {
    /// It must be given.
    Required,
    /// This value (JSON).
    Value(&'static str),
    /// What the editor holds now, as described.
    Now(&'static str),
}

/// A parameter of a method.
#[derive(Clone, Copy, Debug)]
pub struct Param {
    pub name: &'static str,
    pub kind: Kind,
    pub help: &'static str,
    pub otherwise: Otherwise,
}

/// A method of the API: a command of the registry, or a query.
#[derive(Clone, Debug)]
pub struct Method {
    /// What it is called by (the command's name in the registry, in snake case).
    pub name: String,
    /// What it does: a command's description in the registry, and what [`api_help`] adds.
    pub help: String,
    pub params: &'static [Param],
    /// The command it carries out; `None` for a query, or a change the API alone makes.
    pub cmd: Option<Cmd>,
    /// What it is.
    pub role: Role,
}

/// What a method of the API is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Role {
    /// It changes images.
    Command,
    /// It asks about them.
    Query,
    /// It is about the caller's connection, which the server answers itself.
    Connection,
}

const SIDE: i64 = MAX_SIDE as i64;

const DOCUMENT: Param = Param {
    name: "document",
    kind: Kind::Document,
    help: "The image, by id.",
    otherwise: Otherwise::Now("the active image"),
};
const LAYERS: Param = Param {
    name: "layers",
    kind: Kind::Layers,
    help: "The layers, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those).",
    otherwise: Otherwise::Now("the selected layers"),
};
const COMBINE: Param = Param {
    name: "combine",
    kind: Kind::Choice(&opal_core::mask::Combine::NAMES),
    help: "How it combines with what is selected: in its place, added to it, taken away from it, or keeping only \
           what is in both.",
    otherwise: Otherwise::Value("\"replace\""),
};
/// How Select Subject's selection combines with what is selected: by default as the
/// window's button has it, within what is selected if anything is.
const SUBJECT_COMBINE: Param = Param {
    help: "How it combines with what is selected: in its place, added to it, taken away from it, or keeping only \
           what is in both. With intersect, the model looks only within the rectangle round what is selected, \
           which it then sees at its full input size (finer edges on a large picture), and keeps what is in both.",
    otherwise: Otherwise::Now(
        "intersect if something is selected, as Select Subject in the window looks within it; else replace",
    ),
    ..COMBINE
};
const LAYER: Param = Param {
    name: "layer",
    kind: Kind::Layer,
    help: "The layer, by id: what it acts on, which leaves the layers selected as they are (select_layers chooses those).",
    otherwise: Otherwise::Now("the active layer"),
};
/// Where a new layer goes, in place of just above the active one.
const ABOVE: Param = Param {
    name: "above",
    kind: Kind::Layer,
    help: "The layer it goes just above (above the locked group that layer is in, if it is in one), by id, rather \
           than the active one; which leaves the layers selected as they are, the new one not among them.",
    otherwise: Otherwise::Now("the active layer (the top, with none active)"),
};
/// How a color sampler shows its colour.
const SHOWN_AS: Param = Param {
    name: "shown_as",
    kind: Kind::Choice(crate::color_sampler::SHOWN_IDS),
    help: "How it shows its colour: in a colour model, or as sRGB's hex code.",
    otherwise: Otherwise::Now("the Color Sampler tool's New samplers show"),
};
/// Which of an image's color samplers.
const SAMPLER: Param = Param {
    name: "number",
    kind: Kind::Int { min: 1, max: crate::color_sampler::MOST as i64 },
    help: "Which sampler, numbered from 1, as the color_samplers query and the Info panel number them.",
    otherwise: Otherwise::Required,
};

const OVERWRITE: Param = Param {
    name: "overwrite",
    kind: Kind::Bool,
    help: "Write over a file already there (otherwise that is refused).",
    otherwise: Otherwise::Value("false"),
};

const HISTORY: Param = Param {
    name: "history",
    kind: Kind::Bool,
    help: "Keep the image's undo history in the file (the History panel's Save in file), as it then goes on to do.",
    otherwise: Otherwise::Now("the image's choice"),
};

const fn side(name: &'static str, help: &'static str, otherwise: Otherwise) -> Param {
    Param { name, kind: Kind::Pixels { min: 1, max: SIDE }, help, otherwise }
}

/// A canvas side as a length (rounded to whole pixels).
const fn length_side(name: &'static str, help: &'static str, otherwise: Otherwise) -> Param {
    Param { name, kind: Kind::Length { min: 1.0, max: SIDE as f64 }, help, otherwise }
}

const NEW_WIDTH: Param = length_side("width", "Its width.", Otherwise::Required);
const NEW_HEIGHT: Param = length_side("height", "Its height.", Otherwise::Required);
const EXPORT_WIDTH: Param =
    length_side("width", "The width written.", Otherwise::Now("the canvas's, or in proportion to the height given"));
const EXPORT_HEIGHT: Param =
    length_side("height", "The height written.", Otherwise::Now("the canvas's, or in proportion to the width given"));
const RESIZED_WIDTH: Param =
    length_side("width", "The new width.", Otherwise::Now("the canvas's, or in proportion to the height given"));
const RESIZED_HEIGHT: Param =
    length_side("height", "The new height.", Otherwise::Now("the canvas's, or in proportion to the width given"));
const CANVAS_WIDTH: Param = length_side("width", "The new width.", Otherwise::Now("the canvas's"));
const CANVAS_HEIGHT: Param = length_side("height", "The new height.", Otherwise::Now("the canvas's"));

/// The units' short names, as `unit` takes them: `opal_core`'s, in their order.
const UNIT_IDS: [&str; Unit::ALL.len()] = {
    let mut ids = [""; Unit::ALL.len()];
    let mut i = 0;
    while i < ids.len() {
        ids[i] = Unit::ALL[i].id();
        i += 1;
    }
    ids
};

const UNIT: Param = Param {
    name: "unit",
    kind: Kind::Choice(&UNIT_IDS),
    help: "What the lengths given as plain numbers are in: pixels, points, picas, inches, feet, yards, \
           millimeters, centimeters or meters, converted at the image's resolution. A length can also be \
           given as text with a unit of its own: \"8.5in\", \"21 cm\".",
    otherwise: Otherwise::Value("\"px\""),
};

const NEW_RESOLUTION: Param = Param {
    name: "resolution",
    kind: Kind::Number { min: MIN_PPI, max: MAX_PPI },
    help: "Its resolution, in pixels per inch: how large its pixels print, and what lengths in other units \
           than pixels are converted at.",
    otherwise: Otherwise::Value("72"),
};

use crate::box_fields::FAR;

const BOX_X: Param = Param {
    name: "x",
    kind: Kind::Length { min: -FAR, max: FAR },
    help: "Where the box's anchor point (its top-left corner, unless anchor says) goes, across from the point \
           from_layer and from_anchor give (the canvas's top-left corner, unless they say).",
    otherwise: Otherwise::Now("where the box is"),
};
const BOX_Y: Param = Param {
    name: "y",
    kind: Kind::Length { min: -FAR, max: FAR },
    help: "Where the box's anchor point (its top-left corner, unless anchor says) goes, down from the point \
           from_layer and from_anchor give (the canvas's top-left corner, unless they say).",
    otherwise: Otherwise::Now("where the box is"),
};
const BOX_WIDTH: Param = Param {
    name: "width",
    kind: Kind::Length { min: 0.01, max: 1e6 },
    help: "The box's width.",
    otherwise: Otherwise::Now("in proportion to the height given, or as it is"),
};
const BOX_HEIGHT: Param = Param {
    name: "height",
    kind: Kind::Length { min: 0.01, max: 1e6 },
    help: "The box's height.",
    otherwise: Otherwise::Now("in proportion to the width given, or as it is"),
};
/// A paste's or a placed file's box, which starts centered on the canvas at the image's
/// own size (see [`api_help`]).
const PASTE_X: Param = Param { otherwise: Otherwise::Now("centered on the canvas"), ..BOX_X };
const PASTE_Y: Param = Param { otherwise: Otherwise::Now("centered on the canvas"), ..BOX_Y };
const PASTE_WIDTH: Param = Param {
    otherwise: Otherwise::Now(
        "in proportion to the height given, or the image's own width, never shrunk to the canvas unless fit says",
    ),
    ..BOX_WIDTH
};
const PASTE_HEIGHT: Param = Param {
    otherwise: Otherwise::Now(
        "in proportion to the width given, or the image's own height, never shrunk to the canvas unless fit says",
    ),
    ..BOX_HEIGHT
};
const PLACE_WIDTH: Param = Param {
    otherwise: Otherwise::Now(
        "in proportion to the height given, or the file's own width (its print width, if print_size says), never \
         shrunk to the canvas unless fit says",
    ),
    ..BOX_WIDTH
};
const PLACE_HEIGHT: Param = Param {
    otherwise: Otherwise::Now(
        "in proportion to the width given, or the file's own height (its print height, if print_size says), never \
         shrunk to the canvas unless fit says",
    ),
    ..BOX_HEIGHT
};
/// A paste in place's box, which starts where its copy came from.
const IN_PLACE_X: Param = Param {
    otherwise: Otherwise::Now("where the copy came from (one made in Opal Studio), else the canvas's left edge"),
    ..BOX_X
};
const IN_PLACE_Y: Param = Param {
    otherwise: Otherwise::Now("where the copy came from (one made in Opal Studio), else the canvas's top edge"),
    ..BOX_Y
};
const BOX_ANGLE: Param = Param {
    name: "angle",
    kind: Kind::Angle { min: -360.0, max: 360.0 },
    help: "The box's angle, in degrees clockwise, about its anchor point.",
    otherwise: Otherwise::Now("as it is"),
};
const BOX_FIT: Param = Param {
    name: "fit",
    kind: Kind::Choice(&["stretch", "inside", "cover", "shrink"]),
    help: "How the box takes width and height, given both: stretch, to exactly them (along its own sides, turned \
           as it is); inside, its proportions kept, fitted as it is turned inside the rectangle they make on the \
           canvas (placed by its anchor point at x and y), centered on it; cover, its proportions kept, covering \
           that rectangle, centered on it; shrink, as inside but never enlarged (a box that fits already is only \
           centered on it). Given neither, inside, cover and shrink fit it to the canvas instead (placed so, if x \
           and y are given), as the box's Fit and Fill buttons do; stretch leaves it as it is.",
    otherwise: Otherwise::Value("\"stretch\""),
};
const BOX_ANCHOR: Param = Param {
    name: "anchor",
    kind: Kind::Choice(&ANCHOR_NAMES),
    help: "Which point of the box x and y give, and what a size or angle given scales and turns it about (a \
           rectangle given with width and height is placed by its same point).",
    otherwise: Otherwise::Value("\"top-left\""),
};
const FROM_LAYER: Param = Param {
    name: "from_layer",
    kind: Kind::Layer,
    help: "A layer x and y count from (from a point of the bounds of what it holds, as from_anchor says), \
           rather than from the canvas. Held where it is when the call begins (a layer moved counts from where \
           it was). The layers placed remember x and y counted so, plain numbers too (as they remember \
           expressions naming the image): once that layer has moved, reapply_placement puts them where they \
           say again.",
    otherwise: Otherwise::Now("the canvas"),
};
const FROM_ANCHOR: Param = Param {
    name: "from_anchor",
    kind: Kind::Choice(&ANCHOR_NAMES),
    help: "Which point of the canvas (or of from_layer) x and y count from.",
    otherwise: Otherwise::Value("\"top-left\""),
};
/// The image a paste goes into.
const PASTE_DOCUMENT: Param = Param {
    name: "document",
    kind: Kind::Document,
    help: "The image, by id.",
    otherwise: Otherwise::Now("the active image; with none open, the paste becomes a new image"),
};
const INTO_ACTIVE: Param = Param {
    name: "into_active",
    kind: Kind::Bool,
    help: "Draw it into the pixels of the active layer (a plain, unlocked one), or of the one layer names, rather \
           than onto a new layer.",
    otherwise: Otherwise::Value("false"),
};
/// The layer a paste or placed file is drawn into with into_active.
const INTO_LAYER: Param = Param {
    name: "layer",
    kind: Kind::Layer,
    help: "With into_active, the layer it is drawn into (a plain, unlocked one), by id, rather than the active one; \
           which leaves the layers selected as they are.",
    otherwise: Otherwise::Now("the active layer"),
};
/// Where the new layer of a paste or placed file goes.
const PASTE_ABOVE: Param = Param {
    help: "Unless into_active, the layer the new one goes just above (above the locked group that layer is in, if \
           it is in one), by id, rather than the active one; which leaves the layers selected as they are, the new \
           one not among them.",
    ..ABOVE
};

/// Where Resize Canvas puts the old canvas in the new, by name, row by row: the one at `i` is
/// at `[i % 3, i / 3]` (left, center, right; top, middle, bottom).
const ANCHOR_NAMES: [&str; 9] = {
    let mut ids = [""; 9];
    let mut i = 0;
    while i < ids.len() {
        ids[i] = crate::box_fields::POINTS[i].0;
        i += 1;
    }
    ids
};

/// A margin Resize Canvas adds on one side (`side`).
const fn margin(side: &'static str) -> Param {
    Param {
        name: side,
        kind: Kind::Length { min: -(SIDE as f64), max: SIDE as f64 },
        help: "How much to add on that side, rather than give a new size (a negative length cuts it).",
        otherwise: Otherwise::Now("none: the width and height say"),
    }
}

const LEFT: Param = margin("left");
const TOP: Param = margin("top");
const RIGHT: Param = margin("right");
const BOTTOM: Param = margin("bottom");

/// The parameters of command `cmd`, or `None` for one of the interface alone (the view,
/// the panels, the windows). Those that open the transform box take where to put it, and
/// apply it.
pub fn params(cmd: Cmd) -> Option<&'static [Param]> {
    use Cmd::*;
    Some(match cmd {
        New => &[
            NEW_WIDTH,
            NEW_HEIGHT,
            NEW_RESOLUTION,
            UNIT,
            Param {
                name: "background",
                kind: Kind::Choice(&["white", "transparent"]),
                help: "What it starts filled with.",
                otherwise: Otherwise::Value("\"white\""),
            },
        ],
        Open => &[Param {
            name: "path",
            kind: Kind::Path,
            help: "The file, by its absolute path: an Opal Studio file, a PNG or a JPEG.",
            otherwise: Otherwise::Required,
        }],
        OpenAsLayers => &[
            Param {
                name: "paths",
                kind: Kind::Paths,
                help: "The files, PNG or JPEG, by their absolute paths, the first the lowest layer: into the \
                       active image, or a new one if none is open.",
                otherwise: Otherwise::Required,
            },
            Param {
                help: "The layer they go just above (above the locked group that layer is in, if it is in one), \
                       by id, rather than the active one, in the active image; which leaves the layers selected as \
                       they are, the new ones not among them.",
                ..ABOVE
            },
        ],
        Save => &[DOCUMENT, HISTORY],
        SaveAs => &[
            DOCUMENT,
            Param {
                name: "path",
                kind: Kind::Path,
                help: "Where: an Opal Studio file (.opal is added unless it is there), by its absolute path; \
                       not the file of another image open.",
                otherwise: Otherwise::Required,
            },
            OVERWRITE,
            HISTORY,
        ],
        Export => &[
            DOCUMENT,
            Param {
                name: "path",
                kind: Kind::Path,
                help: "Where: a .png, .jpg or .jpeg file (whose extension chooses the format), by its absolute path.",
                otherwise: Otherwise::Required,
            },
            EXPORT_WIDTH,
            EXPORT_HEIGHT,
            UNIT,
            OVERWRITE,
            Param {
                name: "sixteen_bit",
                kind: Kind::Bool,
                help: "For a PNG: 16 bits a channel rather than 8.",
                otherwise: Otherwise::Now("the preference"),
            },
            Param {
                name: "quality",
                kind: Kind::Int { min: 1, max: 100 },
                help: "For a JPEG: its quality.",
                otherwise: Otherwise::Now("the preference"),
            },
            Param {
                name: "metadata",
                kind: Kind::Choice(&["all", "no place", "copyright", "none"]),
                help: "What of the image's metadata (the EXIF, IPTC and XMP its file had) goes into the file: \
                       all; all but where it was taken and serial numbers; only who made it, its copyright and \
                       how to reach them; or none.",
                otherwise: Otherwise::Now("the preference"),
            },
        ],
        Close => &[
            DOCUMENT,
            Param {
                name: "discard",
                kind: Kind::Bool,
                help: "Close it even with unsaved changes, losing them.",
                otherwise: Otherwise::Value("false"),
            },
        ],
        Defringe => &[
            DOCUMENT,
            LAYERS,
            Param {
                name: "width",
                kind: Kind::Int { min: 1, max: 200 },
                help: "How close to transparency (in pixels, diagonals one) an edge pixel is to be given the \
                       colour of those further in.",
                otherwise: Otherwise::Value("1"),
            },
        ],
        RemoveBlackMatte | RemoveWhiteMatte => &[DOCUMENT, LAYERS],
        Straighten => &[
            DOCUMENT,
            Param {
                name: "crop",
                kind: Kind::Bool,
                help: "Crop the turned image to the largest rectangle of its shape within what was there; false \
                       grows the canvas to hold all of it.",
                otherwise: Otherwise::Now("the Measure tool's Crop when straightening"),
            },
        ],
        StraightenLayers => &[DOCUMENT, LAYERS],
        ClearMeasurement | ClearColorSamplers => &[DOCUMENT],
        ResetColors | SwapColors => &[],
        FillPrimary | FillSecondary => &[DOCUMENT, LAYER],
        Trim => &[
            DOCUMENT,
            Param {
                name: "based_on",
                kind: Kind::Choice(&["transparent", "top_left", "bottom_right"]),
                help: "What the border is: transparent pixels, or the colour of the top-left or bottom-right \
                       pixel.",
                otherwise: Otherwise::Value("\"transparent\""),
            },
            Param {
                name: "tolerance",
                kind: Kind::Number { min: 0.0, max: 255.0 },
                help: "How far a pixel may differ from the border and be border still: the largest difference \
                       of a channel (alpha included), from 0 to 255, in 8-bit sRGB terms.",
                otherwise: Otherwise::Value("0"),
            },
            Param { name: "top", kind: Kind::Bool, help: "Trim the top.", otherwise: Otherwise::Value("true") },
            Param { name: "bottom", kind: Kind::Bool, help: "Trim the bottom.", otherwise: Otherwise::Value("true") },
            Param { name: "left", kind: Kind::Bool, help: "Trim the left.", otherwise: Otherwise::Value("true") },
            Param { name: "right", kind: Kind::Bool, help: "Trim the right.", otherwise: Otherwise::Value("true") },
        ],
        Copy => &[DOCUMENT, LAYERS],
        StampVisible => &[
            DOCUMENT,
            Param {
                help: "The layer the stamp goes above, by id, rather than the active one: just above it, or above \
                       the outermost group holding it (the stamp goes in no group); which leaves the layers \
                       selected as they are, the stamp not among them.",
                ..ABOVE
            },
        ],
        Undo | Redo | CopyMerged | MergeVisible | Flatten | CropToContent | RevealAll | RotateCw | RotateCcw
        | Rotate180 | FlipHorizontal | FlipVertical | ReapplyAllPlacements | SelectAll | Deselect | Reselect
        | InvertSelection | CropToSelection => &[DOCUMENT],
        SelectLayerPixels => &[DOCUMENT, LAYER, COMBINE],
        SelectSubject => &[DOCUMENT, SUBJECT_COMBINE],
        Clear | Cut => &[DOCUMENT, LAYERS],
        GrowSelection => &[
            DOCUMENT,
            Param {
                name: "by",
                kind: Kind::Length { min: -opal_core::modify::MAX_DISTANCE, max: opal_core::modify::MAX_DISTANCE },
                help: "How far the outline moves out; less than 0, in.",
                otherwise: Otherwise::Required,
            },
            Param {
                name: "corners",
                kind: Kind::Choice(&opal_core::modify::Reach::NAMES),
                help: "How its corners grow: round, square, or to a point as a diamond's.",
                otherwise: Otherwise::Value("\"round\""),
            },
            UNIT,
        ],
        SmoothSelection => &[
            DOCUMENT,
            Param {
                name: "radius",
                kind: Kind::Length { min: 0.0, max: opal_core::modify::MAX_DISTANCE },
                help: "Pinholes, notches, specks and spurs narrower than twice it go, and corners round to it.",
                otherwise: Otherwise::Required,
            },
            UNIT,
        ],
        BorderSelection => &[
            DOCUMENT,
            Param {
                name: "width",
                kind: Kind::Length { min: 0.0, max: opal_core::modify::MAX_DISTANCE },
                help: "How wide the band along the outline is.",
                otherwise: Otherwise::Required,
            },
            Param {
                name: "side",
                kind: Kind::Choice(&opal_core::modify::Side::NAMES),
                help: "Where the band lies: inside the outline, outside it, or half each way.",
                otherwise: Otherwise::Value("\"centered\""),
            },
            UNIT,
        ],
        FeatherSelection => &[
            DOCUMENT,
            Param {
                name: "width",
                kind: Kind::Length { min: 0.0, max: opal_core::modify::MAX_DISTANCE },
                help: "How wide the falloff from fully selected to not at all is.",
                otherwise: Otherwise::Required,
            },
            Param {
                name: "side",
                kind: Kind::Choice(&opal_core::modify::Side::NAMES),
                help: "Where the falloff lies: inside the outline, outside it, or half each way.",
                otherwise: Otherwise::Value("\"centered\""),
            },
            Param {
                name: "falloff",
                kind: Kind::Falloff,
                help: FALLOFF_HELP,
                otherwise: Otherwise::Value("\"gaussian\""),
            },
            UNIT,
        ],
        NewLayer | NewGroup => &[
            DOCUMENT,
            Param { name: "name", kind: Kind::Text, help: "Its name.", otherwise: Otherwise::Now("a numbered one") },
            ABOVE,
        ],
        Duplicate | LayerViaCopy | LayerViaCut | GroupLayers | DeleteLayer | MergeSelected | Rasterize
        | BringToFront | SendToBack | ReverseLayers | TransformAgain | TransformAgainCopy => &[DOCUMENT, LAYERS],
        SelectAllLayers | DeselectLayers => &[DOCUMENT],
        MoveUp | MoveDown | MergeDown | MergeGroup | ReapplyPlacement => &[DOCUMENT, LAYER],
        AlignLeft
        | AlignHorizontalCenters
        | AlignRight
        | AlignTop
        | AlignVerticalCenters
        | AlignBottom
        | DistributeHorizontalCenters
        | DistributeVerticalCenters
        | DistributeHorizontalSpace
        | DistributeVerticalSpace => &[
            DOCUMENT,
            Param {
                name: "layers",
                kind: Kind::Layers,
                help: "The layers, by id, the first the key they line up to with `to` key: what it acts on, which \
                       leaves the layers the user has selected as they are.",
                otherwise: Otherwise::Now("the selected layers, the active one the key"),
            },
            Param {
                name: "to",
                kind: Kind::Choice(&crate::arrange::To::NAMES),
                help: "What they line up with, or spread across: the box round them (aligning one, the canvas; \
                       distributing, among themselves, the outermost two staying), the canvas, the box round \
                       what is selected, or the active layer (the first given), which stays.",
                otherwise: Otherwise::Value("\"layers\""),
            },
        ],
        ResizeImage => &[
            DOCUMENT,
            RESIZED_WIDTH,
            RESIZED_HEIGHT,
            Param {
                name: "resolution",
                kind: Kind::Number { min: MIN_PPI, max: MAX_PPI },
                help: "The new resolution, in pixels per inch, which lengths in other units than pixels are \
                       converted at. Given without a size, it changes no pixels: only how large they print.",
                otherwise: Otherwise::Now("the image's"),
            },
            UNIT,
            Param {
                name: "resample",
                kind: Kind::Bool,
                help: "Resample the pixel layers now (smaller, but enlarging again later cannot bring \
                       their detail back), rather than keep their pixels and draw them at the new size.",
                otherwise: Otherwise::Now("the preference"),
            },
        ],
        ResizeCanvas => &[
            DOCUMENT,
            CANVAS_WIDTH,
            CANVAS_HEIGHT,
            Param {
                name: "anchor",
                kind: Kind::Choice(&ANCHOR_NAMES),
                help: "Where the old canvas sits in the new.",
                otherwise: Otherwise::Now("the center"),
            },
            LEFT,
            TOP,
            RIGHT,
            BOTTOM,
            UNIT,
        ],
        RotateBy => &[
            DOCUMENT,
            Param {
                name: "degrees",
                kind: Kind::Angle { min: -360.0, max: 360.0 },
                help: "The angle, clockwise.",
                otherwise: Otherwise::Required,
            },
            Param {
                name: "grow",
                kind: Kind::Bool,
                help: "Grow the canvas so that nothing is cut off.",
                otherwise: Otherwise::Value("true"),
            },
        ],
        ToggleVisible => &[
            DOCUMENT,
            LAYERS,
            Param {
                name: "visible",
                kind: Kind::Bool,
                help: "Shown, or hidden.",
                otherwise: Otherwise::Now("each the opposite of what it is"),
            },
        ],
        ToggleLock => &[
            DOCUMENT,
            LAYERS,
            Param {
                name: "locked",
                kind: Kind::Bool,
                help: "Locked, or not.",
                otherwise: Otherwise::Now("each the opposite of what it is"),
            },
        ],
        Rename => &[
            DOCUMENT,
            LAYER,
            Param { name: "name", kind: Kind::Text, help: "Its new name.", otherwise: Otherwise::Required },
        ],
        Paste => &[
            PASTE_DOCUMENT,
            PASTE_X,
            PASTE_Y,
            PASTE_WIDTH,
            PASTE_HEIGHT,
            BOX_ANGLE,
            BOX_FIT,
            BOX_ANCHOR,
            FROM_LAYER,
            FROM_ANCHOR,
            INTO_ACTIVE,
            INTO_LAYER,
            PASTE_ABOVE,
            UNIT,
        ],
        PasteInPlace => &[
            PASTE_DOCUMENT,
            IN_PLACE_X,
            IN_PLACE_Y,
            PASTE_WIDTH,
            PASTE_HEIGHT,
            BOX_ANGLE,
            BOX_FIT,
            BOX_ANCHOR,
            FROM_LAYER,
            FROM_ANCHOR,
            INTO_ACTIVE,
            INTO_LAYER,
            PASTE_ABOVE,
            UNIT,
        ],
        Place => &[
            DOCUMENT,
            Param {
                name: "path",
                kind: Kind::Path,
                help: "The image file, a PNG or a JPEG, by its absolute path.",
                otherwise: Otherwise::Required,
            },
            Param {
                name: "name",
                kind: Kind::Text,
                help: "The new layer's name.",
                otherwise: Otherwise::Now("the file's name"),
            },
            Param {
                name: "print_size",
                kind: Kind::Bool,
                help: "Scale the file by its resolution against the image's, so it prints as large as it did \
                       (before a width or height given), rather than place it pixel for pixel. A file that does \
                       not say its resolution is placed pixel for pixel either way.",
                otherwise: Otherwise::Now("the preference (Transform › Place at the file's print size)"),
            },
            PASTE_X,
            PASTE_Y,
            PLACE_WIDTH,
            PLACE_HEIGHT,
            BOX_ANGLE,
            BOX_FIT,
            BOX_ANCHOR,
            FROM_LAYER,
            FROM_ANCHOR,
            INTO_ACTIVE,
            INTO_LAYER,
            PASTE_ABOVE,
            UNIT,
        ],
        SaveSelection => &[
            DOCUMENT,
            Param {
                name: "name",
                kind: Kind::Text,
                help: "The name it is saved under: a selection saved under it already (whatever the case of its \
                       letters) is replaced.",
                otherwise: Otherwise::Required,
            },
        ],
        LoadSelection => &[
            DOCUMENT,
            SAVED_NAME,
            COMBINE,
            Param {
                name: "invert",
                kind: Kind::Bool,
                help: "Invert it first: what it does not select, before it combines.",
                otherwise: Otherwise::Value("false"),
            },
        ],
        TransformSelection => &[
            DOCUMENT,
            BOX_X,
            BOX_Y,
            BOX_WIDTH,
            BOX_HEIGHT,
            BOX_ANGLE,
            BOX_FIT,
            BOX_ANCHOR,
            FROM_LAYER,
            FROM_ANCHOR,
            UNIT,
        ],
        Transform => &[
            DOCUMENT,
            LAYERS,
            BOX_X,
            BOX_Y,
            BOX_WIDTH,
            BOX_HEIGHT,
            BOX_ANGLE,
            BOX_FIT,
            BOX_ANCHOR,
            FROM_LAYER,
            FROM_ANCHOR,
            UNIT,
        ],
        Preferences
        | SaveHistory
        | Exit
        | RunScript
        | ConnectAssistant
        | ZoomIn
        | ZoomOut
        | RotateViewLeft
        | RotateViewRight
        | ResetRotation
        | ZoomFit
        | Zoom100
        | ToggleOffCanvas
        | ToggleRulers
        | ToggleSelectionOverlay
        | ToggleTheme
        | ToggleRibbon
        | CycleToolsPlace
        | ResetPanels
        | TileImages
        | TabImages
        | MatchViews
        | LockViews
        | BeforeAfter
        | OpenReference
        | ScreenMode
        | Search
        | Help
        | Shortcuts
        | About
        | FileInfo
        | WidgetGallery => return None,
    })
}

/// Where sampler `number` (from 1) is among `d`'s, or why there is none.
fn sampler_index(d: &crate::doc::DocState, number: i64) -> Result<usize, String> {
    let n = d.samplers.len();
    usize::try_from(number - 1)
        .ok()
        .filter(|&i| i < n)
        .ok_or_else(|| format!("The image has no color sampler {number} (it has {n})."))
}

/// The user's view, as a call that changes it found it: the active image, and each image's
/// active and selected layers.
pub type View = (Option<DocId>, Vec<(DocId, (Option<LayerId>, std::collections::HashSet<LayerId>))>);

/// A call being carried out: its name, whether it is heard (answered: not a notification),
/// and the user's view as it found it (for a change), for what it begins that ends later.
#[derive(Clone, Debug)]
pub struct Calling {
    pub name: String,
    pub heard: bool,
    pub view: Option<View>,
    /// The image whose layers the call named, to act on them: once its change is made (now,
    /// or once the edit it began is applied), the layers the user had selected there are
    /// selected again (see [`AppState::layers_back`]).
    pub layers_back: Option<DocId>,
}

/// The queries: what the API tells of the editor and its images.
const QUERIES: &[(&str, &str, &[Param])] = &[
    (
        "metadata",
        "What an image's file said of it besides its pixels (EXIF, IPTC, XMP), kept with it: description \
         (as File Info edits it: title, caption, creators, email, website, copyright, copyright_status \
         (copyrighted, public domain or unknown), copyright_url, keywords), capture (as File \
         Info shows it, label by label), exif (IFD by IFD: image, exif, gps, interop, thumbnail; each tag by \
         its name, or 0xNNNN if it has none: text as text, numbers as numbers, a fraction worked out), iptc \
         (each dataset by record:number, as 2:120 for the caption, a list of texts) and xmp (each property by \
         prefix:name, or {namespace}name for a namespace with no usual prefix: text, a list, {language: \
         text} for an alternative, {field: value} for a structure).",
        &[DOCUMENT],
    ),
    (
        "file_metadata",
        "An image file's metadata, as the metadata query tells it, read without opening its image: a JPEG's, a \
         PNG's, or an Opal Studio file's.",
        &[Param {
            name: "path",
            kind: Kind::Path,
            help: "The file, by its absolute path.",
            otherwise: Otherwise::Required,
        }],
    ),
    (
        "selection",
        "What is selected in an image: the rectangle round it, as [x, y, width, height] from the canvas's \
         corner (null if nothing is; \"unbounded\" where it reaches past every edge, inverted or feathered along a \
         curve whose outer end is above 0), and the \
         steps that made it, in order: shapes (rectangles and ellipses, by their middle, size and angle, \
         and how each combines), inversions, grow steps (by, corners), feather steps (width, side, \
         falloff), smooth steps (radius) and border steps (width, side), as grow_selection, \
         feather_selection, smooth_selection and border_selection take them, and masks (a \"mask\" step is, as \
         its of says, a layer's pixels, from select_layer_pixels; the subject a model found, from \
         select_subject; an object pointed at, from select_object; the pixels like one, from magic_wand; what the \
         steps before it came to, carried pixel by pixel by Rotate, Flip or Resize \
         Image, which could not carry them exactly; or a saved selection, combined by load_selection; it gives \
         no numbers, only how it combines), and outlines (their start and segments, lines and curves, from \
         select_outline or the outline tool). select_all, deselect, reselect, invert_selection, \
         select_layer_pixels, select_subject, select_object and magic_wand answer with it too.",
        &[DOCUMENT],
    ),
    (
        "color_samplers",
        "What an image's color samplers read, in order (numbered from 1, as the Info panel numbers them): \
         each one's pixel, from the canvas's corner, and its colour (as color_at tells one), averaged over \
         the Color Sampler tool's sample size, as the image shows (with an edit in progress, as it would \
         leave it) and, while that differs, before (as the image is without it).",
        &[DOCUMENT],
    ),
    (
        "color_at",
        "The colour an image shows at a pixel, from the canvas's corner: linear (the image's own linear \
         sRGB, not premultiplied: values past 0 to 1 for colours outside sRGB), alpha (0 to 1), srgb (0 \
         to 255, rounded and clamped), hex, and values in the model asked for (as its channels count: \
         sRGB 0 to 255, Lab's L* 0 to 100, a hue in degrees), with that model's id.",
        &[
            DOCUMENT,
            Param {
                name: "x",
                kind: Kind::Pixels { min: -10_000_000, max: 10_000_000 },
                help: "The pixel's column, from the canvas's left edge.",
                otherwise: Otherwise::Required,
            },
            Param {
                name: "y",
                kind: Kind::Pixels { min: -10_000_000, max: 10_000_000 },
                help: "The pixel's row, from the canvas's top edge.",
                otherwise: Otherwise::Required,
            },
            Param {
                name: "size",
                kind: Kind::Choice(crate::color_sampler::SIZE_IDS),
                help: "How many pixels a side the square averaged about it is.",
                otherwise: Otherwise::Value("\"1\""),
            },
            Param { otherwise: Otherwise::Value("\"srgb\""), ..SHOWN_AS },
        ],
    ),
    (
        "measurement",
        "What is measured on an image (the Measure tool, or measure): start and end, from the canvas's \
         corner, in pixels, as it is now (turned, flipped or resized with the image since); width and height \
         (how far the end is from the start, across and down); length; angle (degrees counterclockwise from \
         the right, as a protractor reads it); straightening (the turn, in degrees clockwise, that \
         straighten makes: the least that makes the line level or plumb); and for a protractor, arm (its \
         second arm's end), arm_length and between (the angle between the arms, 0 to 180). Null if nothing \
         is measured.",
        &[DOCUMENT],
    ),
    (
        "saved_selections",
        "The selections saved in an image (save_selection), in the order they were first saved: each one's \
         name, the rectangle round what it selects (as the selection query tells it; if the image has been \
         turned, flipped, resized or cropped since it was saved, the rectangle round that rectangle carried so, \
         which may be larger than what load_selection then selects), its steps as they were when it was saved, \
         and whether the image has changed since (load_selection carries it so).",
        &[DOCUMENT],
    ),
    (
        "documents",
        "The images open: for each, its id, title, file, canvas size, whether it has unsaved changes, and whether \
         saving keeps its history (history).",
        &[],
    ),
    (
        "layers",
        "An image's layers, top first: for each, its id (layer), name, kind (pixels; objects, as an image with \
         pixels of its own, placed, pasted or transformed; or group), whether it is shown (visible) and locked, \
         its opacity (0 to 1), whether it is selected, its bounds (the rectangle round what it holds, [x, y, \
         width, height] from the canvas's top-left corner, as expressions and aligning measure it: round its \
         pixels, or round an image's box as it lies; for a group, round all inside it; null if it holds \
         nothing), for a layer holding one image of its own its box (x and y of the box's top-left corner from \
         the canvas's, its width and height along its own sides, its angle in degrees clockwise, and whether it \
         is mirrored), and the layers inside a group (layers).",
        &[DOCUMENT],
    ),
    (
        "image",
        "What an image shows (or one of its layers alone), all of its canvas or a rectangle of it, as a PNG \
         scaled down to fit a size (never enlarged), what is selected shown if asked: its bytes in base64 (png), \
         its width and height, the rectangle of the canvas it shows (region: [x, y, width, height] from the \
         canvas's top-left corner), and how many of its pixels a pixel of the canvas is, across and down (scale: \
         [sx, sy], which differ only by the rounding of its sides), so that its pixel px, py shows the canvas at \
         x + px / sx, y + py / sy.",
        &[
            DOCUMENT,
            Param {
                name: "layer",
                kind: Kind::Layer,
                help: "One layer alone, by id: as if shown, at full opacity.",
                otherwise: Otherwise::Now("the image as shown, all its visible layers together"),
            },
            REGION_X,
            REGION_Y,
            REGION_WIDTH,
            REGION_HEIGHT,
            Param {
                name: "max_side",
                kind: Kind::Pixels { min: 16, max: 8192 },
                help: "The most pixels it may be across or down: a larger rectangle is scaled down to it, a \
                       smaller one shown pixel for pixel (never enlarged), so a small rectangle shows its part of \
                       the canvas in full detail.",
                otherwise: Otherwise::Value("1024"),
            },
            Param {
                name: "selection",
                kind: Kind::Choice(&crate::api_image::Selection::NAMES),
                help: "How what is selected shows: not at all; its outline (where pixels are at least half \
                       selected) drawn over the picture as a line of black and white dashes; the picture tinted \
                       red where it is not selected, less where partly (as View › Selection Overlay shows it); or \
                       the selection alone, as a grey picture: white where wholly selected, black where not, grey \
                       where partly.",
                otherwise: Otherwise::Value("\"none\""),
            },
        ],
    ),
    (
        "pixels",
        "The pixels of an image, as shown, or of one layer alone, within a rectangle of the canvas: in shared \
         memory that the answer names (to be released once opened), or in the answer, in base64.",
        &[
            DOCUMENT,
            Param {
                name: "layer",
                kind: Kind::Layer,
                help: "One layer alone, by id: as if shown, at full opacity.",
                otherwise: Otherwise::Now("the image as shown, all its visible layers together"),
            },
            REGION_X,
            REGION_Y,
            REGION_WIDTH,
            REGION_HEIGHT,
            PIXEL_FORMAT,
            Param {
                name: "shared",
                kind: Kind::Bool,
                help: "In shared memory, which the answer names as shm, rather than in the answer (on Windows: \
                       elsewhere they always come in the answer).",
                otherwise: Otherwise::Value("true"),
            },
        ],
    ),
    (
        "release_pixels",
        "Lets go of the shared memory pixels gave, once it has been opened (it goes by itself a minute after).",
        &[Param {
            name: "shm",
            kind: Kind::Text,
            help: "The shared memory, by the name pixels gave it.",
            otherwise: Otherwise::Required,
        }],
    ),
    (
        "history",
        "An image's history, a tree: each state kept (its id, what made it, when, the state before it and \
         those after, the one redo goes to), the state it is in, the one last saved, and how many states were \
         dropped to keep within the memory the history may use.",
        &[DOCUMENT],
    ),
    (
        "preferences",
        "Every preference: for each, its key, label, section, help, value and default, and what it takes \
         (its range or choices). set_preference changes them.",
        &[],
    ),
    (
        "colors",
        "The colors the painting tools paint with: primary and secondary, each [red, green, blue, alpha], \
         sRGB, 0 to 255.",
        &[],
    ),
    (
        "models",
        "The AI models the editor may download and run (none comes with it): each one's id (model), name, \
         task (what it is for, as \"Select Subject\"), about (what it is good at), bytes (its size), license \
         (name, allows: what it lets you do, in a few words, url: where its text is, and commercial: whether \
         it allows commercial use), source (where it comes from), gated (for a model Hugging Face gives only \
         to an account let in, the page where it is let in, else null), downloaded (whether it is there to \
         run), begun (bytes a download stopped or cut off \
         left, which the next goes on from), downloading (bytes come so far of a download under way, else \
         null) and chosen (whether its task runs it: Preferences › AI models).",
        &[],
    ),
    ("methods", "Every method of the API, with its parameters: what this list is generated from.", &[]),
];

/// The methods about the caller's connection, which the server answers itself (see
/// `server::serve_connection`): their names, what they do, and their parameters.
const CONNECTION: &[(&str, &str, &[Param])] = &[
    (
        "begin_step",
        "Begins a step of history: what the calls until end_step change in each image becomes one state, \
         called name, which one undo takes back. A step begun inside another is part of it. One left open \
         ends when the connection does, or, on a connection that is no script run (an assistant's), before \
         a call that comes 10 minutes or more after the last.",
        &[Param {
            name: "name",
            kind: Kind::Text,
            help: "The step's name, as the History panel shows it.",
            otherwise: Otherwise::Required,
        }],
    ),
    ("end_step", "Ends the step begin_step began (the outermost, if they are inside one another).", &[]),
];

/// Method `name`, if there is one by that name (looked up in an index made once).
pub fn method(name: &str) -> Option<&'static Method> {
    static INDEX: std::sync::OnceLock<HashMap<&'static str, &'static Method>> = std::sync::OnceLock::new();
    INDEX.get_or_init(|| methods().iter().map(|m| (m.name.as_str(), m)).collect()).get(name).copied()
}

/// The role of method `name`, if there is one by that name.
pub fn role_of(name: &str) -> Option<Role> {
    method(name).map(|m| m.role)
}

/// The outline `value` gives, as the `selection` query tells an outline step (its `start`, its
/// `segments`, lines and curves, and, if wanted, its `joins`, sharp, smooth or symmetric, one
/// for each point; in pixels from the canvas's corner), smoothed as it says or else as
/// `smooth` does, if it is one a script may give: its points and handles each within
/// [`FAR`] of the canvas's corner, three to a million points.
fn given_outline(value: &Value, smooth: bool) -> Option<opal_core::outline::Outline> {
    use opal_core::outline::{Join, Outline, Segment};
    #[derive(serde::Deserialize)]
    struct Given {
        start: [f64; 2],
        segments: Vec<Segment>,
        #[serde(default)]
        joins: Vec<Join>,
        #[serde(default)]
        smooth: Option<bool>,
        #[serde(default)]
        symmetry: Option<opal_core::symmetry::Symmetry>,
    }
    let g: Given = serde_json::from_value(value.clone()).ok()?;
    let o = Outline {
        start: g.start,
        segments: g.segments,
        smooth: g.smooth.unwrap_or(smooth),
        joins: g.joins,
        symmetry: g.symmetry,
    };
    let near = |v: f64| v.is_finite() && v.abs() <= FAR;
    let center = o.symmetry.map_or([0.0; 2], |s| s.center);
    if !o.coordinates().flatten().chain(center).all(near) || o.refused().is_some() {
        return None;
    }
    let n = o.point_count();
    (n >= o.fewest_points() && (o.joins.is_empty() || o.joins.len() == n)).then_some(o)
}

/// Whether `given` are arguments method `name` takes (as every call's are checked): why
/// not, if they are not.
pub fn check_args(name: &str, given: &Map<String, Value>) -> Result<(), String> {
    let method = method(name).ok_or_else(|| format!("There is no method \"{name}\"."))?;
    Args::check(method.params, given).map(|_| ()).map_err(|why| format!("{name}: {why}."))
}

/// What a method's role is called in its description.
fn role_name(role: Role) -> &'static str {
    match role {
        Role::Command => "command",
        Role::Query => "query",
        Role::Connection => "connection",
    }
}

/// The parameters of `select_rectangle` and `select_ellipse`: the shape's box, as the Select
/// tool's box numbers give it, and how it combines.
const SHAPE_PARAMS: &[Param] = &[
    DOCUMENT,
    Param {
        name: "x",
        kind: Kind::Length { min: -FAR, max: FAR },
        help: "Where the shape's anchor point is (of the rectangle round an ellipse), across from the point \
               from_layer and from_anchor give (the canvas's top-left corner, unless they say).",
        otherwise: Otherwise::Now("where that point of the canvas is"),
    },
    Param {
        name: "y",
        kind: Kind::Length { min: -FAR, max: FAR },
        help: "Where the shape's anchor point is, down from the point from_layer and from_anchor give (the \
               canvas's top-left corner, unless they say).",
        otherwise: Otherwise::Now("where that point of the canvas is"),
    },
    Param {
        name: "width",
        kind: Kind::Length { min: 0.01, max: FAR },
        help: "The shape's width (an ellipse's across).",
        otherwise: Otherwise::Now("the canvas's"),
    },
    Param {
        name: "height",
        kind: Kind::Length { min: 0.01, max: FAR },
        help: "The shape's height.",
        otherwise: Otherwise::Now("the canvas's"),
    },
    Param {
        name: "angle",
        kind: Kind::Angle { min: -360.0, max: 360.0 },
        help: "How far the shape is turned, in degrees clockwise, about its anchor point.",
        otherwise: Otherwise::Value("0"),
    },
    COMBINE,
    Param {
        name: "smooth",
        kind: Kind::Bool,
        help: "Select a pixel its edge crosses as much as the shape covers it; else all or nothing, by the \
               pixel's middle.",
        otherwise: Otherwise::Now("the Select tool's Smooth edges"),
    },
    Param {
        name: "anchor",
        kind: Kind::Choice(&ANCHOR_NAMES),
        help: "Which point of the shape (of the rectangle round an ellipse) x and y give, and what the angle \
               turns it about.",
        otherwise: Otherwise::Value("\"top-left\""),
    },
    FROM_LAYER,
    FROM_ANCHOR,
    UNIT,
];

/// A selection saved in the image, by its name.
const SAVED_NAME: Param = Param {
    name: "name",
    kind: Kind::Text,
    help: "The selection saved in the image under this name (whatever the case of its letters).",
    otherwise: Otherwise::Required,
};

/// Which step of the selection's recipe: its number among the selection query's steps.
const STEP_INDEX: Param = Param {
    name: "index",
    kind: Kind::Int { min: 0, max: 1 << 20 },
    help: "Which step: its number among the selection query's steps, from 0.",
    otherwise: Otherwise::Required,
};
/// What `edit_selection_step` may change in a step, each kind of step taking its own.
const STEP_SETTINGS: &[Param] = &[
    DOCUMENT,
    STEP_INDEX,
    Param {
        name: "combine",
        kind: Kind::Choice(&opal_core::mask::Combine::NAMES),
        help: "A shape's, an outline's or a mask's: how it combines with the steps before it.",
        otherwise: Otherwise::Now("as it is"),
    },
    Param {
        name: "outline",
        kind: Kind::Outline,
        help: "An outline's: the outline it becomes, as select_outline takes one (its points, curves and \
               joins, from the canvas's top-left corner; its smoothing as it was, unless it says).",
        otherwise: Otherwise::Now("as it is"),
    },
    Param {
        name: "by",
        kind: Kind::Length { min: -opal_core::modify::MAX_DISTANCE, max: opal_core::modify::MAX_DISTANCE },
        help: "A grow's: how far it grows the selection (shrinks it, less than 0).",
        otherwise: Otherwise::Now("as it is"),
    },
    Param {
        name: "corners",
        kind: Kind::Choice(&opal_core::modify::Reach::NAMES),
        help: "A grow's: how its corners grow.",
        otherwise: Otherwise::Now("as it is"),
    },
    Param {
        name: "width",
        kind: Kind::Length { min: 0.0, max: opal_core::modify::MAX_DISTANCE },
        help: "A feather's or a border's: how wide its falloff or its band is.",
        otherwise: Otherwise::Now("as it is"),
    },
    Param {
        name: "side",
        kind: Kind::Choice(&opal_core::modify::Side::NAMES),
        help: "A feather's or a border's: on which side of the outline it lies.",
        otherwise: Otherwise::Now("as it is"),
    },
    Param {
        name: "falloff",
        kind: Kind::Falloff,
        help: "A feather's: the shape of its falloff, as feather_selection takes it.",
        otherwise: Otherwise::Now("as it is"),
    },
    Param {
        name: "radius",
        kind: Kind::Length { min: 0.0, max: opal_core::modify::MAX_DISTANCE },
        help: "A smooth's: the radius it smooths over.",
        otherwise: Otherwise::Now("as it is"),
    },
    UNIT,
];

/// The changes the API alone makes (no command of the interface makes them): their names,
/// what they do, and their parameters.
const CHANGES: &[(&str, &str, &[Param])] = &[
    (
        "set_metadata",
        "Changes an image's metadata (see the metadata query) as one step of history, as File Info does, and \
         answers with all of it as the metadata query does. Export writes it as its metadata setting says.",
        &[
            DOCUMENT,
            Param {
                name: "changes",
                kind: Kind::Any,
                help: "What to change, as the metadata query tells it: description (the fields given; those not given \
                       kept), exif ({ifd: {tag: value}}), iptc ({\"record:number\": text or texts}) and xmp \
                       ({key: value}); null removes what it names. The description is written to XMP, IPTC \
                       and EXIF alike, as File Info writes it; the rest as given, and where another part \
                       holds the same (an IPTC dataset XMP holds too, as the city or the date created; \
                       EXIF's ImageDescription, Artist and Copyright), changed there too, unless the \
                       changes change that as well.",
                otherwise: Otherwise::Required,
            },
        ],
    ),
    (
        "set_file_metadata",
        "Rewrites a JPEG's or PNG's metadata in place, its image data untouched (not decoded, nor encoded \
         again: no quality lost), and answers with all of it as file_metadata does. How a folder of \
         photographs has its capture times shifted, or its captions filled in, without opening them. A \
         part the file has that Opal Studio could not read (XMP no XML reader takes, say) is not written \
         over: a change to it is refused, the file left as it is.",
        &[
            Param {
                name: "path",
                kind: Kind::Path,
                help: "The file, by its absolute path.",
                otherwise: Otherwise::Required,
            },
            Param {
                name: "changes",
                kind: Kind::Any,
                help: "What to change, as set_metadata takes it.",
                otherwise: Otherwise::Required,
            },
        ],
    ),
    (
        "measure",
        "Measures on an image as the Measure tool does, between points from the canvas's corner: two, a \
         line from the first to the second; three, a protractor's second arm too, from the first to the \
         third. What is measured stays until the next measure, and goes with the image turned or resized; \
         straighten and straighten_layers use it. Answers as the measurement query does.",
        &[
            DOCUMENT,
            Param {
                name: "points",
                kind: Kind::Points { min: 2 },
                help: "The line's start and end, and a protractor's second arm's end if it has one, each [x, y] in \
                       pixels from the canvas's top-left corner.",
                otherwise: Otherwise::Required,
            },
        ],
    ),
    (
        "add_color_sampler",
        "Pins a color sampler on an image, as the Color Sampler tool does (ten at most): the pixel it \
         samples, from the canvas's corner, which must be on the canvas. Answers as the color_samplers \
         query does.",
        &[
            DOCUMENT,
            Param {
                name: "x",
                kind: Kind::Pixels { min: -10_000_000, max: 10_000_000 },
                help: "The pixel's column, from the canvas's left edge.",
                otherwise: Otherwise::Required,
            },
            Param {
                name: "y",
                kind: Kind::Pixels { min: -10_000_000, max: 10_000_000 },
                help: "The pixel's row, from the canvas's top edge.",
                otherwise: Otherwise::Required,
            },
            SHOWN_AS,
        ],
    ),
    (
        "move_color_sampler",
        "Moves an image's color sampler to another pixel, or changes how it shows its colour. Answers as \
         the color_samplers query does.",
        &[
            DOCUMENT,
            SAMPLER,
            Param {
                name: "x",
                kind: Kind::Pixels { min: -10_000_000, max: 10_000_000 },
                help: "The pixel's column, from the canvas's left edge.",
                otherwise: Otherwise::Now("where it is"),
            },
            Param {
                name: "y",
                kind: Kind::Pixels { min: -10_000_000, max: 10_000_000 },
                help: "The pixel's row, from the canvas's top edge.",
                otherwise: Otherwise::Now("where it is"),
            },
            Param { otherwise: Otherwise::Now("as it shows it"), ..SHOWN_AS },
        ],
    ),
    (
        "delete_color_sampler",
        "Removes one of an image's color samplers; those after it are numbered one less. Answers as the \
         color_samplers query does.",
        &[DOCUMENT, SAMPLER],
    ),
    (
        "select_outline",
        "Selects what an outline encloses, as the outline tool does: points joined by straight sides, or an \
         outline with curves, as the selection query tells one; the last point back to the first (a loop \
         crossing itself selects each of its lobes). Give points or outline, one of them. Answers with what \
         is selected then, as the selection query does.",
        &[
            DOCUMENT,
            Param {
                name: "points",
                kind: Kind::Points { min: 3 },
                help: "The outline's points, in order, each [x, y] in pixels from the canvas's top-left corner, \
                       joined by straight sides.",
                otherwise: Otherwise::Now("outline, given instead"),
            },
            Param {
                name: "outline",
                kind: Kind::Outline,
                help: "The outline, as the selection query tells an outline step: its start [x, y]; its \
                       segments, each a line ({\"kind\": \"line\", \"to\": [x, y]}) or a curve ({\"kind\": \
                       \"curve\", \"c1\": [x, y], \"c2\": [x, y], \"to\": [x, y]}, pulled toward c1 and c2); \
                       and, if wanted, how its line goes through each point (joins: \"sharp\", \"smooth\" or \
                       \"symmetric\", one for each, its start first), and its symmetry (symmetry: {\"order\": \
                       copies round, \"mirror\": true or false, \"center\": [x, y], \"angle\": the axis's, in \
                       degrees clockwise from up}; then start and segments are one slice, not closed, which \
                       its copies complete). In pixels from the canvas's top-left corner.",
                otherwise: Otherwise::Now("points, given instead"),
            },
            COMBINE,
            Param {
                name: "smooth",
                kind: Kind::Bool,
                help: "Select a pixel the outline crosses as much as it encloses it; else all or nothing, by the \
                       pixel's middle.",
                otherwise: Otherwise::Now("the outline tool's Smooth edges"),
            },
        ],
    ),
    (
        "delete_saved_selection",
        "Deletes a selection saved in the image (as the Selection panel does), by its name. Answers with the \
         selections saved then, as saved_selections tells them.",
        &[DOCUMENT, SAVED_NAME],
    ),
    (
        "remove_selection_step",
        "Takes a step away from the recipe of what is selected, by its number among the selection query's \
         steps; the selection is worked out again from the rest (as the selection panel does). Answers with \
         what is selected then.",
        &[DOCUMENT, STEP_INDEX],
    ),
    (
        "edit_selection_step",
        "Changes a step of the recipe of what is selected, by its number among the selection query's steps: \
         a shape's or a mask's combine; an outline's combine and outline (its points, curves and joins); a \
         grow's by and corners; a feather's width, side and falloff; a \
         smooth's radius; a border's width and side (what is not given stays as it is; what the step does not \
         take is refused). The selection is worked out again with it changed (as the selection panel does). \
         Answers with what is selected then.",
        STEP_SETTINGS,
    ),
    (
        "select_rectangle",
        "Selects a rectangle, which may be turned, as the Select tool's box numbers give it: the canvas, \
         unless the numbers say otherwise. Answers with what is selected then, as the selection query does.",
        SHAPE_PARAMS,
    ),
    (
        "select_ellipse",
        "Selects an ellipse, given by the rectangle round it (which may be turned), as the Select tool's box \
         numbers give it: the one within the canvas, unless the numbers say otherwise. Answers with what is \
         selected then, as the selection query does.",
        SHAPE_PARAMS,
    ),
    (
        "crop",
        "Crops the image to a rectangle of its canvas, which may be turned: the canvas becomes the \
         rectangle, and if it was turned, everything turns the other way, so its contents come out upright. \
         Only the canvas moves (enlarging it again brings back what was cropped away), unless delete says.",
        &[
            DOCUMENT,
            Param {
                name: "x",
                kind: Kind::Length { min: -FAR, max: FAR },
                help: "Where the rectangle's anchor point is, across from the point from_layer and from_anchor give \
                       (the canvas's top-left corner, unless they say).",
                otherwise: Otherwise::Now("where that point of the canvas is"),
            },
            Param {
                name: "y",
                kind: Kind::Length { min: -FAR, max: FAR },
                help: "Where the rectangle's anchor point is, down from the point from_layer and from_anchor give \
                       (the canvas's top-left corner, unless they say).",
                otherwise: Otherwise::Now("where that point of the canvas is"),
            },
            length_side("width", "The rectangle's width.", Otherwise::Now("the canvas's")),
            length_side("height", "The rectangle's height.", Otherwise::Now("the canvas's")),
            Param {
                name: "angle",
                kind: Kind::Angle { min: -360.0, max: 360.0 },
                help: "The rectangle's angle, in degrees clockwise, about its anchor point.",
                otherwise: Otherwise::Value("0"),
            },
            Param {
                name: "delete",
                kind: Kind::Bool,
                help: "Remove the pixels outside the new canvas, rather than keep them for later.",
                otherwise: Otherwise::Now("the Crop tool's Delete cropped pixels"),
            },
            Param {
                name: "anchor",
                kind: Kind::Choice(&ANCHOR_NAMES),
                help: "Which point of the rectangle x and y give, and what the angle turns it about.",
                otherwise: Otherwise::Value("\"top-left\""),
            },
            FROM_LAYER,
            FROM_ANCHOR,
            UNIT,
        ],
    ),
    (
        "set_preference",
        "Changes a preference, as the Preferences window would, or puts it back to its default. Those of \
         scripting (what runs scripts, who may connect) are changed in the Preferences window only.",
        &[
            Param {
                name: "key",
                kind: Kind::Text,
                help: "The preference, by its key (the preferences query lists them).",
                otherwise: Otherwise::Required,
            },
            Param {
                name: "value",
                kind: Kind::Any,
                help: "Its new value: true or false, a number in its range, one of its choices, a color as \
                       [red, green, blue] or [red, green, blue, alpha] (0 to 255, sRGB), or text.",
                otherwise: Otherwise::Now("its default"),
            },
        ],
    ),
    (
        "put_pixels",
        "Puts pixels into an image, at a place on its canvas: as a new layer above the active one (or the one \
         above names), or into a pixel layer, replacing its pixels there. They come in shared memory the caller \
         made, or in base64.",
        &[
            DOCUMENT,
            Param {
                name: "layer",
                kind: Kind::Layer,
                help: "A pixel layer, by id, whose pixels they replace there.",
                otherwise: Otherwise::Now("a new layer, above the active one"),
            },
            Param {
                name: "x",
                kind: Kind::Pixels { min: -SIDE, max: 2 * SIDE },
                help: "Where their left edge goes, in pixels from the canvas's.",
                otherwise: Otherwise::Value("0"),
            },
            Param {
                name: "y",
                kind: Kind::Pixels { min: -SIDE, max: 2 * SIDE },
                help: "Where their top edge goes, in pixels from the canvas's.",
                otherwise: Otherwise::Value("0"),
            },
            side("width", "How many pixels across.", Otherwise::Required),
            side("height", "How many pixels down.", Otherwise::Required),
            PIXEL_FORMAT,
            Param {
                name: "shm",
                kind: Kind::Text,
                help: "The shared memory holding them, by name: made by the caller, with width × height pixels.",
                otherwise: Otherwise::Now("none: they are in data"),
            },
            Param {
                name: "data",
                kind: Kind::Text,
                help: "The pixels in base64, if not in shared memory (a request is at most 1 MB).",
                otherwise: Otherwise::Now("none: they are in shm"),
            },
            Param {
                name: "name",
                kind: Kind::Text,
                help: "The new layer's name.",
                otherwise: Otherwise::Now("a numbered one"),
            },
            Param {
                help: "For a new layer (not with layer), the layer it goes just above (above the locked group that \
                       layer is in, if it is in one), by id, rather than the active one; which leaves the layers \
                       selected as they are.",
                ..ABOVE
            },
        ],
    ),
    (
        "set_layers",
        "Changes layers' settings, as the Layers panel does: their name, opacity, whether they are shown, and \
         whether they are locked; what is not given stays as it is. One step of history for all of it (none if \
         nothing changes); which layers are selected stays as it is. The opacity of a locked layer, or of one in \
         a locked group, is refused, as the panel's slider is, unless the same call unlocks what locks it. \
         Answers with the layers, as the layers query tells them.",
        &[
            DOCUMENT,
            LAYERS,
            Param {
                name: "name",
                kind: Kind::Text,
                help: "Its new name (one layer's at a time).",
                otherwise: Otherwise::Now("as it is"),
            },
            Param {
                name: "opacity",
                kind: Kind::Number { min: 0.0, max: 1.0 },
                help: "How opaque each is, from 0 (not at all) to 1 (wholly), as the layers query tells it (the \
                       Layers panel shows it in percent).",
                otherwise: Otherwise::Now("as it is"),
            },
            Param {
                name: "visible",
                kind: Kind::Bool,
                help: "Shown, or hidden.",
                otherwise: Otherwise::Now("as it is"),
            },
            Param {
                name: "locked",
                kind: Kind::Bool,
                help: "Locked against changes, or not.",
                otherwise: Otherwise::Now("as it is"),
            },
        ],
    ),
    (
        "select_layers",
        "Selects layers in the Layers panel, as clicking them there does, one of them the active layer: the one \
         paint, bucket_fill, magic_wand (sampling the layer), fill_primary, fill_secondary, a paste into_active and \
         the commands given no layer act on, and new layers go above, when the call names none (layer, layers or \
         above). Naming layers in a call leaves the selection as it is; this is how a script chooses it for the \
         user. Not a step of history (no layer selection is). Answers with the layers selected and the active one.",
        &[
            DOCUMENT,
            Param {
                name: "layers",
                kind: Kind::Layers,
                help: "The layers to select, by id.",
                otherwise: Otherwise::Required,
            },
            Param {
                name: "active",
                kind: Kind::Layer,
                help: "Which of them is the active layer, by id.",
                otherwise: Otherwise::Now("the first given"),
            },
        ],
    ),
    (
        "move_layer",
        "Moves a layer in the stack, as dragging it in the Layers panel does: just above or just below another \
         layer (into that one's group, if it is in one), or into a group, on top of what it holds. Give one of \
         above, below and into. One step of history; refused when it would take the layer out of a locked group, \
         put it into one, or put it inside itself. Which layers are selected stays as it is. Answers with the \
         layer, the group it is in then (group: null at the top level) and where it is there (index, from 0 at \
         the bottom).",
        &[
            DOCUMENT,
            Param {
                name: "layer",
                kind: Kind::Layer,
                help: "The layer to move, by id (a group moves with what it holds).",
                otherwise: Otherwise::Now("the active layer"),
            },
            Param {
                name: "above",
                kind: Kind::Layer,
                help: "The layer it goes just above, by id.",
                otherwise: Otherwise::Now("none: below or into says"),
            },
            Param {
                name: "below",
                kind: Kind::Layer,
                help: "The layer it goes just below, by id.",
                otherwise: Otherwise::Now("none: above or into says"),
            },
            Param {
                name: "into",
                kind: Kind::Layer,
                help: "The group it goes into, on top of what it holds, by id.",
                otherwise: Otherwise::Now("none: above or below says"),
            },
        ],
    ),
    (
        "set_colors",
        "Sets the colors the painting tools paint with, and answers with them as the colors query does.",
        &[
            Param {
                name: "primary",
                kind: Kind::Any,
                help: "[red, green, blue] or [red, green, blue, alpha], sRGB, 0 to 255.",
                otherwise: Otherwise::Now("as it is"),
            },
            Param { name: "secondary", kind: Kind::Any, help: "As primary.", otherwise: Otherwise::Now("as it is") },
        ],
    ),
    (
        "paint",
        "Paints a stroke through points on the active layer (or the one named) with the primary color, as the \
         Brush does (or erases, as the Eraser does): within the selection, if anything is selected; one history \
         state. The tip as the tool's settings say, unless given.",
        &[
            DOCUMENT,
            LAYER,
            Param {
                name: "points",
                kind: Kind::Points { min: 1 },
                help: "The stroke's path, each [x, y] in pixels from the canvas's top-left corner: dabs of the tip \
                       along it, a single one for one point.",
                otherwise: Otherwise::Required,
            },
            Param {
                name: "erase",
                kind: Kind::Bool,
                help: "Erase to transparency, as the Eraser does, rather than paint.",
                otherwise: Otherwise::Value("false"),
            },
            Param {
                name: "size",
                kind: Kind::Number { min: 1.0, max: 5000.0 },
                help: "The tip's diameter, in pixels.",
                otherwise: Otherwise::Now("the tool's"),
            },
            Param {
                name: "hardness",
                kind: Kind::Number { min: 0.0, max: 100.0 },
                help: "How much of the tip, from its middle, is wholly paint, in percent.",
                otherwise: Otherwise::Now("the tool's"),
            },
            Param {
                name: "opacity",
                kind: Kind::Number { min: 1.0, max: 100.0 },
                help: "The most the stroke covers, in percent.",
                otherwise: Otherwise::Now("the tool's"),
            },
            Param {
                name: "flow",
                kind: Kind::Number { min: 1.0, max: 100.0 },
                help: "How much each dab adds, in percent.",
                otherwise: Otherwise::Now("the tool's"),
            },
            Param {
                name: "pencil",
                kind: Kind::Bool,
                help: "Each pixel painted or not, the edge hard (the Brush's Pencil variant).",
                otherwise: Otherwise::Now("the Brush's variant"),
            },
        ],
    ),
    (
        "bucket_fill",
        "Fills what is like the pixel at x, y with the primary color, on the active layer (or the one named), as \
         the Fill tool does: the pixels within the tolerance of its color wholly, those across the softness \
         beyond it in part, joined to it or anywhere, on the canvas and within the selection. One history state.",
        &[
            DOCUMENT,
            LAYER,
            Param {
                name: "x",
                kind: Kind::Number { min: f64::MIN, max: f64::MAX },
                help: "The pixel's column, from the canvas's left edge.",
                otherwise: Otherwise::Required,
            },
            Param {
                name: "y",
                kind: Kind::Number { min: f64::MIN, max: f64::MAX },
                help: "The pixel's row, from the canvas's top edge.",
                otherwise: Otherwise::Required,
            },
            Param {
                name: "tolerance",
                kind: Kind::Number { min: 0.0, max: 100.0 },
                help: "How far a color may be from the pixel's and match wholly, in percent of the way from black to \
                       white (or opaque to transparent), compared as the eye sees colors.",
                otherwise: Otherwise::Now("the Fill tool's"),
            },
            Param {
                name: "softness",
                kind: Kind::Number { min: 0.0, max: 100.0 },
                help: "How far beyond the tolerance a color still matches in part, less the farther it is, in \
                       percent; 0 makes the edge hard.",
                otherwise: Otherwise::Now("the Fill tool's"),
            },
            Param {
                name: "contiguous",
                kind: Kind::Bool,
                help: "Only what is joined to the pixel; false, every pixel like it.",
                otherwise: Otherwise::Now("the Fill tool's"),
            },
            Param {
                name: "sample",
                kind: Kind::Choice(&["layer", "image"]),
                help: "What decides which pixels are like it: the layer filled as it would show alone (a pasted \
                       image kept whole too), or the image as it shows.",
                otherwise: Otherwise::Now("the Fill tool's"),
            },
            Param {
                name: "opacity",
                kind: Kind::Number { min: 1.0, max: 100.0 },
                help: "How much the fill covers, in percent.",
                otherwise: Otherwise::Now("the Fill tool's"),
            },
        ],
    ),
    (
        "magic_wand",
        "Selects the pixels like the one at x, y, as the Magic Wand does: those within the tolerance of its \
         color wholly, those across the softness beyond it in part, joined to it or anywhere, judged by the \
         active layer (or the one named) as it would show alone or by the image as it shows. Answers with what \
         is selected then, as the selection query does.",
        &[
            DOCUMENT,
            Param {
                name: "layer",
                kind: Kind::Layer,
                help: "The layer judged by, by id, rather than the active one: naming it means sample \"layer\" \
                       (given with sample \"image\", the call is refused); which leaves the layers selected as \
                       they are.",
                otherwise: Otherwise::Now("the active layer"),
            },
            Param {
                name: "x",
                kind: Kind::Number { min: f64::MIN, max: f64::MAX },
                help: "The pixel's column, from the canvas's left edge.",
                otherwise: Otherwise::Required,
            },
            Param {
                name: "y",
                kind: Kind::Number { min: f64::MIN, max: f64::MAX },
                help: "The pixel's row, from the canvas's top edge.",
                otherwise: Otherwise::Required,
            },
            Param {
                name: "tolerance",
                kind: Kind::Number { min: 0.0, max: 100.0 },
                help: "How far a color may be from the pixel's and match wholly, in percent of the way from black to \
                       white (or opaque to transparent), compared as the eye sees colors.",
                otherwise: Otherwise::Now("the Magic Wand's"),
            },
            Param {
                name: "softness",
                kind: Kind::Number { min: 0.0, max: 100.0 },
                help: "How far beyond the tolerance a color still matches in part, less the farther it is, in \
                       percent; 0 makes the edge hard.",
                otherwise: Otherwise::Now("the Magic Wand's"),
            },
            Param {
                name: "contiguous",
                kind: Kind::Bool,
                help: "Only what is joined to the pixel; false, every pixel like it.",
                otherwise: Otherwise::Now("the Magic Wand's"),
            },
            Param {
                name: "sample",
                kind: Kind::Choice(&["layer", "image"]),
                help: "What decides which pixels are like it: the active layer (or the one named) as it would show \
                       alone, or the image as it shows.",
                otherwise: Otherwise::Now("the Magic Wand's; \"layer\" if a layer is named"),
            },
            Param {
                name: "sample_size",
                kind: Kind::Number { min: 1.0, max: 11.0 },
                help: "The color matched: the pixel's (1), or the mean of the 3 × 3, 5 × 5 or 11 × 11 pixels round it \
                       (3, 5, 11).",
                otherwise: Otherwise::Now("the Magic Wand's"),
            },
            COMBINE,
        ],
    ),
    (
        "select_object",
        "Selects the object pointed at, as the AI Object tool does: points in it, points out of it and \
         a box round it (one of them at least), found by its model (Preferences › AI models; refused if \
         it is not downloaded: download_model downloads it), its specks and pinholes cleaned up (never \
         what is pointed at). The model looks at a square of the canvas round the box and points (given \
         points alone, round them and the object as it finds it in the whole canvas first), with a margin \
         round them, so that a small object in a large picture is seen at the model's full input size; \
         the whole canvas when that square would be little smaller. Answers with what is selected then, and \
         how sure the model is of it (sure, \
         0 to 1: below 0.5, unsure; points that disagree, or a box that does not hold them, confuse it), as the \
         selection query does.",
        &[
            DOCUMENT,
            Param {
                name: "points",
                kind: Kind::Points { min: 0 },
                help: "Points in the object, each [x, y] in pixels from the canvas's top-left corner.",
                otherwise: Otherwise::Value("[]"),
            },
            Param {
                name: "outside",
                kind: Kind::Points { min: 0 },
                help: "Points not in it (to tell it from what is beside it), each [x, y] as points are.",
                otherwise: Otherwise::Value("[]"),
            },
            Param {
                name: "box",
                kind: Kind::Points { min: 2 },
                help: "A box round it: two opposite corners, [[x, y], [x, y]], as points are.",
                otherwise: Otherwise::Now("none"),
            },
            Param {
                name: "clean",
                kind: Kind::Number { min: 0.0, max: 5.0 },
                help: "Specks of the object and pinholes in it smaller than this share of the picture the model \
                       looks at, in percent, are taken away (0 keeps all it found).",
                otherwise: Otherwise::Now("the AI Object tool's Clean up"),
            },
            COMBINE,
        ],
    ),
    (
        "download_model",
        "Downloads an AI model (see the models query: its size, and what its license allows, which \
         downloading it agrees to), answering once it is in place (as the models query tells it), or why it \
         is not; at once if it is there already. A download stopped or cut off before goes on from what \
         came. One model downloads at a time: asked for another while one does, it is refused; for the same, \
         it is answered when that one ends. Nothing downloads a model unless asked: select_subject refuses \
         without its model. A gated model is downloaded with the user's Hugging Face token, kept in \
         Preferences › AI models (scripts can neither see nor set it): refused without one.",
        &[MODEL],
    ),
    (
        "delete_model",
        "Deletes an AI model from this computer, and what a download of it left: answers with the models \
         query's account of it. Refused while it downloads.",
        &[MODEL],
    ),
];

/// The tolerance and softness a call gives (`tolerance`, `softness`, in percent), each else
/// `otherwise`'s.
fn given_likeness(args: &Args, otherwise: opal_core::likeness::Likeness) -> opal_core::likeness::Likeness {
    let percent = |name: &str, v: f32| args.opt_number(name).unwrap_or(f64::from(v) * 100.0);
    crate::color_match::in_percent(percent("tolerance", otherwise.tolerance), percent("softness", otherwise.softness))
}

/// The AI model a call names.
const MODEL: Param = Param {
    name: "model",
    kind: Kind::Choice(MODEL_IDS),
    help: "The model, by its id (the models query lists them).",
    otherwise: Otherwise::Now("the one Select Subject runs"),
};

/// The models' ids, as the catalog names them (`opal_ai::catalog::MODELS`).
const MODEL_IDS: &[&str] = &[
    "birefnet-general",
    "birefnet-lite",
    "birefnet-portrait",
    "rmbg-2.0",
    "sam2.1-base-plus",
    "sam2.1-large",
    "sam2.1-small",
    "sam2.1-tiny",
];

const REGION_X: Param = Param {
    name: "x",
    kind: Kind::Pixels { min: -SIDE, max: 2 * SIDE },
    help: "The rectangle's left edge, in pixels from the canvas's.",
    otherwise: Otherwise::Value("0"),
};
const REGION_Y: Param = Param {
    name: "y",
    kind: Kind::Pixels { min: -SIDE, max: 2 * SIDE },
    help: "The rectangle's top edge, in pixels from the canvas's.",
    otherwise: Otherwise::Value("0"),
};
const REGION_WIDTH: Param =
    side("width", "The rectangle's width, in pixels.", Otherwise::Now("to the canvas's right edge"));
const REGION_HEIGHT: Param =
    side("height", "The rectangle's height, in pixels.", Otherwise::Now("to the canvas's bottom edge"));
const PIXEL_FORMAT: Param = Param {
    name: "format",
    kind: Kind::Choice(&["srgb8", "srgb16", "linear"]),
    help: "How each pixel is given, row by row from the top left, red, green, blue and alpha (straight, not \
           premultiplied): srgb8 as bytes in sRGB; srgb16 as 16-bit values in sRGB, little-endian; linear as \
           32-bit floats in linear light, little-endian.",
    otherwise: Otherwise::Value("\"srgb8\""),
};

/// How pixels are given to and taken from scripts (see [`PIXEL_FORMAT`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum PixelFormat {
    Srgb8,
    Srgb16,
    Linear,
}

impl PixelFormat {
    fn named(name: &str) -> PixelFormat {
        match name {
            "srgb16" => PixelFormat::Srgb16,
            "linear" => PixelFormat::Linear,
            _ => PixelFormat::Srgb8,
        }
    }

    fn name(self) -> &'static str {
        match self {
            PixelFormat::Srgb8 => "srgb8",
            PixelFormat::Srgb16 => "srgb16",
            PixelFormat::Linear => "linear",
        }
    }

    fn bytes_per_pixel(self) -> usize {
        match self {
            PixelFormat::Srgb8 => 4,
            PixelFormat::Srgb16 => 8,
            PixelFormat::Linear => 16,
        }
    }

    /// Writes `pixels` into `out` (as many bytes as they take) in this format.
    fn write(self, pixels: &[Pixel], out: &mut [u8]) {
        use rayon::prelude::*;
        let put = |o: &mut [u8], values: &[[u8; 4]]| {
            for (chunk, v) in o.chunks_mut(4).zip(values) {
                chunk.copy_from_slice(v);
            }
        };
        out.par_chunks_mut(self.bytes_per_pixel()).zip(pixels.par_iter()).for_each(|(o, &p)| match self {
            PixelFormat::Srgb8 => o.copy_from_slice(&opal_io::pixels::to_srgb8(p)),
            PixelFormat::Srgb16 => {
                let [r, g, b, a] = opal_io::pixels::to_srgb16(p).map(u16::to_le_bytes);
                o.copy_from_slice(&[r[0], r[1], g[0], g[1], b[0], b[1], a[0], a[1]]);
            }
            PixelFormat::Linear => {
                let [r, g, b, a] = p.map(half::f16::to_f32);
                let k = if a > 0.0 { 1.0 / a } else { 0.0 };
                put(o, &[r * k, g * k, b * k, a].map(f32::to_le_bytes));
            }
        });
    }

    /// The pixels `bytes` holds in this format. A linear value that is not a number is
    /// taken as 0, one past a half float's range as its largest, and alpha is kept within 0
    /// to 1.
    fn read(self, bytes: &[u8]) -> Vec<Pixel> {
        use half::f16;
        use rayon::prelude::*;
        bytes
            .par_chunks_exact(self.bytes_per_pixel())
            .map(|c| match self {
                PixelFormat::Srgb8 => opal_io::pixels::from_srgb8([c[0], c[1], c[2], c[3]]),
                PixelFormat::Srgb16 => {
                    let v = |i: usize| u16::from_le_bytes([c[2 * i], c[2 * i + 1]]);
                    opal_io::pixels::from_srgb16([v(0), v(1), v(2), v(3)])
                }
                PixelFormat::Linear => {
                    let v = |i: usize| {
                        let f = f32::from_le_bytes([c[4 * i], c[4 * i + 1], c[4 * i + 2], c[4 * i + 3]]);
                        if f.is_finite() { f } else { 0.0 }
                    };
                    let a = v(3).clamp(0.0, 1.0);
                    // Within what a half float holds: past it, infinity, which compositing
                    // over turns to NaN (infinity times zero).
                    let channel = |i: usize| f16::from_f32((v(i) * a).clamp(-f16::MAX.to_f32(), f16::MAX.to_f32()));
                    if a == 0.0 { [f16::ZERO; 4] } else { [channel(0), channel(1), channel(2), f16::from_f32(a)] }
                }
            })
            .collect()
    }
}

/// What a method made off the interface thread: its answer, or (for a change) what is left
/// to do on the interface thread, which answers; and the shared memory to keep until the
/// caller has opened it, if any.
pub struct Made {
    done: Done,
    keep: Option<(String, crate::shared_memory::Mapping)>,
}

/// What a method made off the interface thread has done.
enum Done {
    /// Answered, with this.
    Answer(Value),
    /// Made a change ready, which this makes, answering.
    Finish(Finish),
}

/// Where `put_pixels` takes its pixels from.
enum Source {
    /// Shared memory the caller made, by name.
    Shared(String),
    /// The request itself, in base64.
    Data(String),
}

/// What a change made ready off the interface thread does on it: its answer.
pub type Finish = Box<dyn FnOnce(&mut AppState) -> Result<Value, String> + Send>;

/// Pixels to put in, made ready: as a new layer's image (at the canvas's origin), or the
/// pixels themselves, to go into a layer.
enum Content {
    Image(Box<RasterImage>),
    Pixels(Vec<Pixel>),
}

/// Whether pixels can go into layer `target` of `doc`: one not locked (nor in a locked
/// group) that holds nothing yet or pixels alone, in one object.
pub(crate) fn pixels_go_into(doc: &opal_core::document::Document, target: LayerId) -> Result<(), String> {
    let layer = doc.layer(target).ok_or_else(|| format!("There is no layer {} in the image.", target.0))?;
    // A group is said to be one first: what is locked inside it is beside the point.
    let LayerContent::Objects(objects) = &layer.content else {
        return Err(format!("\"{}\" is a group: put them in a layer of it.", layer.name));
    };
    if let Some(locked) = crate::commands::locked_for(doc, layer) {
        return Err(format!("\"{}\" is locked. Unlock it first.", locked.name));
    }
    match &objects[..] {
        [] => Ok(()),
        [only] if matches!(only.kind, ObjectKind::Pixels(_)) => Ok(()),
        _ => Err(format!(
            "\"{}\" holds an image or several objects, which pixels do not go into: put them in a new layer.",
            layer.name
        )),
    }
}

/// Puts `content` into image `id` (made ready by `put_pixels`), at `rect` of the canvas: as
/// a new layer above the active one (called `name`), or into layer `target`, replacing its
/// pixels there; as made in `groups`, the call's (a script run, a step). The layer's id.
fn put_pixels_now(
    st: &mut AppState,
    id: DocId,
    target: Option<LayerId>,
    rect: IRect,
    content: Content,
    name: Option<String>,
    groups: Vec<u64>,
) -> Result<Value, String> {
    let d = st.doc_mut(id).ok_or("The image was closed before the pixels could be put in.")?;
    // The call's groups, as when it was carried out (its changes join theirs).
    let before = std::mem::replace(&mut d.groups, groups);
    let into = (|| match (target, content) {
        (None, Content::Image(image)) => {
            let pos = AppState::above_active(d);
            let mut made = None;
            d.apply("Put pixels", |doc, ids| {
                let name = name.unwrap_or_else(|| format!("Layer {}", crate::layer_ops::count_layers(doc) + 1));
                let mut layer = Layer::new_raster(ids.layer(), ids.object(), name, *image);
                if let LayerContent::Objects(objects) = &mut layer.content
                    && let ObjectKind::Pixels(p) = &mut objects[0].kind
                {
                    p.offset = [rect.x0, rect.y0];
                }
                made = Some(layer.id);
                doc.insert(pos, layer)
            })
            .map_err(|e| e.to_string())?;
            Ok(made.expect("added"))
        }
        (Some(target), Content::Pixels(pixels)) => {
            pixels_go_into(d.doc(), target)?;
            d.apply("Put pixels", |doc, ids| {
                let l = doc.layer_mut(target).ok_or(opal_core::document::TreeError::NoSuchLayer(target))?;
                let LayerContent::Objects(objects) = &mut l.content else { unreachable!("checked") };
                if objects.is_empty() {
                    let mut image = RasterImage::new();
                    image.write_rect(&rect, &pixels);
                    objects.push(opal_core::document::Object::pixels(ids.object(), image));
                } else if let ObjectKind::Pixels(p) = &mut objects[0].kind {
                    let local = rect.translate(-p.offset[0], -p.offset[1]);
                    Arc::make_mut(&mut p.image).write_rect(&local, &pixels);
                }
                Ok::<(), opal_core::document::TreeError>(())
            })
            .map_err(|e| e.to_string())?;
            Ok(target)
        }
        _ => unreachable!("an image is made for a new layer, pixels for one there"),
    })();
    d.groups = before;
    into.map(|layer| json!({ "layer": layer.0 }))
}

/// The methods clients give in their own way, not as they are: the list of methods itself,
/// and those of pixels, which pass through shared memory (the Python package makes them
/// numpy arrays; an assistant sees an image as `image` gives it).
pub const OWN_WAY: &[&str] = &["methods", "pixels", "put_pixels", "release_pixels"];

/// How long shared memory pixels gave is kept, if the caller never releases it.
const KEEP_SHARED: std::time::Duration = std::time::Duration::from_secs(60);

/// `Name` (a variant's name) in snake case: `SaveAs` → `save_as`.
fn snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// Every method of the API: the commands that have parameterized forms, then the queries
/// (made once).
pub fn methods() -> &'static [Method] {
    static METHODS: std::sync::OnceLock<Vec<Method>> = std::sync::OnceLock::new();
    METHODS.get_or_init(make_methods)
}

fn make_methods() -> Vec<Method> {
    let commands = Cmd::ALL.into_iter().filter_map(|cmd| {
        let params = params(cmd)?;
        let help = cmd.info().description;
        Some(Method {
            name: snake(&format!("{cmd:?}")),
            help: api_help(cmd).map_or_else(|| help.to_owned(), |more| format!("{help} {more}")),
            params,
            cmd: Some(cmd),
            role: Role::Command,
        })
    });
    let others = QUERIES.iter().map(|&(name, help, params)| (name, help, params, Role::Query));
    let others = others.chain(CHANGES.iter().map(|&(name, help, params)| (name, help, params, Role::Command)));
    let others = others.chain(CONNECTION.iter().map(|&(name, help, params)| (name, help, params, Role::Connection)));
    commands
        .chain(others.map(|(name, help, params, role)| Method {
            name: name.to_owned(),
            help: help.to_owned(),
            params,
            cmd: None,
            role,
        }))
        .collect()
}

/// What the API's help on command `cmd` says after its description in the registry (which
/// is written for the window): how a call of it differs from the command there, and what it
/// answers.
fn api_help(cmd: Cmd) -> Option<String> {
    let box_answer = "where its box ended (box: x and y of its anchor point, from the point x and y count from; its \
                      width and height; its angle, in degrees clockwise)";
    let pasted = "; with no image open, with the new image (document) it made";
    Some(match cmd {
        Cmd::Paste => format!(
            "The box is applied at once: it starts at the image's own size, centered on the canvas (never shrunk to \
             fit it, whatever the preference: fit says how to fit it), then takes the numbers given. Answers with \
             the layer it went onto (layer) and {box_answer}{pasted}."
        ),
        Cmd::PasteInPlace => format!(
            "The box is applied at once: it starts at the image's own size, where it was copied from (a copy made in \
             Opal Studio; anything else at the canvas's top-left corner), then takes the numbers given. Answers \
             with the layer it went onto (layer) and {box_answer}{pasted}."
        ),
        Cmd::Place => format!(
            "The box is applied at once: it starts at the file's own size (its print size, if print_size says), \
             centered on the canvas, never shrunk to fit it, whatever the preference (Transform › Shrink large \
             pastes to fit): fit says how to fit it. Then it takes the numbers given. Answers with the layer it \
             went onto (layer) and {box_answer}."
        ),
        Cmd::Transform => format!("The box is applied at once. Answers with the layers (layers) and {box_answer}."),
        Cmd::SelectSubject => "With something selected it looks within it, as in the window, unless \
                               combine says otherwise: the model then sees only the rectangle round what is \
                               selected, at its full input size, which gives finer edges on a large picture. \
                               Answers once the model has run, with what is selected then, as the selection query \
                               tells it."
            .to_owned(),
        Cmd::ToggleVisible | Cmd::ToggleLock => {
            let (does, flag) =
                if cmd == Cmd::ToggleVisible { ("shown or hidden", "visible") } else { ("locked or not", "locked") };
            format!(
                "Here it acts on the layers given, or else on the selected ones: each {does} as {flag} says, or \
                 else the opposite of what it is, all as one step of history (none if nothing changes). Answers \
                 with the layers it acted on (layers)."
            )
        }
        _ => return None,
    })
}

/// The arguments of a call, checked against its method's parameters, with the values that
/// stand for those left out where they are fixed.
#[derive(Debug)]
pub struct Args(Map<String, Value>);

impl Args {
    /// Checks `given` against `params`: no unknown name, each value of its kind and in its
    /// range, each required one given.
    pub fn check(params: &[Param], given: &Map<String, Value>) -> Result<Args, String> {
        if let Some(unknown) = given.keys().find(|k| !params.iter().any(|p| p.name == *k)) {
            let known: Vec<&str> = params.iter().map(|p| p.name).collect();
            return Err(if known.is_empty() {
                format!("\"{unknown}\" is not a parameter: it takes none")
            } else {
                format!("\"{unknown}\" is not a parameter (it takes {})", known.join(", "))
            });
        }
        let mut out = Map::new();
        for p in params {
            let value = match (given.get(p.name), p.otherwise) {
                (Some(Value::Null) | None, Otherwise::Required) => return Err(format!("\"{}\" must be given", p.name)),
                (Some(Value::Null) | None, Otherwise::Now(_)) => continue,
                (Some(Value::Null) | None, Otherwise::Value(json)) => {
                    serde_json::from_str(json).expect("a parameter's default is valid JSON")
                }
                (Some(v), _) => v.clone(),
            };
            check_value(p, &value)?;
            out.insert(p.name.to_owned(), value);
        }
        Ok(Args(out))
    }

    fn get(&self, name: &str) -> Option<&Value> {
        self.0.get(name)
    }

    /// The value of a parameter that is there (given, or fixed when left out).
    fn int(&self, name: &str) -> i64 {
        self.opt_int(name).unwrap_or_else(|| panic!("\"{name}\" was checked to be there"))
    }

    fn opt_int(&self, name: &str) -> Option<i64> {
        self.get(name).and_then(Value::as_i64)
    }

    fn number(&self, name: &str) -> f64 {
        self.opt_number(name).unwrap_or_else(|| panic!("\"{name}\" was checked to be there"))
    }

    fn opt_number(&self, name: &str) -> Option<f64> {
        self.get(name).and_then(Value::as_f64)
    }

    /// A canvas side, in whole pixels, if given (once [`worked_out`](Self::worked_out)).
    fn side(&self, name: &str) -> Option<u32> {
        self.opt_number(name).map(crate::lengths::whole_side)
    }

    /// These arguments with the numbers of those `params` that `which` takes worked out: a
    /// length in pixels (a number in the call's `unit`, converted at `scope`'s resolution),
    /// an angle in degrees, a number; given as an expression, worked out in `scope`. Each
    /// must then be in its parameter's range. An expression for a parameter named in
    /// `later` is left as it is: a box's, worked out once the box is open (see [`BoxArgs`]).
    fn worked_out(
        mut self,
        params: &[Param],
        scope: &Scope,
        later: &[&str],
        which: impl Fn(&Param) -> bool,
    ) -> Result<Args, String> {
        let unit = self.text("unit").and_then(Unit::from_name).unwrap_or(Unit::Px);
        let ppi = scope.ppi;
        for p in params.iter().filter(|p| which(p)) {
            let Some(v) = self.0.get_mut(p.name) else { continue };
            let text = v.as_str().map(str::to_owned);
            if text.is_some() && later.contains(&p.name) {
                continue;
            }
            let work = |want, unit| -> Result<f64, String> {
                let text = text.as_deref().expect("an expression");
                let scope = Scope { unit, ..*scope };
                Expr::parse(text).and_then(|e| e.eval(&scope, want)).map_err(|e| expr_error(p.name, text, &e))
            };
            // What a value out of range was given as, said after it.
            let given = || text.as_ref().map_or(String::new(), |t| format!(", what \"{t}\" comes to"));
            match p.kind {
                Kind::Length { min, max } => {
                    let px = match &text {
                        Some(_) => work(Want::Length, unit)?,
                        None => unit.to_px(v.as_f64().expect("checked"), ppi),
                    };
                    if !(min..=max).contains(&px) {
                        // A length typed in a unit is told in it too.
                        let typed = match text.as_deref() {
                            Some(t) => parse_length(t),
                            None => Some((v.as_f64().expect("checked"), None)),
                        };
                        let told = match typed {
                            Some((value, u)) if u.unwrap_or(unit) != Unit::Px => {
                                let u = u.unwrap_or(unit);
                                format!("{value} {u}, which is {px} pixels at {ppi} pixels per inch")
                            }
                            Some(_) => format!("{px}"),
                            None => format!("{px}{}", given()),
                        };
                        return Err(format!("\"{}\" must lie between {min} and {max} pixels, not {told}", p.name));
                    }
                    *v = json!(px);
                }
                Kind::Number { min, max } | Kind::Angle { min, max } if text.is_some() => {
                    let want = if matches!(p.kind, Kind::Angle { .. }) { Want::Angle } else { Want::Number };
                    let x = work(want, unit)?;
                    if !(min..=max).contains(&x) {
                        return Err(format!("\"{}\" must lie between {min} and {max}, not {x}{}", p.name, given()));
                    }
                    *v = json!(x);
                }
                Kind::Int { min, max } | Kind::Pixels { min, max } if text.is_some() => {
                    let x = if matches!(p.kind, Kind::Pixels { .. }) {
                        // In whole pixels, whatever the call's unit: a bare number is pixels.
                        work(Want::Pixels, Unit::Px)?.round()
                    } else {
                        let x = work(Want::Number, unit)?;
                        if x.fract() != 0.0 {
                            return Err(format!("\"{}\" must be a whole number, not {x}{}", p.name, given()));
                        }
                        x
                    };
                    if !(min as f64..=max as f64).contains(&x) {
                        return Err(format!("\"{}\" must lie between {min} and {max}, not {x}{}", p.name, given()));
                    }
                    *v = json!(x as i64);
                }
                _ => {}
            }
        }
        Ok(self)
    }

    fn flag(&self, name: &str) -> Option<bool> {
        self.get(name).and_then(Value::as_bool)
    }

    fn text(&self, name: &str) -> Option<&str> {
        self.get(name).and_then(Value::as_str)
    }

    fn path(&self, name: &str) -> PathBuf {
        PathBuf::from(self.text(name).unwrap_or_else(|| panic!("\"{name}\" was checked to be there")))
    }

    fn document(&self) -> Option<DocId> {
        self.opt_int("document").map(|d| DocId(d as u64))
    }

    fn layer(&self) -> Option<LayerId> {
        self.opt_int("layer").map(|l| LayerId(l as u64))
    }

    fn above(&self) -> Option<LayerId> {
        self.opt_int("above").map(|l| LayerId(l as u64))
    }

    fn layers(&self) -> Option<Vec<LayerId>> {
        let ids = self.get("layers")?.as_array()?;
        Some(ids.iter().filter_map(Value::as_i64).map(|l| LayerId(l as u64)).collect())
    }
}

/// Where an API call puts a box, in pixels, its anchor point (`at`) from the point `from`:
/// each number given replaces the box's own; a side left out keeps the box's proportions if
/// the other is given; and with both, `fit` says how they are taken.
#[derive(Clone, Debug, Default)]
pub struct BoxArgs {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub angle: Option<f64>,
    pub fit: Fit,
    /// The point of the box (and of a rectangle given) that `x` and `y` give, and that a
    /// size or angle scales and turns about (see [`box_fields::POINTS`]).
    ///
    /// [`box_fields::POINTS`]: crate::box_fields::POINTS
    pub at: [f64; 2],
    /// The point `x` and `y` count from, in the document: located when the call is made,
    /// so a paste whose clipboard is read later, or a box moving the layer counted from,
    /// counts from where it was then.
    pub from: [f64; 2],
    /// What `from` is the point of: kept with a placement, to be counted from again.
    pub origin: crate::box_fields::Origin,
    /// Numbers given as expressions, to be worked out once the box is open (they may name
    /// it: `x + 1cm`), each in place of its number (see [`worked_out`](Self::worked_out)).
    pub typed: Vec<Typed>,
}

/// One of a box's numbers given as an expression.
#[derive(Clone, Debug)]
pub struct Typed {
    pub field: BoxNumber,
    pub expr: Expr,
    /// As it was given, for what is said about it.
    pub text: String,
    /// What a bare number in it is in (the call's `unit`).
    pub unit: Unit,
    /// What it may come to: in pixels, or for the angle, in degrees.
    pub range: (f64, f64),
}

/// What box number `n` may come to, as the calls that place a box take it: in pixels, or
/// for the angle, in degrees.
pub(crate) fn box_range(n: BoxNumber) -> (f64, f64) {
    let p = match n {
        BoxNumber::X => BOX_X,
        BoxNumber::Y => BOX_Y,
        BoxNumber::Width => BOX_WIDTH,
        BoxNumber::Height => BOX_HEIGHT,
        BoxNumber::Angle => BOX_ANGLE,
    };
    match p.kind {
        Kind::Length { min, max } | Kind::Angle { min, max } => (min, max),
        kind => unreachable!("a box's number is a length or an angle, not {kind:?}"),
    }
}

/// The parameters a box's call gives as numbers: worked out once the box is open, if
/// expressions.
const BOXED: [&str; 5] = ["x", "y", "width", "height", "angle"];

/// Whether `method` puts a box somewhere (its numbers counted from a point it is told).
fn takes_box(method: &Method) -> bool {
    method.params.iter().any(|p| p.name == "from_anchor") && method.params.iter().any(|p| p.name == "x")
}

/// How a box given both a width and a height takes them; given neither, how it takes the
/// canvas (see [`BOX_FIT`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fit {
    /// Stretched to them (given neither, left as it is).
    #[default]
    Stretch,
    /// As large as fits inside them, in its own proportions, centered on them.
    Inside,
    /// As small as covers them, in its own proportions, centered on them.
    Cover,
    /// As [`Inside`](Self::Inside), but never enlarged.
    Shrink,
}

impl BoxArgs {
    /// The box `args` give to a method of `params` (once worked out: its expressions kept for
    /// the box), counted from the point their `from_layer` and `from_anchor` give in `doc`
    /// (as it is when the call is made; a new image's canvas corner, with none open), or why
    /// there is no such point.
    fn of(args: &Args, params: &[Param], doc: Option<&opal_core::document::Document>) -> Result<BoxArgs, String> {
        let origin = origin_of(args);
        let from = match doc {
            Some(doc) => located(&origin, doc)?,
            None if args.get("from_layer").is_some() => {
                return Err("No image is open, so there is no layer to count from.".to_owned());
            }
            None => [0.0, 0.0],
        };
        let unit = args.text("unit").and_then(Unit::from_name).unwrap_or(Unit::Px);
        let mut typed = Vec::new();
        for (field, name) in BoxNumber::ALL {
            let Some(text) = args.text(name) else { continue };
            let range = match params.iter().find(|p| p.name == name).map(|p| p.kind) {
                Some(Kind::Length { min, max } | Kind::Angle { min, max }) => (min, max),
                kind => unreachable!("a box's {name} is a length or an angle, not {kind:?}"),
            };
            let expr = Expr::parse(text).expect("checked to read");
            typed.push(Typed { field, expr, text: text.to_owned(), unit, range });
        }
        Ok(BoxArgs {
            x: args.opt_number("x"),
            y: args.opt_number("y"),
            width: args.opt_number("width"),
            height: args.opt_number("height"),
            angle: args.opt_number("angle"),
            typed,
            fit: match args.text("fit") {
                Some("inside") => Fit::Inside,
                Some("cover") => Fit::Cover,
                Some("shrink") => Fit::Shrink,
                _ => Fit::Stretch,
            },
            at: crate::box_fields::point(args.text("anchor").unwrap_or("top-left")),
            from,
            origin,
        })
    }

    /// These numbers with the expressions given worked out, in image `doc` (as it was before
    /// the box opened) at `ppi`, for the box `own` (its numbers as these count them).
    pub fn worked_out(&self, doc: &opal_core::document::Document, ppi: f64, own: Own) -> Result<BoxArgs, String> {
        let mut out = BoxArgs { typed: Vec::new(), ..self.clone() };
        for t in &self.typed {
            let want = if t.field == BoxNumber::Angle { Want::Angle } else { Want::Length };
            let scope = Scope { doc: Some(doc), ppi, unit: t.unit, origin: self.from, own: Some(own) };
            let name = t.field.name();
            let v = t.expr.eval(&scope, want).map_err(|e| expr_error(name, &t.text, &e))?;
            let (min, max) = t.range;
            if !(min..=max).contains(&v) {
                let unit = if want == Want::Angle { "" } else { " pixels" };
                return Err(format!(
                    "\"{name}\" must lie between {min} and {max}{unit}, not {v}, what \"{}\" comes to",
                    t.text
                ));
            }
            *match t.field {
                BoxNumber::X => &mut out.x,
                BoxNumber::Y => &mut out.y,
                BoxNumber::Width => &mut out.width,
                BoxNumber::Height => &mut out.height,
                BoxNumber::Angle => &mut out.angle,
            } = Some(v);
        }
        Ok(out)
    }

    /// Whether the box is fitted to a rectangle (see [`BOX_FIT`]), whose numbers these are
    /// rather than the box's: the one the width and height make, or with neither, the
    /// canvas.
    fn fits(&self) -> bool {
        self.fit != Fit::Stretch && self.width.is_some() == self.height.is_some()
    }

    /// The box `p` (as the document has it, its position that of the point [`at`](Self::at))
    /// with these numbers put in, counted from [`from`](Self::from); its size as given, or
    /// kept in proportion. (A fit inside or covering a rectangle is [`place_box`]'s.)
    pub fn applied(&self, p: &crate::transform::Params) -> crate::transform::Params {
        let corner = self.from;
        let (w, h) = match (self.width, self.height) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, p.height * w / p.width),
            (None, Some(h)) => (p.width * h / p.height, h),
            (None, None) => (p.width, p.height),
        };
        crate::transform::Params {
            x: self.x.map_or(p.x, |x| corner[0] + x),
            y: self.y.map_or(p.y, |y| corner[1] + y),
            width: w,
            height: h,
            angle: self.angle.unwrap_or(p.angle),
            mirrored: p.mirrored,
        }
    }
}

/// Puts the transform box open on `d` where `place` says, or says why it cannot go there,
/// leaving it as it was. To be fitted (see [`BOX_FIT`]), the box is turned as asked, then
/// fitted, as it is turned, into the rectangle the sides given make on the canvas, or with
/// none given the canvas's (placed by its point `at` at `x` and `y` if they are given, else
/// at the box's own point, or where the canvas is); otherwise its numbers are put in (see
/// [`BoxArgs::applied`]).
pub(crate) fn place_box(d: &mut crate::doc::DocState, place: &BoxArgs) -> Result<(), String> {
    let corner = place.from;
    let canvas = d.doc().canvas.rect().to_f();
    let s = d.transform.as_ref().expect("a box is open");
    let at = place.at;
    let p = s.params_at(at);
    // Expressions given are worked out in the image as it was before the box opened, for
    // the box as it is.
    let own = Own { x: p.x - corner[0], y: p.y - corner[1], width: p.width, height: p.height, angle: p.angle };
    let given = place;
    let place = &place.worked_out(d.history.doc(), d.doc().resolution, own)?;
    let s = d.transform.as_ref().expect("a box is open");
    let m = if place.fits() {
        // The rectangle's sides, and where its point `at` is unless x and y say.
        let (w, h, own) = match (place.width, place.height) {
            (Some(w), Some(h)) => (w, h, [p.x, p.y]),
            _ => {
                let (w, h) = (canvas.width(), canvas.height());
                (w, h, [canvas.x0 + at[0] * w, canvas.y0 + at[1] * h])
            }
        };
        let turned = s.edited(&p, &crate::transform::Params { angle: place.angle.unwrap_or(p.angle), ..p }, at);
        let x = place.x.map_or(own[0], |x| corner[0] + x) - at[0] * w;
        let y = place.y.map_or(own[1], |y| corner[1] + y) - at[1] * h;
        let rect = opal_core::geom::FRect::new(x, y, x + w, y + h);
        let most = if place.fit == Fit::Shrink { 1.0 } else { f64::INFINITY };
        crate::transform::fitted_by(turned, &s.frame, &rect, place.fit == Fit::Cover, most)
    } else {
        s.edited(&p, &place.applied(&p), at)
    };
    if let Some(why) = d.box_refused(&m) {
        let mut why = why.to_owned();
        why[..1].make_ascii_uppercase();
        return Err(format!("{why}."));
    }
    d.set_box(m, None);
    // What was given as expressions, for the layers to be placed so again: not the sides
    // and position of a rectangle the box was fitted into, which are not the box's.
    let s = d.transform.as_mut().expect("a box is open");
    let anchor = crate::box_fields::index_of(at);
    let fitted = place.fits();
    for t in given.typed.iter().filter(|t| !fitted || t.field == BoxNumber::Angle) {
        let side = matches!(t.field, BoxNumber::Width | BoxNumber::Height);
        let keep = side && place.width.is_none() != place.height.is_none();
        s.given.push(crate::transform::Given {
            number: t.field,
            expr: t.expr.clone(),
            unit: t.unit,
            anchor,
            origin: given.origin,
            keep,
        });
    }
    // A position given as a plain number is given too, in pixels (what the call's numbers
    // come to): counted from a layer, it depends on where that layer is, and a placement keeps
    // it (`transform::placement_made` decides).
    for (number, v) in [(BoxNumber::X, given.x), (BoxNumber::Y, given.y)] {
        let typed = given.typed.iter().any(|t| t.field == number);
        if let (Some(v), false, false) = (v, typed, fitted) {
            let expr = opal_core::expr::Expr::parse(&v.to_string()).expect("a number reads");
            let origin = given.origin;
            s.given.push(crate::transform::Given { number, expr, unit: Unit::Px, anchor, origin, keep: false });
        }
    }
    Ok(())
}

/// What is wrong with expression `text`, given for parameter `name`, and where.
fn expr_error(name: &str, text: &str, e: &opal_core::expr::Error) -> String {
    let at = match text.get(e.at.clone()) {
        Some(part) if !part.is_empty() => format!("at \"{part}\" in \"{text}\""),
        _ => format!("at the end of \"{text}\""),
    };
    format!("\"{name}\": {} ({at})", e.message)
}

/// What `args` say x and y count from (`from_layer`, `from_anchor`).
fn origin_of(args: &Args) -> crate::box_fields::Origin {
    use crate::box_fields::{Base, Origin, point_index};
    Origin {
        base: args.opt_int("from_layer").map_or(Base::Canvas, |l| Base::Layer(LayerId(l as u64))),
        point: point_index(args.text("from_anchor").unwrap_or("top-left")),
    }
}

/// Where `origin` is in `doc`, or why it cannot be counted from.
fn located(origin: &crate::box_fields::Origin, doc: &opal_core::document::Document) -> Result<[f64; 2], String> {
    origin.locate(doc).ok_or_else(|| match origin.base {
        crate::box_fields::Base::Layer(id) if doc.layer(id).is_some() => {
            format!("Layer {} holds nothing, so there is nothing of it to count from.", id.0)
        }
        crate::box_fields::Base::Layer(id) => format!("There is no layer {} in the image.", id.0),
        crate::box_fields::Base::Canvas => unreachable!("the canvas is always there"),
        crate::box_fields::Base::Selection => unreachable!("scripts count from no selection (see origin_of)"),
    })
}

/// Rewrites the metadata of the file `args` name as their `changes` say (see
/// `metadata::file::rewrite`); answers with all of it.
fn set_file_metadata_by_args(args: &Args) -> Result<Value, String> {
    use opal_io::metadata::{file, json};
    let path = args.path("path");
    let changes = args.get("changes").expect("required").clone();
    let meta = file::rewrite(&path, |m| json::changed(m, &changes)).map_err(|e| format!("set_file_metadata: {e}"))?;
    Ok(json::to_json(&meta))
}

/// `value` with `notes` added to its "notes", if there are any.
pub(crate) fn with_notes(mut value: Value, notes: Vec<String>) -> Value {
    if !notes.is_empty()
        && let Value::Object(fields) = &mut value
        && let Some(list) = fields.entry("notes").or_insert_with(|| json!([])).as_array_mut()
    {
        list.extend(notes.into_iter().map(Value::from));
    }
    value
}

/// The width and height `args` give (once in pixels) for a canvas `c` wide and tall: as
/// given, or one given and the other in proportion, or the canvas's. Refused past the
/// largest side.
fn sides(args: &Args, c: (u32, u32)) -> Result<(u32, u32), String> {
    let ratio = |given: f64, a: u32, b: u32| (given * f64::from(b) / f64::from(a)).round().max(1.0);
    let (w, h) = match (args.opt_number("width"), args.opt_number("height")) {
        (Some(w), Some(h)) => (w.round(), h.round()),
        (Some(w), None) => (w.round(), ratio(w, c.0, c.1)),
        (None, Some(h)) => (ratio(h, c.1, c.0), h.round()),
        (None, None) => (f64::from(c.0), f64::from(c.1)),
    };
    if w.max(h) > f64::from(MAX_SIDE) {
        return Err(format!(
            "in proportion, that is {w} × {h} pixels, past the most a side can be ({MAX_SIDE}): give both sides."
        ));
    }
    Ok((w.max(1.0) as u32, h.max(1.0) as u32))
}

/// Whether scripts may change preference `d`: not those of scripting (what runs scripts,
/// who may connect, which would let a script or an assistant give itself more than it
/// has), nor curves, which are drawn.
fn settable(d: &crate::settings::Def) -> bool {
    d.section != "Scripting" && !matches!(d.kind, crate::settings::Kind::Curve { .. })
}

/// A setting's value as JSON: a color as [red, green, blue, alpha].
fn setting_json(v: &crate::settings::Value) -> Value {
    use crate::settings::Value as Set;
    match v {
        Set::Bool(b) => json!(b),
        Set::Float(f) => json!(f),
        Set::Choice(c) | Set::Text(c) => json!(c),
        Set::Color(c) => json!(c),
        Set::Curve(c) => serde_json::to_value(c).unwrap_or(Value::Null),
    }
}

/// Whether `value` is of `p`'s kind and in its range.
fn check_value(p: &Param, value: &Value) -> Result<(), String> {
    let name = p.name;
    let id = |v: &Value| v.as_i64().is_some_and(|i| i >= 0);
    let ok = match p.kind {
        Kind::Bool => value.is_boolean(),
        // An expression must read; what it comes to is checked once worked out.
        Kind::Int { .. } | Kind::Pixels { .. } | Kind::Number { .. } | Kind::Angle { .. } | Kind::Length { .. }
            if value.is_string() =>
        {
            let text = value.as_str().expect("checked");
            return Expr::parse(text).map(|_| ()).map_err(|e| expr_error(name, text, &e));
        }
        Kind::Int { min, max } | Kind::Pixels { min, max } => match value.as_i64() {
            Some(i) if (min..=max).contains(&i) => true,
            Some(i) => return Err(format!("\"{name}\" must lie between {min} and {max}, not {i}")),
            None => false,
        },
        Kind::Number { min, max } | Kind::Angle { min, max } => match value.as_f64() {
            Some(x) if (min..=max).contains(&x) => true,
            Some(x) => return Err(format!("\"{name}\" must lie between {min} and {max}, not {x}")),
            None => false,
        },
        Kind::Length { .. } => value.as_f64().is_some_and(f64::is_finite),
        Kind::Any => true,
        Kind::Text => value.as_str().is_some_and(|s| !s.trim().is_empty()),
        Kind::Path => match value.as_str() {
            Some(p) if std::path::Path::new(p).is_absolute() => true,
            Some(p) => {
                return Err(format!(
                    "\"{name}\" must be an absolute path (the editor's folder is not the caller's), not \"{p}\""
                ));
            }
            None => false,
        },
        Kind::Paths => match value.as_array() {
            Some(paths) if !paths.is_empty() => {
                for p in paths {
                    match p.as_str() {
                        Some(p) if std::path::Path::new(p).is_absolute() => {}
                        Some(p) => {
                            return Err(format!(
                                "\"{name}\" must be absolute paths (the editor's folder is not the caller's), not \"{p}\""
                            ));
                        }
                        None => return Err(format!("\"{name}\" must be a list of paths, which are text")),
                    }
                }
                true
            }
            _ => false,
        },
        Kind::Choice(words) => match value.as_str() {
            Some(w) if words.contains(&w) => true,
            Some(w) => return Err(format!("\"{name}\" must be one of {}, not \"{w}\"", words.join(", "))),
            None => false,
        },
        Kind::Document | Kind::Layer => id(value),
        Kind::Layers => value.as_array().is_some_and(|a| !a.is_empty() && a.iter().all(id)),
        // Each as far from the canvas's corner as a box's may be put, and no more of them than
        // an outline may have.
        Kind::Points { min } => value.as_array().is_some_and(|a| {
            let near = |v: &Value| v.as_f64().is_some_and(|v| v.abs() <= crate::box_fields::FAR);
            let point = |p: &Value| p.as_array().is_some_and(|xy| xy.len() == 2 && xy.iter().all(near));
            (min..=opal_core::selection::MOST_POINTS).contains(&a.len()) && a.iter().all(point)
        }),
        Kind::Outline => given_outline(value, true).is_some(),
        Kind::Falloff => {
            use serde::Deserialize;
            // A name, or an object of a curve alone (not a name as an object's key).
            let curve_given = value.as_object().is_some_and(|o| o.len() == 1 && o.contains_key("custom"));
            if value.is_object() && !curve_given {
                return Err(format!("\"{name}\" must be {}, not {value}", kind_text(p.kind)));
            }
            match opal_core::modify::Falloff::deserialize(value) {
                // A curve made other than given (a point moved within 0 to 1, or one too near
                // the next taken out), or not given as an object of points: refused, not
                // changed quietly.
                Ok(opal_core::modify::Falloff::Custom(curve)) => {
                    let given = value.pointer("/custom/points").and_then(|p| Vec::<[f64; 2]>::deserialize(p).ok());
                    let mut given = given.unwrap_or_default();
                    given.sort_by(|a, b| a[0].total_cmp(&b[0]));
                    if given != curve.points() {
                        return Err(format!(
                            "\"{name}\"'s curve must be {{\"custom\": {{\"points\": [[x, y], ...]}}}}, each point \
                             within 0 to 1 and at least {} across from the next",
                            opal_core::curve::MIN_GAP
                        ));
                    }
                    true
                }
                Ok(_) => true,
                // A name not one of them, or a curve not right: said so.
                Err(why) if value.is_object() => return Err(format!("\"{name}\" is not a falloff's curve: {why}")),
                Err(_) => false,
            }
        }
    };
    if ok { Ok(()) } else { Err(format!("\"{name}\" must be {}, not {value}", kind_text(p.kind))) }
}

/// What a value of `kind` is, in words.
pub fn kind_text(kind: Kind) -> std::borrow::Cow<'static, str> {
    let text = match kind {
        Kind::Points { min } => {
            return format!("a list of {min} to a million points, each [x, y] within 1e7 pixels").into();
        }
        Kind::Outline => {
            "an outline as the selection query tells one (start, segments, and joins and symmetry if wanted), \
             of 3 to a million points (a symmetric outline's slice, 2), each [x, y] within 1e7 pixels, a join for \
             each point if any"
        }
        Kind::Falloff => "\"gaussian\" or \"linear\", or {\"custom\": {\"points\": [[x, y], ...]}}, each within 0 to 1",
        Kind::Bool => "true or false",
        Kind::Int { .. } => "a whole number, or an expression",
        Kind::Number { .. } => "a number, or an expression",
        Kind::Length { .. } => "a number, or an expression: a length with its unit (\"8.5in\"), or arithmetic",
        Kind::Angle { .. } => "a number of degrees, or an expression",
        Kind::Pixels { .. } => "a whole number of pixels, or an expression",
        Kind::Any => "a value",
        Kind::Text => "text that is not blank",
        Kind::Path => "a file's path",
        Kind::Paths => "a list of files' absolute paths, not empty",
        Kind::Choice(_) => "one of its words",
        Kind::Document => "an image's id",
        Kind::Layer => "a layer's id",
        Kind::Layers => "a list of layers' ids, not empty",
    };
    text.into()
}

/// What a call answers.
#[derive(Debug, PartialEq)]
pub enum Reply {
    /// Done: what it gives back, or why it could not be done.
    Now(Result<Value, String>),
    /// Started (a file being written): its answer comes as [`AppState::answers`] does
    /// this number's.
    Later(u64),
}

impl AppState {
    /// Calls method `name` of the API with the arguments `given`: carries out the command
    /// (or answers the query) as the interface would, without asking anything.
    #[cfg(test)]
    pub fn call(&mut self, name: &str, given: &Map<String, Value>, ctx: &egui::Context) -> Reply {
        self.call_heard(true, name, given, ctx)
    }

    /// [`call`](Self::call); but unless `heard`, no one reads the answer (the call was a
    /// notification), so what would have been told in a dialog is told in one after all.
    fn call_heard(&mut self, heard: bool, name: &str, given: &Map<String, Value>, ctx: &egui::Context) -> Reply {
        let Some(method) = method(name) else {
            return Reply::Now(Err(format!("There is no method \"{name}\".")));
        };
        if method.role == Role::Connection {
            return Reply::Now(Err(format!("{name} is about a connection to the editor, which answers it.")));
        }
        let args = match Args::check(method.params, given) {
            Ok(args) => args,
            Err(why) => return Reply::Now(Err(format!("{name}: {why}."))),
        };
        let args = match self.worked_out_args(method, args) {
            Ok(args) => args,
            Err(why) => return Reply::Now(Err(format!("{name}: {why}."))),
        };
        let told = if heard { self.messages.len() } else { usize::MAX };
        let notice = self.notice.clone();
        // The image and layers the user had, to put back if the change is refused (it makes
        // those it names the active ones).
        let view = (method.role == Role::Command).then(|| {
            (self.active_doc, self.docs.iter().map(|d| (d.id, d.layer_selection_state())).collect::<Vec<_>>())
        });
        self.calling = Some(Calling { name: name.to_owned(), heard, view, layers_back: None });
        let reply = match method.cmd {
            Some(cmd) => self.carry_out(cmd, method.params, &args, ctx),
            None if method.name == "image" => self.image_by_args(&args, ctx),
            None if method.name == "pixels" => self.pixels_by_args(&args, ctx),
            None if method.name == "put_pixels" => self.put_pixels_by_args(&args, ctx),
            None if method.name == "crop" => match self.crop_by_args(&args) {
                Ok(()) => self.reply_when_done(|st, id| st.canvas_json_of(id)),
                Err(why) => Reply::Now(Err(why)),
            },
            None if method.name == "select_rectangle" => {
                Reply::Now(self.select_by_args(opal_core::mask::ShapeKind::Rectangle, &args))
            }
            None if method.name == "select_ellipse" => {
                Reply::Now(self.select_by_args(opal_core::mask::ShapeKind::Ellipse, &args))
            }
            None if method.name == "select_outline" => Reply::Now(self.select_outline_by_args(&args)),
            None if method.name == "measure" => Reply::Now(self.measure_by_args(&args)),
            None if method.name == "add_color_sampler" => Reply::Now(self.sampler_by_args(None, &args)),
            None if method.name == "move_color_sampler" => {
                Reply::Now(self.sampler_by_args(Some(args.int("number")), &args))
            }
            None if method.name == "delete_color_sampler" => Reply::Now(self.delete_sampler_by_args(&args)),
            None if method.name == "remove_selection_step" => self.selection_step_by_args(true, &args),
            None if method.name == "edit_selection_step" => self.selection_step_by_args(false, &args),
            None if method.name == "delete_saved_selection" => Reply::Now(self.delete_saved_by_args(&args)),
            None if method.name == "set_preference" => Reply::Now(self.set_preference(&args, ctx)),
            None if method.name == "set_metadata" => Reply::Now(self.set_metadata_by_args(&args)),
            None if method.name == "set_file_metadata" => Reply::Now(set_file_metadata_by_args(&args)),
            None if method.name == "download_model" => self.download_by_args(&args),
            None if method.name == "select_object" => self.select_object_by_args(&args),
            None if method.name == "set_colors" => Reply::Now(self.set_colors_by_args(&args)),
            None if method.name == "set_layers" => Reply::Now(self.set_layers_by_args(&args)),
            None if method.name == "move_layer" => Reply::Now(self.move_layer_by_args(&args)),
            None if method.name == "select_layers" => Reply::Now(self.select_layers_by_args(&args)),
            None if method.name == "paint" => Reply::Now(self.paint_by_args(&args)),
            None if method.name == "bucket_fill" => self.bucket_fill_by_args(&args),
            None if method.name == "magic_wand" => self.magic_wand_by_args(&args),
            None if method.name == "delete_model" => Reply::Now(self.delete_model_by_args(&args)),
            None => Reply::Now(self.answer(&method.name, &args)),
        };
        let calling = self.calling.take().expect("set above");
        let (refusals, notes) = self.told_since(told, notice);
        let reply = match reply {
            Reply::Now(Ok(_)) if !refusals.is_empty() => Reply::Now(Err(refusals.join("\n"))),
            Reply::Now(Ok(value)) if !notes.is_empty() => Reply::Now(Ok(with_notes(value, notes))),
            other => other,
        };
        match (&calling.view, &reply) {
            (Some(view), Reply::Now(Err(_))) => self.restore_view(view.clone()),
            _ => self.layers_back(&calling),
        }
        reply
    }

    /// Selects again the layers the user had selected in the image whose layers `call`
    /// named (and makes their active layer active again), as the call found them, once its
    /// change is made: naming layers chooses what a call acts on, not what the user has
    /// selected. Those the change removed are left out; if it removed every one of them,
    /// the layers stay as the change left them (a merge's result selected, say).
    pub(crate) fn layers_back(&mut self, call: &Calling) {
        let (Some(id), Some((_, views))) = (call.layers_back, &call.view) else { return };
        let Some((_, theirs)) = views.iter().find(|(d, _)| *d == id) else { return };
        self.select_again(id, theirs);
    }

    /// Selects again in image `id` the layers `theirs` says were selected (and makes its
    /// active one active again): those no longer there left out; if none of them is, the
    /// layers stay as they are.
    fn select_again(&mut self, id: DocId, (active, selected): &(Option<LayerId>, std::collections::HashSet<LayerId>)) {
        let Some(d) = self.doc_mut(id) else { return };
        let there = |l: &LayerId| d.doc().layer(*l).is_some();
        let kept: std::collections::HashSet<LayerId> = selected.iter().copied().filter(there).collect();
        if kept.is_empty() && !selected.is_empty() {
            return;
        }
        let active = active.filter(there);
        d.set_layer_selection_state((active, kept));
        // Its active layer gone, the topmost of those left is.
        if active.is_none()
            && let Some(&top) = d.selected_layers().last()
        {
            d.make_active(top);
        }
    }

    /// What `work` does with layer `layer` of image `id` the active one in place of the user's
    /// (the layer a call named for what is put in once read, when the call has returned: a
    /// paste, a file placed or opened as layers, pixels), the user's layers selected again after
    /// it; or with the layers as they are, given none. Refused if that layer is no longer there.
    pub(crate) fn standing_in<T>(
        &mut self,
        id: DocId,
        layer: Option<LayerId>,
        work: impl FnOnce(&mut AppState) -> Result<T, String>,
    ) -> Result<T, String> {
        let Some(layer) = layer else { return work(self) };
        let d = self.doc_mut(id).ok_or("The image was closed meanwhile.")?;
        if d.doc().layer(layer).is_none() {
            return Err(format!("There is no layer {} in the image: it was removed before this was put in.", layer.0));
        }
        let theirs = d.layer_selection_state();
        d.select_layers(&[layer], layer);
        let done = work(self);
        self.select_again(id, &theirs);
        done
    }

    /// Puts the user back on image `id`, if it is open still, as a call refused after the
    /// user may have done more (an edit, a file read) leaves them: not their layers, which
    /// they may have chosen since (see [`restore_view`](Self::restore_view)).
    pub(crate) fn back_to(&mut self, id: DocId) {
        if self.doc(id).is_some() {
            self.show_doc(id);
        }
    }

    /// Puts the user's view back as `view` had it: the active image, and each image's
    /// selected and active layers.
    pub(crate) fn restore_view(&mut self, (active, selections): View) {
        for (id, s) in selections {
            if let Some(d) = self.doc_mut(id) {
                d.set_layer_selection_state(s);
            }
        }
        if let Some(id) = active.filter(|id| self.doc(*id).is_some()) {
            self.show_doc(id);
        }
    }

    /// [`call`](Self::call), made in `groups` (the script run the connection is, the step
    /// the call is in: what it changes in each image is joined into one history state when
    /// each ends: see [`group_ended`](Self::group_ended)), and `heard` unless it is a
    /// notification. A file opened by a notification (one handed over by an editor started
    /// to open it) brings the window to the front.
    pub fn call_from(
        &mut self,
        groups: &[u64],
        heard: bool,
        name: &str,
        given: &Map<String, Value>,
        ctx: &egui::Context,
    ) -> Reply {
        self.docs.iter_mut().for_each(|d| d.groups = groups.to_vec());
        let reply = self.call_heard(heard, name, given, ctx);
        self.docs.iter_mut().for_each(|d| d.groups.clear());
        if !heard && name == "open" {
            self.raise_window = true;
        }
        reply
    }

    /// Group `group` (a script run, or a step a client began: `step`) has ended: in each
    /// image, the states it made one after another become one, labeled `label`, so that one
    /// undo takes back what it did.
    pub fn group_ended(&mut self, group: u64, label: &str, step: bool) {
        self.docs.iter_mut().for_each(|d| d.group_ended(group, label, step));
    }

    /// What would have been told in a dialog since `told` messages were, while the status bar
    /// said `notice`, which comes back with a call's reply instead (the messages taken): the
    /// errors, and refusals (told as information), as the call's failure; the warnings, and a
    /// notice the status bar would have shown, as notes.
    pub(crate) fn told_since(
        &mut self,
        told: usize,
        notice: Option<(String, std::time::Instant)>,
    ) -> (Vec<String>, Vec<String>) {
        let messages: Vec<_> = self.messages.drain(told.min(self.messages.len())..).collect();
        let text = |m: &crate::state::Message| format!("{}: {}", m.title, m.body);
        let refusals: Vec<String> = messages.iter().filter(|m| m.kind != MessageKind::Warning).map(text).collect();
        let mut notes: Vec<String> = messages.iter().filter(|m| m.kind == MessageKind::Warning).map(text).collect();
        if self.notice != notice
            && let Some((said, _)) = &self.notice
        {
            notes.push(said.clone());
        }
        (refusals, notes)
    }

    /// The number a call answered later is answered by (see `answered`).
    fn later_answer(&mut self) -> u64 {
        self.next_answer += 1;
        self.next_answer
    }

    /// The reply to the call being carried out (`calling`), which may have begun an edit of the
    /// active image (see `edits`): once that is applied, what `answer` gives of that image then;
    /// at once, if it began none (nothing, with no image open).
    fn reply_when_done(&mut self, answer: impl FnOnce(&AppState, DocId) -> Value + 'static) -> Reply {
        let Some(id) = self.active_doc else { return Reply::Now(Ok(json!({}))) };
        let begun = self.doc(id).and_then(|d| d.busy.as_ref()).is_some_and(|b| b.answer.is_none());
        if !begun {
            return Reply::Now(Ok(answer(self, id)));
        }
        self.next_answer += 1;
        let n = self.next_answer;
        let call = self.calling.clone().expect("a call's reply");
        // The user's layers are selected again once the edit is applied, not now.
        self.calling.as_mut().expect("a call's reply").layers_back = None;
        let b = self.doc_mut(id).and_then(|d| d.busy.as_mut()).expect("checked above");
        b.answer = Some(crate::edits::Answer { n, call, with: Box::new(answer) });
        Reply::Later(n)
    }

    /// Whether scripts' calls wait now: while the user has a dialog open, holds a button
    /// (`pointer_down`), or has a transform box open, an edit in progress that a command
    /// would commit under them; or while an edit is under way (`edits`), which the script
    /// may have begun and would go on from.
    pub fn scripts_wait(&self, pointer_down: bool) -> bool {
        self.dialog_open() || pointer_down || self.docs.iter().any(|d| d.transform.is_some()) || self.editing()
    }

    /// Answers query `name`.
    fn answer(&mut self, name: &str, args: &Args) -> Result<Value, String> {
        match name {
            "colors" => Ok(colors_json(self)),
            "models" => {
                Ok(json!(opal_ai::catalog::MODELS.iter().map(|m| crate::ai::model_json(self, m)).collect::<Vec<_>>()))
            }
            "documents" => Ok(json!(
                self.docs
                    .iter()
                    .map(|d| {
                        let c = d.doc().canvas;
                        json!({
                            "document": d.id.0,
                            "title": d.title,
                            "path": d.path.as_ref().map(|p| p.display().to_string()),
                            "history": d.keeps_history(),
                            "width": c.width,
                            "height": c.height,
                            "resolution": d.doc().resolution,
                            "unsaved": d.is_dirty(),
                            "active": self.active_doc == Some(d.id),
                        })
                    })
                    .collect::<Vec<_>>()
            )),
            "layers" => {
                let d = self.doc(self.which(args)?).expect("found");
                Ok(json!(d.doc().layers.iter().rev().map(|l| layer_json(l, d)).collect::<Vec<_>>()))
            }
            "history" => {
                let d = self.doc(self.which(args)?).expect("found");
                Ok(history_json(d))
            }
            "selection" => {
                let d = self.doc(self.which(args)?).expect("found");
                Ok(selection_json(d))
            }
            "measurement" => {
                let d = self.doc(self.which(args)?).expect("found");
                Ok(crate::measure_tool::to_json(d))
            }
            "color_samplers" => {
                let id = self.which(args)?;
                Ok(self.samplers_json(id))
            }
            "color_at" => {
                let id = self.which(args)?;
                let d = self.doc_mut(id).expect("found");
                let c = d.doc().canvas;
                let p = [c.x + args.int("x"), c.y + args.int("y")];
                let size = args.text("size").and_then(|s| s.parse().ok()).unwrap_or(1);
                let shown = args.text("shown_as").and_then(crate::color_sampler::Shown::from_id).unwrap_or_default();
                let layers = d.doc().layers.clone();
                let (read, _) = d.readings[0].get(&layers, p, size, false);
                Ok(crate::color_sampler::color_json(&read, shown))
            }
            "saved_selections" => {
                let d = self.doc(self.which(args)?).expect("found");
                Ok(saved_json(d.doc()))
            }
            "metadata" => {
                let d = self.doc(self.which(args)?).expect("found");
                Ok(opal_io::metadata::json::to_json(&d.doc().metadata))
            }
            "file_metadata" => {
                let path = args.path("path");
                let meta = opal_io::metadata::file::of_file(&path).map_err(|e| format!("file_metadata: {e}"))?;
                Ok(opal_io::metadata::json::to_json(&meta))
            }
            "methods" => Ok(describe()),
            "preferences" => Ok(self.preferences_json()),
            "release_pixels" => {
                // Whether or not it is still kept (it goes by itself after a while).
                self.shared_out.remove(args.text("shm").expect("required"));
                Ok(json!({}))
            }
            _ => unreachable!("every query is answered (but `image`, by image_by_args)"),
        }
    }

    /// The image `args` names, or the active one; it must be open.
    fn which(&self, args: &Args) -> Result<DocId, String> {
        match args.document() {
            Some(id) if self.doc(id).is_some() => Ok(id),
            Some(id) => Err(format!("There is no image {}.", id.0)),
            None => self.active_doc.ok_or_else(|| "No image is open.".to_owned()),
        }
    }

    /// Carries out `cmd` with `args`.
    fn carry_out(&mut self, cmd: Cmd, params: &[Param], args: &Args, ctx: &egui::Context) -> Reply {
        let now = |r: Result<Value, String>| Reply::Now(r);
        // The image and layers named become the active ones, as clicking them would make
        // them, so that the command acts on them.
        // (A paste shows its image once it is placed, which may be refused after the call has
        // returned, when nothing would put the user's back.)
        let pastes = matches!(cmd, Cmd::Paste | Cmd::PasteInPlace);
        if params.iter().any(|p| p.kind == Kind::Document) && !pastes {
            match self.which(args) {
                Ok(id) => self.show_doc(id),
                Err(why) => return now(Err(why)),
            }
        }
        // What is put in once read (a paste, a file placed or opened as layers), once the call has
        // returned, takes the layer it goes by with it instead (`standing_in`).
        let read_later = pastes || matches!(cmd, Cmd::Place | Cmd::OpenAsLayers);
        if !read_later && let Err(why) = self.target(args) {
            return now(Err(why));
        }
        // Aligning goes by what the call says it aligns to, not by the Move tool's setting.
        let to = args.text("to").and_then(crate::arrange::To::named).unwrap_or(crate::arrange::To::Layers);
        let refused = match crate::arrange::Arrange::of(cmd) {
            Some(how) => crate::arrange::refused(self, how, to),
            None => availability(self, cmd),
        };
        if let Err(why) = refused {
            return now(Err(format!("{}: {why}", cmd.info().name)));
        }
        let doc = self.active_doc;
        if let Some(how) = crate::arrange::Arrange::of(cmd) {
            return match self.arrange(how, to) {
                Ok(()) => now(Ok(self.selected_layers_json_of(doc.expect("available")))),
                Err(why) => now(Err(format!("{}: {why}", cmd.info().name))),
            };
        }
        match cmd {
            Cmd::New => {
                let background = match args.text("background") {
                    Some("transparent") => Background::Transparent,
                    _ => Background::White,
                };
                let (width, height) = (args.side("width").expect("required"), args.side("height").expect("required"));
                let resolution = args.number("resolution");
                self.create_image(&NewImage { width, height, background, resolution });
                now(Ok(json!({ "document": self.active_doc.expect("just made").0 })))
            }
            Cmd::OpenAsLayers => {
                let paths: Vec<PathBuf> = args
                    .get("paths")
                    .and_then(Value::as_array)
                    .expect("checked to be there")
                    .iter()
                    .filter_map(Value::as_str)
                    .map(PathBuf::from)
                    .collect();
                if let Err(why) = self.layer_there(None, args.above()) {
                    return now(Err(format!("open_as_layers: {why}")));
                }
                let n = self.later_answer();
                let groups = self.active().map(|d| d.groups.clone()).unwrap_or_default();
                self.open_as_layers_later(paths, self.active_doc, Some((n, groups)), args.above(), ctx);
                Reply::Later(n)
            }
            Cmd::Open => {
                // Opened once read, or shown if it already was.
                let n = self.later_answer();
                self.open_later(vec![args.path("path")], Some((n, Vec::new())), ctx);
                Reply::Later(n)
            }
            Cmd::Save => {
                let id = doc.expect("available");
                let Some(path) = self.doc(id).and_then(|d| d.path.clone()) else {
                    return now(Err("The image has no file yet: save it with save_as.".to_owned()));
                };
                self.keep_history_as(id, args);
                self.reply_after_write(|st, then| st.save_to(id, path, then, ctx))
            }
            Cmd::SaveAs => {
                let id = doc.expect("available");
                let path = crate::state::with_extension(args.path("path"), "opal");
                if let Some(why) = self.save_refused(id, &path) {
                    return now(Err(why));
                }
                let own =
                    self.doc(id).and_then(|d| d.path.as_deref()).is_some_and(|p| crate::state::same_file(p, &path));
                if !own && path.exists() && args.flag("overwrite") != Some(true) {
                    return now(Err(format!("{} is there already: give overwrite to write over it.", path.display())));
                }
                self.keep_history_as(id, args);
                self.reply_after_write(|st, then| st.save_to(id, path, then, ctx))
            }
            Cmd::Export => self.export_by_args(args, ctx),
            Cmd::Copy | Cmd::CopyMerged => {
                // Answered once on the clipboard (a failure there is the call's).
                self.next_answer += 1;
                let n = self.next_answer;
                let all = crate::memory::Allowance::now();
                if self.copy_within(cmd == Cmd::CopyMerged, all, Some(n), ctx) {
                    Reply::Later(n)
                } else {
                    now(Ok(json!({})))
                }
            }
            Cmd::Cut => {
                self.next_answer += 1;
                let n = self.next_answer;
                if self.cut(Some(n), ctx) { Reply::Later(n) } else { now(Ok(json!({}))) }
            }
            Cmd::Close => {
                let id = doc.expect("available");
                let unsaved = self.doc(id).is_some_and(|d| d.is_dirty());
                if unsaved && args.flag("discard") != Some(true) {
                    return now(Err(
                        "The image has unsaved changes: save it first, or close it with discard.".to_owned()
                    ));
                }
                self.close_now(id);
                now(Ok(json!({})))
            }
            Cmd::NewLayer | Cmd::NewGroup => match self.new_layer_named(cmd == Cmd::NewGroup, args.text("name")) {
                Some(id) => now(Ok(json!({ "layer": id.0 }))),
                // Refused, and said why.
                None => now(Ok(json!({}))),
            },
            Cmd::ResizeImage => {
                let d = self.active().expect("available").doc();
                let (c, resolution) = (d.canvas, args.opt_number("resolution").unwrap_or(d.resolution));
                let (width, height) = match sides(args, (c.width, c.height)) {
                    Ok(sides) => sides,
                    Err(why) => return now(Err(format!("resize_image: {why}"))),
                };
                let spec = ResizeImage { width, height, keep_aspect: false, resolution, keep_print_size: false };
                let resample = args.flag("resample").unwrap_or_else(|| self.prefs.bool("resize.resample"));
                self.resize_image(&spec, resample);
                self.reply_when_done(|st, id| st.canvas_json_of(id))
            }
            Cmd::ResizeCanvas => {
                let c = self.active().expect("available").doc().canvas;
                let anchor = args.text("anchor").map(|a| crate::box_fields::point(a).map(|f| (f * 2.0) as u8));
                let margins = ["left", "top", "right", "bottom"].map(|s| args.opt_number(s).map(|v| v.round() as i64));
                let by_margins = margins.iter().any(Option::is_some);
                if by_margins && ["width", "height", "anchor"].iter().any(|n| args.get(n).is_some()) {
                    return now(Err(
                        "resize_canvas: give margins (left, top, right, bottom), or a size and anchor, not both."
                            .to_owned(),
                    ));
                }
                let spec = ResizeCanvas {
                    width: args.side("width").unwrap_or(c.width),
                    height: args.side("height").unwrap_or(c.height),
                    anchor: anchor.unwrap_or([1, 1]),
                    by_margins,
                    margins: margins.map(|m| m.unwrap_or(0)),
                };
                self.resize_canvas(&spec);
                now(Ok(self.canvas_json()))
            }
            Cmd::Defringe | Cmd::RemoveBlackMatte | Cmd::RemoveWhiteMatte => {
                use crate::layer_ops::Matting;
                let m = match cmd {
                    Cmd::Defringe => Matting::Defringe(args.opt_int("width").unwrap_or(1) as u32),
                    Cmd::RemoveBlackMatte => Matting::RemoveMatte(0.0),
                    _ => Matting::RemoveMatte(1.0),
                };
                self.matte(m);
                self.reply_when_done(|st, id| st.selected_layers_json_of(id))
            }
            Cmd::Trim => {
                use crate::image_ops::{Trim, TrimBy};
                let by = match args.text("based_on") {
                    Some("top_left") => TrimBy::TopLeft,
                    Some("bottom_right") => TrimBy::BottomRight,
                    _ => TrimBy::Transparent,
                };
                let side = |name: &str| args.flag(name).unwrap_or(true);
                let spec = Trim {
                    by,
                    tolerance: args.opt_number("tolerance").unwrap_or(0.0),
                    sides: [side("top"), side("bottom"), side("left"), side("right")],
                };
                self.trim(&spec);
                self.reply_when_done(|st, id| st.canvas_json_of(id))
            }
            Cmd::Straighten => {
                let crop = args
                    .flag("crop")
                    .unwrap_or_else(|| self.tool_settings(crate::tools::ToolId::Measure).bool("measure.crop"));
                match self.straighten(crop) {
                    Ok(()) => self.reply_when_done(|st, id| st.canvas_json_of(id)),
                    Err(why) => now(Err(format!("{}: {why}", cmd.info().name))),
                }
            }
            Cmd::StraightenLayers => match self.straighten_layers() {
                Ok(()) => self.reply_when_done(|st, id| st.selected_layers_json_of(id)),
                Err(why) => now(Err(format!("{}: {why}", cmd.info().name))),
            },
            Cmd::RotateBy => {
                let degrees = args.number("degrees");
                if degrees != 0.0 {
                    self.rotate_by(&RotateBy { degrees, grow: args.flag("grow").unwrap_or(true) });
                }
                self.reply_when_done(|st, id| st.canvas_json_of(id))
            }
            Cmd::RotateCw | Cmd::RotateCcw | Cmd::Rotate180 | Cmd::FlipHorizontal | Cmd::FlipVertical => {
                self.turn(match cmd {
                    Cmd::RotateCw => Turn::Clockwise,
                    Cmd::RotateCcw => Turn::Counterclockwise,
                    Cmd::Rotate180 => Turn::Half,
                    Cmd::FlipHorizontal => Turn::FlipHorizontal,
                    _ => Turn::FlipVertical,
                });
                self.reply_when_done(|st, id| st.canvas_json_of(id))
            }
            Cmd::ToggleVisible | Cmd::ToggleLock => {
                let visibility = cmd == Cmd::ToggleVisible;
                let wanted = args.flag(if visibility { "visible" } else { "locked" });
                let d = self.active_mut().expect("available");
                let ids = d.selected_layers();
                let flag = |l: &Layer| if visibility { l.visible } else { l.locked };
                // Already as asked: nothing to record.
                if wanted.is_some_and(|w| ids.iter().all(|&id| d.doc().layer(id).is_none_or(|l| flag(l) == w))) {
                    return now(Ok(self.selected_layers_json()));
                }
                let label = match (visibility, wanted) {
                    (true, Some(true)) => "Show layers",
                    (true, Some(false)) => "Hide layers",
                    (true, None) => "Show or hide layers",
                    (false, Some(true)) => "Lock layers",
                    (false, Some(false)) => "Unlock layers",
                    (false, None) => "Lock or unlock layers",
                };
                // One step of history for all of them.
                let result = d.apply(label, |doc, _| {
                    for id in ids {
                        let l = doc.layer_mut(id).ok_or(opal_core::document::TreeError::NoSuchLayer(id))?;
                        let flag = if visibility { &mut l.visible } else { &mut l.locked };
                        *flag = wanted.unwrap_or(!*flag);
                    }
                    Ok::<(), opal_core::document::TreeError>(())
                });
                self.report(result);
                now(Ok(self.selected_layers_json()))
            }
            Cmd::Paste | Cmd::PasteInPlace => {
                // The image named, or the active one; with none open, and none named, the
                // paste makes one.
                let target = match (args.document(), self.active_doc) {
                    (None, None) => None,
                    _ => match self.which(args) {
                        Ok(id) => Some(id),
                        Err(why) => return now(Err(why)),
                    },
                };
                let name = snake(&format!("{cmd:?}"));
                let into_active = args.flag("into_active") == Some(true);
                let layer = match self.paste_layer(target, args, into_active) {
                    Ok(layer) => layer,
                    Err(why) => return now(Err(format!("{name}: {why}"))),
                };
                let groups = target.and_then(|t| self.doc(t)).map(|d| d.groups.clone()).unwrap_or_default();
                let place = match BoxArgs::of(args, params, target.and_then(|t| self.doc(t)).map(|d| d.history.doc())) {
                    Ok(place) => place,
                    Err(why) => return now(Err(format!("{name}: {why}"))),
                };
                self.next_answer += 1;
                let answer = crate::state::PasteAnswer { n: self.next_answer, place, into_active, layer, groups };
                let n = answer.n;
                self.paste_answering(cmd == Cmd::PasteInPlace, target, Some(answer), ctx);
                // Answered at once if the clipboard was read at once, else once it is.
                Reply::Later(n)
            }
            Cmd::Place => {
                let place = match BoxArgs::of(args, params, self.active().map(|d| d.history.doc())) {
                    Ok(place) => place,
                    Err(why) => return now(Err(format!("place: {why}"))),
                };
                let name = args.text("name").map(str::to_owned);
                let print_size =
                    args.flag("print_size").unwrap_or_else(|| self.prefs.bool("transform.place_print_size"));
                let into = args.flag("into_active") == Some(true);
                let layer = match self.paste_layer(self.active_doc, args, into) {
                    Ok(layer) => layer,
                    Err(why) => return now(Err(format!("place: {why}"))),
                };
                let n = self.later_answer();
                let groups = self.active().map(|d| d.groups.clone()).unwrap_or_default();
                let apply = crate::state::PasteAnswer { n, place, into_active: into, layer, groups };
                self.place_later(args.path("path"), self.active_doc, name, print_size, Some(apply), ctx);
                Reply::Later(n)
            }
            Cmd::Transform => {
                let place = match BoxArgs::of(args, params, self.active().map(|d| d.history.doc())) {
                    Ok(place) => place,
                    Err(why) => return now(Err(format!("transform: {why}"))),
                };
                self.transform();
                if self.active().is_some_and(|d| d.transform.is_none()) {
                    // Refused, and said why.
                    return now(Ok(json!({})));
                }
                now(self.apply_box(&place, false))
            }
            Cmd::SaveSelection => {
                // (Blank text is refused as the call is checked.)
                self.save_selection(args.text("name").expect("required"));
                now(Ok(saved_json(self.active().expect("available").doc())))
            }
            Cmd::LoadSelection => {
                let name = args.text("name").expect("required");
                let combine = args.text("combine").and_then(opal_core::mask::Combine::named).unwrap_or_default();
                self.load_selection(name, combine, args.flag("invert").unwrap_or(false));
                self.reply_when_done(|st, id| selection_json(st.doc(id).expect("open")))
            }
            Cmd::TransformSelection => {
                let place = match BoxArgs::of(args, params, self.active().map(|d| d.history.doc())) {
                    Ok(place) => place,
                    Err(why) => return now(Err(format!("transform_selection: {why}"))),
                };
                self.transform_selection();
                let Some(d) = self.active_mut().filter(|d| d.transform.is_some()) else {
                    // Refused, and said why.
                    return now(Ok(json!({})));
                };
                if let Err(why) = place_box(d, &place) {
                    d.cancel_transform();
                    return now(Err(why));
                }
                let id = d.id;
                self.commit_box(id);
                self.reply_when_done(|st, id| selection_json(st.doc(id).expect("its image")))
            }
            Cmd::Rename => {
                let id = self.active().and_then(|d| d.active_layer()).expect("available");
                self.rename_layer(doc.expect("available"), id, args.text("name").expect("required").to_owned());
                now(Ok(json!({ "layer": id.0 })))
            }
            Cmd::GrowSelection | Cmd::FeatherSelection | Cmd::SmoothSelection | Cmd::BorderSelection => {
                use opal_core::modify::{Reach, Side};
                use opal_core::selection::Step;
                // Each a name its choice allows (checked), or its default.
                let step = match cmd {
                    Cmd::GrowSelection => Step::Grow {
                        by: args.number("by"),
                        corners: args.text("corners").and_then(Reach::named).unwrap_or_default(),
                    },
                    Cmd::SmoothSelection => Step::Smooth { radius: args.number("radius") },
                    Cmd::BorderSelection => Step::Border {
                        width: args.number("width"),
                        side: args.text("side").and_then(Side::named).unwrap_or_default(),
                    },
                    _ => Step::Feather {
                        width: args.number("width"),
                        side: args.text("side").and_then(Side::named).unwrap_or_default(),
                        falloff: given_falloff(args).unwrap_or_default(),
                    },
                };
                self.add_modifier(step);
                self.reply_when_done(|st, id| selection_json(st.doc(id).expect("its edit was applied")))
            }
            Cmd::SelectLayerPixels => {
                let combine = args.text("combine").and_then(opal_core::mask::Combine::named).unwrap_or_default();
                let layer = self.active().and_then(|d| d.active_layer()).expect("available");
                self.select_layer_pixels(layer, combine);
                self.reply_when_done(|st, id| selection_json(st.doc(id).expect("open")))
            }
            // A model is downloaded only when it is asked for, by the user or a call of its own.
            Cmd::SelectSubject => {
                let model = self.model_for(opal_ai::catalog::Task::Subject);
                if !self.ai.store.has(model) {
                    return now(Err(format!(
                        "{} ({}), Select Subject's model, is not downloaded: download_model downloads it (its \
                         license, {}, allows {}), as do Select Subject and Preferences › AI models in the window.",
                        model.name,
                        crate::ai::megabytes(model.bytes()),
                        model.license.name,
                        model.license.allows,
                    )));
                }
                // Unless told, as the window's button combines.
                let otherwise = self.subject_combine(doc.expect("available"));
                let combine = args.text("combine").and_then(opal_core::mask::Combine::named).unwrap_or(otherwise);
                self.select_subject(combine);
                self.reply_when_done(|st, id| selection_json(st.doc(id).expect("its edit was applied")))
            }
            Cmd::SelectAll | Cmd::Deselect | Cmd::InvertSelection => {
                self.run(cmd, ctx);
                // What is selected now, as the `selection` query tells it.
                now(Ok(selection_json(self.active().expect("available"))))
            }
            // Carried as the image has changed since, which may be worked out off the interface
            // thread.
            Cmd::Reselect => {
                self.run(cmd, ctx);
                self.reply_when_done(|st, id| selection_json(st.doc(id).expect("open")))
            }
            // The canvas they leave.
            Cmd::CropToContent | Cmd::RevealAll => {
                self.run(cmd, ctx);
                now(Ok(self.canvas_json()))
            }
            _ => {
                // The rest take no more than the image and layers set above.
                self.run(cmd, ctx);
                self.reply_when_done(|st, id| st.selected_layers_json_of(id))
            }
        }
    }

    /// Makes the layers `args` names the selected ones (the first named the active one, or
    /// the one `layer` names, or `above`, which a new layer goes above), so that the command
    /// acts on them: each must be in the active image. The user's are selected again once the
    /// change is made (see [`layers_back`](Self::layers_back)).
    fn target(&mut self, args: &Args) -> Result<(), String> {
        let ids = match (args.layer(), args.layers(), args.above()) {
            (Some(one), ..) | (None, None, Some(one)) => vec![one],
            (None, Some(many), _) => many,
            (None, None, None) => return Ok(()),
        };
        let d = self.active_mut().ok_or("No image is open.")?;
        if let Some(missing) = ids.iter().find(|id| d.doc().layer(**id).is_none()) {
            return Err(format!("There is no layer {} in the image.", missing.0));
        }
        d.select_layers(&ids, ids[0]);
        let id = d.id;
        if let Some(c) = self.calling.as_mut() {
            c.layers_back = Some(id);
        }
        Ok(())
    }

    /// The layer a paste or a placed file goes by in place of the active one, as `args` name it
    /// (`layer`, drawn into with `into_active`; else `above`, which its new layer goes just
    /// above), if they name one, in image `id`: why not, if they name it for the other way, or
    /// it is not there.
    fn paste_layer(&self, id: Option<DocId>, args: &Args, into_active: bool) -> Result<Option<LayerId>, String> {
        let layer = match (args.layer(), args.above(), into_active) {
            (Some(_), _, false) => {
                return Err("layer names the one into_active draws into; above says where a new layer goes.".into());
            }
            (_, Some(_), true) => {
                return Err("above says where a new layer goes, which into_active makes none of; layer names the \
                            one drawn into."
                    .into());
            }
            (layer, above, _) => layer.or(above),
        };
        self.layer_there(id, layer)?;
        Ok(layer)
    }

    /// Whether `layer`, if one is named, is in image `id` (else the active one): why not, if not.
    fn layer_there(&self, id: Option<DocId>, layer: Option<LayerId>) -> Result<(), String> {
        let Some(layer) = layer else { return Ok(()) };
        let d = id.or(self.active_doc).and_then(|id| self.doc(id)).ok_or("No image is open.")?;
        match d.doc().layer(layer) {
            Some(_) => Ok(()),
            None => Err(format!("There is no layer {} in the image.", layer.0)),
        }
    }

    /// Changes the metadata of the image `args` names as their `changes` say, as one history
    /// state; answers with all of it.
    fn set_metadata_by_args(&mut self, args: &Args) -> Result<Value, String> {
        let id = self.which(args)?;
        let changes = args.get("changes").expect("required").clone();
        let d = self.doc_mut(id).expect("found");
        let meta =
            opal_io::metadata::json::changed(&d.doc().metadata, &changes).map_err(|e| format!("set_metadata: {e}."))?;
        // (A part left as it was keeps its bytes.)
        if meta != d.doc().metadata {
            let new = meta.clone();
            d.apply("Set metadata", |doc, _| {
                doc.metadata = new;
                Ok::<(), String>(())
            })
            .map_err(|e| format!("set_metadata: {e}"))?;
        }
        Ok(opal_io::metadata::json::to_json(&meta))
    }

    /// Exports the active image as `args` say.
    fn export_by_args(&mut self, args: &Args, ctx: &egui::Context) -> Reply {
        let path = args.path("path");
        let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase());
        let kind = match ext.as_deref() {
            Some("png") => crate::state::ExportKind::Png,
            Some("jpg" | "jpeg") => crate::state::ExportKind::Jpeg,
            _ => return Reply::Now(Err("export: \"path\" must end in .png, .jpg or .jpeg.".to_owned())),
        };
        if path.exists() && args.flag("overwrite") != Some(true) {
            return Reply::Now(Err(format!("{} is there already: give overwrite to write over it.", path.display())));
        }
        let format = self.export_format(kind, args.flag("sixteen_bit"), args.opt_int("quality").map(|q| q as u8));
        let doc = self.active().expect("available").doc().clone();
        let c = doc.canvas;
        let (width, height) = match sides(args, (c.width, c.height)) {
            Ok(sides) => sides,
            Err(why) => return Reply::Now(Err(format!("export: {why}"))),
        };
        let size = ((width, height) != (c.width, c.height)).then(|| ExportSize {
            width,
            height,
            sampling: crate::prefs::sampling(&self.prefs, "export"),
        });
        let keep = args.text("metadata").map_or_else(|| self.export_metadata(), |k| Keep::named(k).expect("checked"));
        self.reply_after_write(|st, then| st.export_to(doc, path, format, size, keep, None, then, ctx))
    }

    /// The resolution lengths given to `method` with `args` are converted at: the one they
    /// give (a new image's, a resize's), else that of the image the method acts on, else
    /// the default.
    fn resolution_for(&self, method: &Method, args: &Args) -> f64 {
        if let Some(ppi) = args.opt_number("resolution") {
            return ppi;
        }
        let acts_on_one = method.params.iter().any(|p| p.kind == Kind::Document);
        let doc = acts_on_one.then(|| self.which(args).ok()).flatten().and_then(|id| self.doc(id));
        doc.map_or(DEFAULT_PPI, |d| d.doc().resolution)
    }

    /// `args` (checked) with their numbers worked out: expressions in the image the method
    /// acts on (else the active one), positions from its canvas's top-left corner. The
    /// resolution first, as the lengths are converted at it; a box's numbers given as
    /// expressions are left for the box (see [`BoxArgs::worked_out`]).
    fn worked_out_args(&self, method: &Method, args: Args) -> Result<Args, String> {
        let acts_on_one = method.params.iter().any(|p| p.kind == Kind::Document);
        let id = if acts_on_one { self.which(&args).ok() } else { self.active_doc };
        let doc = id.and_then(|id| self.doc(id)).map(|d| d.doc());
        let origin = doc.map_or([0.0, 0.0], |d| [d.canvas.x as f64, d.canvas.y as f64]);
        let scope = |ppi| Scope { doc, ppi, unit: Unit::Px, origin, own: None };
        let ppi = doc.map_or(DEFAULT_PPI, |d| d.resolution);
        let args = args.worked_out(method.params, &scope(ppi), &[], |p| p.name == "resolution")?;
        let ppi = self.resolution_for(method, &args);
        let later: &[&str] = if takes_box(method) { &BOXED } else { &[] };
        args.worked_out(method.params, &scope(ppi), later, |p| p.name != "resolution")
    }

    /// Puts the transform box open on the active image where `place` says, and applies it
    /// (into the active layer, for a paste, if `into_active`). Answers with the layer it
    /// ends on (or the selected layers, for a transform) and the box: in pixels, its anchor
    /// point from the point `place` counts from. Refused, the box cancelled, if it would go
    /// past what an image file can hold, or there is no layer to go into.
    pub(crate) fn apply_box(&mut self, place: &BoxArgs, into_active: bool) -> Result<Value, String> {
        let d = self.active_mut().expect("a box is open");
        let corner = place.from;
        let paste = d.transform.as_ref().expect("a box is open").paste.clone();
        if let Err(why) = place_box(d, place) {
            d.cancel_transform();
            return Err(why);
        }
        if into_active {
            match paste {
                Some(p) if p.active.is_some() => d.toggle_paste_into_active(),
                Some(_) => {
                    d.cancel_transform();
                    return Err("There is no plain, unlocked active layer (or layer named) to put it into.".to_owned());
                }
                None => {}
            }
        }
        let s = d.transform.as_ref().expect("still open");
        let b = s.params_at(place.at);
        let (kind, layer) = (s.kind, s.targets[0].layer);
        d.notice = None;
        d.commit_pending();
        let boxed = json!({
            "x": b.x - corner[0],
            "y": b.y - corner[1],
            "width": b.width,
            "height": b.height,
            "angle": b.angle,
        });
        let out = if kind == crate::transform::Kind::Transform {
            json!({ "layers": d.selected_layers().iter().map(|l| l.0).collect::<Vec<_>>(), "box": boxed })
        } else {
            json!({ "layer": layer.0, "box": boxed })
        };
        // What applying it said (it stays an image, say), the status bar says too.
        Ok(with_notes(out, d.notice.clone().into_iter().collect()))
    }

    /// Crops the image `args` names to the rectangle they give (see the `crop` method).
    fn crop_by_args(&mut self, args: &Args) -> Result<(), String> {
        let id = self.which(args)?;
        self.show_doc(id);
        let delete =
            args.flag("delete").unwrap_or_else(|| self.tool_settings(crate::tools::ToolId::Crop).bool("crop.delete"));
        let sampling = crate::prefs::sampling(&self.prefs, "transform");
        let b = self.box_by_args(id, args, "crop", true)?;
        let d = self.doc_mut(id).expect("found");
        let c = d.doc().canvas;
        // The Crop tool's box, if it had one, goes back around the new canvas (once cropped).
        if !b.crops_nothing(&c) || delete {
            self.crop_with(id, b, delete, sampling).map_err(|why| format!("crop: {why}"))?;
        } else {
            d.let_go_crop();
        }
        Ok(())
    }

    /// The box call `name` (`crop`, or a select call) gives in `args` for image `id`, as its
    /// box numbers measure it: the canvas's where they leave numbers out (x and y where the
    /// anchor's point of it is, so too for an expression naming the box), its sides whole
    /// pixels if `whole`.
    fn box_by_args(&self, id: DocId, args: &Args, name: &str, whole: bool) -> Result<crate::edit_box::EditBox, String> {
        let params = method(name).expect("a method").params;
        let d = self.doc(id).expect("found");
        let (c, ppi) = (d.doc().canvas, d.doc().resolution);
        let doc = d.history.doc();
        let place = BoxArgs::of(args, params, Some(doc)).map_err(|why| format!("{name}: {why}"))?;
        let (at, from) = (place.at, place.from);
        let (w, h) = (f64::from(c.width), f64::from(c.height));
        let own = Own {
            x: c.x as f64 + at[0] * w - from[0],
            y: c.y as f64 + at[1] * h - from[1],
            width: w,
            height: h,
            angle: 0.0,
        };
        let b = place.worked_out(doc, ppi, own).map_err(|why| format!("{name}: {why}"))?;
        let side = |v: Option<f64>, canvas: f64| v.map_or(canvas, |v| if whole { v.round() } else { v });
        let p = crate::transform::Params {
            x: b.x.unwrap_or(own.x),
            y: b.y.unwrap_or(own.y),
            width: side(b.width, w),
            height: side(b.height, h),
            angle: b.angle.unwrap_or(0.0),
            mirrored: false,
        };
        Ok(crate::edit_box::EditBox::from_numbers(&p, from, at))
    }

    /// Selects a shape of `kind` as `args` give its box (the canvas's, unless they say), as
    /// `select_rectangle` and `select_ellipse` do; what is selected then, as the `selection`
    /// query tells it.
    fn select_by_args(&mut self, kind: opal_core::mask::ShapeKind, args: &Args) -> Result<Value, String> {
        use opal_core::mask::{Combine, Shape, ShapeKind};
        let name = match kind {
            ShapeKind::Rectangle => "select_rectangle",
            ShapeKind::Ellipse => "select_ellipse",
        };
        let id = self.which(args)?;
        self.show_doc(id);
        let smooth = args
            .flag("smooth")
            .unwrap_or_else(|| self.tool_settings(crate::tools::ToolId::Select).bool("select.smooth"));
        let combine = args.text("combine").and_then(Combine::named).unwrap_or_default();
        let b = self.box_by_args(id, args, name, false)?;
        let like = Shape { kind, center: [0.0; 2], size: [0.0; 2], angle: 0.0, smooth };
        let d = self.doc_mut(id).expect("found");
        let step = opal_core::selection::Step::Shape { shape: b.shape(&like), combine };
        d.select_with(step, crate::select_tool::label(crate::select_tool::Draws::Shape(kind)))
            .map_err(|why| format!("{name}: {why}"))?;
        Ok(selection_json(d))
    }

    /// The model a call names (`model`), or Select Subject's.
    fn model_by_args(&self, args: &Args) -> &'static opal_ai::catalog::Model {
        args.text("model")
            .and_then(opal_ai::catalog::model)
            .unwrap_or_else(|| self.model_for(opal_ai::catalog::Task::Subject))
    }

    /// `download_model`: answered once the model is in place (see `ai::Then::Answer`), or
    /// at once if it is there, or refused.
    fn download_by_args(&mut self, args: &Args) -> Reply {
        let model = self.model_by_args(args);
        if self.ai.store.has(model) {
            return Reply::Now(Ok(crate::ai::model_json(self, model)));
        }
        let n = self.later_answer();
        self.download_model(model, Some(crate::ai::Then::Answer(n)));
        // Refused (said as the call's refusal), or under way.
        if self.ai.download.as_ref().is_some_and(|d| std::ptr::eq(d.model, model) && !d.stopping()) {
            Reply::Later(n)
        } else {
            Reply::Now(Ok(json!({})))
        }
    }

    /// Changes the settings of the layers `args` name, or the selected ones (`set_layers`), as
    /// they say, as one history state (none if nothing changes); answers with the layers as
    /// the `layers` query tells them.
    fn set_layers_by_args(&mut self, args: &Args) -> Result<Value, String> {
        use opal_core::document::TreeError;
        let id = self.which(args)?;
        self.show_doc(id);
        let d = self.doc_mut(id).expect("found");
        let mut ids = args.layers().unwrap_or_else(|| d.selected_layers());
        let mut seen = std::collections::HashSet::new();
        ids.retain(|l| seen.insert(*l));
        if ids.is_empty() {
            return Err("set_layers: No layer is selected: name the layers.".to_owned());
        }
        if let Some(missing) = ids.iter().find(|l| d.doc().layer(**l).is_none()) {
            return Err(format!("set_layers: There is no layer {} in the image.", missing.0));
        }
        let name = args.text("name").map(str::to_owned);
        if name.is_some() && ids.len() > 1 {
            return Err("set_layers: Name one layer at a time.".to_owned());
        }
        let opacity = args.opt_number("opacity").map(|o| o as f32);
        let (visible, locked) = (args.flag("visible"), args.flag("locked"));
        // A locked layer's opacity stays, as the panel's slider has it, unless the call
        // unlocks what locks it (locking comes after, so a layer may be set and locked).
        if opacity.is_some() {
            let unlocked: &[LayerId] = if locked == Some(false) { &ids } else { &[] };
            for l in &ids {
                let layer = d.doc().layer(*l).expect("checked above");
                if let Some(lock) = crate::commands::locked_for_but(d.doc(), layer, unlocked) {
                    return Err(format!("set_layers: \"{}\" is locked, so its opacity stays: unlock it.", lock.name));
                }
            }
        }
        let changes = |l: &Layer| {
            name.as_ref().is_some_and(|n| *n != l.name)
                || opacity.is_some_and(|o| o.to_bits() != l.opacity.to_bits())
                || visible.is_some_and(|v| v != l.visible)
                || locked.is_some_and(|k| k != l.locked)
        };
        if ids.iter().any(|l| changes(d.doc().layer(*l).expect("checked above"))) {
            let s = if ids.len() == 1 { "" } else { "s" };
            let label = match (name.is_some(), opacity.is_some(), visible, locked) {
                (true, false, None, None) => "Rename layer".to_owned(),
                (false, true, None, None) => "Change opacity".to_owned(),
                (false, false, Some(v), None) => format!("{} layer{s}", if v { "Show" } else { "Hide" }),
                (false, false, None, Some(k)) => format!("{} layer{s}", if k { "Lock" } else { "Unlock" }),
                _ => format!("Change layer{s}"),
            };
            d.apply(&label, |doc, _| {
                for &l in &ids {
                    let layer = doc.layer_mut(l).ok_or(TreeError::NoSuchLayer(l))?;
                    if let Some(n) = &name {
                        layer.name = n.clone();
                    }
                    layer.opacity = opacity.unwrap_or(layer.opacity);
                    layer.visible = visible.unwrap_or(layer.visible);
                    layer.locked = locked.unwrap_or(layer.locked);
                }
                Ok::<(), TreeError>(())
            })
            .map_err(|e| format!("set_layers: {e}"))?;
        }
        let d = self.doc(id).expect("found");
        Ok(json!(ids.iter().map(|l| layer_json(d.doc().layer(*l).expect("checked above"), d)).collect::<Vec<_>>()))
    }

    /// Selects the layers `args` name, the one `active` names (else the first) the active one
    /// (`select_layers`); answers with the layers selected then.
    fn select_layers_by_args(&mut self, args: &Args) -> Result<Value, String> {
        let id = self.which(args)?;
        self.show_doc(id);
        let ids = args.layers().expect("required");
        let active = args.opt_int("active").map_or(ids[0], |l| LayerId(l as u64));
        let d = self.doc_mut(id).expect("found");
        if let Some(missing) = ids.iter().find(|l| d.doc().layer(**l).is_none()) {
            return Err(format!("select_layers: There is no layer {} in the image.", missing.0));
        }
        if !ids.contains(&active) {
            return Err(format!("select_layers: The active layer, {}, must be one of those given.", active.0));
        }
        d.select_layers(&ids, active);
        Ok(self.selected_layers_json_of(id))
    }

    /// Moves the layer `args` name, or the active one, where they say (`move_layer`), as a
    /// drag in the Layers panel does; answers with where it is then.
    fn move_layer_by_args(&mut self, args: &Args) -> Result<Value, String> {
        use opal_core::document::Position;
        let id = self.which(args)?;
        self.show_doc(id);
        let d = self.doc(id).expect("found");
        let doc = d.doc();
        let layer = args.layer().or(d.active_layer()).ok_or("move_layer: No layer is active: name the layer.")?;
        let at =
            |l: LayerId| doc.position(l).ok_or_else(|| format!("move_layer: There is no layer {} in the image.", l.0));
        let from = at(layer)?;
        let given: Vec<(&str, LayerId)> = ["above", "below", "into"]
            .into_iter()
            .filter_map(|n| Some((n, LayerId(args.opt_int(n)? as u64))))
            .collect();
        let [(how, other)] = given[..] else {
            return Err("move_layer: Give one of above, below and into.".to_owned());
        };
        if other == layer || doc.is_descendant(other, layer) {
            return Err("move_layer: A layer cannot go into, above or below itself, or what is inside it.".to_owned());
        }
        let mut to = match how {
            "into" => {
                let group = doc
                    .layer(other)
                    .ok_or_else(|| format!("move_layer: There is no layer {} in the image.", other.0))?;
                let inside =
                    group.children().ok_or_else(|| format!("move_layer: \"{}\" is not a group.", group.name))?;
                Position { parent: Some(other), index: inside.len() }
            }
            _ => {
                let p = at(other)?;
                Position { parent: p.parent, index: p.index + usize::from(how == "above") }
            }
        };
        // Counted as it will be once the layer is taken out of where it is.
        if from.parent == to.parent && from.index < to.index {
            to.index -= 1;
        }
        // Refused (a locked group) as the panel refuses it, said as the call's refusal.
        self.move_layer_to(layer, to);
        let p = self.doc(id).and_then(|d| d.doc().position(layer)).expect("moved, not removed");
        Ok(json!({ "layer": layer.0, "group": p.parent.map(|g| g.0), "index": p.index }))
    }

    /// `set_colors`.
    fn set_colors_by_args(&mut self, args: &Args) -> Result<Value, String> {
        // Both read first: refused, neither changes.
        let mut colors = self.colors;
        for (i, name) in ["primary", "secondary"].iter().enumerate() {
            let Some(v) = args.get(name) else { continue };
            let channels: Option<Vec<f64>> = v.as_array().and_then(|a| a.iter().map(Value::as_f64).collect());
            let c = match channels.as_deref() {
                Some(&[r, g, b]) => [r, g, b, 255.0],
                Some(&[r, g, b, a]) => [r, g, b, a],
                _ => return Err(format!("set_colors: {name} is [red, green, blue] or [red, green, blue, alpha].")),
            };
            if c.iter().any(|v| !(0.0..=255.0).contains(v)) {
                return Err(format!("set_colors: {name}'s channels are from 0 to 255."));
            }
            let dec = |v: f64| opal_color::srgb_decode(v / 255.0) as f32;
            colors[i] = [dec(c[0]), dec(c[1]), dec(c[2]), (c[3] / 255.0) as f32];
        }
        self.colors = colors;
        Ok(colors_json(self))
    }

    /// `paint`.
    fn paint_by_args(&mut self, args: &Args) -> Result<Value, String> {
        let id = self.which(args)?;
        self.show_doc(id);
        self.target(args).map_err(|why| format!("paint: {why}"))?;
        let erase = args.flag("erase") == Some(true);
        let tool = if erase { crate::tools::ToolId::Eraser } else { crate::tools::ToolId::Brush };
        let mut o = crate::paint_tool::Options::of(self, tool).expect("a tool that paints strokes");
        let pct = |name: &str| args.opt_number(name).map(|v| (v / 100.0) as f32);
        o.brush.size = args.opt_number("size").unwrap_or(o.brush.size);
        o.brush.hardness = pct("hardness").unwrap_or(o.brush.hardness);
        o.brush.opacity = pct("opacity").unwrap_or(o.brush.opacity);
        o.brush.flow = pct("flow").unwrap_or(o.brush.flow);
        if let Some(pencil) = args.flag("pencil") {
            o.brush.antialias = !pencil;
        }
        // From the canvas's corner, as everywhere in the API.
        let c = self.doc(id).expect("found").doc().canvas;
        let points: Vec<[f64; 2]> = args.get("points").and_then(Value::as_array).map_or(Vec::new(), |points| {
            points
                .iter()
                .map(|p| [p[0].as_f64().expect("checked") + c.x as f64, p[1].as_f64().expect("checked") + c.y as f64])
                .collect()
        });
        self.paint_stroke(id, &points, o).map_err(|why| format!("paint: {why}"))?;
        Ok(json!({}))
    }

    /// `bucket_fill`: answered once the fill is done, or refused.
    fn bucket_fill_by_args(&mut self, args: &Args) -> Reply {
        let id = match self.which(args) {
            Ok(id) => id,
            Err(why) => return Reply::Now(Err(why)),
        };
        self.show_doc(id);
        if let Err(why) = self.target(args) {
            return Reply::Now(Err(format!("bucket_fill: {why}")));
        }
        let mut o = crate::paint_tool::FillOptions::of(self.tool_settings(crate::tools::ToolId::Fill));
        o.like = given_likeness(args, o.like);
        o.contiguous = args.flag("contiguous").unwrap_or(o.contiguous);
        if let Some(sample) = args.text("sample") {
            o.sample_image = sample == "image";
        }
        if let Some(op) = args.opt_number("opacity") {
            o.opacity = (op / 100.0) as f32;
        }
        let c = self.doc(id).expect("found").doc().canvas;
        let at = [args.number("x") + c.x as f64, args.number("y") + c.y as f64];
        if let Err(why) = self.bucket_fill(id, at, Some(o)) {
            return Reply::Now(Err(format!("bucket_fill: {why}")));
        }
        self.reply_when_done(|_, _| json!({}))
    }

    /// `magic_wand`: answered once what is like the pixel is selected, or refused.
    fn magic_wand_by_args(&mut self, args: &Args) -> Reply {
        let id = match self.which(args) {
            Ok(id) => id,
            Err(why) => return Reply::Now(Err(why)),
        };
        self.show_doc(id);
        // A layer named is the one judged by.
        match (args.layer(), args.text("sample")) {
            (Some(_), Some("image")) => {
                return Reply::Now(Err(
                    "magic_wand: a layer is named to be judged by, and sample says the image is.".into()
                ));
            }
            (Some(_), _) => {
                if let Err(why) = self.target(args) {
                    return Reply::Now(Err(format!("magic_wand: {why}")));
                }
            }
            (None, _) => {}
        }
        let mut o = crate::wand_tool::Options::of(self.tool_settings(crate::tools::ToolId::Wand));
        o.like = given_likeness(args, o.like);
        o.contiguous = args.flag("contiguous").unwrap_or(o.contiguous);
        if let Some(sample) = args.text("sample") {
            o.sample_image = sample == "image";
        }
        if args.layer().is_some() {
            o.sample_image = false;
        }
        if let Some(side) = args.opt_number("sample_size") {
            match crate::color_match::sample_reach(side as u32).filter(|_| side.fract() == 0.0) {
                Some(reach) => o.sample = reach,
                None => return Reply::Now(Err("magic_wand: sample_size is 1, 3, 5 or 11.".into())),
            }
        }
        let combine = args.text("combine").and_then(opal_core::mask::Combine::named).unwrap_or_default();
        let c = self.doc(id).expect("found").doc().canvas;
        let at = [args.number("x") + c.x as f64, args.number("y") + c.y as f64];
        if let Err(why) = self.magic_wand(id, at, combine, Some(o)) {
            return Reply::Now(Err(format!("magic_wand: {why}")));
        }
        self.reply_when_done(|st, id| selection_json(st.doc(id).expect("its edit was applied")))
    }

    /// `select_object`: answered once the object is found, or refused.
    fn select_object_by_args(&mut self, args: &Args) -> Reply {
        let id = match self.which(args) {
            Ok(id) => id,
            Err(why) => return Reply::Now(Err(why)),
        };
        self.show_doc(id);
        let model = self.model_for(opal_ai::catalog::Task::Object);
        if !self.ai.store.has(model) {
            return Reply::Now(Err(format!(
                "{} ({}), the AI Object tool's model, is not downloaded: download_model downloads it (its \
                 license, {}, allows {}), as does the tool in the window.",
                model.name,
                crate::ai::megabytes(model.bytes()),
                model.license.name,
                model.license.allows,
            )));
        }
        // From the canvas's corner, as everywhere in the API.
        let c = self.doc(id).expect("found").doc().canvas;
        let read = |name: &str| -> Vec<[f64; 2]> {
            args.get(name).and_then(Value::as_array).map_or(Vec::new(), |points| {
                points
                    .iter()
                    .map(|p| {
                        [p[0].as_f64().expect("checked") + c.x as f64, p[1].as_f64().expect("checked") + c.y as f64]
                    })
                    .collect()
            })
        };
        // On the canvas: a box cut to it, a point off it refused.
        use crate::object_tool::{Pointed, on_canvas};
        let canvas = c.rect();
        let frame = match read("box")[..] {
            [] => None,
            [a, b] => match on_canvas(Pointed::Frame([a[0], a[1], b[0], b[1]]), &canvas) {
                Some(Pointed::Frame(f)) => Some(f),
                _ => return Reply::Now(Err("select_object: The box is off the canvas.".into())),
            },
            _ => return Reply::Now(Err("select_object: A box is two corners.".into())),
        };
        let points: Vec<([f64; 2], bool)> = read("points")
            .into_iter()
            .map(|p| (p, true))
            .chain(read("outside").into_iter().map(|p| (p, false)))
            .collect();
        if let Some((p, _)) = points.iter().find(|&&(p, inside)| on_canvas(Pointed::At(p, inside), &canvas).is_none()) {
            let [x, y] = [p[0] - c.x as f64, p[1] - c.y as f64];
            return Reply::Now(Err(format!("select_object: [{x}, {y}] is off the canvas.")));
        }
        if points.is_empty() && frame.is_none() {
            return Reply::Now(Err("select_object: Give points, outside points or a box.".into()));
        }
        let combine = args.text("combine").and_then(opal_core::mask::Combine::named).unwrap_or_default();
        let clean = args.opt_number("clean");
        let n = self.later_answer();
        match self.select_object(id, points, frame, combine, n, clean) {
            Ok(()) => Reply::Later(n),
            Err(why) => Reply::Now(Err(format!("select_object: {why}"))),
        }
    }

    /// `delete_model`.
    fn delete_model_by_args(&mut self, args: &Args) -> Result<Value, String> {
        let model = self.model_by_args(args);
        self.delete_model(model);
        Ok(crate::ai::model_json(self, model))
    }

    /// Deletes the saved selection `args` name (`delete_saved_selection`): the selections saved
    /// then, as `saved_selections` tells them; or why not.
    fn delete_saved_by_args(&mut self, args: &Args) -> Result<Value, String> {
        let id = self.which(args)?;
        self.show_doc(id);
        let name = args.text("name").expect("required");
        if self.doc(id).and_then(|d| d.doc().saved_selection(name)).is_none() {
            return Err(format!("delete_saved_selection: No selection is saved as \"{name}\"."));
        }
        self.delete_saved_selection(name);
        Ok(saved_json(self.doc(id).expect("open").doc()))
    }

    /// Takes away (`remove`), or changes as `args` say, the step of the selection they name
    /// (`remove_selection_step`, `edit_selection_step`): answered once the selection is worked
    /// out again, with what is selected then.
    fn selection_step_by_args(&mut self, remove: bool, args: &Args) -> Reply {
        let name = if remove { "remove_selection_step" } else { "edit_selection_step" };
        let id = match self.which(args) {
            Ok(id) => id,
            Err(why) => return Reply::Now(Err(why)),
        };
        self.show_doc(id);
        let Some(selection) = self.doc(id).and_then(|d| d.pixel_selection()).cloned() else {
            return Reply::Now(Err(format!("{name}: Nothing is selected.")));
        };
        let index = args.int("index") as usize;
        let Some(step) = selection.steps().get(index).cloned() else {
            let n = selection.steps().len();
            return Reply::Now(Err(format!(
                "{name}: The selection has {n} steps, numbered from 0: there is no step {index}."
            )));
        };
        if remove {
            self.remove_selection_step(index);
        } else {
            let canvas = self.doc(id).expect("found").doc().canvas;
            let changed = match changed_step(step, args, canvas) {
                Ok(changed) => changed,
                Err(why) => return Reply::Now(Err(format!("{name}: {why}"))),
            };
            let mut steps = selection.steps().to_vec();
            steps[index] = changed;
            self.rework_selection(steps, crate::select::STEP_CHANGED);
        }
        self.reply_when_done(|st, id| selection_json(st.doc(id).expect("its image")))
    }

    /// Measures on the image `args` names between the points it gives, as the Measure tool
    /// does: two, a line from the first to the second; three, a protractor's second arm too,
    /// from the first to the third. Answers as the `measurement` query does.
    fn measure_by_args(&mut self, args: &Args) -> Result<Value, String> {
        let id = self.which(args)?;
        let d = self.doc_mut(id).expect("found");
        let c = d.doc().canvas;
        // From the canvas's corner, as everywhere in the API.
        let points: Vec<[f64; 2]> = args
            .get("points")
            .and_then(Value::as_array)
            .expect("required")
            .iter()
            .map(|p| [p[0].as_f64().expect("checked") + c.x as f64, p[1].as_f64().expect("checked") + c.y as f64])
            .collect();
        let [start, end] = *points.first_chunk::<2>().expect("two at least, checked");
        let arm = points.get(2).copied();
        if points.len() > 3 {
            return Err("measure: Give two points, or three for a protractor.".into());
        }
        let m = crate::measure_tool::Measure { start, end, arm, carried: d.doc().carried };
        if !m.measures() {
            return Err("measure: The line, and a protractor's second arm, need some length.".into());
        }
        d.measure = Some(m);
        d.revision += 1;
        Ok(crate::measure_tool::to_json(d))
    }

    /// Pins a color sampler (`number` none) on the image `args` names, or moves sampler
    /// `number` (from 1) of its, as `args` says. Answers as the `color_samplers` query does.
    fn sampler_by_args(&mut self, number: Option<i64>, args: &Args) -> Result<Value, String> {
        use crate::color_sampler::{MOST, Sampler, Shown};
        let id = self.which(args)?;
        let new =
            crate::color_sampler::shown_by(self.tool_settings(crate::tools::ToolId::ColorSampler), "sampler.model");
        let d = self.doc_mut(id).expect("found");
        let c = d.doc().canvas;
        let carried = d.doc().carried;
        let name = if number.is_some() { "move_color_sampler" } else { "add_color_sampler" };
        let index = match number {
            Some(n) => Some(sampler_index(d, n).map_err(|why| format!("{name}: {why}"))?),
            None if d.samplers.len() >= MOST => return Err(format!("{name}: {}", crate::color_sampler::FULL)),
            None => None,
        };
        let was = index.map(|i| (d.samplers[i].pixel(carried), d.samplers[i].shown));
        let at = |k: usize, name: &str| args.opt_int(name).map(|v| [c.x, c.y][k] + v);
        let p = [
            at(0, "x").or(was.map(|w| w.0[0])).expect("given, or there"),
            at(1, "y").or(was.map(|w| w.0[1])).expect("given, or there"),
        ];
        // (Where it is moved to: one a crop left off the canvas may be shown otherwise there.)
        let moved = index.is_none() || args.opt_int("x").is_some() || args.opt_int("y").is_some();
        if moved && !c.rect().contains(p[0], p[1]) {
            return Err(format!("{name}: The pixel ({}, {}) is off the canvas.", p[0] - c.x, p[1] - c.y));
        }
        let shown = args.text("shown_as").and_then(Shown::from_id).or(was.map(|w| w.1)).unwrap_or(new);
        let s = Sampler::of(p, carried, shown);
        match index {
            Some(i) => d.samplers[i] = s,
            None => d.samplers.push(s),
        }
        d.samplers_changed();
        Ok(self.samplers_json(id))
    }

    /// Removes the color sampler of the image `args` names that its `number` says. Answers as
    /// the `color_samplers` query does.
    fn delete_sampler_by_args(&mut self, args: &Args) -> Result<Value, String> {
        let id = self.which(args)?;
        let d = self.doc_mut(id).expect("found");
        let i = sampler_index(d, args.int("number")).map_err(|why| format!("delete_color_sampler: {why}"))?;
        d.samplers.remove(i);
        d.samplers_changed();
        Ok(self.samplers_json(id))
    }

    /// What image `id`'s color samplers read (the `color_samplers` query).
    fn samplers_json(&mut self, id: DocId) -> Value {
        let size = crate::color_sampler::sample_size(self.tool_settings(crate::tools::ToolId::ColorSampler));
        let d = self.doc_mut(id).expect("found");
        let c = d.doc().canvas;
        let (readings, _) = d.sampler_readings(size, false);
        let pixels = d.sampler_pixels();
        let list: Vec<Value> = readings
            .iter()
            .zip(pixels)
            .zip(&d.samplers)
            .enumerate()
            .map(|(i, (((now, before), p), s))| {
                let mut v = json!({
                    "number": i + 1,
                    "at": [p[0] - c.x, p[1] - c.y],
                    "color": crate::color_sampler::color_json(now, s.shown),
                });
                if let Some(b) = before {
                    v["before"] = crate::color_sampler::color_json(b, s.shown);
                }
                v
            })
            .collect();
        json!(list)
    }

    /// Selects what the outline `args` give encloses (`select_outline`); what is selected then,
    /// as the `selection` query tells it.
    fn select_outline_by_args(&mut self, args: &Args) -> Result<Value, String> {
        use opal_core::outline::{Outline, Segment};
        let id = self.which(args)?;
        self.show_doc(id);
        let smooth = args
            .flag("smooth")
            .unwrap_or_else(|| self.tool_settings(crate::tools::ToolId::Outline).bool("outline.smooth"));
        let combine = args.text("combine").and_then(opal_core::mask::Combine::named).unwrap_or_default();
        let d = self.doc_mut(id).expect("found");
        let c = d.doc().canvas;
        let outline = match (args.get("points").and_then(Value::as_array), args.get("outline")) {
            (Some(points), None) => {
                let points: Vec<[f64; 2]> =
                    points.iter().map(|p| [p[0].as_f64().expect("checked"), p[1].as_f64().expect("checked")]).collect();
                Outline::new(points[0], points[1..].iter().map(|&to| Segment::Line { to }).collect(), smooth)
            }
            // (The call's smooth, if it gives one, over the outline's own.)
            (None, Some(outline)) => {
                let mut o = given_outline(outline, smooth).expect("checked");
                o.smooth = args.flag("smooth").unwrap_or(o.smooth);
                o
            }
            _ => return Err("select_outline: Give points or an outline, one of them.".into()),
        };
        // From the canvas's corner, as everywhere in the API.
        let outline = outline.transformed(&opal_core::geom::Affine::translate(c.x as f64, c.y as f64));
        let step = opal_core::selection::Step::Outline { outline, combine };
        d.select_with(step, crate::outline_tool::LABEL).map_err(|why| format!("select_outline: {why}"))?;
        Ok(selection_json(d))
    }

    /// Every preference, as the `preferences` query tells them.
    fn preferences_json(&self) -> Value {
        use crate::settings::Kind as Setting;
        let prefs: Vec<Value> = crate::prefs::PREFS
            .iter()
            .map(|d| {
                let mut v = json!({
                    "key": d.key,
                    "label": d.label,
                    "section": d.section,
                    "help": d.help,
                    "value": setting_json(&self.prefs.get(d.key)),
                    "default": setting_json(&d.default_value()),
                });
                v["kind"] = json!(match d.kind {
                    Setting::Bool => "bool",
                    Setting::Float { min, max, .. } => {
                        (v["min"], v["max"]) = (json!(min), json!(max));
                        "number"
                    }
                    Setting::Choice(options) => {
                        v["choices"] = json!(options.iter().map(|(id, _)| *id).collect::<Vec<_>>());
                        "choice"
                    }
                    Setting::Color => "color",
                    Setting::Curve { .. } => "curve",
                    Setting::Text { .. } => "text",
                });
                if !settable(d) {
                    v["settable"] = json!(false);
                }
                v
            })
            .collect();
        json!(prefs)
    }

    /// Changes the preference `args` names, or puts it back to its default (see the
    /// `set_preference` method), applying it to `ctx` as the Preferences window does.
    fn set_preference(&mut self, args: &Args, ctx: &egui::Context) -> Result<Value, String> {
        use crate::settings::{Kind as Setting, Value as Set};
        let key = args.text("key").expect("required");
        let Some(def) = crate::prefs::PREFS.iter().find(|d| d.key == key) else {
            return Err(format!(
                "set_preference: there is no preference \"{key}\" (the preferences query lists them)."
            ));
        };
        if !settable(def) {
            return Err(format!(
                "set_preference: {key} is changed in the Preferences window only{}.",
                if def.section == "Scripting" {
                    ": it says what runs scripts and who may connect, which no script or assistant may change"
                } else {
                    ""
                }
            ));
        }
        let Some(given) = args.get("value") else {
            self.prefs.reset(key);
            self.settings_touched();
            self.apply_prefs(ctx);
            return Ok(json!({ "key": key, "value": setting_json(&self.prefs.get(key)) }));
        };
        let value = match (def.kind, given) {
            (Setting::Bool, Value::Bool(b)) => Some(Set::Bool(*b)),
            (Setting::Float { .. }, Value::Number(n)) => n.as_f64().map(Set::Float),
            (Setting::Choice(_), Value::String(s)) => Some(Set::Choice(s.clone())),
            (Setting::Text { .. }, Value::String(s)) => Some(Set::Text(s.clone())),
            (Setting::Color, Value::Array(a)) if matches!(a.len(), 3 | 4) => {
                let c: Option<Vec<u8>> = a.iter().map(|x| x.as_u64().and_then(|x| u8::try_from(x).ok())).collect();
                c.map(|c| Set::Color([c[0], c[1], c[2], c.get(3).copied().unwrap_or(255)]))
            }
            _ => None,
        };
        let Some(value) = value.filter(|v| def.accepts(v)) else {
            let takes = match def.kind {
                Setting::Bool => "true or false".to_owned(),
                Setting::Float { min, max, .. } => format!("a number from {min} to {max}"),
                Setting::Choice(options) => {
                    format!(
                        "one of {}",
                        options.iter().map(|(id, _)| format!("\"{id}\"")).collect::<Vec<_>>().join(", ")
                    )
                }
                Setting::Color => "[red, green, blue] or [red, green, blue, alpha], each from 0 to 255".to_owned(),
                Setting::Text { .. } => "text that is not blank and has no spaces at either end".to_owned(),
                Setting::Curve { .. } => unreachable!("not settable"),
            };
            return Err(format!("set_preference: {key} takes {takes}, not {given}."));
        };
        self.prefs.set(key, value);
        self.settings_touched();
        self.apply_prefs(ctx);
        Ok(json!({ "key": key, "value": setting_json(&self.prefs.get(key)) }))
    }

    /// Makes image `id` keep its history in its file, or not, as a save's `history` says, if
    /// it says.
    fn keep_history_as(&mut self, id: DocId, args: &Args) {
        if let (Some(keeps), Some(d)) = (args.flag("history"), self.doc_mut(id)) {
            d.choose_keeps_history(keeps);
        }
    }

    /// Starts a write with `start`, which is given what to do once it is written: answer
    /// this call.
    fn reply_after_write(&mut self, start: impl FnOnce(&mut AppState, Then)) -> Reply {
        self.next_answer += 1;
        let n = self.next_answer;
        start(self, Then::Answer(n));
        Reply::Later(n)
    }

    /// Makes the image `args` names, or the rectangle of its canvas they give, scaled to fit
    /// `max_side`, with what is selected shown as they say, as a PNG (in memory, on a thread
    /// of its own: nothing the user sees, unlike an export); the answer, once made, is its
    /// bytes in base64, with its size, the rectangle it shows and its scale (see
    /// [`answers`]).
    ///
    /// [`answers`]: Self::answers
    fn image_by_args(&mut self, args: &Args, ctx: &egui::Context) -> Reply {
        use crate::api_image::{Picture, Selection};
        let id = match self.which(args) {
            Ok(id) => id,
            Err(why) => return Reply::Now(Err(why)),
        };
        let d = self.doc(id).expect("found");
        let mut doc = d.doc().clone();
        doc.layers = match shown_layers(&doc, args) {
            Ok(layers) => layers,
            Err(why) => return Reply::Now(Err(why)),
        };
        // The rectangle shown is the canvas of the picture made: of the document as it is,
        // the canvas moved.
        let region = match region_of(args, &doc.canvas, "image") {
            Ok(region) => region,
            Err(why) => return Reply::Now(Err(why)),
        };
        let c = doc.canvas;
        let (x, y, width, height) = (region.x0 - c.x, region.y0 - c.y, region.width(), region.height());
        let (rw, rh) = (width as u32, height as u32);
        doc.canvas = opal_core::document::Canvas { x: region.x0, y: region.y0, width: rw, height: rh };
        let k = (args.int("max_side") as f64 / f64::from(rw.max(rh))).min(1.0);
        let side = |s: u32| ((f64::from(s) * k).round() as u32).max(1);
        let (w, h) = (side(rw), side(rh));
        let size = ((w, h) != (rw, rh)).then(|| ExportSize {
            width: w,
            height: h,
            sampling: crate::prefs::sampling(&self.prefs, "export"),
        });
        let shown = Selection::named(args.text("selection").expect("it has a default"));
        let mask = d.pixel_selection().map(|s| s.mask().clone());
        let notes = match (shown, &mask) {
            (Selection::Unshown, _) | (_, Some(_)) => Vec::new(),
            _ => vec!["Nothing is selected.".to_owned()],
        };
        let mask = mask.unwrap_or_else(|| Arc::new(opal_core::mask::Mask::none()));
        let opacity = (self.prefs.f64("selection.overlay_opacity") / 100.0) as f32;
        let picture = Picture { region: doc.canvas.rect(), width: w, height: h };
        self.off_thread("image", ctx, move || {
            // Kept while it is made, as an export's: it caps the tiles' memory.
            let mut memory = crate::memory::Allowance::now();
            let pool = crate::background::pool();
            let pixels = u64::from(w) * u64::from(h);
            let png = match shown {
                Selection::Unshown => {
                    memory.take(opal_io::image_files::export_memory(&doc, size.as_ref()))?;
                    opal_io::image_files::png_in_memory(&doc, size.as_ref(), Some(pool))?
                }
                Selection::Mask => {
                    // Its levels, and what they become.
                    memory.take(crate::memory::Need::at_once(pixels * 3))?;
                    let grey = pool.install(|| crate::api_image::grey(&mask, &picture));
                    opal_io::image_files::encode_png8(&grey, w, h, true)
                }
                Selection::Outline | Selection::Overlay => {
                    memory.take(opal_io::image_files::export_memory(&doc, size.as_ref()))?;
                    // Its pixels, and an overlay's levels.
                    memory.take(crate::memory::Need::at_once(pixels * 6))?;
                    let rgba = pool.install(|| {
                        let mut rgba = crate::api_image::rgba8(&doc, size.as_ref());
                        match shown {
                            Selection::Outline => crate::api_image::outline(&mut rgba, &mask, &picture),
                            _ => crate::api_image::tint(&mut rgba, &mask, &picture, opacity),
                        }
                        rgba
                    });
                    opal_io::image_files::encode_png8(&rgba, w, h, false)
                }
            };
            let answer = json!({
                "png": base64(&png),
                "width": w,
                "height": h,
                "region": [x, y, width, height],
                "scale": picture.scale(),
            });
            Ok(Made { done: Done::Answer(with_notes(answer, notes)), keep: None })
        })
    }

    /// Reads the pixels `args` asks for (the `pixels` query) on a thread of its own.
    fn pixels_by_args(&mut self, args: &Args, ctx: &egui::Context) -> Reply {
        let id = match self.which(args) {
            Ok(id) => id,
            Err(why) => return Reply::Now(Err(why)),
        };
        let doc = self.doc(id).expect("found").doc();
        let layers = match shown_layers(doc, args) {
            Ok(layers) => layers,
            Err(why) => return Reply::Now(Err(why)),
        };
        let rect = match region_of(args, &doc.canvas, "pixels") {
            Ok(rect) => rect,
            Err(why) => return Reply::Now(Err(why)),
        };
        let format = PixelFormat::named(args.text("format").expect("it has a default"));
        // Elsewhere, there is no shared memory yet: always in the answer.
        let shared = cfg!(windows) && args.flag("shared") == Some(true);
        let count = rect.width() as u64 * rect.height() as u64;
        let bytes = count * format.bytes_per_pixel() as u64;
        self.off_thread("pixels", ctx, move || {
            let len =
                usize::try_from(bytes).map_err(|_| "pixels: that is more than this computer can hold.".to_owned())?;
            let mut memory = crate::memory::Allowance::now();
            memory.take_tiles(opal_core::composite::composite_cost(&layers, Some(&rect)))?;
            // The pixels read, and what they are written to (in base64, a third more again).
            let written = if shared { bytes } else { bytes + bytes.div_ceil(3) * 4 };
            memory.take(crate::memory::Need::at_once(count * 8 + written))?;
            // The work in parallel goes to the background pool, not the interface thread's.
            let pool = crate::background::pool();
            let pixels = pool.install(|| opal_core::composite::flatten(&layers, &rect));
            let mut answer = json!({ "width": rect.width(), "height": rect.height(), "format": format.name() });
            if shared {
                let name = crate::shared_memory::new_name().map_err(|e| format!("pixels: {e}"))?;
                let mut mapping = crate::shared_memory::Mapping::create(&name, len)?;
                pool.install(|| format.write(&pixels, mapping.bytes_mut()));
                answer["shm"] = json!(name);
                answer["bytes"] = json!(len);
                Ok(Made { done: Done::Answer(answer), keep: Some((name, mapping)) })
            } else {
                let mut out = vec![0u8; len];
                pool.install(|| format.write(&pixels, &mut out));
                answer["data"] = json!(base64(&out));
                Ok(Made { done: Done::Answer(answer), keep: None })
            }
        })
    }

    /// Puts the pixels `args` gives into an image (the `put_pixels` change): read and made
    /// tiles on a thread of its own, then put in on this one, when the user is not busy (see
    /// [`answers_while`](Self::answers_while)); its answer, the layer they went into.
    fn put_pixels_by_args(&mut self, args: &Args, ctx: &egui::Context) -> Reply {
        let now = |r: Result<Value, String>| Reply::Now(r);
        let id = match self.which(args) {
            Ok(id) => id,
            Err(why) => return now(Err(why)),
        };
        let d = self.doc(id).expect("found");
        let (target, above) = (args.layer(), args.above());
        if target.is_some() && above.is_some() {
            return now(Err(
                "put_pixels: layer names the one they go into, above where a new one goes: not both.".into()
            ));
        }
        if let Err(why) = self.layer_there(Some(id), above) {
            return now(Err(format!("put_pixels: {why}")));
        }
        // Asked again once the pixels are ready: the layer may have changed meanwhile.
        if let Some(t) = target
            && let Err(why) = pixels_go_into(d.doc(), t)
        {
            return now(Err(why));
        }
        let (width, height) = (args.int("width"), args.int("height"));
        let format = PixelFormat::named(args.text("format").expect("it has a default"));
        let count = width as u64 * height as u64;
        let Ok(len) = usize::try_from(count * format.bytes_per_pixel() as u64) else {
            return now(Err("put_pixels: that is more than this computer can hold.".to_owned()));
        };
        let source = match (args.text("shm"), args.text("data")) {
            (Some(name), None) => Source::Shared(name.to_owned()),
            (None, Some(data)) => Source::Data(data.to_owned()),
            _ => return now(Err("put_pixels: give the pixels in shm or in data, one of them.".to_owned())),
        };
        let canvas = d.doc().canvas.rect();
        let (x0, y0) = (canvas.x0 + args.int("x"), canvas.y0 + args.int("y"));
        let rect = IRect::new(x0, y0, x0 + width, y0 + height);
        let name = args.text("name").map(str::to_owned);
        let groups = d.groups.clone();
        let (w, h) = (width as u32, height as u32);
        self.off_thread("put", ctx, move || {
            // What they are read into, and the tiles they become.
            let mut memory = crate::memory::Allowance::now();
            memory.take(crate::memory::Need::at_once(count * 16))?;
            let pool = crate::background::pool();
            // All their parallel work in the background pool, not the interface thread's.
            let made = |bytes: &[u8]| {
                pool.install(|| match (target, format) {
                    // Kept at 8 bits, as an 8-bit image file's pixels are.
                    (None, PixelFormat::Srgb8) => {
                        Content::Image(Box::new(RasterImage::from_srgb8(w, h, bytemuck::cast_slice(bytes))))
                    }
                    (None, _) => Content::Image(Box::new(RasterImage::from_pixels(w, h, &format.read(bytes)))),
                    (Some(_), _) => Content::Pixels(format.read(bytes)),
                })
            };
            let content = match source {
                Source::Shared(shm) => made(&crate::shared_memory::Mapping::open(&shm, len)?.bytes()[..len]),
                Source::Data(data) => {
                    let raw = unbase64(&data).ok_or("put_pixels: data is not base64.")?;
                    if raw.len() != len {
                        return Err(format!(
                            "put_pixels: data holds {} bytes, not the {len} of {width} × {height} {} pixels.",
                            raw.len(),
                            format.name()
                        ));
                    }
                    made(&raw)
                }
            };
            let finish: Finish = Box::new(move |st| {
                st.standing_in(id, above, |st| put_pixels_now(st, id, target, rect, content, name, groups))
            });
            Ok(Made { done: Done::Finish(finish), keep: None })
        })
    }

    /// Runs `make` (making the answer to a call that does `what`) on a thread of its own:
    /// its answer comes as [`answers`](Self::answers) does the number this replies with.
    fn off_thread(
        &mut self,
        what: &str,
        ctx: &egui::Context,
        make: impl FnOnce() -> Result<Made, String> + Send + 'static,
    ) -> Reply {
        self.next_answer += 1;
        let n = self.next_answer;
        let (send, made) = std::sync::mpsc::channel();
        let ctx = ctx.clone();
        let run = move || {
            let _ = send.send(make());
            ctx.request_repaint();
        };
        if let Err(e) = std::thread::Builder::new().name(format!("api {what}")).spawn(run) {
            return Reply::Now(Err(format!("The {what} could not be made: {e}")));
        }
        self.made.push((n, made));
        Reply::Later(n)
    }

    /// [`answers_while`](Self::answers_while) the user is not busy.
    #[cfg(test)]
    pub fn answers(&mut self) -> Vec<(u64, Result<Value, String>)> {
        self.answers_while(false, false)
    }

    /// The answers to calls whose writes, copies to the clipboard, images or pixels have
    /// finished since asked last, by number. Shared memory pixels were put in is kept until
    /// the caller releases it, or for a minute. A change made ready off this thread is made
    /// once the user is not `busy` (as a call waits then), and refused once `quitting`.
    pub fn answers_while(&mut self, busy: bool, quitting: bool) -> Vec<(u64, Result<Value, String>)> {
        let mut answered = std::mem::take(&mut self.answered);
        let shared_out = &mut self.shared_out;
        let finishing = &mut self.finishing;
        shared_out.retain(|_, (_, since)| since.elapsed() < KEEP_SHARED);
        self.made.retain_mut(|(n, made)| match made.try_recv() {
            Ok(Ok(made)) => {
                if let Some((name, mapping)) = made.keep {
                    shared_out.insert(name, (mapping, std::time::Instant::now()));
                }
                match made.done {
                    Done::Finish(finish) => finishing.push_back((*n, finish)),
                    Done::Answer(answer) => answered.push((*n, Ok(answer))),
                }
                false
            }
            Ok(Err(why)) => {
                answered.push((*n, Err(why)));
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                answered.push((*n, Err("The answer could not be made.".to_owned())));
                false
            }
        });
        while (quitting || !busy)
            && let Some((n, finish)) = self.finishing.pop_front()
        {
            let result = if quitting { Err("The editor is closing.".to_owned()) } else { finish(self) };
            answered.push((n, result));
        }
        answered
    }

    fn canvas_json(&self) -> Value {
        self.canvas_json_of(self.active_doc.expect("available"))
    }

    /// Image `id`'s canvas and resolution, as the calls that change them answer.
    fn canvas_json_of(&self, id: DocId) -> Value {
        let d = self.doc(id).expect("open").doc();
        json!({ "width": d.canvas.width, "height": d.canvas.height, "resolution": d.resolution })
    }

    /// The active image's selected layers, and its active layer, as many calls answer.
    fn selected_layers_json(&self) -> Value {
        self.active_doc.map_or_else(|| json!({}), |id| self.selected_layers_json_of(id))
    }

    /// Image `id`'s selected layers and its active layer (nothing, if it is closed).
    fn selected_layers_json_of(&self, id: DocId) -> Value {
        match self.doc(id) {
            Some(d) => json!({
                "layers": d.selected_layers().iter().map(|l| l.0).collect::<Vec<_>>(),
                "active": d.active_layer().map(|l| l.0),
            }),
            None => json!({}),
        }
    }
}

/// `step` changed as `args` say (see `edit_selection_step`), an outline given from the corner of
/// the image's canvas `canvas`; or why it cannot be: it does not take a setting they give.
fn changed_step(
    step: opal_core::selection::Step,
    args: &Args,
    canvas: opal_core::document::Canvas,
) -> Result<opal_core::selection::Step, String> {
    use opal_core::mask::Combine;
    use opal_core::modify::{Reach, Side};
    use opal_core::selection::Step;
    let (kind, takes): (&str, &[&str]) = match &step {
        Step::Shape { .. } => ("A shape", &["combine"]),
        Step::Outline { .. } => ("An outline", &["combine", "outline"]),
        Step::Mask { .. } => ("A mask", &["combine"]),
        Step::Invert => ("An inverting step", &[]),
        Step::Grow { .. } => ("A grow", &["by", "corners"]),
        Step::Feather { .. } => ("A feather", &["width", "side", "falloff"]),
        Step::Smooth { .. } => ("A smooth", &["radius"]),
        Step::Border { .. } => ("A border", &["width", "side"]),
    };
    let given = ["combine", "outline", "by", "corners", "width", "side", "falloff", "radius"];
    if let Some(wrong) = given.iter().find(|&&g| args.get(g).is_some() && !takes.contains(&g)) {
        return Err(match takes {
            [] => format!("{kind} has nothing to change."),
            _ => format!("{kind} takes {}, not {wrong}.", takes.join(" and ")),
        });
    }
    let combine = |c: Combine| args.text("combine").and_then(Combine::named).unwrap_or(c);
    let side = |s: Side| args.text("side").and_then(Side::named).unwrap_or(s);
    Ok(match step {
        Step::Shape { shape, combine: c } => Step::Shape { shape, combine: combine(c) },
        Step::Outline { outline, combine: c } => {
            let to_doc = opal_core::geom::Affine::translate(canvas.x as f64, canvas.y as f64);
            let outline = match args.get("outline") {
                Some(v) => given_outline(v, outline.smooth).expect("checked").transformed(&to_doc),
                None => outline,
            };
            Step::Outline { outline, combine: combine(c) }
        }
        Step::Mask { mask, combine: c, of } => Step::Mask { mask, combine: combine(c), of },
        Step::Invert => Step::Invert,
        Step::Grow { by, corners } => Step::Grow {
            by: args.opt_number("by").unwrap_or(by),
            corners: args.text("corners").and_then(Reach::named).unwrap_or(corners),
        },
        Step::Feather { width, side: s, falloff } => Step::Feather {
            width: args.opt_number("width").unwrap_or(width),
            side: side(s),
            falloff: given_falloff(args).unwrap_or(falloff),
        },
        Step::Smooth { radius } => Step::Smooth { radius: args.opt_number("radius").unwrap_or(radius) },
        Step::Border { width, side: s } => {
            Step::Border { width: args.opt_number("width").unwrap_or(width), side: side(s) }
        }
    })
}

/// What image `d` has selected, as the `selection` query gives it: the rectangle round it and
/// the steps that made it, positions counted from the canvas's corner, as everywhere in the
/// API.
/// The painting tools' colors, as the `colors` query tells them.
fn colors_json(st: &AppState) -> Value {
    let enc = |v: f32| (opal_color::srgb_encode(f64::from(v.clamp(0.0, 1.0))) * 255.0).round() as u8;
    let one = |c: opal_core::tile::PixelF32| {
        json!([enc(c[0]), enc(c[1]), enc(c[2]), (c[3].clamp(0.0, 1.0) * 255.0).round() as u8])
    };
    json!({ "primary": one(st.colors[0]), "secondary": one(st.colors[1]) })
}

pub(crate) fn selection_json(d: &crate::doc::DocState) -> Value {
    match d.pixel_selection() {
        Some(s) => selection_value(s, &d.doc().canvas, &opal_core::geom::Affine::IDENTITY),
        None => json!({ "bounds": Value::Null, "steps": [] }),
    }
}

/// The selections saved in `doc`, as the `saved_selections` query gives them.
fn saved_json(doc: &opal_core::document::Document) -> Value {
    let saved: Vec<Value> = doc
        .saved
        .iter()
        .map(|s| {
            let mut v = selection_value(&s.kept.selection, &doc.canvas, &s.kept.since);
            v["name"] = s.name.clone().into();
            v["changed_since"] = (s.kept.since != opal_core::geom::Affine::IDENTITY).into();
            v
        })
        .collect();
    json!(saved)
}

/// Selection `s` as the `selection` query tells it: the rectangle round what it selects,
/// carried by `since` (the box round its corners so carried), from the corner of `c`; and its
/// steps, shapes by their middles from that corner.
fn selection_value(
    s: &opal_core::selection::Selection,
    c: &opal_core::document::Canvas,
    since: &opal_core::geom::Affine,
) -> Value {
    use opal_core::selection::Step;
    let bounds = match s.mask().extent() {
        opal_core::mask::Extent::Nothing => Value::Null,
        opal_core::mask::Extent::Within(r) => {
            let r = opal_core::geom::IRect::covering(&since.bounds(&r.to_f()));
            json!([r.x0 - c.x, r.y0 - c.y, r.width(), r.height()])
        }
        opal_core::mask::Extent::Unbounded => json!("unbounded"),
    };
    let steps: Vec<Step> = s
        .steps()
        .iter()
        .map(|step| match step {
            Step::Shape { shape, combine } => {
                let center = [shape.center[0] - c.x as f64, shape.center[1] - c.y as f64];
                Step::Shape { shape: opal_core::mask::Shape { center, ..*shape }, combine: *combine }
            }
            Step::Outline { outline, combine } => {
                let from_corner = opal_core::geom::Affine::translate(-c.x as f64, -c.y as f64);
                Step::Outline { outline: outline.transformed(&from_corner), combine: *combine }
            }
            other => other.clone(),
        })
        .collect();
    json!({ "bounds": bounds, "steps": steps })
}

/// Image `d`'s history, as the `history` query gives it.
fn history_json(d: &crate::doc::DocState) -> Value {
    let h = &d.history;
    let id = |n: opal_core::history::NodeId| n.0;
    let states: Vec<Value> = h
        .nodes()
        .map(|(n, node)| {
            let time = node.created.duration_since(std::time::UNIX_EPOCH).map_or(0.0, |t| t.as_secs_f64());
            json!({
                "state": id(n),
                "label": node.label,
                "time": time,
                "parent": node.parent.map(id),
                "children": node.children.iter().copied().map(id).collect::<Vec<_>>(),
                "redo": h.redo_target_of(n).map(id),
            })
        })
        .collect();
    // Saved at a state no longer kept: as good as at none.
    let saved = d.saved_at.filter(|&s| h.contains(s)).map(id);
    json!({ "current": id(h.current()), "saved": saved, "dropped": h.dropped(), "states": states })
}

/// The rectangle of `canvas` that query `name`'s `args` give (`x`, `y`, `width`, `height`:
/// see [`REGION_X`]), in document pixels: from x and y, to the canvas's edges unless its
/// sides are given; or why it holds nothing.
fn region_of(args: &Args, canvas: &opal_core::document::Canvas, name: &str) -> Result<IRect, String> {
    let (x, y) = (args.int("x"), args.int("y"));
    let width = args.opt_int("width").unwrap_or(i64::from(canvas.width) - x);
    let height = args.opt_int("height").unwrap_or(i64::from(canvas.height) - y);
    if width < 1 || height < 1 {
        return Err(format!(
            "{name}: From {x}, {y}, the rectangle to the canvas's edge is empty: give its width and height."
        ));
    }
    let (x0, y0) = (canvas.x + x, canvas.y + y);
    Ok(IRect::new(x0, y0, x0 + width, y0 + height))
}

/// The layers a query about `doc` shows: the one `args` names (alone, shown, at full
/// opacity), or all of them.
fn shown_layers(doc: &opal_core::document::Document, args: &Args) -> Result<Vec<Arc<Layer>>, String> {
    match args.layer() {
        None => Ok(doc.layers.clone()),
        Some(id) => doc
            .layer(id)
            .map(|l| vec![Arc::new(Layer { visible: true, opacity: 1.0, ..l.clone() })])
            .ok_or_else(|| format!("There is no layer {} in the image.", id.0)),
    }
}

/// The bytes `text` holds in base64 (the standard alphabet; padding optional), or `None` if
/// it is not base64.
pub fn unbase64(text: &str) -> Option<Vec<u8>> {
    let digit = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let text = text.trim_end_matches('=').as_bytes();
    if text.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 4 * 3 + 2);
    for chunk in text.chunks(4) {
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= u32::from(digit(c)?) << (18 - 6 * i);
        }
        out.extend_from_slice(&n.to_be_bytes()[1..chunk.len()]);
    }
    Some(out)
}

/// `bytes` in base64 (the standard alphabet, padded).
pub fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], chunk.get(1).copied().unwrap_or(0), chunk.get(2).copied().unwrap_or(0)];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            out.push(if i <= chunk.len() { DIGITS[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// Layer `l` of image `d`, as the `layers` query tells it: positions from the canvas's
/// top-left corner, as everywhere in the API.
fn layer_json(l: &Layer, d: &crate::doc::DocState) -> Value {
    let kind = match &l.content {
        LayerContent::Group(_) => "group",
        LayerContent::Objects(objects) if objects.iter().all(|o| matches!(o.kind, ObjectKind::Pixels(_))) => "pixels",
        LayerContent::Objects(_) => "objects",
    };
    let c = d.doc().canvas;
    let (cx, cy) = (c.x as f64, c.y as f64);
    let mut out = json!({
        "layer": l.id.0,
        "name": l.name,
        "kind": kind,
        "visible": l.visible,
        "locked": l.locked,
        "opacity": l.opacity,
        "selected": d.is_selected(l.id),
        // As expressions and aligning measure it.
        "bounds": l.bounds().map(|b| json!([b.x0 - cx, b.y0 - cy, b.width(), b.height()])),
    });
    // An image of its own (placed, pasted, transformed): its box, as a box's calls answer it.
    if let [opal_core::document::Object { kind: ObjectKind::Image(image), .. }] = l.objects() {
        let p = crate::transform::box_params(&image.transform, &image.frame.to_f(), [0.0, 0.0]);
        out["box"] = json!({
            "x": p.x - cx,
            "y": p.y - cy,
            "width": p.width,
            "height": p.height,
            "angle": p.angle,
            "mirrored": p.mirrored,
        });
    }
    if let Some(children) = l.children() {
        out["layers"] = json!(children.iter().rev().map(|c| layer_json(c, d)).collect::<Vec<_>>());
    }
    out
}

/// The whole API as data: each method's name, help and parameters (each with its kind,
/// range or words, help, and what leaving it out stands for).
pub fn describe() -> Value {
    json!(
        methods()
            .iter()
            .map(|m| {
                let params: Vec<Value> = m
                    .params
                    .iter()
                    .map(|p| {
                        let mut v = json!({ "name": p.name, "kind": kind_name(p.kind), "help": p.help });
                        match p.kind {
                            Kind::Int { min, max } | Kind::Pixels { min, max } => {
                                (v["min"], v["max"]) = (json!(min), json!(max))
                            }
                            Kind::Number { min, max } | Kind::Length { min, max } | Kind::Angle { min, max } => {
                                (v["min"], v["max"]) = (json!(min), json!(max))
                            }
                            Kind::Choice(words) => v["choices"] = json!(words),
                            Kind::Falloff => v["choices"] = json!(opal_core::modify::Falloff::NAMES),
                            Kind::Points { min } => v["min"] = json!(min),
                            _ => {}
                        }
                        match p.otherwise {
                            Otherwise::Required => v["required"] = json!(true),
                            Otherwise::Value(json) => {
                                v["default"] = serde_json::from_str(json).expect("a parameter's default is valid JSON")
                            }
                            Otherwise::Now(what) => v["otherwise"] = json!(what),
                        }
                        v
                    })
                    .collect();
                json!({ "name": m.name, "help": m.help, "kind": role_name(m.role), "params": params })
            })
            .collect::<Vec<_>>()
    )
}

/// A kind's name in [`describe`].
fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Bool => "bool",
        Kind::Int { .. } => "int",
        Kind::Number { .. } => "number",
        Kind::Length { .. } => "length",
        Kind::Angle { .. } => "angle",
        Kind::Pixels { .. } => "pixels",
        Kind::Any => "any",
        Kind::Text => "text",
        Kind::Path => "path",
        Kind::Paths => "paths",
        Kind::Choice(_) => "choice",
        Kind::Document => "document",
        Kind::Layer => "layer",
        Kind::Layers => "layers",
        Kind::Points { .. } => "points",
        Kind::Outline => "outline",
        Kind::Falloff => "falloff",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: Value) -> Map<String, Value> {
        v.as_object().expect("an object").clone()
    }

    /// A parameter's Python type, as the stubs give it.
    fn py_type(p: &Value) -> String {
        match p["kind"].as_str().unwrap() {
            "bool" => "bool".into(),
            "document" | "layer" => "int".into(),
            // An expression is text, or built by the package's own (Expr).
            "int" | "pixels" => "int | str | Expr".into(),
            "number" | "length" | "angle" => "float | str | Expr".into(),
            "any" => "Any".into(),
            "text" => "str".into(),
            "path" => "str | os.PathLike[str]".into(),
            // Any sequence (a list is invariant: a list[str] would not do), or one path alone.
            "paths" => "str | os.PathLike[str] | Sequence[str | os.PathLike[str]]".into(),
            "layers" => "list[int]".into(),
            "points" => "list[tuple[float, float]]".into(),
            "outline" => "dict[str, Any]".into(),
            "falloff" => {
                let words: Vec<String> = p["choices"].as_array().unwrap().iter().map(|w| format!("{w}")).collect();
                format!("Literal[{}] | dict[str, Any]", words.join(", "))
            }
            "choice" => {
                let words: Vec<String> = p["choices"].as_array().unwrap().iter().map(|w| format!("{w}")).collect();
                format!("Literal[{}]", words.join(", "))
            }
            other => panic!("no Python type for {other}"),
        }
    }

    /// What a parameter is, in words: its help, its range or words, and what leaving it out
    /// stands for.
    fn param_text(p: &Value) -> String {
        let mut text = p["help"].as_str().unwrap().to_owned();
        if let (Some(min), Some(max)) = (p.get("min"), p.get("max")) {
            let pixels = match p["kind"].as_str() {
                Some("length" | "pixels") => " pixels",
                Some("angle") => " degrees",
                _ => "",
            };
            text += &format!(" From {min} to {max}{pixels}.");
        }
        if let Some(d) = p.get("default") {
            text += &format!(" Default: {d}.");
        } else if let Some(o) = p.get("otherwise") {
            text += &format!(" Default: {}.", o.as_str().unwrap());
        }
        text
    }

    /// The Python stubs for the methods: the `Editor` class's methods, with their types
    /// and help, for editors and type checkers.
    fn python_stubs() -> String {
        let mut out = String::from(
            "# The editor's methods, for editors and type checkers. Made from its command\n\
             # registry by the test `api::tests::the_python_stubs_and_api_page_are_current`: run\n\
             # it with OPAL_WRITE_STUBS=1 to make this again. Do not edit by hand.\n\n\
             import contextlib\nimport os\nfrom collections.abc import Sequence\nfrom pathlib import Path\nfrom typing import Any, Literal\n\n\
             from opal.expr import Expr as Expr, box as box, canvas as canvas, cm as cm, deg as deg, fn as fn, \
             ft as ft, inch as inch, layer as layer, m as m, mm as mm, pc as pc, pi as pi, ppi as ppi, pt as pt, \
             px as px, rad as rad, yd as yd\n\n\
             PROTOCOL: int\n\n\
             class OpalError(Exception):\n    code: int | None\n    def __init__(self, message: str, code: int | None = None) -> None: ...\n\n\
             def connection_file() -> Path: ...\n\
             def editor_program() -> str | None: ...\n\
             def connect(file: str | os.PathLike[str] | None = None, *, script: str | None = ..., \
             windowless: bool | None = None) -> Editor: ...\n\n\
             class Editor:\n    version: str | None\n\
             \x20   def __init__(self, pipe: str, token: str, script: str | None = None) -> None: ...\n\
             \x20   def call(self, method: str, **params: Any) -> Any: ...\n\
             \x20   def methods(self) -> list[dict[str, Any]]: ...\n\
             \x20   def step(self, name: str) -> contextlib.AbstractContextManager[Editor]: ...\n\
             \x20   def pixels(self, document: int | None = None, layer: int | None = None, x: int = 0, y: int = 0, \
             width: int | None = None, height: int | None = None, \
             format: Literal[\"srgb8\", \"srgb16\", \"linear\"] = \"srgb8\") -> Any: ...\n\
             \x20   def put_pixels(self, pixels: Any, document: int | None = None, layer: int | None = None, \
             x: int = 0, y: int = 0, name: str | None = None, above: int | None = None) -> int: ...\n\
             \x20   def disconnect(self) -> None: ...\n\
             \x20   def __enter__(self) -> Editor: ...\n\
             \x20   def __exit__(self, *exc: Any) -> None: ...\n",
        );
        // The client gives these itself (`methods`, the list it fetched on connecting).
        for m in describe().as_array().unwrap().iter().filter(|m| !OWN_WAY.contains(&m["name"].as_str().unwrap())) {
            let params = m["params"].as_array().unwrap();
            let mut sig: Vec<String> = Vec::new();
            for p in params {
                let name = p["name"].as_str().unwrap();
                let ty = py_type(p);
                sig.push(match (p.get("required"), p.get("default")) {
                    (Some(_), _) => format!("{name}: {ty}"),
                    (None, Some(d)) => format!("{name}: {ty} = {}", py_value(d)),
                    (None, None) => format!("{name}: {ty} | None = None"),
                });
            }
            let star = if sig.is_empty() { String::new() } else { format!(", *, {}", sig.join(", ")) };
            out += &format!(
                "    def {}(self{star}) -> Any:\n        \"\"\"{}",
                m["name"].as_str().unwrap(),
                m["help"].as_str().unwrap()
            );
            if !params.is_empty() {
                out += "\n\n";
                for p in params {
                    out += &format!("        {}: {}\n", p["name"].as_str().unwrap(), param_text(p));
                }
                out += "        ";
            }
            out += "\"\"\"\n";
        }
        out
    }

    /// A JSON value as Python writes it.
    fn py_value(v: &Value) -> String {
        match v {
            Value::Bool(true) => "True".into(),
            Value::Bool(false) => "False".into(),
            Value::Null => "None".into(),
            other => other.to_string(),
        }
    }

    /// The API's reference page: each method with its help and parameters.
    fn api_page() -> String {
        let mut out = String::from(
            "# The Opal Studio API\n\n\
             Every method a script or assistant can call (see `design.md`, *Scripting*), made from the\n\
             editor's command registry by the test `api::tests::the_python_stubs_and_api_page_are_current`:\n\
             run it with `OPAL_WRITE_STUBS=1` to make this page again; do not edit it by hand. From Python,\n\
             each is a method of the editor (`editor.new(width=640, height=480)`), taking its parameters by\n\
             name; over the pipe, a JSON-RPC method of the same name.\n\n\
             ## Connecting\n\n\
             The pipe's name and a token are in `api.json` in the user's settings folder\n\
             (`%APPDATA%\\Opal Studio\\config` on Windows; an editor started with `OPAL_STUDIO_SETTINGS`\n\
             keeps it in the folder that names), or in the file `OPAL_STUDIO_API` names. Each\n\
             request and each response is one line of JSON-RPC 2.0. A connection's first request must be\n\
             `hello`, with `token`; anything else is refused and the connection dropped. `hello` may also\n\
             name a `script` (the Python package gives the running script's file name): the connection is\n\
             then a script run, and once it closes, what it changed in each image one change after another\n\
             becomes one history state, `Script: <name>`. Without it, each call is a state of its own.\n\n\
             ## Expressions\n\n\
             Every number, length, angle and pixel count a method takes may be an expression instead, as\n\
             text (`\"Logo.right + 5mm\"`), worked out by the editor when the call runs, against the image as\n\
             it is then: the language its fields take (see `design.md`, *Expressions*). It has numbers in\n\
             any unit, mixed (`2in + 3mm`; a bare number added to a length is in the call's `unit`, one\n\
             multiplying it a plain factor); `+ - * / ^` and parentheses; `min`, `max`, `abs`, `round`,\n\
             `floor`, `ceil` (to whole pixels, or a step: `round(x, 1mm)`), `sqrt`, `sin`, `cos`, `tan`,\n\
             `asin`, `acos`, `atan`, `atan2`, `pi`; the canvas and layers, by name or `layer(id)`, as bounds\n\
             (`left`, `right`, `top`, `bottom`, `width`, `height`, `x`, `y`, and the points `top_left`,\n\
             `top_right`, `bottom_left`, `bottom_right`, `center`, each with `.x` and `.y`), positions from\n\
             what the call counts from (the canvas's top-left corner, unless `from_layer` and `from_anchor`\n\
             say); points (`mid`, `lerp`, `dist`, `point(x, y)`); the image's `ppi`; and for a call that\n\
             places a box, the box as it was (`x`, `y`, `width`, `height`, `angle`): `transform(x=\"x + 1cm\")`\n\
             moves the selected layers 1 cm right. What cannot be worked out is refused, saying where. The\n\
             Python package builds the same text with operators: `opal.layer(logo).right + opal.mm(5)`,\n\
             `opal.box.width / 2`, `opal.fn.mid(a, b)` (`opal.expr`).\n",
        );
        for (role, heading) in
            [(Role::Command, "Commands"), (Role::Query, "Queries"), (Role::Connection, "The connection")]
        {
            out += &format!("\n## {heading}\n");
            for m in describe().as_array().unwrap().iter().filter(|m| m["kind"] == json!(role_name(role))) {
                out += &format!("\n### `{}`\n\n{}\n", m["name"].as_str().unwrap(), m["help"].as_str().unwrap());
                let params = m["params"].as_array().unwrap();
                if !params.is_empty() {
                    out += "\n| Parameter | Kind | |\n|---|---|---|\n";
                    for p in params {
                        let kind = match p["kind"].as_str().unwrap() {
                            "choice" => {
                                let words: Vec<String> = p["choices"]
                                    .as_array()
                                    .unwrap()
                                    .iter()
                                    .map(|w| format!("`{}`", w.as_str().unwrap()))
                                    .collect();
                                words.join(", ")
                            }
                            "falloff" => "`gaussian`, `linear`, or a curve".to_owned(),
                            k => k.to_owned(),
                        };
                        let required = if p.get("required").is_some() { " (required)" } else { "" };
                        out +=
                            &format!("| `{}`{required} | {kind} | {} |\n", p["name"].as_str().unwrap(), param_text(p));
                    }
                }
            }
        }
        out
    }

    #[test]
    fn selections_are_made_inverted_cleared_and_told_by_calls() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 300, "height": 200 })).unwrap();
        let selection = |st: &mut AppState| now(st, "selection", json!({})).unwrap();
        assert_eq!(selection(&mut st), json!({ "bounds": null, "steps": [] }));
        let refused = now(&mut st, "clear", json!({})).unwrap_err();
        assert!(refused.contains("Select an area first"), "{refused}");
        // Selecting answers with what is selected, as the query does.
        let s = now(&mut st, "select_all", json!({})).unwrap();
        assert_eq!(s, selection(&mut st));
        assert_eq!(s["bounds"], json!([0, 0, 300, 200]));
        assert_eq!(s["steps"][0]["step"], json!("shape"));
        assert_eq!(s["steps"][0]["shape"]["kind"], json!("rectangle"));
        now(&mut st, "invert_selection", json!({})).unwrap();
        assert_eq!(selection(&mut st)["bounds"], json!("unbounded"));
        assert_eq!(selection(&mut st)["steps"][1]["step"], json!("invert"));
        // Inverted back, then cleared: the background is gone within the canvas.
        now(&mut st, "invert_selection", json!({})).unwrap();
        now(&mut st, "clear", json!({})).unwrap();
        let d = st.active().unwrap();
        let flat = opal_core::composite::composite_within(&d.doc().layers, &d.doc().canvas.rect());
        assert!(flat.content_bounds().is_none(), "the canvas was not cleared");
        now(&mut st, "deselect", json!({})).unwrap();
        assert_eq!(selection(&mut st)["bounds"], Value::Null);
        // Positions count from the canvas's corner, wherever it is: cropped to a selection,
        // the selection is the canvas, at (0, 0).
        let shape = opal_core::mask::Shape {
            kind: opal_core::mask::ShapeKind::Rectangle,
            center: [60.0, 45.0],
            size: [100.0, 50.0],
            angle: 0.0,
            smooth: true,
        };
        let step = opal_core::selection::Step::Shape { shape, combine: opal_core::mask::Combine::Replace };
        let s = opal_core::selection::Selection::new(step);
        st.active_mut().unwrap().set_pixel_selection(Some(s), "Select");
        assert_eq!(selection(&mut st)["bounds"], json!([10, 20, 100, 50]));
        now(&mut st, "crop_to_selection", json!({})).unwrap();
        let s = selection(&mut st);
        assert_eq!(s["bounds"], json!([0, 0, 100, 50]));
        assert_eq!(s["steps"][0]["shape"]["center"], json!([50.0, 25.0]));
    }

    #[test]
    fn shapes_are_selected_by_their_box_numbers() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 300, "height": 200 })).unwrap();
        // Left out, the box is the canvas.
        let s = now(&mut st, "select_rectangle", json!({})).unwrap();
        assert_eq!(s["bounds"], json!([0, 0, 300, 200]));
        assert_eq!(s["steps"][0]["shape"]["kind"], json!("rectangle"));
        // An ellipse by its middle, added; its numbers expressions.
        let s = now(
            &mut st,
            "select_ellipse",
            json!({ "x": "canvas.width + 50", "y": 100, "width": 40, "height": "20", "anchor": "center", "combine": "add" }),
        )
        .unwrap();
        assert_eq!(s["bounds"], json!([0, 0, 370, 200]), "{s}");
        assert_eq!(s["steps"][1]["shape"]["center"], json!([350.0, 100.0]));
        assert_eq!(s["steps"][1]["combine"], json!("add"));
        // Taken away, sharp, in another unit (72 pixels an inch).
        let s = now(
            &mut st,
            "select_rectangle",
            json!({ "x": 0, "y": 0, "width": "1in", "height": 200, "combine": "subtract", "smooth": false }),
        )
        .unwrap();
        assert_eq!(s["bounds"], json!([72, 0, 298, 200]));
        assert_eq!(s["steps"][2]["shape"]["smooth"], json!(false));
        // Turned, about its anchor.
        let s = now(&mut st, "select_rectangle", json!({ "x": 10, "y": 10, "width": 100, "height": 1, "angle": 90 }))
            .unwrap();
        assert_eq!(s["bounds"], json!([9, 10, 1, 100]), "{s}");
        // A box made of nothing is refused.
        assert!(now(&mut st, "select_ellipse", json!({ "width": 0 })).is_err());
    }

    #[test]
    fn selections_are_grown_shrunk_and_feathered_by_calls() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 300, "height": 200 })).unwrap();
        // Nothing selected: refused, saying why.
        assert!(now(&mut st, "grow_selection", json!({ "by": 5 })).unwrap_err().contains("Nothing is selected"));
        now(&mut st, "select_rectangle", json!({ "x": 100, "y": 50, "width": 100, "height": 100, "smooth": false }))
            .unwrap();
        let s = now(&mut st, "grow_selection", json!({ "by": "10px", "corners": "square" })).unwrap();
        assert_eq!(s["bounds"], json!([90, 40, 120, 120]));
        assert_eq!(s["steps"][1], json!({ "step": "grow", "by": 10.0, "corners": "square" }));
        let s = now(&mut st, "grow_selection", json!({ "by": -20 })).unwrap();
        assert_eq!(s["bounds"], json!([110, 60, 80, 80]));
        let s =
            now(&mut st, "feather_selection", json!({ "width": 8, "side": "outward", "falloff": "linear" })).unwrap();
        // Falling off outward over 8: pixel 102, whose middle is 7.5 out of the side at 110,
        // still a little selected; 101 not.
        assert_eq!(s["bounds"], json!([102, 52, 96, 96]), "{s}");
        assert_eq!(s["steps"][3]["step"], json!("feather"));
        let label = st.active().unwrap().history.undo_label().map(str::to_owned);
        assert_eq!(label.as_deref(), Some("Feather selection"));
        // Smoothed and bordered: steps of the recipe too; the border a band along the outline,
        // here inward, 10 pixels wide.
        now(&mut st, "select_rectangle", json!({ "x": 100, "y": 50, "width": 100, "height": 100, "smooth": false }))
            .unwrap();
        let s = now(&mut st, "smooth_selection", json!({ "radius": 3 })).unwrap();
        assert_eq!(s["steps"][1], json!({ "step": "smooth", "radius": 3.0 }));
        let s = now(&mut st, "border_selection", json!({ "width": 10, "side": "inward" })).unwrap();
        assert_eq!(s["steps"][2], json!({ "step": "border", "width": 10.0, "side": "inward" }));
        let d = st.active().unwrap();
        let level = |x, y| d.pixel_selection().unwrap().mask().level_at(x, y);
        assert_eq!([level(105, 100), level(150, 100), level(95, 100)], [opal_core::mask::FULL, 0, 0]);
        assert_eq!(d.history.undo_label(), Some("Border selection"));
        // Not memory enough: refused, saying why, the selection as it was.
        let states = st.active().unwrap().history.nodes().count();
        let _pretend = crate::memory::testing::pretend_free(Some(1000));
        let why = now(&mut st, "grow_selection", json!({ "by": 5 })).unwrap_err();
        assert!(why.starts_with("grow_selection: This would need about"), "{why}");
        assert_eq!(st.active().unwrap().history.nodes().count(), states);
    }

    #[test]
    fn a_feather_falls_off_along_a_curve_a_script_gives() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 300, "height": 200 })).unwrap();
        now(&mut st, "select_rectangle", json!({ "x": 100, "y": 50, "width": 100, "height": 100, "smooth": false }))
            .unwrap();
        // Nothing for the outer half of 20 pixels centered on the side, then all: a hard edge
        // at the side.
        let curve =
            json!({ "custom": { "points": [[0, 0], [0.49, 0], [0.51, 1], [1, 1]], "interpolation": "linear" } });
        let s = now(&mut st, "feather_selection", json!({ "width": 20, "falloff": curve })).unwrap();
        let told = &s["steps"][1]["falloff"]["custom"];
        assert_eq!(told["points"], json!([[0.0, 0.0], [0.49, 0.0], [0.51, 1.0], [1.0, 1.0]]), "{s}");
        let level = |st: &AppState, x| st.active().unwrap().pixel_selection().unwrap().mask().level_at(x, 100);
        assert_eq!([level(&st, 95), level(&st, 104)], [0, opal_core::mask::FULL]);
        // As the query tells it, a call takes it back; changed to a name, and to a curve again.
        let s = now(&mut st, "edit_selection_step", json!({ "index": 1, "falloff": "linear" })).unwrap();
        assert_eq!(s["steps"][1]["falloff"], json!("linear"));
        let s = now(&mut st, "edit_selection_step", json!({ "index": 1, "falloff": { "custom": told } })).unwrap();
        assert_eq!(s["steps"][1]["falloff"]["custom"], *told);
        // Refused, saying why: a curve that wraps round, a point not within 0 to 1 (not moved
        // there quietly), a name not one of them.
        let wraps = json!({ "custom": { "points": [[0, 0], [0.5, 1]], "periodic": true } });
        let why = now(&mut st, "feather_selection", json!({ "width": 4, "falloff": wraps })).unwrap_err();
        assert!(why.contains("not a falloff's curve") && why.contains("wrap"), "{why}");
        let beyond = json!({ "custom": { "points": [[0, 0], [1, 1.5]] } });
        let why = now(&mut st, "feather_selection", json!({ "width": 4, "falloff": beyond })).unwrap_err();
        assert!(why.contains("within 0 to 1"), "{why}");
        // Two points at one x, a hard edge as one would write it, would lose the second; a
        // curve given as an array would go unchecked: both refused.
        let step = json!({ "custom": { "points": [[0, 0], [0.5, 0], [0.5, 1], [1, 1]] } });
        let why = now(&mut st, "feather_selection", json!({ "width": 4, "falloff": step })).unwrap_err();
        assert!(why.contains("at least 0.001 across"), "{why}");
        let array = json!({ "custom": [[[0, 0], [1, 1.5]]] });
        let why = now(&mut st, "feather_selection", json!({ "width": 4, "falloff": array })).unwrap_err();
        assert!(why.contains("must be {\"custom\": {\"points\""), "{why}");
        let why = now(&mut st, "feather_selection", json!({ "width": 4, "falloff": "steep" })).unwrap_err();
        assert!(why.contains("\"gaussian\" or \"linear\""), "{why}");
    }

    #[test]
    fn a_call_that_begins_an_edit_is_answered_once_it_is_applied() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 40, "height": 20 })).unwrap();
        now(&mut st, "new_layer", json!({})).unwrap();
        st.edit_wait = std::time::Duration::ZERO;
        // The edits' threads held, so that the merge is still under way when answered.
        let held = crate::background::testing::hold(Some(crate::edits::pool()));
        let Reply::Later(n) = st.call("merge_down", &args(json!({})), &egui::Context::default()) else {
            panic!("answered before the merge was done")
        };
        assert!(st.scripts_wait(false), "the next call would not wait for it");
        // Another image made active meanwhile: the answer is still about the merged one.
        let merged = st.active_doc.unwrap();
        st.create_image(&crate::state::NewImage {
            width: 10,
            height: 10,
            background: crate::state::Background::White,
            resolution: 72.0,
        });
        // (Its selected layer's id another than the merged image's: ids are each image's own.)
        for _ in 0..2 {
            now(&mut st, "new_layer", json!({})).unwrap();
        }
        drop(held);
        let layers = later(&mut st, n).unwrap();
        let d = st.doc(merged).unwrap();
        let ids: Vec<u64> = d.selected_layers().iter().map(|l| l.0).collect();
        assert_eq!(layers["layers"], json!(ids), "answered about the image active then");
        assert_eq!(d.history.undo_label(), Some("Merge down"));
    }

    #[test]
    fn a_script_transforms_the_selection_by_its_box_numbers() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 300, "height": 200 })).unwrap();
        let rect = json!({ "x": 10, "y": 20, "width": 40, "height": 30, "smooth": false });
        now(&mut st, "select_rectangle", rect).unwrap();
        let s = now(&mut st, "transform_selection", json!({ "x": 100, "y": 50 })).unwrap();
        assert_eq!(s["bounds"], json!([100, 50, 40, 30]), "{s}");
        // A quarter turn about its middle: 30 wide and 40 tall about the same middle.
        let s = now(&mut st, "transform_selection", json!({ "angle": 90, "anchor": "center" })).unwrap();
        assert_eq!(s["bounds"], json!([105, 45, 30, 40]), "{s}");
        let d = st.active().unwrap();
        assert_eq!(d.history.undo_label(), Some("Transform selection"));
        assert!(d.transform.is_none(), "the box was left open");
        // Inverted: refused, saying why.
        now(&mut st, "invert_selection", json!({})).unwrap();
        let why = now(&mut st, "transform_selection", json!({ "x": 0 })).unwrap_err();
        assert!(why.contains("no box"), "{why}");
    }

    #[test]
    fn what_reselect_brings_back_turns_and_resizes_with_the_image() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 40, "height": 20 })).unwrap();
        let rect = json!({ "x": 0, "y": 0, "width": 10, "height": 5, "smooth": false });
        now(&mut st, "select_rectangle", rect).unwrap();
        now(&mut st, "deselect", json!({})).unwrap();
        let kept = st.active().unwrap().doc().deselected.clone().unwrap().selection;
        now(&mut st, "rotate_cw", json!({})).unwrap();
        now(&mut st, "resize_image", json!({ "width": 40, "height": 80 })).unwrap();
        // Not worked out as the image turned and grew: kept as it was, with how.
        let d = st.active().unwrap().doc().deselected.clone().unwrap();
        assert!(Arc::ptr_eq(&d.selection, &kept), "carried as the image changed");
        assert_ne!(d.since, opal_core::geom::Affine::IDENTITY);
        // A quarter turn clockwise: the top-left corner's 10 x 5 is the top-right's 5 x 10 of
        // the 20 x 40 canvas; twice the size, 10 x 20.
        let s = now(&mut st, "reselect", json!({})).unwrap();
        assert_eq!(s["bounds"], json!([30, 0, 10, 20]), "{s}");
    }

    #[test]
    fn a_script_saves_lists_loads_and_deletes_selections() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 40, "height": 20 })).unwrap();
        let rect = json!({ "x": 1, "y": 1, "width": 10, "height": 5, "smooth": false });
        now(&mut st, "select_rectangle", rect).unwrap();
        now(&mut st, "grow_selection", json!({ "by": 1, "corners": "square" })).unwrap();
        let before = st.active().unwrap().doc().clone();
        let listed = now(&mut st, "save_selection", json!({ "name": "Corner" })).unwrap();
        assert_eq!(listed[0]["name"], json!("Corner"));
        assert_eq!(listed[0]["bounds"], json!([0, 0, 12, 7]), "{listed}");
        assert!(!st.active().unwrap().doc().saves_as(&before), "a saved selection is no change to save");
        // Saved again under the same name, whatever its case: replaced.
        now(&mut st, "select_rectangle", json!({ "x": 30, "y": 10, "width": 5, "height": 5 })).unwrap();
        now(&mut st, "save_selection", json!({ "name": "Other" })).unwrap();
        now(&mut st, "deselect", json!({})).unwrap();
        // Loaded in place of nothing: its steps come back.
        let s = now(&mut st, "load_selection", json!({ "name": "corner" })).unwrap();
        assert_eq!((s["bounds"].clone(), s["steps"].as_array().unwrap().len()), (json!([0, 0, 12, 7]), 2), "{s}");
        // Added to it, inverted: everything but the other, so the rectangle round it is unbounded.
        let s = now(&mut st, "load_selection", json!({ "name": "Other", "combine": "add", "invert": true })).unwrap();
        assert_eq!(s["bounds"], json!("unbounded"), "{s}");
        assert_eq!(s["steps"][2]["of"], json!("saved"), "{s}");
        // The image turned a quarter: loaded, carried so; listed, said so.
        now(&mut st, "deselect", json!({})).unwrap();
        now(&mut st, "rotate_cw", json!({})).unwrap();
        let listed = now(&mut st, "saved_selections", json!({})).unwrap();
        assert_eq!(
            (listed[0]["changed_since"].clone(), listed[0]["bounds"].clone()),
            (json!(true), json!([13, 0, 7, 12])),
            "{listed}"
        );
        let s = now(&mut st, "load_selection", json!({ "name": "Corner" })).unwrap();
        assert_eq!(s["bounds"], json!([13, 0, 7, 12]), "{s}");
        // Refused: a name not saved, an empty one; deleted, gone.
        let why = now(&mut st, "load_selection", json!({ "name": "Nowhere" })).unwrap_err();
        assert!(why.contains("No selection is saved as \"Nowhere\""), "{why}");
        let why = now(&mut st, "save_selection", json!({ "name": "  " })).unwrap_err();
        assert!(why.contains("not blank"), "{why}");
        let s = now(&mut st, "load_selection", json!({ "name": " corner " })).unwrap();
        assert_eq!(s["bounds"], json!([13, 0, 7, 12]), "{s}");
        let left = now(&mut st, "delete_saved_selection", json!({ "name": " CORNER " })).unwrap();
        assert_eq!(left.as_array().unwrap().len(), 1);
        assert_eq!(left[0]["name"], json!("Other"));
    }

    #[test]
    fn a_script_makes_and_edits_curved_outlines_as_the_selection_query_tells_them() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 400, "height": 300 })).unwrap();
        // The canvas's corner moved off the document's origin, which what scripts give counts from.
        now(&mut st, "crop", json!({ "x": 10, "y": 20, "width": 300, "height": 200 })).unwrap();
        // A square whose top bulges up.
        let bulging = json!({
            "start": [100, 100],
            "segments": [
                { "kind": "curve", "c1": [130, 70], "c2": [170, 70], "to": [200, 100] },
                { "kind": "line", "to": [200, 180] },
                { "kind": "line", "to": [100, 180] },
            ],
        });
        let s = now(&mut st, "select_outline", json!({ "outline": bulging })).unwrap();
        assert_eq!(s["bounds"], json!([100, 77, 100, 103]), "{s}");
        // As the query tells it, given back: the same.
        let told = s["steps"][0]["outline"].clone();
        assert_eq!(
            (told["start"].clone(), told["segments"][0]["c1"].clone()),
            (json!([100.0, 100.0]), json!([130.0, 70.0]))
        );
        let again = now(&mut st, "select_outline", json!({ "outline": told })).unwrap();
        assert_eq!(again["steps"], s["steps"], "{again}");
        // The call's smooth over the outline's own (the query tells it smooth).
        assert_eq!(told["smooth"], json!(true));
        let sharp = now(&mut st, "select_outline", json!({ "outline": told, "smooth": false })).unwrap();
        assert_eq!(sharp["steps"][0]["outline"]["smooth"], json!(false), "{sharp}");
        // Edited: its top made straight, its joins given.
        let flat = json!({
            "start": [100, 100],
            "segments": [{ "kind": "line", "to": [200, 100] }, { "kind": "line", "to": [200, 180] }, { "kind": "line", "to": [100, 180] }],
            "joins": ["sharp", "sharp", "sharp", "sharp"],
        });
        let s = now(&mut st, "edit_selection_step", json!({ "index": 0, "outline": flat })).unwrap();
        assert_eq!(s["bounds"], json!([100, 100, 100, 80]), "{s}");
        assert_eq!(s["steps"][0]["outline"]["joins"], json!(["sharp", "sharp", "sharp", "sharp"]));
        // A quarter of a diamond and its symmetry, from the canvas's corner: the whole diamond,
        // told as given.
        let quarter = json!({
            "start": [150, 100],
            "segments": [{ "kind": "line", "to": [200, 150] }],
            "symmetry": { "order": 4, "mirror": false, "center": [150, 150], "angle": 0.0 },
        });
        let s = now(&mut st, "select_outline", json!({ "outline": quarter })).unwrap();
        assert_eq!(s["bounds"], json!([100, 100, 100, 100]), "{s}");
        assert_eq!(s["steps"][0]["outline"]["symmetry"]["center"], json!([150.0, 150.0]), "{s}");
        // Of an order past what the editor makes: refused.
        let mut many = quarter.clone();
        many["symmetry"]["order"] = json!(opal_core::symmetry::MOST_ORDER + 1);
        assert!(now(&mut st, "select_outline", json!({ "outline": many })).is_err());
        // Refused: points and an outline both, or neither; a join short; a handle far off; an
        // outline given to a step that is not one.
        let why = now(&mut st, "select_outline", json!({ "points": [[0, 0], [5, 0], [5, 5]], "outline": bulging }))
            .unwrap_err();
        assert!(why.contains("one of them"), "{why}");
        assert!(now(&mut st, "select_outline", json!({})).unwrap_err().contains("one of them"));
        let short = json!({ "start": [0, 0], "segments": [{ "kind": "line", "to": [9, 0] }, { "kind": "line", "to": [9, 9] }], "joins": ["sharp"] });
        assert!(
            now(&mut st, "select_outline", json!({ "outline": short })).unwrap_err().contains("a join for each point")
        );
        let far = json!({ "start": [0, 0], "segments": [{ "kind": "curve", "c1": [2e7, 0], "c2": [9, 0], "to": [9, 0] }, { "kind": "line", "to": [9, 9] }] });
        assert!(now(&mut st, "select_outline", json!({ "outline": far })).unwrap_err().contains("within 1e7 pixels"));
        now(&mut st, "select_rectangle", json!({ "x": 10, "y": 10, "width": 40, "height": 30 })).unwrap();
        let wrong = now(&mut st, "edit_selection_step", json!({ "index": 0, "outline": flat })).unwrap_err();
        assert!(wrong.contains("A shape takes combine, not outline"), "{wrong}");
    }

    #[test]
    fn a_script_selects_what_an_outline_encloses() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 300, "height": 200 })).unwrap();
        let triangle = json!({ "points": [[10, 10], [110, 10], [10, 90]] });
        let s = now(&mut st, "select_outline", triangle).unwrap();
        assert_eq!(s["bounds"], json!([10, 10, 100, 80]), "{s}");
        assert_eq!(s["steps"][0]["step"], json!("outline"));
        assert_eq!(s["steps"][0]["outline"]["start"], json!([10.0, 10.0]));
        // Added: the two together; and fewer than three points refused.
        let more = json!({ "points": [[200, 100], [250, 100], [250, 150], [200, 150]], "combine": "add" });
        let s = now(&mut st, "select_outline", more).unwrap();
        assert_eq!(s["bounds"], json!([10, 10, 240, 140]), "{s}");
        let why = now(&mut st, "select_outline", json!({ "points": [[0, 0], [5, 5]] })).unwrap_err();
        assert!(why.contains("a list of 3 to a million points"), "{why}");
        // A slanting outline whose mask would take more memory than is free: refused, said so,
        // nothing changed.
        let before = st.active().unwrap().pixel_selection().cloned();
        let slant = json!({ "points": [[0, 0], [2e5, 1e5], [0, 10]] });
        let why = {
            let _pretend = crate::memory::testing::pretend_free(Some(64 << 20));
            now(&mut st, "select_outline", slant).unwrap_err()
        };
        assert!(why.starts_with("select_outline: ") && why.contains("memory"), "{why}");
        assert_eq!(st.active().unwrap().pixel_selection().cloned(), before);
        // A point farther from the canvas's corner than a box's may be put: refused.
        let far = json!({ "points": [[-1e8, -1e8], [1e8, -1e8], [1e8, 500]] });
        let why = now(&mut st, "select_outline", far).unwrap_err();
        assert!(why.contains("within 1e7 pixels"), "{why}");
        assert_eq!(st.active().unwrap().history.undo_label(), Some("Outline selection"));
    }

    #[test]
    fn a_script_changes_and_takes_away_the_selection_s_steps() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 300, "height": 200 })).unwrap();
        let rect = json!({ "x": 10, "y": 10, "width": 40, "height": 30, "smooth": false });
        now(&mut st, "select_rectangle", rect).unwrap();
        now(&mut st, "grow_selection", json!({ "by": 5, "corners": "square" })).unwrap();
        let s = now(&mut st, "edit_selection_step", json!({ "index": 1, "by": 10 })).unwrap();
        assert_eq!((s["bounds"].clone(), s["steps"][1]["by"].clone()), (json!([0, 0, 60, 50]), json!(10.0)), "{s}");
        // A grow takes no radius; there is no step 5.
        let wrong = now(&mut st, "edit_selection_step", json!({ "index": 1, "radius": 3 })).unwrap_err();
        assert!(wrong.contains("A grow takes by and corners, not radius"), "{wrong}");
        let missing = now(&mut st, "remove_selection_step", json!({ "index": 5 })).unwrap_err();
        assert!(missing.contains("there is no step 5"), "{missing}");
        // The first rectangle subtracted from nothing: nothing selected.
        let s = now(&mut st, "edit_selection_step", json!({ "index": 0, "combine": "subtract" })).unwrap();
        assert_eq!(s["bounds"], Value::Null, "{s}");
        now(&mut st, "undo", json!({})).unwrap();
        let s = now(&mut st, "remove_selection_step", json!({ "index": 1 })).unwrap();
        assert_eq!(s["bounds"], json!([10, 10, 40, 30]), "{s}");
        assert_eq!(st.active().unwrap().history.undo_label(), Some("Remove selection step"));
    }

    #[test]
    fn a_notification_whose_edit_fails_once_under_way_tells_the_user() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 40, "height": 20 })).unwrap();
        now(&mut st, "select_rectangle", json!({ "x": 5, "y": 5, "width": 10, "height": 10 })).unwrap();
        st.edit_wait = std::time::Duration::ZERO;
        let held = crate::background::testing::hold(Some(crate::edits::pool()));
        let _pretend = crate::memory::testing::pretend_free(Some(1000));
        let reply = st.call_from(&[], false, "grow_selection", &args(json!({ "by": 5 })), &egui::Context::default());
        assert!(matches!(reply, Reply::Later(_)), "answered before the grow was done");
        drop(held);
        let mut waited = 0;
        while st.editing() {
            assert!(waited < 1000, "the grow never ended");
            st.poll_edits();
            std::thread::sleep(std::time::Duration::from_millis(5));
            waited += 1;
        }
        // Told as a refusal, as it would be at once.
        let said = st.messages.back().map(|m| (m.kind, m.title.clone(), m.body.clone()));
        let refused = |(k, t, b): &(MessageKind, String, String)| {
            *k == MessageKind::Info && t == "grow_selection" && b.contains("would need")
        };
        assert!(said.as_ref().is_some_and(refused), "{said:?}");
    }

    #[test]
    fn a_call_whose_edit_fails_once_under_way_puts_the_view_back() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 40, "height": 20 })).unwrap();
        let first = st.active_doc.unwrap();
        now(&mut st, "select_rectangle", json!({ "x": 5, "y": 5, "width": 10, "height": 10 })).unwrap();
        now(&mut st, "new", json!({ "width": 30, "height": 30 })).unwrap();
        let second = st.active_doc.unwrap();
        st.edit_wait = std::time::Duration::ZERO;
        // Under way when answered, and refused memory once it runs.
        let held = crate::background::testing::hold(Some(crate::edits::pool()));
        let _pretend = crate::memory::testing::pretend_free(Some(1000));
        let call = args(json!({ "document": first.0, "by": 5 }));
        let Reply::Later(n) = st.call("grow_selection", &call, &egui::Context::default()) else {
            panic!("answered before the grow was done")
        };
        assert_eq!(st.active_doc, Some(first), "the call did not make its image active");
        drop(held);
        let why = later(&mut st, n).unwrap_err();
        assert!(why.starts_with("grow_selection: This would need about"), "{why}");
        assert_eq!(st.active_doc, Some(second), "the view was not put back");
    }

    #[test]
    fn a_cut_erases_what_it_copied_and_nothing_once_the_copy_fails() {
        use crate::clipboard::TestClipboard;
        use opal_core::document::{LayerContent, ObjectKind};
        use opal_core::mask::{Combine, Shape, ShapeKind};
        use opal_core::selection::{Selection, Step};
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        st.clipboard = Box::new(TestClipboard::default());
        // A white background reaching 100 pixels past the canvas's right edge.
        now(&mut st, "new", json!({ "width": 400, "height": 200 })).unwrap();
        let narrow = |doc: &mut opal_core::document::Document, _: &mut _| {
            doc.canvas.width = 300;
            Ok::<(), ()>(())
        };
        st.active_mut().unwrap().apply("Narrow the canvas", narrow).unwrap();
        let select = |st: &mut AppState, [x0, y0, x1, y1]: [f64; 4]| {
            let shape = Shape {
                kind: ShapeKind::Rectangle,
                center: [(x0 + x1) / 2.0, (y0 + y1) / 2.0],
                size: [x1 - x0, y1 - y0],
                angle: 0.0,
                smooth: false,
            };
            let s = Selection::new(Step::Shape { shape, combine: Combine::Replace });
            st.active_mut().unwrap().set_pixel_selection(Some(s), "Select");
        };
        let alpha = |st: &AppState, x: i64, y: i64| {
            let LayerContent::Objects(o) = &st.active().unwrap().doc().layers[0].content else { panic!("a group") };
            let ObjectKind::Pixels(p) = &o[0].kind else { panic!("not pixels") };
            opal_core::tile::pixel_to_f32(p.image.pixel(x - p.offset[0], y - p.offset[1]))[3]
        };
        let cut = |st: &mut AppState| match st.call("cut", &args(json!({})), &egui::Context::default()) {
            Reply::Later(n) => later(st, n),
            Reply::Now(r) => panic!("answered at once: {r:?}"),
        };
        // Selected across the canvas's edge: copied, and erased, only within the canvas.
        select(&mut st, [250.0, 50.0, 400.0, 150.0]);
        assert_eq!(cut(&mut st).unwrap(), json!({ "width": 50, "height": 100 }));
        assert_eq!([alpha(&st, 275, 100), alpha(&st, 350, 100)], [0.0, 1.0], "erased what it did not copy");
        // A copy the clipboard refuses: the cut is taken back, and cannot be redone.
        st.clipboard =
            Box::new(TestClipboard { refuses: Some("The clipboard is in use.".into()), ..Default::default() });
        select(&mut st, [0.0, 0.0, 100.0, 100.0]);
        let said = cut(&mut st).unwrap_err();
        assert!(said.contains("in use, so nothing was cut"), "{said}");
        assert_eq!(alpha(&st, 50, 50), 1.0, "erased what was not copied");
        let d = st.active().unwrap();
        assert_eq!((d.history.undo_label(), d.history.can_redo()), (Some("Select"), false));
        // Something done since, it stays (in history), and the user is told how to get it back.
        let n = match st.call("cut", &args(json!({})), &egui::Context::default()) {
            Reply::Later(n) => n,
            Reply::Now(r) => panic!("answered at once: {r:?}"),
        };
        now(&mut st, "deselect", json!({})).unwrap();
        let said = later(&mut st, n).unwrap_err();
        assert!(said.contains("undo it to get it back"), "{said}");
        assert_eq!(alpha(&st, 50, 50), 0.0);
        // Undone before the copy fails: nothing is cut, and no redo cuts it without the copy.
        select(&mut st, [100.0, 100.0, 150.0, 150.0]);
        let n = match st.call("cut", &args(json!({})), &egui::Context::default()) {
            Reply::Later(n) => n,
            Reply::Now(r) => panic!("answered at once: {r:?}"),
        };
        st.active_mut().unwrap().undo();
        let said = later(&mut st, n).unwrap_err();
        assert!(said.contains("so nothing was cut"), "{said}");
        let d = st.active().unwrap();
        assert!(!d.history.can_redo(), "the cut is still there to redo: {:?}", d.history.redo_label());
        // Its image closed meanwhile: nothing is said of the cut.
        let n = match st.call("cut", &args(json!({})), &egui::Context::default()) {
            Reply::Later(n) => n,
            Reply::Now(r) => panic!("answered at once: {r:?}"),
        };
        now(&mut st, "close", json!({ "discard": true })).unwrap();
        assert_eq!(later(&mut st, n).unwrap_err(), "Could not copy: The clipboard is in use.");
    }

    #[test]
    fn the_models_a_call_names_are_the_catalog_s() {
        let ids: Vec<&str> = opal_ai::catalog::MODELS.iter().map(|m| m.id).collect();
        assert_eq!(MODEL_IDS, &ids[..]);
    }

    #[test]
    fn the_python_stubs_and_api_page_are_current() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../python");
        for (file, made) in [("opal/__init__.pyi", python_stubs()), ("API.md", api_page())] {
            let path = root.join(file);
            if std::env::var_os("OPAL_WRITE_STUBS").is_some() {
                std::fs::write(&path, &made).unwrap();
            }
            let on_disk = std::fs::read_to_string(&path).unwrap_or_default().replace("\r\n", "\n");
            assert!(on_disk == made, "python/{file} is out of date: run this test with OPAL_WRITE_STUBS=1");
        }
    }

    fn now(st: &mut AppState, name: &str, given: Value) -> Result<Value, String> {
        match st.call(name, &args(given), &egui::Context::default()) {
            Reply::Now(r) => r,
            Reply::Later(n) => panic!("{name} answers later ({n})"),
        }
    }

    #[test]
    fn a_place_that_fails_once_its_file_is_read_puts_the_user_s_image_back() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 40, "height": 20 })).unwrap();
        now(&mut st, "new", json!({ "width": 30, "height": 20 })).unwrap();
        let (a, b) = (st.docs[0].id, st.docs[1].id);
        st.show_doc(a);
        let missing = missing_file();
        let placed = call(&mut st, "place", json!({ "document": b.0, "path": missing }));
        assert!(placed.is_err(), "{placed:?}");
        assert_eq!(st.active_doc, Some(a), "left on the image the call named");
    }

    #[test]
    fn files_open_as_layers_of_the_image_or_of_a_new_one() {
        let mut st = AppState::new();
        let dir = scratch();
        let file = |name: &str| dir.path().join(name);
        let (a, b, missing) =
            (png_at(file("layers-a.png"), 40, 20), png_at(file("layers-b.png"), 10, 10), file("layers-none.png"));
        let bounds = |st: &AppState, id: u64| st.active().unwrap().doc().layer(LayerId(id)).unwrap().bounds().unwrap();
        let ids = |r: &Value| r["layers"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect::<Vec<_>>();
        // None open: a new image the size of the first file, each a layer, centered; one that
        // cannot be read left out, and said.
        let r = call(&mut st, "open_as_layers", json!({ "paths": [a, b, missing] })).unwrap();
        let made = ids(&r);
        let d = st.active().unwrap();
        assert_eq!((d.doc().canvas.width, d.doc().canvas.height, d.doc().layers.len()), (40, 20, 2));
        assert_eq!(d.doc().layers.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["layers-a", "layers-b"]);
        assert_eq!(bounds(&st, made[1]), opal_core::geom::FRect::new(15.0, 5.0, 25.0, 15.0));
        let notes = r["notes"].as_array().unwrap();
        let note = notes[0].as_str().unwrap();
        assert!(notes.len() == 1 && note.starts_with("Left out ") && note.contains("layers-none.png"), "{notes:?}");
        let d = st.active().unwrap();
        assert_eq!((d.selected_layers().len(), d.active_layer().map(|l| l.0)), (2, Some(made[1])));
        // Into the image open: above the active layer, the first lowest, as one history state.
        st.active_mut().unwrap().select_only(LayerId(made[0]));
        let (c, e) = (png_at(file("layers-c.png"), 6, 4), png_at(file("layers-e.png"), 2, 2));
        let r = call(&mut st, "open_as_layers", json!({ "paths": [&c, &e] })).unwrap();
        assert!(r.get("notes").is_none(), "notes with nothing to say: {r}");
        let more = ids(&r);
        let order = |st: &AppState| st.active().unwrap().doc().layers.iter().map(|l| l.id.0).collect::<Vec<u64>>();
        assert_eq!(order(&st), vec![made[0], more[0], more[1], made[1]]);
        assert_eq!(bounds(&st, more[0]), opal_core::geom::FRect::new(17.0, 8.0, 23.0, 12.0));
        let d = st.active_mut().unwrap();
        assert_eq!(d.history.undo_label(), Some("Open as layers"));
        assert!(d.undo());
        assert_eq!(order(&st), vec![made[0], made[1]]);
        // A new image takes the first file's resolution.
        let mut fresh = AppState::new();
        let jpeg = file("layers-150.jpg");
        crate::paste::testing::white_jpeg(&jpeg, 8, 8, Some([150, 150]));
        call(&mut fresh, "open_as_layers", json!({ "paths": [jpeg] })).unwrap();
        assert_eq!(fresh.active().unwrap().doc().resolution, 150.0);
        // Its pixels not square: said, as Open says it.
        let mut fresh = AppState::new();
        let tall = file("layers-tall.jpg");
        crate::paste::testing::white_jpeg(&tall, 8, 8, Some([300, 150]));
        let r = call(&mut fresh, "open_as_layers", json!({ "paths": [tall] })).unwrap();
        assert_eq!(fresh.active().unwrap().doc().resolution, 300.0);
        assert!(r["notes"].to_string().contains("not square"), "{r}");
        // A path not absolute, or none that can be read: refused.
        let why = call(&mut st, "open_as_layers", json!({ "paths": ["relative.png"] })).unwrap_err();
        assert!(why.contains("absolute"), "{why}");
        let why = call(&mut st, "open_as_layers", json!({ "paths": [missing] })).unwrap_err();
        assert!(why.contains("Left out "), "{why}");
        // Refused while an edit is under way on the image: what was left out is said too.
        st.edit_wait = std::time::Duration::ZERO;
        let held = crate::background::testing::hold(Some(crate::edits::pool()));
        now(&mut st, "select_rectangle", json!({ "x": 5, "y": 5, "width": 10, "height": 10 })).unwrap();
        let busy = st.call_from(&[], false, "grow_selection", &args(json!({ "by": 2 })), &egui::Context::default());
        assert!(matches!(busy, Reply::Later(_)), "the grow did not wait");
        let why = st.open_as_layers(&[c.clone(), missing.clone()]).unwrap_err();
        assert!(why.contains("under way") && why.contains("Left out "), "{why}");
        drop(held);
        st.finish_edits();
    }

    #[test]
    fn what_export_keeps_of_metadata_is_named_alike_in_the_preference_and_for_scripts() {
        let names: Vec<&str> = opal_io::metadata::Keep::ALL.map(|k| k.name()).to_vec();
        let def = crate::prefs::PREFS.iter().find(|d| d.key == "export.metadata").expect("the preference");
        let crate::settings::Kind::Choice(choices) = def.kind else { panic!("not a choice") };
        assert_eq!(choices.iter().map(|(n, _)| *n).collect::<Vec<_>>(), names);
        let param = params(Cmd::Export).unwrap().iter().find(|p| p.name == "metadata").expect("the parameter");
        let Kind::Choice(words) = param.kind else { panic!("not a choice") };
        assert_eq!(words.to_vec(), names);
    }

    #[test]
    fn a_script_hears_what_export_left_out_and_a_change_to_nothing_makes_nothing() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 8, "height": 8 })).unwrap();
        // EXIF past what a JPEG's segment holds (a maker note of 70 KB).
        let mut e = opal_io::metadata::exif::Exif::new();
        e.set(opal_io::metadata::exif::Ifd::Exif, 0x927C, &opal_io::metadata::exif::Value::Undefined(vec![1; 70_000]));
        let d = st.active_mut().unwrap();
        let meta =
            opal_core::document::Metadata { exif: Some(std::sync::Arc::from(e.into_bytes())), ..Default::default() };
        d.apply("EXIF", |doc, _| {
            doc.metadata = meta;
            Ok::<(), String>(())
        })
        .unwrap();
        let dir = scratch();
        let out = dir.path().join("big.jpg");
        let answer = call(&mut st, "export", json!({ "path": out.display().to_string(), "metadata": "all" })).unwrap();
        assert!(answer["notes"].to_string().contains("EXIF was left out"), "{answer}");
        // A description given as it is, of XMP another program wrote in its own form: no state.
        let packet = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title><rdf:Alt><rdf:li xml:lang="x-default">Harbour</rdf:li></rdf:Alt></dc:title></rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let d = st.active_mut().unwrap();
        let meta =
            opal_core::document::Metadata { xmp: Some(std::sync::Arc::from(packet.as_bytes())), ..Default::default() };
        d.apply("XMP", |doc, _| {
            doc.metadata = meta;
            Ok::<(), String>(())
        })
        .unwrap();
        let before = st.active().unwrap().history.current();
        now(&mut st, "set_metadata", json!({ "changes": { "description": { "title": "Harbour" } } })).unwrap();
        assert_eq!(st.active().unwrap().history.current(), before, "a change to nothing made a state");
    }

    #[test]
    fn a_photographs_metadata_is_kept_edited_saved_and_exported_as_chosen() {
        let dir = scratch();
        let file = |name: &str| dir.path().join(name);
        // A photograph as a camera leaves it: taken at a place, by a camera with a serial
        // number; turned a quarter by its orientation.
        let photo = file("photo.jpg");
        crate::paste::testing::white_jpeg(&photo, 8, 6, None);
        let camera = json!({
            "exif": {
                "image": { "Make": "Canon", "Model": "Canon EOS R5", "Orientation": 6 },
                "exif": { "ExposureTime": 0.004, "FNumber": 2.8, "BodySerialNumber": "SERIAL-1" },
                "gps": { "GPSLatitudeRef": "N", "GPSLatitude": [48, 51, 29.6] }
            },
            "description": { "title": "Harbour", "creators": ["Ann"] }
        });
        let path = |p: &std::path::Path| p.display().to_string();
        now(&mut AppState::new(), "set_file_metadata", json!({ "path": path(&photo), "changes": camera })).unwrap();
        // Opened: kept, upright (6 by 8), and read as File Info reads it.
        let mut st = AppState::new();
        call(&mut st, "open", json!({ "path": path(&photo) })).unwrap();
        let c = st.active().unwrap().doc().canvas;
        assert_eq!((c.width, c.height), (6, 8));
        let m = now(&mut st, "metadata", json!({})).unwrap();
        assert_eq!(
            (m["description"]["title"].as_str(), m["capture"]["Camera"].as_str()),
            (Some("Harbour"), Some("Canon EOS R5"))
        );
        assert_eq!(m["capture"]["Aperture"], "f/2.8");
        // Edited as one step, and undone.
        let changed =
            now(&mut st, "set_metadata", json!({ "changes": { "description": { "title": "Quay" } } })).unwrap();
        assert_eq!(changed["description"]["title"], "Quay");
        assert_eq!(st.active().unwrap().history.undo_label(), Some("Set metadata"));
        assert!(st.active().unwrap().is_dirty(), "a change to what the file keeps not counted unsaved");
        // Saved and opened again: kept.
        let opal = file("photo.opal");
        call(&mut st, "save_as", json!({ "path": path(&opal) })).unwrap();
        let mut again = AppState::new();
        call(&mut again, "open", json!({ "path": path(&opal) })).unwrap();
        assert_eq!(now(&mut again, "metadata", json!({})).unwrap()["description"]["title"], "Quay");
        assert_eq!(
            now(&mut again, "file_metadata", json!({ "path": path(&opal) })).unwrap()["description"]["title"],
            "Quay"
        );
        // Exported as each choice keeps it, upright and at the size exported.
        let exported = |st: &mut AppState, name: &str, keep: Option<&str>| {
            let out = file(name);
            let mut args = json!({ "path": path(&out), "overwrite": true });
            if let Some(k) = keep {
                args["metadata"] = json!(k);
            }
            call(st, "export", args).unwrap();
            now(st, "file_metadata", json!({ "path": path(&out) })).unwrap()
        };
        let all = exported(&mut again, "all.jpg", Some("all"));
        assert_eq!(all["exif"]["image"]["Orientation"], 1, "not upright");
        assert_eq!(all["exif"]["gps"]["GPSLatitudeRef"], "N");
        assert_eq!(all["exif"]["exif"]["BodySerialNumber"], "SERIAL-1");
        // The preference's default: no place, no serial number, the rest kept.
        let default = exported(&mut again, "default.png", None);
        assert!(default["exif"].get("gps").is_none() && default["exif"]["exif"].get("BodySerialNumber").is_none());
        assert_eq!(
            (default["description"]["title"].as_str(), default["exif"]["exif"]["FNumber"].as_f64()),
            (Some("Quay"), Some(2.8))
        );
        let copyright = exported(&mut again, "copyright.jpg", Some("copyright"));
        assert!(copyright["exif"].get("exif").is_none() && copyright["description"]["title"] == "");
        assert_eq!(copyright["description"]["creators"], json!(["Ann"]));
        let none = exported(&mut again, "none.jpg", Some("none"));
        assert_eq!(
            (none["exif"].as_object().map(|o| o.len()), none["xmp"].as_object().map(|o| o.len())),
            (Some(0), Some(0))
        );
        let why = now(&mut again, "export", json!({ "path": path(&file("x.jpg")), "metadata": "most" })).unwrap_err();
        assert!(why.contains("metadata"), "{why}");
        // A file not an image's: refused.
        let why = now(&mut again, "set_file_metadata", json!({ "path": path(&opal), "changes": {} })).unwrap_err();
        assert!(why.contains("in place"), "{why}");
    }

    #[test]
    fn transform_again_repeats_a_box_applied_not_a_placement_worked_out_again() {
        use opal_core::document::{IdGen, Position};
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 400, "height": 300, "background": "transparent" })).unwrap();
        let red = opal_core::tile::pixel_from_f32([1.0, 0.0, 0.0, 1.0]);
        let mut ids = Vec::new();
        st.active_mut()
            .unwrap()
            .apply("Layers", |doc, made: &mut IdGen| {
                for (r, name) in [(IRect::new(10, 10, 50, 30), "A"), (IRect::new(100, 60, 120, 100), "B")] {
                    let id = made.layer();
                    let layer = Layer::new_raster(id, made.object(), name, RasterImage::filled(&r, red));
                    doc.insert(Position { parent: None, index: doc.layers.len() }, layer)?;
                    ids.push(id);
                }
                Ok::<(), opal_core::document::TreeError>(())
            })
            .unwrap();
        let (a, b) = (ids[0], ids[1]);
        // A placed beside B by a script's box; then B moved by the user's box, down 30.
        now(&mut st, "transform", json!({ "layers": [a.0], "x": "layer(\"B\").right" })).unwrap();
        now(&mut st, "transform", json!({ "layers": [b.0], "y": "90" })).unwrap();
        let moves = |st: &AppState| st.active().unwrap().transform_again_map().unwrap().apply([0.0, 0.0]);
        assert_eq!(moves(&st), [0.0, 30.0]);
        // B moved right without a box, and A placed beside it again: still B's move.
        st.active_mut()
            .unwrap()
            .apply("Move", |doc, _| {
                crate::move_tool::shift(doc.layer_mut(b).unwrap(), [15, 0]);
                Ok::<(), ()>(())
            })
            .unwrap();
        now(&mut st, "reapply_placement", json!({ "layer": a.0 })).unwrap();
        let left = st.active().unwrap().doc().layer(a).unwrap().bounds().unwrap().x0;
        assert_eq!(left, 135.0, "not placed again");
        assert_eq!(moves(&st), [0.0, 30.0], "Re-apply Placement became the transform done again");
    }

    #[test]
    fn scripts_align_layers_to_what_they_say_the_first_given_the_key() {
        use opal_core::document::{IdGen, Position};
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 400, "height": 300, "background": "transparent" })).unwrap();
        let red = opal_core::tile::pixel_from_f32([1.0, 0.0, 0.0, 1.0]);
        let mut ids = Vec::new();
        st.active_mut()
            .unwrap()
            .apply("Layers", |doc, made: &mut IdGen| {
                for r in [IRect::new(10, 10, 50, 30), IRect::new(100, 60, 120, 100)] {
                    let id = made.layer();
                    let layer = Layer::new_raster(id, made.object(), "L", RasterImage::filled(&r, red));
                    doc.insert(Position { parent: None, index: doc.layers.len() }, layer)?;
                    ids.push(id.0);
                }
                Ok::<(), opal_core::document::TreeError>(())
            })
            .unwrap();
        let top = |st: &AppState, id: u64| st.active().unwrap().doc().layer(LayerId(id)).unwrap().bounds().unwrap().y0;
        // The Move tool's setting is the interface's: a call says its own, or aligns them to each other.
        let settings = st.tool_settings.get_mut(&crate::tools::ToolId::Move).unwrap();
        settings.set("move.align_to", crate::settings::Value::Choice("canvas".into()));
        now(&mut st, "align_top", json!({ "layers": [ids[1], ids[0]], "to": "key" })).unwrap();
        assert_eq!((top(&st, ids[0]), top(&st, ids[1])), (60.0, 60.0), "the first given moved");
        now(&mut st, "align_bottom", json!({ "layers": ids })).unwrap();
        assert_eq!((top(&st, ids[0]), top(&st, ids[1])), (80.0, 60.0));
        // Nothing selected to align to: refused, saying so.
        let why = now(&mut st, "align_left", json!({ "to": "selection" })).unwrap_err();
        assert!(why.starts_with("Align Left Edges: Nothing is selected"), "{why}");
    }

    #[test]
    fn every_parameter_default_is_valid_json_of_its_kind_and_names_are_unique() {
        let methods = methods();
        let mut names: Vec<&str> = methods.iter().map(|m| m.name.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), methods.len(), "two methods share a name");
        for m in methods {
            for p in m.params {
                if let Otherwise::Value(json) = p.otherwise {
                    let v: Value = serde_json::from_str(json).unwrap_or_else(|_| panic!("{}.{}", m.name, p.name));
                    check_value(p, &v).unwrap_or_else(|e| panic!("{}.{}: {e}", m.name, p.name));
                }
            }
        }
        assert!(names.contains(&"save_as") && names.contains(&"merge_down") && names.contains(&"layers"));
        assert!(!names.contains(&"zoom_in"), "the view is the interface's alone");
    }

    #[test]
    fn base64_is_the_standard_padded_alphabet() {
        assert_eq!([base64(b""), base64(b"M"), base64(b"Ma"), base64(b"Man")], ["", "TQ==", "TWE=", "TWFu"]);
        assert_eq!(base64(&[0xfb, 0xff, 0xbf]), "+/+/");
    }

    #[test]
    fn an_image_is_answered_as_a_png_scaled_to_fit() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 400, "height": 100 })).unwrap();
        let Reply::Later(n) = st.call("image", &args(json!({ "max_side": 100 })), &egui::Context::default()) else {
            panic!("answered at once")
        };
        assert!(st.writer.pending().next().is_none(), "made as an export is, in the status bar");
        let mut answers = Vec::new();
        for _ in 0..500 {
            st.poll_writes(false);
            answers.extend(st.answers());
            if !answers.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(answers.len(), 1);
        let (got, image) = answers.pop().unwrap();
        let image = image.unwrap();
        assert_eq!((got, image["width"].as_u64(), image["height"].as_u64()), (n, Some(100), Some(25)));
        // A PNG's signature, in base64.
        assert!(image["png"].as_str().unwrap().starts_with("iVBORw0KGgo"), "{image}");
        assert!(st.made.is_empty());
    }

    #[test]
    fn the_image_query_shows_a_rectangle_of_the_canvas_and_what_is_selected() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 200, "height": 100 })).unwrap();
        let seen = |st: &mut AppState, given: Value| {
            let v = call(st, "image", given).unwrap();
            let png = unbase64(v["png"].as_str().unwrap()).unwrap();
            let picture = image::load_from_memory(&png).unwrap();
            assert_eq!(
                (v["width"].as_u64(), v["height"].as_u64()),
                (Some(picture.width().into()), Some(picture.height().into()))
            );
            (v, picture.to_rgba8())
        };
        // A rectangle, shown at its own max_side: half its size here.
        let (v, picture) = seen(&mut st, json!({ "x": 50, "y": 25, "width": 100, "height": 50, "max_side": 50 }));
        assert_eq!((v["region"].clone(), v["scale"].clone()), (json!([50, 25, 100, 50]), json!([0.5, 0.5])));
        assert_eq!(picture.dimensions(), (50, 25));
        // From x alone, to the canvas's edge; nothing of the canvas, refused.
        let (v, _) = seen(&mut st, json!({ "x": 150 }));
        assert_eq!((v["region"].clone(), v["scale"].clone()), (json!([150, 0, 50, 100]), json!([1.0, 1.0])));
        let empty = call(&mut st, "image", json!({ "x": 200 })).unwrap_err();
        assert!(empty.contains("empty"), "{empty}");
        // Asked to show what is selected with nothing selected: said so.
        let (v, picture) = seen(&mut st, json!({ "selection": "mask" }));
        assert!(v["notes"][0].as_str().unwrap().contains("Nothing is selected"), "{v}");
        assert!(picture.pixels().all(|p| p.0 == [0, 0, 0, 255]), "the mask of no selection is not black");
        // The left half selected: the mask white there, black past it.
        now(&mut st, "select_rectangle", json!({ "width": 100, "height": 100 })).unwrap();
        let (v, mask) = seen(&mut st, json!({ "selection": "mask" }));
        assert!(v.get("notes").is_none(), "{v}");
        assert_eq!((mask.get_pixel(10, 50).0, mask.get_pixel(150, 50).0), ([255, 255, 255, 255], [0, 0, 0, 255]));
        // Of a rectangle across its edge, scaled: half and half, grey where a pixel covers both.
        let (v, mask) =
            seen(&mut st, json!({ "x": 90, "width": 21, "height": 20, "max_side": 16, "selection": "mask" }));
        assert_eq!(mask.dimensions(), (16, 15));
        // Each side rounded on its own: its scale across and down.
        assert_eq!(v["scale"], json!([16.0 / 21.0, 15.0 / 20.0]));
        let row: Vec<u8> = (0..16).map(|x| mask.get_pixel(x, 7).0[0]).collect();
        assert!(row[0] == 255 && row[15] == 0 && row.windows(2).all(|w| w[0] >= w[1]), "{row:?}");
        // Its outline drawn over the white picture: black dashes along the edge, at x = 100.
        let (_, outlined) = seen(&mut st, json!({ "selection": "outline" }));
        // (Rows clear of the top and bottom edges, which it runs along too.)
        let black = |x: u32| (5..95).filter(|&y| outlined.get_pixel(x, y).0 == [0, 0, 0, 255]).count();
        assert!((20..=80).contains(&black(100)) && (20..=80).contains(&black(99)), "{} {}", black(99), black(100));
        assert_eq!((black(50), black(150)), (0, 0));
        // The overlay: red over what is not selected, the rest as it is.
        let (_, tinted) = seen(&mut st, json!({ "selection": "overlay" }));
        assert_eq!(
            (tinted.get_pixel(50, 50).0, tinted.get_pixel(150, 50).0),
            ([255, 255, 255, 255], [255, 128, 128, 255])
        );
        // One layer alone, a rectangle of it.
        let bg = now(&mut st, "layers", json!({})).unwrap()[0]["layer"].clone();
        let (v, _) = seen(&mut st, json!({ "layer": bg, "y": 90, "selection": "outline" }));
        assert_eq!(v["region"], json!([0, 90, 200, 10]));
    }

    #[test]
    fn arguments_are_checked_against_the_parameters() {
        let p = params(Cmd::New).unwrap();
        assert!(Args::check(p, &args(json!({ "width": 10, "height": 20 }))).is_ok());
        // Lengths are checked once in pixels, at the image's resolution.
        let worked = |a: Args, ppi| a.worked_out(p, &Scope::bare(Unit::Px, ppi), &[], |_| true);
        let err = |v| Args::check(p, &args(v)).and_then(|a| worked(a, 72.0)).unwrap_err();
        assert!(err(json!({ "width": 10 })).contains("\"height\" must be given"));
        assert!(err(json!({ "width": 0, "height": 5 })).contains("between 1 and"));
        // An expression that names nothing there is, or does not read, is told where.
        let ten = err(json!({ "width": "ten", "height": 5 }));
        assert!(ten.contains("\"width\": “ten” is not a word the language has") && ten.contains("at \"ten\""), "{ten}");
        let furlongs = err(json!({ "width": "5 furlongs", "height": 5 }));
        assert!(furlongs.contains("An operator") && furlongs.contains("at \"furlongs\""), "{furlongs}");
        let sum = err(json!({ "width": "2in * 1in", "height": 5 }));
        assert!(sum.contains("an area, not a length"), "{sum}");
        let past = err(json!({ "width": "100000in + 1px", "height": 5 }));
        assert!(past.contains("not 7200001, what \"100000in + 1px\" comes to"), "{past}");
        let far = err(json!({ "width": "400 ft", "height": 5 }));
        assert!(far.contains("400 ft, which is 345600 pixels at 72 pixels per inch"), "{far}");
        let px = |v| Args::check(p, &args(v)).and_then(|a| worked(a, 300.0)).unwrap();
        let sized = px(json!({ "width": "8.5in", "height": 11, "unit": "in" }));
        assert_eq!((sized.side("width"), sized.side("height")), (Some(2550), Some(3300)));
        let mixed = px(json!({ "width": "25.4 mm", "height": "1 pc", "unit": "in" }));
        assert_eq!((mixed.side("width"), mixed.side("height")), (Some(300), Some(50)));
        // Arithmetic, a bare number in the call's unit.
        let sum = px(json!({ "width": "1 + 1in / 2", "height": "2cm * 3", "unit": "in" }));
        assert_eq!((sum.side("width"), sum.side("height")), (Some(450), Some(709)));
        assert!(err(json!({ "width": 1, "height": 5, "colour": 1 })).contains("not a parameter"));
        assert!(err(json!({ "width": 1, "height": 5, "background": "blue" })).contains("one of white, transparent"));
        let fixed = Args::check(p, &args(json!({ "width": 1, "height": 5 }))).unwrap();
        assert_eq!(fixed.text("background"), Some("white"), "the default stands in");
    }

    /// The answer to call `reply`, waited for if it comes later.
    fn answered(st: &mut AppState, reply: Reply) -> Result<Value, String> {
        let n = match reply {
            Reply::Now(r) => return r,
            Reply::Later(n) => n,
        };
        for _ in 0..1000 {
            st.poll_writes(false);
            st.poll_files(false);
            if let Some((_, r)) = st.answers().into_iter().find(|(m, _)| *m == n) {
                return r;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("call {n} was never answered")
    }

    fn call(st: &mut AppState, name: &str, given: Value) -> Result<Value, String> {
        let reply = st.call(name, &args(given), &egui::Context::default());
        answered(st, reply)
    }

    #[test]
    fn base64_comes_back_as_it_went() {
        for bytes in [&b""[..], b"M", b"Ma", b"Man", &[0xfb, 0xff, 0xbf, 0, 1]] {
            assert_eq!(unbase64(&base64(bytes)).as_deref(), Some(bytes));
        }
        assert_eq!(unbase64("TWE").as_deref(), Some(&b"Ma"[..]), "unpadded");
        assert!(unbase64("T").is_none() && unbase64("TW!=").is_none());
    }

    #[test]
    fn pixels_go_in_and_come_out_in_each_format() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 3, "height": 2, "background": "transparent" })).unwrap();
        // Two rows of three: red, half-transparent blue, nothing; then green, white, black.
        let rgba: Vec<u8> =
            [[255, 0, 0, 255], [0, 0, 255, 128], [0, 0, 0, 0], [0, 255, 0, 255], [255, 255, 255, 255], [0, 0, 0, 255]]
                .concat();
        let put = json!({ "width": 3, "height": 2, "data": base64(&rgba), "name": "Given" });
        let layer = call(&mut st, "put_pixels", put).unwrap()["layer"].as_u64().unwrap();
        assert_eq!(st.active().unwrap().active_layer().map(|l| l.0), Some(layer), "the new layer is the active one");
        let got = call(&mut st, "pixels", json!({ "shared": false })).unwrap();
        assert_eq!(
            (got["width"].as_u64(), got["height"].as_u64(), got["format"].as_str()),
            (Some(3), Some(2), Some("srgb8"))
        );
        assert_eq!(unbase64(got["data"].as_str().unwrap()).unwrap(), rgba);
        // Linear light, straight alpha; and 16 bits.
        let linear = call(&mut st, "pixels", json!({ "layer": layer, "format": "linear", "shared": false })).unwrap();
        let bytes = unbase64(linear["data"].as_str().unwrap()).unwrap();
        let f = |i: usize| f32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().unwrap());
        assert!(
            (f(0) - 1.0).abs() < 1e-3 && f(1) == 0.0 && (f(7) - 128.0 / 255.0).abs() < 1e-2,
            "{:?}",
            [f(0), f(6), f(7)]
        );
        assert!((f(6) - 1.0).abs() < 1e-3, "blue, straight: {}", f(6));
        let sixteen = call(
            &mut st,
            "pixels",
            json!({ "format": "srgb16", "shared": false, "x": 1, "y": 1, "width": 1, "height": 1 }),
        );
        assert_eq!(unbase64(sixteen.unwrap()["data"].as_str().unwrap()).unwrap(), [255u8; 8], "white");
        // Back in as linear floats, into the layer, replacing its pixels there.
        let black: Vec<u8> = [0f32, 0.0, 0.0, 1.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        let into = json!({ "layer": layer, "x": 2, "y": 0, "width": 1, "height": 1, "format": "linear", "data": base64(&black) });
        assert_eq!(call(&mut st, "put_pixels", into).unwrap()["layer"].as_u64(), Some(layer));
        let corner =
            call(&mut st, "pixels", json!({ "x": 2, "y": 0, "width": 1, "height": 1, "shared": false })).unwrap();
        assert_eq!(unbase64(corner["data"].as_str().unwrap()).unwrap(), [0, 0, 0, 255]);
        // A layer hidden still gives its own pixels.
        now(&mut st, "toggle_visible", json!({ "layers": [layer], "visible": false })).unwrap();
        let alone =
            call(&mut st, "pixels", json!({ "layer": layer, "x": 2, "width": 1, "height": 1, "shared": false }));
        assert_eq!(unbase64(alone.unwrap()["data"].as_str().unwrap()).unwrap(), [0, 0, 0, 255]);
        now(&mut st, "toggle_visible", json!({ "layers": [layer], "visible": true })).unwrap();
        // Into a layer placed away from the canvas's corner: where it is on the canvas.
        let one = |p: [u8; 4]| base64(&p);
        let placed = json!({ "x": 1, "y": 1, "width": 1, "height": 1, "data": one([9, 9, 9, 255]) });
        let dot = call(&mut st, "put_pixels", placed).unwrap()["layer"].as_u64().unwrap();
        let again = json!({ "layer": dot, "x": 1, "y": 1, "width": 1, "height": 1, "data": one([7, 7, 7, 255]) });
        call(&mut st, "put_pixels", again).unwrap();
        let at =
            call(&mut st, "pixels", json!({ "layer": dot, "x": 1, "y": 1, "width": 1, "height": 1, "shared": false }));
        assert_eq!(unbase64(at.unwrap()["data"].as_str().unwrap()).unwrap(), [7, 7, 7, 255]);
        // Refused: pixels said to be more than they are; and into a layer that is not of pixels.
        let short = json!({ "width": 3, "height": 3, "data": base64(&rgba) });
        assert!(call(&mut st, "put_pixels", short).unwrap_err().contains("not the 36"));
        let group = now(&mut st, "new_group", json!({})).unwrap()["layer"].as_u64().unwrap();
        let err =
            call(&mut st, "put_pixels", json!({ "layer": group, "width": 1, "height": 1, "data": base64(&[0; 4]) }));
        assert!(err.unwrap_err().contains("is a group"));
        // Into a layer with nothing in it yet, as new_layer makes one.
        let empty = now(&mut st, "new_layer", json!({ "name": "Empty" })).unwrap()["layer"].as_u64().unwrap();
        let fill = json!({ "layer": empty, "x": 1, "y": 0, "width": 1, "height": 1, "data": one([5, 6, 7, 255]) });
        assert_eq!(call(&mut st, "put_pixels", fill).unwrap()["layer"].as_u64(), Some(empty));
        let got = call(&mut st, "pixels", json!({ "layer": empty, "x": 1, "width": 1, "height": 1, "shared": false }));
        assert_eq!(unbase64(got.unwrap()["data"].as_str().unwrap()).unwrap(), [5, 6, 7, 255]);
        // Linear light past a half float's range: its largest, not infinity.
        let bright: Vec<u8> = [1e5f32, 0.5, 0.5, 1.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        let put = json!({ "width": 1, "height": 1, "format": "linear", "data": base64(&bright) });
        let hdr = call(&mut st, "put_pixels", put).unwrap()["layer"].as_u64().unwrap();
        let back = call(
            &mut st,
            "pixels",
            json!({ "layer": hdr, "width": 1, "height": 1, "format": "linear", "shared": false }),
        );
        let back = unbase64(back.unwrap()["data"].as_str().unwrap()).unwrap();
        let red = f32::from_le_bytes(back[0..4].try_into().unwrap());
        assert_eq!(red, half::f16::MAX.to_f32(), "{red}");
        let neither = call(&mut st, "put_pixels", json!({ "width": 1, "height": 1 }));
        assert!(neither.unwrap_err().contains("one of them"));
        // A layer alone, as an image.
        assert!(call(&mut st, "image", json!({ "layer": layer })).unwrap()["png"].is_string());
        assert!(call(&mut st, "image", json!({ "layer": 999 })).unwrap_err().contains("no layer 999"));
    }

    #[cfg(windows)]
    #[test]
    fn pixels_asked_for_wait_in_shared_memory_until_released() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 5, "height": 4 })).unwrap();
        let got = call(&mut st, "pixels", json!({})).unwrap();
        let (name, bytes) = (got["shm"].as_str().unwrap().to_owned(), got["bytes"].as_u64().unwrap() as usize);
        assert_eq!(bytes, 5 * 4 * 4);
        let opened = crate::shared_memory::Mapping::open(&name, bytes).unwrap();
        assert!(opened.bytes().iter().all(|&b| b == 255), "a white canvas");
        now(&mut st, "release_pixels", json!({ "shm": name })).unwrap();
        assert!(st.shared_out.is_empty());
        // Again, or after it went by itself: no harm.
        assert!(now(&mut st, "release_pixels", json!({ "shm": name })).is_ok());
        // Given through shared memory the caller made.
        let given = crate::shared_memory::new_name().unwrap();
        let mut made = crate::shared_memory::Mapping::create(&given, 4).unwrap();
        made.bytes_mut().copy_from_slice(&[10, 20, 30, 255]);
        let put = json!({ "width": 1, "height": 1, "shm": given });
        let layer = call(&mut st, "put_pixels", put).unwrap()["layer"].as_u64().unwrap();
        let back =
            call(&mut st, "pixels", json!({ "layer": layer, "width": 1, "height": 1, "shared": false })).unwrap();
        assert_eq!(unbase64(back["data"].as_str().unwrap()).unwrap(), [10, 20, 30, 255]);
        let missing = json!({ "width": 1, "height": 1, "shm": "Local\\opal-no-such-memory" });
        assert!(call(&mut st, "put_pixels", missing).unwrap_err().contains("no shared memory"));
    }

    #[test]
    fn pixels_made_ready_wait_to_go_in_while_the_user_is_busy() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 4, "height": 4 })).unwrap();
        let layers = |st: &AppState| st.active().unwrap().doc().layers.len();
        let before = layers(&st);
        let put = |st: &mut AppState| {
            let given = args(json!({ "width": 1, "height": 1, "data": base64(&[1, 2, 3, 255]) }));
            match st.call("put_pixels", &given, &egui::Context::default()) {
                Reply::Later(n) => n,
                Reply::Now(r) => panic!("answered at once: {r:?}"),
            }
        };
        let n = put(&mut st);
        // Made ready, but the user busy: held, not put in.
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while st.finishing.is_empty() && std::time::Instant::now() < until {
            assert!(st.answers_while(true, false).is_empty());
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert_eq!((st.finishing.len(), layers(&st)), (1, before), "put in while the user was busy");
        let answered = st.answers_while(false, false);
        assert!(matches!(answered.as_slice(), [(m, Ok(_))] if *m == n), "{answered:?}");
        assert_eq!(layers(&st), before + 1);
        // Once the user has asked to quit: refused.
        let n = put(&mut st);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let mut answered = Vec::new();
        while answered.is_empty() && std::time::Instant::now() < until {
            answered = st.answers_while(true, true);
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        assert!(matches!(answered.as_slice(), [(m, Err(why))] if *m == n && why.contains("closing")), "{answered:?}");
        assert_eq!(layers(&st), before + 1);
    }

    #[test]
    fn the_history_is_told_as_a_tree() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 8, "height": 8 })).unwrap();
        now(&mut st, "new_layer", json!({ "name": "A" })).unwrap();
        now(&mut st, "undo", json!({})).unwrap();
        now(&mut st, "new_layer", json!({ "name": "B" })).unwrap();
        let h = now(&mut st, "history", json!({})).unwrap();
        let states = h["states"].as_array().unwrap();
        let labels: Vec<&str> = states.iter().map(|s| s["label"].as_str().unwrap()).collect();
        assert_eq!(labels, ["New image", "New layer", "New layer"]);
        // The first has the other two after it, a branch; the image is in the last.
        let (root, a, b) = (&states[0], &states[1], &states[2]);
        assert_eq!(root["children"], json!([a["state"], b["state"]]));
        assert_eq!((a["parent"].clone(), root["redo"].clone()), (root["state"].clone(), b["state"].clone()));
        assert_eq!(h["current"], b["state"]);
        // New, it is as saved where it began.
        assert_eq!(h["saved"], root["state"]);
        assert!(root["time"].as_f64().unwrap() > 1.7e9 && h["dropped"] == json!(0));
    }

    #[test]
    fn a_call_that_changes_nothing_records_nothing() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 64, "height": 32 })).unwrap();
        let layer = now(&mut st, "new_layer", json!({ "name": "Sky" })).unwrap()["layer"].as_u64().unwrap();
        let at = st.active().unwrap().history.current();
        // Already visible, and not locked: no step of history, and nothing to save.
        now(&mut st, "toggle_visible", json!({ "layers": [layer], "visible": true })).unwrap();
        now(&mut st, "toggle_lock", json!({ "layers": [layer], "locked": false })).unwrap();
        assert_eq!(st.active().unwrap().history.current(), at, "a step that changed nothing");
        now(&mut st, "toggle_visible", json!({ "layers": [layer], "visible": false })).unwrap();
        assert_ne!(st.active().unwrap().history.current(), at);
    }

    #[test]
    fn layers_a_call_names_are_what_it_acts_on_and_the_user_s_selection_stays() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 30, "height": 30 })).unwrap();
        let bg = now(&mut st, "layers", json!({})).unwrap()[0]["layer"].as_u64().unwrap();
        let new = |st: &mut AppState, name: &str| {
            now(st, "new_layer", json!({ "name": name })).unwrap()["layer"].as_u64().unwrap()
        };
        let (a, b, c) = (new(&mut st, "a"), new(&mut st, "b"), new(&mut st, "c"));
        st.active_mut().unwrap().select_only(LayerId(b));
        let chosen = |st: &AppState| {
            let d = st.active().unwrap();
            (d.selected_layers().iter().map(|l| l.0).collect::<Vec<_>>(), d.active_layer().map(|l| l.0))
        };
        let user = (vec![b], Some(b));
        // Shown, hidden, locked, renamed: acted on, and answered with, but not selected.
        let hidden = now(&mut st, "toggle_visible", json!({ "layers": [a], "visible": false })).unwrap();
        assert_eq!(hidden["layers"], json!([a]));
        assert_eq!(now(&mut st, "layers", json!({})).unwrap()[2]["visible"], json!(false));
        assert_eq!(chosen(&st), user, "hiding a layer moved the user's selection");
        now(&mut st, "toggle_lock", json!({ "layers": [c, a], "locked": true })).unwrap();
        now(&mut st, "toggle_lock", json!({ "layers": [c, a] })).unwrap();
        now(&mut st, "rename", json!({ "layer": a, "name": "A" })).unwrap();
        assert_eq!(chosen(&st), user, "locking or renaming moved it");
        // A copy made is answered with, and not selected either.
        let copied = call(&mut st, "duplicate", json!({ "layers": [a] })).unwrap();
        let copy = copied["layers"][0].as_u64().unwrap();
        assert!(![a, b, c, bg].contains(&copy), "{copied}");
        assert_eq!(chosen(&st), user, "a copy made moved it");
        // An edit carried out off the interface thread, once applied (not waited for as it
        // begins, so answered later).
        st.edit_wait = std::time::Duration::ZERO;
        let defringe = st.call("defringe", &args(json!({ "layers": [bg] })), &egui::Context::default());
        let Reply::Later(n) = defringe else { panic!("answered before its edit was applied: {defringe:?}") };
        let matted = later(&mut st, n).unwrap();
        assert_eq!(matted["layers"], json!([bg]));
        assert_eq!(chosen(&st), user, "an edit applied later moved it");
        // A layer removed that the user had not selected leaves theirs.
        call(&mut st, "delete_layer", json!({ "layers": [copy] })).unwrap();
        assert_eq!(chosen(&st), user, "deleting another layer moved it");
        // Of the user's several, one removed: the others stay, the topmost active.
        st.active_mut().unwrap().select_layers(&[LayerId(a), LayerId(c)], LayerId(c));
        call(&mut st, "delete_layer", json!({ "layers": [c] })).unwrap();
        assert_eq!(chosen(&st), (vec![a], Some(a)));
        // None selected stays none.
        st.active_mut().unwrap().deselect_layers();
        now(&mut st, "toggle_visible", json!({ "layers": [b] })).unwrap();
        assert_eq!(chosen(&st).0, Vec::<u64>::new(), "a layer was selected");
        // All the user's removed: the layers as the command leaves them, as in the window.
        st.active_mut().unwrap().select_only(LayerId(b));
        call(&mut st, "delete_layer", json!({ "layers": [b] })).unwrap();
        let (left, active) = chosen(&st);
        assert!(!left.is_empty() && !left.contains(&b) && active.is_some(), "{left:?}");
        // Given no layers, a command acts on the user's, and selects what it makes, as in the
        // window.
        st.active_mut().unwrap().select_only(LayerId(a));
        let copied = call(&mut st, "duplicate", json!({})).unwrap();
        assert_eq!(chosen(&st).0, vec![copied["layers"][0].as_u64().unwrap()]);
        // Refused, a call puts the user's back too.
        st.active_mut().unwrap().select_only(LayerId(a));
        assert!(now(&mut st, "merge_down", json!({ "layer": bg })).is_err());
        assert_eq!(chosen(&st), (vec![a], Some(a)));
    }

    #[test]
    fn a_layer_named_is_what_paint_fills_and_pastes_go_by_and_new_layers_go_above() {
        use crate::clipboard::{Pasted, TestClipboard};
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        st.edit_wait = std::time::Duration::ZERO;
        let ctx = egui::Context::default();
        // Answered, after as many frames as it takes (a paste read slowly, an edit, a write).
        let done = |st: &mut AppState, name: &str, given: Value| match st.call(name, &args(given), &ctx) {
            Reply::Now(r) => r,
            Reply::Later(n) => done_later(st, n),
        };
        done(&mut st, "new", json!({ "width": 20, "height": 20, "background": "transparent" })).unwrap();
        let bg = done(&mut st, "layers", json!({})).unwrap()[0]["layer"].as_u64().unwrap();
        let new = |st: &mut AppState, name: &str| {
            now(st, "new_layer", json!({ "name": name })).unwrap()["layer"].as_u64().unwrap()
        };
        let (e, a, b) = (new(&mut st, "e"), new(&mut st, "a"), new(&mut st, "b"));
        st.active_mut().unwrap().select_only(LayerId(b));
        let chosen = |st: &AppState| {
            let d = st.active().unwrap();
            (d.selected_layers().iter().map(|l| l.0).collect::<Vec<_>>(), d.active_layer().map(|l| l.0))
        };
        let user = (vec![b], Some(b));
        // Each layer's name, top first, and whether it holds anything (by id).
        let names = |st: &mut AppState| -> Vec<String> {
            let layers = now(st, "layers", json!({})).unwrap();
            layers.as_array().unwrap().iter().map(|l| l["name"].as_str().unwrap().to_owned()).collect()
        };
        let holds = |st: &mut AppState, id: u64| -> bool {
            let layers = now(st, "layers", json!({})).unwrap();
            let l = layers.as_array().unwrap().iter().find(|l| l["layer"] == json!(id)).unwrap().clone();
            !l["bounds"].is_null()
        };
        // Painted, filled and bucket-filled: on the layer named (none of them the user's, which
        // holds nothing throughout), the user's still chosen.
        done(&mut st, "paint", json!({ "layer": a, "points": [[5, 5]], "size": 3 })).unwrap();
        assert!(holds(&mut st, a) && !holds(&mut st, e), "painted elsewhere");
        done(&mut st, "fill_primary", json!({ "layer": e })).unwrap();
        assert!(holds(&mut st, e) && !holds(&mut st, bg), "filled elsewhere");
        done(&mut st, "bucket_fill", json!({ "layer": bg, "x": 15, "y": 15 })).unwrap();
        assert!(holds(&mut st, bg) && !holds(&mut st, b), "bucket-filled elsewhere");
        assert_eq!(chosen(&st), user, "painting or filling a layer named chose it");
        // The wand judged by the layer named (its dab alone), the image refused with it.
        let wand = done(&mut st, "magic_wand", json!({ "layer": a, "x": 5, "y": 5, "tolerance": 0 })).unwrap();
        assert!(wand["bounds"][2].as_i64().is_some_and(|w| w < 10), "judged by more than the dab: {wand}");
        let refused = now(&mut st, "magic_wand", json!({ "layer": a, "x": 5, "y": 5, "sample": "image" }));
        assert!(refused.unwrap_err().contains("sample says the image"));
        assert_eq!(chosen(&st), user, "the wand chose the layer it judged by");
        now(&mut st, "deselect", json!({})).unwrap();
        // New layers above the layer named, the user's still chosen.
        now(&mut st, "new_layer", json!({ "name": "c", "above": bg })).unwrap();
        assert_eq!(names(&mut st), ["b", "a", "e", "c", "Background"]);
        let pixel = base64(&[255, 0, 0, 255]);
        let put = json!({ "above": a, "width": 1, "height": 1, "format": "srgb8", "data": pixel, "name": "put" });
        done(&mut st, "put_pixels", put).unwrap();
        assert_eq!(names(&mut st), ["b", "put", "a", "e", "c", "Background"]);
        done(&mut st, "stamp_visible", json!({ "above": bg })).unwrap();
        assert_eq!(names(&mut st), ["b", "put", "a", "e", "c", "Stamp", "Background"]);
        assert_eq!(chosen(&st), user, "a new layer above another chose it");
        // Copied from the layer named.
        done(&mut st, "copy", json!({ "layers": [a] })).unwrap();
        assert_eq!(chosen(&st), user, "copying a layer named chose it");
        // A paste read slowly, put above the layer named (or into it) once read.
        let px = vec![opal_core::tile::pixel_from_f32([0.0, 0.0, 1.0, 1.0]); 4];
        let image = || Pasted {
            width: 2,
            height: 2,
            image: RasterImage::from_pixels(2, 2, &px),
            from: None,
            resolution: None,
            warnings: Vec::new(),
        };
        st.clipboard = Box::new(TestClipboard { image: Some(image()), slow: true, ..Default::default() });
        done(&mut st, "paste", json!({ "above": bg })).unwrap();
        assert_eq!(names(&mut st), ["b", "put", "a", "e", "c", "Stamp", "Pasted image", "Background"]);
        st.clipboard = Box::new(TestClipboard { image: Some(image()), slow: true, ..Default::default() });
        let into = done(&mut st, "paste", json!({ "into_active": true, "layer": a, "x": 0, "y": 0 })).unwrap();
        assert_eq!(into["layer"], json!(a), "{into}");
        assert_eq!(names(&mut st).len(), 8, "a layer was made");
        let wrong = now(&mut st, "paste", json!({ "layer": b })).unwrap_err();
        assert!(wrong.contains("into_active draws into"), "{wrong}");
        let wrong = now(&mut st, "paste", json!({ "above": b, "into_active": true })).unwrap_err();
        assert!(wrong.contains("where a new layer goes"), "{wrong}");
        // A file placed, and files opened as layers, above the layer named.
        let dir = scratch();
        let path = png_in(&dir, "strip.png", 4, 2);
        done(&mut st, "place", json!({ "path": path, "above": a, "name": "placed" })).unwrap();
        assert_eq!(names(&mut st)[2..4], ["placed", "a"]);
        let placed = done(&mut st, "place", json!({ "path": path, "into_active": true, "layer": e })).unwrap();
        assert_eq!((placed["layer"].clone(), names(&mut st).len()), (json!(e), 9), "{placed}");
        let c = c_of(&mut st);
        done(&mut st, "open_as_layers", json!({ "paths": [path], "above": c })).unwrap();
        assert_eq!(names(&mut st)[5..7], ["strip", "c"]);
        assert_eq!(chosen(&st), user, "pasting, placing or opening above a layer chose it");
        assert!(!holds(&mut st, b), "the user's layer was changed");
        // The layer a paste was to go above, removed before the paste was read: refused.
        st.clipboard = Box::new(TestClipboard { image: Some(image()), slow: true, ..Default::default() });
        let Reply::Later(n) = st.call("paste", &args(json!({ "above": e })), &ctx) else { panic!("answered at once") };
        now(&mut st, "delete_layer", json!({ "layers": [e] })).unwrap();
        let gone = done_later(&mut st, n).unwrap_err();
        assert!(gone.contains("removed before"), "{gone}");
        // A layer not there is refused.
        let gone = now(&mut st, "fill_primary", json!({ "layer": 9999 })).unwrap_err();
        assert!(gone.contains("no layer 9999"), "{gone}");
        let gone = now(&mut st, "new_layer", json!({ "above": 9999 })).unwrap_err();
        assert!(gone.contains("no layer 9999"), "{gone}");
        assert_eq!(chosen(&st), user);
        // Given none, as in the window: the new layer goes above the active one, and is chosen.
        let made = now(&mut st, "new_layer", json!({})).unwrap()["layer"].as_u64().unwrap();
        assert_eq!(chosen(&st), (vec![made], Some(made)));
    }

    /// The answer to call `n`, once it comes (after as many frames as it takes).
    fn done_later(st: &mut AppState, n: u64) -> Result<Value, String> {
        for _ in 0..1000 {
            st.between_frames(false);
            if let Some((_, r)) = st.answers().into_iter().find(|(m, _)| *m == n) {
                return r;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("call {n} was never answered")
    }

    /// The id of the layer called "c" in the active image.
    fn c_of(st: &mut AppState) -> u64 {
        let layers = now(st, "layers", json!({})).unwrap();
        layers.as_array().unwrap().iter().find(|l| l["name"] == json!("c")).unwrap()["layer"].as_u64().unwrap()
    }

    #[test]
    fn scripts_set_layers_settings_as_the_layers_panel_does_and_move_them_anywhere() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 30, "height": 30 })).unwrap();
        let bg = now(&mut st, "layers", json!({})).unwrap()[0]["layer"].as_u64().unwrap();
        let new = |st: &mut AppState, name: &str| {
            now(st, "new_layer", json!({ "name": name })).unwrap()["layer"].as_u64().unwrap()
        };
        let (a, b) = (new(&mut st, "a"), new(&mut st, "b"));
        let g = now(&mut st, "new_group", json!({ "name": "g" })).unwrap()["layer"].as_u64().unwrap();
        st.active_mut().unwrap().select_only(LayerId(bg));
        let states = |st: &AppState| st.active().unwrap().history.nodes().count();
        let n = states(&st);
        // The opacity of two, as one step, answered as the layers query tells them.
        let set = now(&mut st, "set_layers", json!({ "layers": [a, b], "opacity": 0.25 })).unwrap();
        assert_eq!((set[0]["layer"].as_u64(), set[0]["opacity"].clone()), (Some(a), json!(0.25)));
        assert_eq!(set[1]["opacity"], json!(0.25));
        assert_eq!((states(&st), st.active().unwrap().history.undo_label()), (n + 1, Some("Change opacity")));
        // As they are already: no step.
        now(&mut st, "set_layers", json!({ "layers": [a, b], "opacity": 0.25 })).unwrap();
        assert_eq!(states(&st), n + 1, "a change to nothing made a step");
        // Several settings, one step; the user's selection as it was.
        let set = now(&mut st, "set_layers", json!({ "layers": [a], "name": "A", "visible": false, "locked": true }))
            .unwrap();
        assert_eq!(
            (set[0]["name"].clone(), set[0]["visible"].clone(), set[0]["locked"].clone()),
            (json!("A"), json!(false), json!(true))
        );
        assert_eq!(st.active().unwrap().history.undo_label(), Some("Change layer"));
        assert_eq!(st.active().unwrap().selected_layers(), [LayerId(bg)], "setting layers selected them");
        now(&mut st, "undo", json!({})).unwrap();
        let layers = now(&mut st, "layers", json!({})).unwrap();
        assert_eq!((layers[2]["name"].clone(), layers[2]["visible"].clone()), (json!("a"), json!(true)), "{layers}");
        // Given no layers, the selected ones.
        now(&mut st, "set_layers", json!({ "opacity": 0.5 })).unwrap();
        assert_eq!(now(&mut st, "layers", json!({})).unwrap()[3]["opacity"], json!(0.5));
        // One name for several, and a locked layer's opacity, are refused; unlocked in the
        // same call, it is set.
        let refused = now(&mut st, "set_layers", json!({ "layers": [a, b], "name": "x" })).unwrap_err();
        assert!(refused.contains("one layer at a time"), "{refused}");
        now(&mut st, "set_layers", json!({ "layers": [g], "locked": true })).unwrap();
        now(&mut st, "move_layer", json!({ "layer": b, "into": g })).unwrap_err();
        now(&mut st, "set_layers", json!({ "layers": [g], "locked": false })).unwrap();
        // Moved into the group, on top of what it holds; then out above the background.
        let moved = now(&mut st, "move_layer", json!({ "layer": b, "into": g })).unwrap();
        assert_eq!(moved, json!({ "layer": b, "group": g, "index": 0 }));
        now(&mut st, "set_layers", json!({ "layers": [g], "locked": true })).unwrap();
        let refused = now(&mut st, "set_layers", json!({ "layers": [b], "opacity": 1 })).unwrap_err();
        assert!(refused.contains("\"g\" is locked"), "{refused}");
        now(&mut st, "set_layers", json!({ "layers": [g, b], "opacity": 1, "locked": false })).unwrap();
        let moved = now(&mut st, "move_layer", json!({ "layer": b, "above": bg })).unwrap();
        assert_eq!(moved, json!({ "layer": b, "group": null, "index": 1 }));
        // Just below a layer under it; then above one over it, counted once it is taken out.
        let order = |st: &mut AppState| -> Vec<u64> {
            let layers = now(st, "layers", json!({})).unwrap();
            layers.as_array().unwrap().iter().map(|l| l["layer"].as_u64().unwrap()).collect()
        };
        assert_eq!(order(&mut st), [g, a, b, bg]);
        assert_eq!(now(&mut st, "move_layer", json!({ "layer": a, "below": b })).unwrap()["index"], json!(1));
        assert_eq!(order(&mut st), [g, b, a, bg]);
        assert_eq!(now(&mut st, "move_layer", json!({ "layer": a, "above": g })).unwrap()["index"], json!(3));
        assert_eq!(order(&mut st), [a, g, b, bg]);
        // The active layer, given none; and what cannot be is refused.
        st.active_mut().unwrap().select_only(LayerId(bg));
        assert_eq!(now(&mut st, "move_layer", json!({ "above": g })).unwrap()["index"], json!(2));
        assert_eq!(order(&mut st), [a, bg, g, b]);
        assert!(now(&mut st, "move_layer", json!({ "layer": g, "into": g })).unwrap_err().contains("itself"));
        assert!(now(&mut st, "move_layer", json!({ "layer": a, "into": b })).unwrap_err().contains("not a group"));
        assert!(
            now(&mut st, "move_layer", json!({ "layer": a, "above": b, "below": g })).unwrap_err().contains("one of")
        );
        assert_eq!(st.active().unwrap().selected_layers(), [LayerId(bg)], "moving a layer selected it");
    }

    #[test]
    fn a_script_chooses_the_active_layer_that_painting_and_new_layers_go_by() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 30, "height": 30, "background": "transparent" })).unwrap();
        let bg = now(&mut st, "layers", json!({})).unwrap()[0]["layer"].as_u64().unwrap();
        let a = now(&mut st, "new_layer", json!({ "name": "a" })).unwrap()["layer"].as_u64().unwrap();
        let b = now(&mut st, "new_layer", json!({ "name": "b" })).unwrap()["layer"].as_u64().unwrap();
        let chosen = now(&mut st, "select_layers", json!({ "layers": [b, a], "active": a })).unwrap();
        assert_eq!(chosen, json!({ "layers": [a, b], "active": a }));
        // The first given, unless told.
        now(&mut st, "select_layers", json!({ "layers": [bg] })).unwrap();
        assert_eq!(st.active().unwrap().active_layer(), Some(LayerId(bg)));
        // What acts on the active layer acts on it: a stroke painted, a new layer above it.
        now(&mut st, "paint", json!({ "points": [[15, 15]], "size": 5 })).unwrap();
        let layers = now(&mut st, "layers", json!({})).unwrap();
        assert!(layers[2]["bounds"].is_array() && layers[1]["bounds"].is_null(), "{layers}");
        let made = now(&mut st, "new_layer", json!({})).unwrap()["layer"].clone();
        assert_eq!(now(&mut st, "layers", json!({})).unwrap()[2]["layer"], made, "not above the active layer");
        // Refused: a layer not there, an active one not among them; the selection as it was.
        let before = st.active().unwrap().layer_selection_state();
        assert!(now(&mut st, "select_layers", json!({ "layers": [999] })).unwrap_err().contains("no layer 999"));
        let refused = now(&mut st, "select_layers", json!({ "layers": [a], "active": b })).unwrap_err();
        assert!(refused.contains("one of those given"), "{refused}");
        assert_eq!(st.active().unwrap().layer_selection_state(), before);
    }

    #[test]
    fn what_cannot_be_done_as_asked_is_refused() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 10, "height": 30000 })).unwrap();
        // The other side, in proportion, would be far past the most a side can be.
        // (In a folder that is not there: were it not refused, the write would fail at once.)
        let path = std::env::temp_dir().join("opal-no-such-folder").join("strip.png").display().to_string();
        let err = now(&mut st, "export", json!({ "path": path, "width": 3000 })).unwrap_err();
        assert!(err.contains("give both sides"), "{err}");
        // A blank name, which the interface would never give a layer.
        let err = now(&mut st, "new_layer", json!({ "name": "  " })).unwrap_err();
        assert!(err.contains("not blank"), "{err}");
        let layer = now(&mut st, "new_layer", json!({})).unwrap()["layer"].as_u64().unwrap();
        let err = now(&mut st, "rename", json!({ "layer": layer, "name": "" })).unwrap_err();
        assert!(err.contains("not blank"), "{err}");
    }

    #[test]
    fn a_file_handed_over_to_open_is_told_of_here_and_brings_the_window_up() {
        let mut st = AppState::new();
        let missing = missing_file();
        let given = args(json!({ "path": missing.display().to_string() }));
        // A notification: no one hears its answer, so the user is told, as by a dialog.
        st.call_from(&[], false, "open", &given, &egui::Context::default());
        crate::opening::testing::wait(&mut st);
        assert!(st.messages.iter().any(|m| m.kind == MessageKind::Error), "what opening it said was lost");
        assert!(st.raise_window);
    }

    #[test]
    fn scripts_wait_while_a_transform_box_is_open() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 64, "height": 32 })).unwrap();
        assert!(!st.scripts_wait(false));
        assert!(st.scripts_wait(true), "a button held");
        assert!(st.active_mut().unwrap().begin_transform(opal_core::resample::Sampling::default()));
        assert!(st.scripts_wait(false), "the box is an edit in progress");
    }

    #[test]
    fn a_script_makes_an_image_and_edits_its_layers() {
        let mut st = AppState::new();
        let made = now(&mut st, "new", json!({ "width": 64, "height": 32, "background": "transparent" })).unwrap();
        let doc = made["document"].as_u64().unwrap();
        let docs = now(&mut st, "documents", json!({})).unwrap();
        assert_eq!((docs[0]["document"].as_u64(), docs[0]["width"].as_u64()), (Some(doc), Some(64)));
        let layer =
            now(&mut st, "new_layer", json!({ "document": doc, "name": "Sky" })).unwrap()["layer"].as_u64().unwrap();
        let layers = now(&mut st, "layers", json!({ "document": doc })).unwrap();
        assert_eq!((layers[0]["layer"].as_u64(), layers[0]["name"].as_str()), (Some(layer), Some("Sky")), "{layers}");
        now(&mut st, "toggle_visible", json!({ "layers": [layer], "visible": false })).unwrap();
        now(&mut st, "toggle_visible", json!({ "layers": [layer], "visible": false })).unwrap();
        assert_eq!(now(&mut st, "layers", json!({})).unwrap()[0]["visible"], json!(false), "a second hide showed it");
        now(&mut st, "rename", json!({ "layer": layer, "name": "Clouds" })).unwrap();
        now(&mut st, "undo", json!({})).unwrap();
        assert_eq!(now(&mut st, "layers", json!({})).unwrap()[0]["name"], json!("Sky"));
        let canvas = now(&mut st, "resize_canvas", json!({ "width": 100, "anchor": "top-left" })).unwrap();
        assert_eq!(canvas, json!({ "width": 100, "height": 32, "resolution": 72.0 }));
        // Refused, with the reason, and nothing left to show in a dialog.
        let err = now(&mut st, "rename", json!({ "layer": 999, "name": "x" })).unwrap_err();
        assert!(err.contains("no layer 999"), "{err}");
        let err = now(&mut st, "close", json!({})).unwrap_err();
        assert!(err.contains("unsaved"), "{err}");
        now(&mut st, "close", json!({ "discard": true })).unwrap();
        assert!(now(&mut st, "documents", json!({})).unwrap().as_array().unwrap().is_empty());
        assert!(st.messages.is_empty(), "{:?}", st.messages);
        let err = now(&mut st, "zoom_in", json!({})).unwrap_err();
        assert!(err.contains("no method"), "{err}");
    }

    /// Waits for the answer to call `n`, polling the copies, writes and pastes (not all that is
    /// done between frames, which would give the tiles of every test in this process a
    /// budget).
    fn later(st: &mut AppState, n: u64) -> Result<Value, String> {
        for _ in 0..1000 {
            st.poll_edits();
            st.poll_copies();
            st.poll_writes(false);
            st.poll_paste(false);
            if let Some((_, r)) = st.answers().into_iter().find(|(m, _)| *m == n) {
                return r;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("call {n} was never answered");
    }

    #[test]
    fn an_opal_file_a_script_opens_saves_to_itself_and_another_image_may_not_take_it() {
        let mut st = AppState::new();
        let folder = scratch();
        let first = folder.path().join("first.opal");
        let at = first.display().to_string();
        call(&mut st, "new", json!({ "width": 8, "height": 8 })).unwrap();
        call(&mut st, "save_as", json!({ "path": at })).unwrap();
        call(&mut st, "close", json!({})).unwrap();
        call(&mut st, "open", json!({ "path": at })).unwrap();
        call(&mut st, "new_layer", json!({ "name": "Added" })).unwrap();
        // Its own file: `save` asks for none.
        call(&mut st, "save", json!({})).unwrap();
        let layers = |p: &std::path::Path| opal_io::native::load(p, None).unwrap().doc.layers.len();
        assert_eq!(layers(&first), 2, "not saved to its file");
        // Another image is refused that file while it is open, told to write over or not.
        call(&mut st, "new", json!({ "width": 4, "height": 4 })).unwrap();
        let refused = call(&mut st, "save_as", json!({ "path": at, "overwrite": true })).unwrap_err();
        assert!(refused.contains("\"first.opal\" is open as another image"), "{refused}");
        assert_eq!(layers(&first), 2, "written over");
    }

    #[test]
    fn a_scripts_save_keeps_the_images_history_or_not_as_it_says() {
        let mut st = AppState::new();
        let folder = scratch();
        let path = folder.path().join("history.opal");
        let at = path.display().to_string();
        call(&mut st, "new", json!({ "width": 8, "height": 8 })).unwrap();
        call(&mut st, "new_layer", json!({ "name": "Added" })).unwrap();
        assert_eq!(call(&mut st, "documents", json!({})).unwrap()[0]["history"], json!(true));
        let kept = |p: &std::path::Path| opal_io::native::load(p, None).unwrap().history.map(|h| h.nodes().count());
        call(&mut st, "save_as", json!({ "path": at, "history": false })).unwrap();
        assert_eq!(kept(&path), None);
        // The image goes on choosing so.
        assert_eq!(call(&mut st, "documents", json!({})).unwrap()[0]["history"], json!(false));
        call(&mut st, "save", json!({})).unwrap();
        assert_eq!(kept(&path), None);
        call(&mut st, "save", json!({ "history": true })).unwrap();
        assert_eq!(kept(&path), Some(2));
    }

    #[test]
    fn files_are_named_as_the_interface_names_them_and_not_written_over() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        let ctx = egui::Context::default();
        now(&mut st, "new", json!({ "width": 40, "height": 20 })).unwrap();
        let folder = scratch();
        let dir = folder.path();
        // A file of another kind, there already: saving "as" it adds .opal, as the dialog does.
        let photo = dir.join("photo.jpg");
        std::fs::write(&photo, b"not to be lost").unwrap();
        let Reply::Later(n) = st.call("save_as", &args(json!({ "path": photo.display().to_string() })), &ctx) else {
            panic!("answered at once")
        };
        let saved = later(&mut st, n).unwrap();
        assert_eq!(saved["path"], json!(dir.join("photo.jpg.opal").display().to_string()));
        assert_eq!(std::fs::read(&photo).unwrap(), b"not to be lost");
        // Over a file there already, only when told to; its own file, always.
        let other = dir.join("other.opal");
        std::fs::write(&other, b"x").unwrap();
        let refused = now(&mut st, "save_as", json!({ "path": other.display().to_string() })).unwrap_err();
        assert!(refused.contains("there already"), "{refused}");
        let Reply::Later(n) = st.call("save", &args(json!({})), &ctx) else { panic!("refused its own file") };
        later(&mut st, n).unwrap();
        // An export of one side given keeps the proportions.
        let png = dir.join("half.png");
        let Reply::Later(n) = st.call("export", &args(json!({ "path": png.display().to_string(), "width": 20 })), &ctx)
        else {
            panic!("answered at once")
        };
        later(&mut st, n).unwrap();
        let header = std::fs::read(&png).unwrap();
        let side = |at: usize| u32::from_be_bytes(header[at..at + 4].try_into().unwrap());
        assert_eq!((side(16), side(20)), (20, 10), "not in proportion");
        let again = now(&mut st, "export", json!({ "path": png.display().to_string() })).unwrap_err();
        assert!(again.contains("overwrite"), "{again}");
        let Reply::Later(n) =
            st.call("export", &args(json!({ "path": png.display().to_string(), "overwrite": true })), &ctx)
        else {
            panic!("refused with overwrite")
        };
        later(&mut st, n).unwrap();
        // A relative path: the editor's folder is not the caller's.
        let relative = now(&mut st, "export", json!({ "path": "sky.png" })).unwrap_err();
        assert!(relative.contains("absolute"), "{relative}");
    }

    #[test]
    fn a_refusal_fails_the_call_and_leaves_the_users_view_as_it_was() {
        let mut st = AppState::new();
        let first = now(&mut st, "new", json!({ "width": 30, "height": 30, "background": "transparent" })).unwrap();
        let first = first["document"].as_u64().unwrap();
        let a = now(&mut st, "new_layer", json!({ "name": "a" })).unwrap()["layer"].as_u64().unwrap();
        let b = now(&mut st, "new_layer", json!({ "name": "b" })).unwrap()["layer"].as_u64().unwrap();
        st.active_mut().unwrap().select_layers(&[LayerId(a), LayerId(b)], LayerId(a));
        let second = now(&mut st, "new", json!({ "width": 10, "height": 10 })).unwrap()["document"].as_u64().unwrap();
        // The user is on the second image; a script's call on the first is refused (its
        // layers are all empty: told as information, a refusal).
        let refused = now(&mut st, "crop_to_content", json!({ "document": first })).unwrap_err();
        assert!(refused.contains("empty"), "{refused}");
        assert_eq!(st.active_doc.map(|d| d.0), Some(second), "the active image changed");
        let d = st.doc(DocId(first)).unwrap();
        assert_eq!(d.selected_layers(), [LayerId(a), LayerId(b)], "the selection changed");
        // Ids named twice, each once.
        let both = now(&mut st, "toggle_visible", json!({ "document": first, "layers": [a, b, a], "visible": false }))
            .unwrap();
        assert_eq!(both["layers"], json!([a, b]));
        let layers = now(&mut st, "layers", json!({ "document": first })).unwrap();
        assert!(
            layers.as_array().unwrap().iter().filter(|l| l["layer"] != json!(1)).all(|l| l["visible"] == json!(false))
        );
        // One step of history for both.
        now(&mut st, "undo", json!({ "document": first })).unwrap();
        let layers = now(&mut st, "layers", json!({ "document": first })).unwrap();
        assert!(layers.as_array().unwrap().iter().all(|l| l["visible"] == json!(true)), "{layers}");
        assert!(st.messages.is_empty());
    }

    #[test]
    fn a_layer_made_with_a_name_is_one_step_of_history() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 10, "height": 10 })).unwrap();
        let before = now(&mut st, "layers", json!({})).unwrap().as_array().unwrap().len();
        now(&mut st, "new_layer", json!({ "name": "Sky" })).unwrap();
        now(&mut st, "undo", json!({})).unwrap();
        let after = now(&mut st, "layers", json!({})).unwrap();
        assert_eq!(after.as_array().unwrap().len(), before, "one undo left a layer: {after}");
    }

    #[test]
    fn a_copy_is_answered_once_on_the_clipboard() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 30, "height": 20 })).unwrap();
        let Reply::Later(n) = st.call("copy_merged", &args(json!({})), &egui::Context::default()) else {
            panic!("answered before the clipboard had it")
        };
        let mut answers = Vec::new();
        for _ in 0..500 {
            st.poll_copies();
            answers.extend(st.answers());
            if !answers.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(answers, vec![(n, Ok(json!({ "width": 30, "height": 20 })))]);
        assert!(st.messages.is_empty());
    }

    #[test]
    fn what_a_dialog_would_have_said_comes_back_with_the_call() {
        let mut st = AppState::new();
        let missing = missing_file();
        let err = call(&mut st, "open", json!({ "path": missing.display().to_string() })).unwrap_err();
        assert!(err.contains("Could not open"), "{err}");
        assert!(st.messages.is_empty(), "the error was left to a dialog too");
    }

    #[test]
    fn a_save_is_answered_once_written() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        let ctx = egui::Context::default();
        now(&mut st, "new", json!({ "width": 8, "height": 8 })).unwrap();
        let dir = scratch();
        let path = dir.path().join("saved.opal");
        let Reply::Later(n) = st.call("save_as", &args(json!({ "path": path.display().to_string() })), &ctx) else {
            panic!("answered at once")
        };
        let mut answers = Vec::new();
        for _ in 0..500 {
            st.poll_writes(false);
            answers.extend(st.answers());
            if !answers.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(answers.len(), 1);
        assert_eq!(answers[0].0, n);
        assert!(answers[0].1.is_ok(), "{:?}", answers[0].1);
        assert!(!now(&mut st, "documents", json!({})).unwrap()[0]["unsaved"].as_bool().unwrap());
    }

    #[test]
    fn sizes_are_given_in_any_unit_at_the_image_s_resolution() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 8.5, "height": "11in", "unit": "in", "resolution": 300 })).unwrap();
        let docs = now(&mut st, "documents", json!({})).unwrap();
        let d = &docs[0];
        assert_eq!(
            (d["width"].as_u64(), d["height"].as_u64(), d["resolution"].as_f64()),
            (Some(2550), Some(3300), Some(300.0))
        );
        // A resolution alone changes how large the pixels print, not them.
        let c = now(&mut st, "resize_image", json!({ "resolution": 150 })).unwrap();
        assert_eq!(c, json!({ "width": 2550, "height": 3300, "resolution": 150.0 }));
        // Lengths are converted at the new resolution; one side keeps the proportions.
        let c = now(&mut st, "resize_image", json!({ "width": "4in", "resolution": 100 })).unwrap();
        assert_eq!(c, json!({ "width": 400, "height": 518, "resolution": 100.0 }));
        // Margins, in any unit, a negative one cutting.
        let c = now(&mut st, "resize_canvas", json!({ "left": "1in", "right": -50, "top": "0.5 in" })).unwrap();
        assert_eq!((c["width"].as_u64(), c["height"].as_u64()), (Some(450), Some(568)));
        assert_eq!(st.active().unwrap().doc().canvas.x, -100, "the left margin went on the left");
        let both = now(&mut st, "resize_canvas", json!({ "left": 1, "anchor": "top" })).unwrap_err();
        assert!(both.contains("not both"), "{both}");
        let far = now(&mut st, "resize_image", json!({ "width": "100 yd" })).unwrap_err();
        assert!(far.contains("100 yd, which is 360000 pixels at 100 pixels per inch"), "{far}");
    }

    /// A folder of a test's own in the temporary folder (under a name no other has), removed
    /// with its files when dropped: as the test ends, or unwinds. To be bound to a name for
    /// the whole test (`let dir = scratch();`): a temporary is dropped at the end of its
    /// statement, its files with it.
    fn scratch() -> tempfile::TempDir {
        tempfile::Builder::new().prefix("opal-api-").tempdir().unwrap()
    }

    /// A file that is not there.
    fn missing_file() -> std::path::PathBuf {
        std::env::temp_dir().join("opal-api-no-such-file.png")
    }

    /// A `w × h` PNG of one color, written in `dir` as `name`; its path, as a call names it.
    fn png_in(dir: &tempfile::TempDir, name: &str, w: u32, h: u32) -> String {
        png_at(dir.path().join(name), w, h).display().to_string()
    }

    /// A white JPEG `w × h` pixels at `ppi` pixels per inch across and down (none recorded
    /// if `None`), written in `dir` as `name`; its path, as a call names it.
    fn jpeg_in(dir: &tempfile::TempDir, name: &str, w: u32, h: u32, ppi: Option<[u16; 2]>) -> String {
        let path = dir.path().join(name);
        crate::paste::testing::white_jpeg(&path, w, h, ppi);
        path.display().to_string()
    }

    /// A `w × h` PNG of one color, written at `path`; the path.
    fn png_at(path: std::path::PathBuf, w: u32, h: u32) -> std::path::PathBuf {
        image::RgbaImage::from_pixel(w, h, image::Rgba([200, 30, 30, 255])).save(&path).unwrap();
        path
    }

    #[test]
    fn a_file_is_placed_into_a_box_given_in_any_unit_and_fitted_to_it() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 200, "height": 100, "resolution": 100 })).unwrap();
        let dir = scratch();
        let path = png_in(&dir, "strip.png", 40, 20);
        // Fitted inside a 1-inch square, centered on it: plain numbers in the call's unit,
        // the others in their own.
        let given =
            json!({ "path": path, "x": "0.1in", "y": "10px", "width": 1, "height": 1, "unit": "in", "fit": "inside" });
        let placed = call(&mut st, "place", given).unwrap();
        assert_eq!(placed["box"], json!({ "x": 10.0, "y": 35.0, "width": 100.0, "height": 50.0, "angle": 0.0 }));
        let layer = placed["layer"].as_u64().unwrap();
        let d = st.active().unwrap();
        assert!(d.transform.is_none(), "the box was left open");
        assert_eq!(d.history.undo_label(), Some("Place"));
        assert_eq!(now(&mut st, "layers", json!({})).unwrap()[0]["name"], json!("strip"), "named after its file");
        // Covering a rectangle, and then turned, by numbers.
        let cover = json!({ "layers": [layer], "x": 0, "y": 0, "width": 100, "height": 100, "fit": "cover" });
        let t = now(&mut st, "transform", cover).unwrap();
        assert_eq!(t["box"], json!({ "x": -50.0, "y": 0.0, "width": 200.0, "height": 100.0, "angle": 0.0 }));
        let t = now(&mut st, "transform", json!({ "angle": 90 })).unwrap();
        assert_eq!((t["box"]["x"].clone(), t["box"]["angle"].clone()), (json!(-50.0), json!(90.0)));
        assert_eq!(t["layers"], json!([layer]));
        // Turned, it is fitted as turned into the rectangle as it lies on the canvas: a
        // quarter turn makes the 40 × 20 image 20 wide and 40 tall, 7.5 times larger inside
        // 400 × 300, centered; its own top-left corner is then at the right.
        let turned =
            json!({ "layers": [layer], "x": 0, "y": 0, "width": 400, "height": 300, "angle": 90, "fit": "inside" });
        let t = now(&mut st, "transform", turned).unwrap();
        let b = &t["box"];
        let close = |v: &Value, want: f64| (v.as_f64().unwrap() - want).abs() < 1e-6;
        assert!(close(&b["x"], 275.0) && close(&b["y"], 0.0) && close(&b["width"], 300.0), "{t}");
        assert!(close(&b["height"], 150.0) && close(&b["angle"], 90.0), "{t}");
        // Given at its center, a box is placed by its center, and turns about it.
        let centered = json!({ "layers": [layer], "x": 50, "y": 50, "width": 40, "anchor": "center" });
        let t = now(&mut st, "transform", centered).unwrap();
        assert_eq!((t["box"]["x"].clone(), t["box"]["y"].clone()), (json!(50.0), json!(50.0)), "{t}");
        let t = now(&mut st, "transform", json!({ "angle": 45, "anchor": "center" })).unwrap();
        let (x, y) = (t["box"]["x"].as_f64().unwrap(), t["box"]["y"].as_f64().unwrap());
        assert!((x - 50.0).abs() < 1e-9 && (y - 50.0).abs() < 1e-9, "it did not turn about its center: {t}");
        // Into the active layer, if it can take it; else refused, and no box left open.
        now(&mut st, "new_group", json!({})).unwrap();
        let refused = call(&mut st, "place", json!({ "path": path, "into_active": true })).unwrap_err();
        assert!(refused.contains("no plain, unlocked active layer (or layer named)"), "{refused}");
        assert!(st.active().unwrap().transform.is_none(), "the refused box was left open");
        let missing = call(&mut st, "place", json!({ "path": format!("{path}.gone") })).unwrap_err();
        assert!(missing.starts_with("place:"), "{missing}");
    }

    #[test]
    fn a_script_places_and_pastes_an_image_larger_than_the_canvas_as_it_is_unless_fit_says() {
        use crate::clipboard::{Pasted, TestClipboard};
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        assert!(st.prefs.bool("transform.fit_large"), "the window shrinks large pastes, which scripts' do not");
        now(&mut st, "new", json!({ "width": 200, "height": 100 })).unwrap();
        let dir = scratch();
        let big = png_in(&dir, "big.png", 400, 300);
        // At its own size, centered on the canvas, whatever the preference.
        let placed = call(&mut st, "place", json!({ "path": big })).unwrap();
        assert_eq!(box_of(&placed), [-100.0, -100.0, 400.0, 300.0], "{placed}");
        // Fitted inside the canvas, or covering it, only when asked: given no sides, fit
        // takes the canvas.
        let inside = call(&mut st, "place", json!({ "path": big, "fit": "inside" })).unwrap();
        let close = |b: [f64; 4], want: [f64; 4]| b.iter().zip(want).all(|(a, w)| (a - w).abs() < 1e-9);
        assert!(close(box_of(&inside), [100.0 / 3.0, 0.0, 400.0 / 3.0, 100.0]), "{inside}");
        let cover = call(&mut st, "place", json!({ "path": big, "fit": "cover" })).unwrap();
        assert!(close(box_of(&cover), [0.0, -25.0, 200.0, 150.0]), "{cover}");
        // Shrink fits a large one as inside does, and leaves a small one as it is, centered.
        let shrunk = call(&mut st, "place", json!({ "path": big, "fit": "shrink" })).unwrap();
        assert!(close(box_of(&shrunk), box_of(&inside)), "{shrunk}");
        let small = png_in(&dir, "small.png", 40, 20);
        let kept = call(&mut st, "place", json!({ "path": small, "fit": "shrink" })).unwrap();
        assert_eq!(box_of(&kept), [80.0, 40.0, 40.0, 20.0], "{kept}");
        // Inside a rectangle given, shrink never enlarges it either.
        let given = json!({ "path": small, "x": 0, "y": 0, "width": 100, "height": 100, "fit": "shrink" });
        assert_eq!(box_of(&call(&mut st, "place", given).unwrap()), [30.0, 40.0, 40.0, 20.0]);
        // A paste too: at its own size, centered on the canvas (not on the view).
        let px = vec![opal_core::tile::pixel_from_f32([0.0, 0.0, 1.0, 1.0]); 400 * 300];
        let image = Pasted {
            width: 400,
            height: 300,
            image: RasterImage::from_pixels(400, 300, &px),
            from: None,
            resolution: None,
            warnings: Vec::new(),
        };
        st.clipboard = Box::new(TestClipboard { image: Some(image), ..Default::default() });
        let pasted = call(&mut st, "paste", json!({})).unwrap();
        assert_eq!(box_of(&pasted), [-100.0, -100.0, 400.0, 300.0], "{pasted}");
        // The window's Place still shrinks it, as its preference says.
        st.place_file(std::path::Path::new(&big), None, true).unwrap();
        let s = st.active().unwrap().transform.as_ref().unwrap().params();
        assert!(close([s.x, s.y, s.width, s.height], box_of(&inside)), "{s:?}");
    }

    #[test]
    fn the_layers_query_tells_where_each_layer_holds_something_and_an_image_s_box() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 200, "height": 100 })).unwrap();
        let dir = scratch();
        let path = png_in(&dir, "strip.png", 40, 20);
        let strip = call(&mut st, "place", json!({ "path": path, "x": 10, "y": 20 })).unwrap()["layer"].clone();
        let empty = now(&mut st, "new_layer", json!({})).unwrap()["layer"].clone();
        let layers = now(&mut st, "layers", json!({})).unwrap();
        // Top first: the empty layer holds nothing; the placed image is its box; the
        // background covers the canvas.
        assert_eq!((layers[0]["layer"].clone(), layers[0]["bounds"].clone()), (empty.clone(), Value::Null));
        assert!(layers[0].get("box").is_none() && layers[2].get("box").is_none(), "{layers}");
        assert_eq!(layers[1]["layer"], strip);
        assert_eq!(layers[1]["bounds"], json!([10.0, 20.0, 40.0, 20.0]));
        let placed = json!({ "x": 10.0, "y": 20.0, "width": 40.0, "height": 20.0, "angle": 0.0, "mirrored": false });
        assert_eq!(layers[1]["box"], placed);
        assert_eq!(
            (layers[2]["kind"].clone(), layers[2]["bounds"].clone()),
            (json!("pixels"), json!([0.0, 0.0, 200.0, 100.0]))
        );
        // Turned a quarter about its middle (30, 30): its box's top-left corner is at its
        // top right, and its bounds stand upright; its box is the one the transform answered.
        let turned = now(&mut st, "transform", json!({ "layers": [strip], "angle": 90, "anchor": "center" })).unwrap();
        let layers = now(&mut st, "layers", json!({})).unwrap();
        let close =
            |v: &Value, want: &[f64]| want.iter().enumerate().all(|(i, w)| (v[i].as_f64().unwrap() - w).abs() < 1e-9);
        let b = &layers[1]["box"];
        let numbers = json!([b["x"], b["y"], b["width"], b["height"], b["angle"]]);
        assert!(close(&numbers, &[40.0, 10.0, 40.0, 20.0, 90.0]), "{b}");
        assert!(close(&layers[1]["bounds"], &[20.0, 10.0, 20.0, 40.0]), "{}", layers[1]["bounds"]);
        let t = &turned["box"];
        assert!(close(&json!([t["width"], t["height"], t["angle"]]), &[40.0, 20.0, 90.0]), "{turned}");
        // A group's bounds are round all inside it; it has no box of its own.
        now(&mut st, "group_layers", json!({ "layers": [strip, empty] })).unwrap();
        let layers = now(&mut st, "layers", json!({})).unwrap();
        assert_eq!(layers[0]["kind"], json!("group"));
        assert!(close(&layers[0]["bounds"], &[20.0, 10.0, 20.0, 40.0]) && layers[0].get("box").is_none(), "{layers}");
        // Counted from the canvas's corner wherever it is.
        now(&mut st, "resize_canvas", json!({ "left": 10, "top": 5 })).unwrap();
        let layers = now(&mut st, "layers", json!({})).unwrap();
        assert_eq!(layers[1]["bounds"], json!([10.0, 5.0, 200.0, 100.0]), "{layers}");
        assert!(close(&layers[0]["layers"][1]["bounds"], &[30.0, 15.0, 20.0, 40.0]), "{layers}");
    }

    #[test]
    fn a_paste_read_off_the_interface_thread_is_placed_with_no_window() {
        // As --headless and the editor --mcp starts run it: between frames, nothing else, and
        // with a message no one will ever dismiss.
        use crate::clipboard::{Pasted, TestClipboard};
        let mut st = AppState::new();
        st.windowless = true;
        now(&mut st, "new", json!({ "width": 50, "height": 50 })).unwrap();
        st.message(MessageKind::Warning, "Settings not loaded", "the file could not be read");
        let px = vec![opal_core::tile::pixel_from_f32([0.0, 1.0, 0.0, 1.0]); 4];
        let image = Pasted {
            width: 2,
            height: 2,
            image: RasterImage::from_pixels(2, 2, &px),
            from: None,
            resolution: None,
            warnings: Vec::new(),
        };
        st.clipboard = Box::new(TestClipboard { image: Some(image), slow: true, ..Default::default() });
        let Reply::Later(n) = st.call("paste", &args(json!({ "x": 1, "y": 2 })), &egui::Context::default()) else {
            panic!("answered at once")
        };
        for _ in 0..1000 {
            st.between_frames(false);
            if let Some((_, placed)) = st.answers().into_iter().find(|(m, _)| *m == n) {
                assert_eq!(
                    (placed.clone().unwrap()["box"]["x"].clone(), placed.unwrap()["box"]["y"].clone()),
                    (json!(1.0), json!(2.0))
                );
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("the paste was never placed");
    }

    #[test]
    fn an_image_opened_has_its_file_s_resolution() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        // A file that does not say has the preference's.
        now(&mut st, "set_preference", json!({ "key": "ui.default_resolution", "value": 96 })).unwrap();
        let dir = scratch();
        let plain = dir.path().join("no-ppi.png");
        image::RgbaImage::new(4, 4).save(&plain).unwrap();
        call(&mut st, "open", json!({ "path": plain.display().to_string() })).unwrap();
        assert_eq!(st.active().unwrap().doc().resolution, 96.0);
        now(&mut st, "close", json!({ "discard": true })).unwrap();
        now(&mut st, "new", json!({ "width": 30, "height": 20, "resolution": 240 })).unwrap();
        let path = dir.path().join("ppi.png");
        let doc = st.active().unwrap().doc().clone();
        opal_io::image_files::export(
            &doc,
            &path,
            &opal_io::image_files::ExportFormat::Png { sixteen_bit: false },
            None,
        )
        .unwrap();
        call(&mut st, "open", json!({ "path": path.display().to_string() })).unwrap();
        let docs = now(&mut st, "documents", json!({})).unwrap();
        assert_eq!(docs[1]["resolution"], json!(240.0), "{docs}");
        // Pixels that are not square: the resolution across, and a note that says so.
        use image::codecs::jpeg::{JpegEncoder, PixelDensity, PixelDensityUnit};
        let tall = dir.path().join("tall.jpg");
        let mut jpeg = Vec::new();
        let mut encoder = JpegEncoder::new_with_quality(&mut jpeg, 90);
        encoder.set_pixel_density(PixelDensity { density: (100, 200), unit: PixelDensityUnit::Inches });
        image::DynamicImage::ImageRgb8(image::RgbImage::new(8, 8)).write_with_encoder(encoder).unwrap();
        std::fs::write(&tall, jpeg).unwrap();
        let opened = call(&mut st, "open", json!({ "path": tall.display().to_string() })).unwrap();
        assert!(opened["notes"][0].as_str().is_some_and(|n| n.contains("not square")), "{opened}");
        assert_eq!(now(&mut st, "documents", json!({})).unwrap()[2]["resolution"], json!(100.0));
    }

    #[test]
    fn what_a_script_places_transforms_and_pastes_is_part_of_its_run() {
        use crate::clipboard::{Pasted, TestClipboard};
        let _turn = crate::background::testing::turn();
        let ctx = egui::Context::default();
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 100, "height": 100 })).unwrap();
        let dir = scratch();
        let path = png_in(&dir, "run.png", 10, 10);
        let states = st.active().unwrap().history.nodes().count();
        // Each call made in the run's group, as the server makes a script's.
        let call = |st: &mut AppState, name: &str, given: Value| st.call_from(&[7], true, name, &args(given), &ctx);
        let reply = call(&mut st, "place", json!({ "path": path, "x": 5 }));
        let placed = answered(&mut st, reply).expect("placed");
        let Reply::Now(Ok(_)) = call(&mut st, "transform", json!({ "layers": [placed["layer"]], "angle": 30 })) else {
            panic!("not transformed")
        };
        // A paste read off the interface thread, placed after its call has returned.
        let px = vec![opal_core::tile::pixel_from_f32([1.0; 4]); 4];
        let image = Pasted {
            width: 2,
            height: 2,
            image: RasterImage::from_pixels(2, 2, &px),
            from: None,
            resolution: None,
            warnings: Vec::new(),
        };
        st.clipboard = Box::new(TestClipboard { image: Some(image), slow: true, ..Default::default() });
        let Reply::Later(n) = call(&mut st, "paste", json!({})) else { panic!("answered at once") };
        later(&mut st, n).unwrap();
        st.group_ended(7, "Script: run", false);
        let d = st.active().unwrap();
        assert_eq!(d.history.undo_label(), Some("Script: run"));
        assert_eq!(d.history.nodes().count(), states + 1, "the run is not one state");
    }

    #[test]
    fn a_box_takes_the_numbers_given_and_keeps_its_proportions_for_the_rest() {
        let p = crate::transform::Params { x: 10.0, y: 20.0, width: 40.0, height: 20.0, angle: 0.0, mirrored: false };
        let corner = [100.0, 200.0];
        let applied = |b: BoxArgs| {
            let q = BoxArgs { from: corner, ..b }.applied(&p);
            (q.x, q.y, q.width, q.height)
        };
        assert_eq!(applied(BoxArgs::default()), (10.0, 20.0, 40.0, 20.0));
        assert_eq!(
            applied(BoxArgs { x: Some(5.0), width: Some(80.0), ..BoxArgs::default() }),
            (105.0, 20.0, 80.0, 40.0)
        );
        assert_eq!(applied(BoxArgs { height: Some(10.0), ..BoxArgs::default() }), (10.0, 20.0, 20.0, 10.0));
        let both = BoxArgs { x: Some(0.0), y: Some(0.0), width: Some(60.0), height: Some(60.0), ..BoxArgs::default() };
        assert_eq!(applied(both), (100.0, 200.0, 60.0, 60.0));
    }

    #[test]
    fn the_image_is_cropped_to_a_rectangle_given_in_any_unit() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 200, "height": 100, "resolution": 100 })).unwrap();
        let c = now(&mut st, "crop", json!({ "x": "0.5in", "width": "1in", "height": 50 })).unwrap();
        assert_eq!(c, json!({ "width": 100, "height": 50, "resolution": 100.0 }));
        let d = st.active().unwrap();
        assert_eq!((d.doc().canvas.x, d.doc().canvas.y), (50, 0));
        assert_eq!(d.history.undo_label(), Some("Crop"));
        // The same rectangle again: nothing to do, no state made.
        let before = st.active().unwrap().history.current();
        now(&mut st, "crop", json!({})).unwrap();
        assert_eq!(st.active().unwrap().history.current(), before, "an empty crop made a state");
        // Refused (a locked layer and a turn), the user's image stays the one shown.
        let other = now(&mut st, "new", json!({ "width": 10, "height": 10 })).unwrap()["document"].clone();
        let first = now(&mut st, "documents", json!({})).unwrap()[0]["document"].clone();
        let bg = now(&mut st, "layers", json!({ "document": first })).unwrap()[0]["layer"].clone();
        now(&mut st, "toggle_lock", json!({ "document": first, "layers": [bg], "locked": true })).unwrap();
        now(&mut st, "new_layer", json!({ "document": other })).unwrap();
        let refused = now(&mut st, "crop", json!({ "document": first, "angle": 10 })).unwrap_err();
        assert!(refused.contains("locked"), "{refused}");
        assert_eq!(st.active_doc.map(|d| d.0), other.as_u64(), "a refused crop left its image shown");
        now(&mut st, "toggle_lock", json!({ "document": first, "layers": [bg], "locked": false })).unwrap();
        let turned = now(
            &mut st,
            "crop",
            json!({ "document": first, "x": 10, "y": 10, "width": 20, "height": 20, "angle": 30 }),
        )
        .unwrap();
        assert_eq!((turned["width"].as_u64(), turned["height"].as_u64()), (Some(20), Some(20)));
        assert_eq!(st.active().unwrap().history.undo_label(), Some("Crop and straighten"));
        // By its center, with no place given: the canvas's center, so a centered crop.
        now(&mut st, "new", json!({ "width": 200, "height": 100 })).unwrap();
        now(&mut st, "crop", json!({ "width": 100, "height": 50, "anchor": "center" })).unwrap();
        let c = st.active().unwrap().doc().canvas;
        assert_eq!((c.x, c.y, c.width, c.height), (50, 25, 100, 50));
    }

    #[test]
    fn preferences_are_told_and_changed_but_not_those_of_scripting() {
        use crate::settings::Value as Set;
        let mut st = AppState::new();
        let prefs = now(&mut st, "preferences", json!({})).unwrap();
        let find = |key: &str| prefs.as_array().unwrap().iter().find(|p| p["key"] == key).unwrap().clone();
        let unit = find("ui.unit");
        assert_eq!((unit["value"].clone(), unit["kind"].clone()), (json!("px"), json!("choice")));
        assert!(unit["choices"].as_array().unwrap().contains(&json!("mm")));
        assert_eq!(find("scripting.python")["settable"], json!(false));
        assert_eq!(find("export.jpeg_quality")["max"], json!(100.0));
        now(&mut st, "set_preference", json!({ "key": "ui.unit", "value": "mm" })).unwrap();
        assert_eq!(st.unit(), Unit::Mm);
        // Those egui keeps take effect at once, as from the Preferences window.
        let ctx = egui::Context::default();
        let scaled = st.call("set_preference", &args(json!({ "key": "ui.scale", "value": 150 })), &ctx);
        assert!(matches!(scaled, Reply::Now(Ok(_))), "{scaled:?}");
        // (egui takes a new zoom at its next frame.)
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        assert_eq!(ctx.zoom_factor(), 1.5, "the interface size was not applied");
        now(&mut st, "set_preference", json!({ "key": "export.jpeg_quality", "value": 77 })).unwrap();
        assert_eq!(st.prefs.f64("export.jpeg_quality"), 77.0);
        now(&mut st, "set_preference", json!({ "key": "canvas.checker_a", "value": [10, 20, 30] })).unwrap();
        assert_eq!(st.prefs.get("canvas.checker_a"), Set::Color([10, 20, 30, 255]));
        let set = |st: &mut AppState, key: &str, value: Value| {
            now(st, "set_preference", json!({ "key": key, "value": value })).unwrap_err()
        };
        assert!(set(&mut st, "export.jpeg_quality", json!(500)).contains("a number from 1 to 100"));
        assert!(set(&mut st, "ui.unit", json!("furlongs")).contains("one of \"px\""));
        assert!(set(&mut st, "ui.tooltips", json!("yes")).contains("true or false"));
        assert!(set(&mut st, "canvas.checker_a", json!([1, 2, 300])).contains("0 to 255"));
        // Left out, a value goes back to its default.
        now(&mut st, "set_preference", json!({ "key": "ui.unit" })).unwrap();
        assert_eq!(st.unit(), Unit::Px);
        // What runs scripts, and who may connect, no script or assistant may change.
        let refused = set(&mut st, "scripting.python", json!("calc.exe"));
        assert!(refused.contains("Preferences window only"), "{refused}");
        assert_ne!(st.prefs.text("scripting.python"), "calc.exe");
        assert!(set(&mut st, "scripting.mcp_http", json!(true)).contains("Preferences window only"));
        let none = now(&mut st, "set_preference", json!({ "key": "no.such" })).unwrap_err();
        assert!(none.contains("no preference"), "{none}");
    }

    #[test]
    fn a_paste_is_placed_where_the_call_says_and_applied() {
        use crate::clipboard::{Pasted, TestClipboard};
        let ctx = egui::Context::default();
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 100, "height": 100 })).unwrap();
        let image = || {
            let px = vec![opal_core::tile::pixel_from_f32([1.0, 0.0, 0.0, 1.0]); 200];
            Pasted {
                width: 20,
                height: 10,
                image: RasterImage::from_pixels(20, 10, &px),
                from: None,
                resolution: None,
                warnings: Vec::new(),
            }
        };
        let clipboard = |slow| Box::new(TestClipboard { image: Some(image()), slow, ..Default::default() });
        let call = |st: &mut AppState, name: &str, given: Value| match st.call(name, &args(given), &ctx) {
            Reply::Later(n) => n,
            Reply::Now(r) => panic!("{name} answered at once: {r:?}"),
        };
        st.clipboard = clipboard(false);
        let n = call(&mut st, "paste", json!({ "x": 5, "y": 6, "width": 40 }));
        let placed = later(&mut st, n).unwrap();
        assert_eq!(placed["box"], json!({ "x": 5.0, "y": 6.0, "width": 40.0, "height": 20.0, "angle": 0.0 }));
        assert!(st.active().unwrap().transform.is_none(), "the box was left open");
        assert_eq!(st.active().unwrap().history.undo_label(), Some("Paste"));
        // Read off the interface thread, it is placed once read; asked for again before
        // then, the first is told it was replaced.
        st.clipboard = clipboard(true);
        let first = call(&mut st, "paste_in_place", json!({}));
        let second = call(&mut st, "paste_in_place", json!({ "angle": 45 }));
        assert!(later(&mut st, first).unwrap_err().contains("Another paste"));
        assert_eq!(later(&mut st, second).unwrap()["box"]["angle"], json!(45.0));
        // Nothing on the clipboard: the call is told so, no dialog is left, and the image
        // the user had stays shown, though the paste named another.
        let first = st.active_doc.unwrap().0;
        let second = now(&mut st, "new", json!({ "width": 10, "height": 10 })).unwrap()["document"].as_u64();
        st.clipboard = Box::new(TestClipboard::default());
        let empty = call(&mut st, "paste", json!({ "document": first }));
        assert!(later(&mut st, empty).unwrap_err().contains("holds no image"));
        assert!(st.messages.is_empty(), "{:?}", st.messages);
        assert_eq!(st.active_doc.map(|d| d.0), second, "a refused paste left its image shown");
        now(&mut st, "close", json!({ "discard": true })).unwrap();
        // With no image open, a paste is a new image.
        now(&mut st, "close", json!({ "discard": true })).unwrap();
        st.clipboard = clipboard(false);
        let anew = call(&mut st, "paste", json!({}));
        let made = later(&mut st, anew).unwrap();
        assert_eq!(made["document"].as_u64(), st.active_doc.map(|d| d.0));
        assert_eq!(st.active().unwrap().doc().canvas.width, 20);
        // A copy from an image at 300 ppi, pasted as a new image, is at 300 ppi too.
        now(&mut st, "resize_image", json!({ "resolution": 300 })).unwrap();
        let copied = call(&mut st, "copy_merged", json!({}));
        later(&mut st, copied).unwrap();
        now(&mut st, "close", json!({ "discard": true })).unwrap();
        let anew = call(&mut st, "paste", json!({}));
        later(&mut st, anew).unwrap();
        assert_eq!(st.active().unwrap().doc().resolution, 300.0, "the copy's resolution was lost");
    }

    /// The box of what a call answered: its position, width and height.
    fn box_of(v: &Value) -> [f64; 4] {
        ["x", "y", "width", "height"].map(|k| v["box"][k].as_f64().unwrap())
    }

    #[test]
    fn a_file_is_placed_at_its_print_size_unless_asked_otherwise() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        let dir = scratch();
        now(&mut st, "new", json!({ "width": 400, "height": 300, "resolution": 100 })).unwrap();
        // 90 pixels at 300 ppi are 0.3 in: 30 pixels at 100 ppi.
        let logo = jpeg_in(&dir, "logo.jpg", 90, 60, Some([300, 300]));
        let width = |v: Value| box_of(&v)[2];
        assert_eq!(width(call(&mut st, "place", json!({ "path": logo })).unwrap()), 30.0);
        assert_eq!(width(call(&mut st, "place", json!({ "path": logo, "print_size": false })).unwrap()), 90.0);
        // So too from the preference.
        now(&mut st, "set_preference", json!({ "key": "transform.place_print_size", "value": false })).unwrap();
        assert_eq!(width(call(&mut st, "place", json!({ "path": logo })).unwrap()), 90.0);
        // A file that does not say its resolution: pixel for pixel either way.
        let shot = jpeg_in(&dir, "shot.jpg", 90, 60, None);
        assert_eq!(width(call(&mut st, "place", json!({ "path": shot, "print_size": true })).unwrap()), 90.0);
        // Pixels that are not square: 200 × 100 at 200 ppi across and 100 down is an inch
        // each way, so 100 pixels each way here.
        let fax = jpeg_in(&dir, "fax.jpg", 200, 100, Some([200, 100]));
        let b = box_of(&call(&mut st, "place", json!({ "path": fax, "print_size": true })).unwrap());
        assert_eq!(b, [150.0, 100.0, 100.0, 100.0]);
        // The box switches between the two, about its center, and back.
        st.place_file(std::path::Path::new(&logo), None, true).unwrap();
        let d = st.active_mut().unwrap();
        let center = |d: &crate::doc::DocState| {
            let s = d.transform.as_ref().unwrap();
            (s.current.apply(s.frame.center()), s.params().width)
        };
        let (c0, w0) = center(d);
        d.toggle_print_size().unwrap();
        let (c1, w1) = center(d);
        assert!((w0, w1) == (30.0, 90.0) && (c0[0] - c1[0]).abs() < 1e-9 && (c0[1] - c1[1]).abs() < 1e-9);
        d.toggle_print_size().unwrap();
        assert_eq!(center(d).1, 30.0);
        d.cancel_transform();
        // A file at the image's own resolution has nothing to switch.
        let same = jpeg_in(&dir, "same.jpg", 90, 60, Some([100, 100]));
        st.place_file(std::path::Path::new(&same), None, true).unwrap();
        let d = st.active_mut().unwrap();
        assert!(d.toggle_print_size().is_err() && d.transform.as_ref().unwrap().params().width == 90.0);
        d.cancel_transform();
    }

    #[test]
    fn a_placed_file_s_switch_gives_what_placing_it_so_gives() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        let dir = scratch();
        now(&mut st, "new", json!({ "width": 400, "height": 300, "resolution": 200 })).unwrap();
        let place = |st: &mut AppState, path: &str, on: bool| {
            box_of(&call(st, "place", json!({ "path": path, "print_size": on })).unwrap())
        };
        // The canvas's pixels at half its resolution print twice its size: so a script's call
        // places them (centered on the canvas), and fitted inside it, as asked, exactly the
        // canvas.
        let half = jpeg_in(&dir, "half.jpg", 400, 300, Some([100, 100]));
        assert_eq!(place(&mut st, &half, true), [-200.0, -150.0, 800.0, 600.0]);
        let fitted = call(&mut st, "place", json!({ "path": half, "print_size": true, "fit": "shrink" })).unwrap();
        assert_eq!(box_of(&fitted), [0.0, 0.0, 400.0, 300.0]);
        // Larger than the canvas at its print size only: fitted to it there, its own size
        // pixel for pixel, and the switch gives each, either way. (The call commits its
        // box; this leaves it open.)
        let open = |st: &mut AppState, path: &str, on: bool| {
            st.place_file(std::path::Path::new(path), None, on).unwrap();
        };
        let cancel = |st: &mut AppState| st.active_mut().unwrap().cancel_transform();
        now(&mut st, "resize_image", json!({ "resolution": 100 })).unwrap();
        let wide = jpeg_in(&dir, "wide.jpg", 300, 200, Some([50, 50]));
        let width = |st: &AppState| st.active().unwrap().transform.as_ref().unwrap().params().width;
        for on in [true, false] {
            let [w0, w1] = if on { [400.0, 300.0] } else { [300.0, 400.0] };
            open(&mut st, &wide, on);
            assert!((width(&st) - w0).abs() < 1e-9, "placed at {} rather than {w0}", width(&st));
            st.active_mut().unwrap().toggle_print_size().unwrap();
            assert!((width(&st) - w1).abs() < 1e-9, "switched to {} rather than {w1}", width(&st));
            st.active_mut().unwrap().toggle_print_size().unwrap();
            assert!((width(&st) - w0).abs() < 1e-9, "switched back to {} rather than {w0}", width(&st));
            cancel(&mut st);
        }
        // Switched to its own pixels, upright, it is on whole pixels, as placing it so is:
        // 91 × 61 pixels at 300 ppi are 30.33 × 20.33 here, centered at (200, 150).
        let odd = jpeg_in(&dir, "odd.jpg", 91, 61, Some([300, 300]));
        open(&mut st, &odd, true);
        let d = st.active_mut().unwrap();
        d.toggle_print_size().unwrap();
        let m = d.transform.as_ref().unwrap().current;
        assert_eq!([m.a, m.b, m.c, m.d], [1.0, 0.0, 0.0, 1.0]);
        let whole = |v: f64, near: f64| v.fract() == 0.0 && (v - near).abs() <= 0.5;
        assert!(whole(m.e, 154.5) && whole(m.f, 119.5), "at ({}, {})", m.e, m.f);
        cancel(&mut st);
        // A resolution too far from the image's to scale by: pixel for pixel, and said.
        now(&mut st, "resize_image", json!({ "resolution": 0.01 })).unwrap();
        let fine = jpeg_in(&dir, "fine.jpg", 10, 10, Some([65000, 65000]));
        let v = call(&mut st, "place", json!({ "path": fine, "print_size": true })).unwrap();
        assert_eq!(box_of(&v)[2], 10.0);
        assert!(v["notes"].to_string().contains("too far from the image's"), "{v}");
        open(&mut st, &fine, true);
        let why = st.active_mut().unwrap().toggle_print_size().unwrap_err();
        assert!(why.contains("no print size to switch to"), "{why}");
        cancel(&mut st);
    }

    #[test]
    fn a_call_s_numbers_may_be_expressions_naming_the_image_and_the_box() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        // At 144 ppi (worked out first: the lengths are converted at it), 2 in by 1 in.
        now(&mut st, "new", json!({ "width": "2in", "height": "1in", "resolution": "72 * 2" })).unwrap();
        let c = st.active().unwrap().doc().canvas;
        assert_eq!((c.width, c.height, st.active().unwrap().doc().resolution), (288, 144, 144.0));
        let dir = scratch();
        let path = png_in(&dir, "logo.png", 40, 20);
        let logo = call(&mut st, "place", json!({ "path": path, "name": "Logo", "x": 10, "y": 20 })).unwrap();
        let logo = logo["layer"].clone();
        let bounds = |st: &AppState, layer: &Value| {
            let id = LayerId(layer.as_u64().unwrap());
            let b = st.active().unwrap().doc().layer(id).unwrap().bounds().unwrap();
            [b.x0, b.y0, b.x1, b.y1]
        };
        // Another layer's edge, a length in a unit, and a bare number in the call's unit.
        let given =
            json!({ "path": path, "x": "Logo.right + 0.25in", "y": "layer(\"Logo\").bottom + 1", "unit": "in" });
        let mark = call(&mut st, "place", given).unwrap()["layer"].clone();
        assert_eq!(bounds(&st, &mark), [86.0, 184.0, 126.0, 204.0]);
        // The box's own numbers, as it was: moved 1 in right, then half as wide (its
        // proportions kept), and turned.
        now(&mut st, "transform", json!({ "layers": [mark], "x": "x + 1in" })).unwrap();
        assert_eq!(bounds(&st, &mark), [230.0, 184.0, 270.0, 204.0]);
        let v = now(&mut st, "transform", json!({ "layers": [mark], "width": "width / 2", "angle": "90deg - 60" }))
            .unwrap();
        let (w, angle) = (v["box"]["width"].as_f64().unwrap(), v["box"]["angle"].as_f64().unwrap());
        assert!((w - 20.0).abs() < 1e-9 && (angle - 30.0).abs() < 1e-9, "{v}");
        // A crop's rectangle, the canvas less an inch.
        let c = now(&mut st, "crop", json!({ "width": "canvas.width - 1in", "height": "height" })).unwrap();
        assert_eq!((c["width"].as_u64(), c["height"].as_u64()), (Some(144), Some(144)), "{c}");
        // A whole number of pixels may be a length.
        let image = method("image").unwrap().params;
        let doc = st.active().unwrap().doc().clone();
        let scope = Scope { doc: Some(&doc), ppi: 144.0, unit: Unit::Px, origin: [0.0, 0.0], own: None };
        // (Rounded, not cut short.)
        let a = Args::check(image, &args(json!({ "max_side": "canvas.width / 4 + 0.6" }))).unwrap();
        assert_eq!(a.worked_out(image, &scope, &[], |_| true).unwrap().int("max_side"), 37);
        // What cannot be worked out says what, and where; nothing is done.
        let wrong = now(&mut st, "transform", json!({ "layers": [logo], "x": "Lgo.right" })).unwrap_err();
        assert!(wrong.contains("\"x\": There is no layer called “Lgo”") && wrong.contains("at \"Lgo\""), "{wrong}");
        assert!(st.active().unwrap().transform.is_none(), "the box was left open");
        let turned = now(&mut st, "transform", json!({ "layers": [logo], "angle": "400" })).unwrap_err();
        assert!(turned.contains("between -360 and 360, not 400, what \"400\" comes to"), "{turned}");
        let kind = now(&mut st, "transform", json!({ "layers": [logo], "x": "30deg" })).unwrap_err();
        assert!(kind.contains("an angle, not a length"), "{kind}");
        let unread = now(&mut st, "transform", json!({ "layers": [logo], "x": "1 +" })).unwrap_err();
        assert!(unread.contains("Something is missing at the end"), "{unread}");
    }

    /// A position given as a plain number counted from a layer (as the Align grid gives it,
    /// aligning with a layer) depends on where that layer is: kept, and followed by
    /// Re-apply. One counted from the canvas is not kept (centering on the canvas is a
    /// one-off).
    #[test]
    fn a_plain_position_counted_from_a_layer_is_placed_so_again_but_not_one_from_the_canvas() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 200, "height": 100, "resolution": 100 })).unwrap();
        let dir = scratch();
        let path = png_in(&dir, "counted.png", 10, 10);
        let id = |v: &Value| LayerId(v["layer"].as_u64().unwrap());
        let logo = id(&call(&mut st, "place", json!({ "path": path, "name": "Logo", "x": 20, "y": 30 })).unwrap());
        let placed = |st: &AppState, l: LayerId| st.active().unwrap().doc().layer(l).unwrap().placed.clone();
        let center = |st: &AppState, l: LayerId| {
            let b = st.active().unwrap().doc().layer(l).unwrap().bounds().unwrap();
            ((b.x0 + b.x1) / 2.0, (b.y0 + b.y1) / 2.0)
        };
        // Centered on the logo: its center 0, 0 from the logo's.
        let on_logo =
            json!({ "path": path, "x": 0, "y": 0, "anchor": "center", "from_layer": logo.0, "from_anchor": "center" });
        let mark = id(&call(&mut st, "place", on_logo).unwrap());
        assert_eq!(center(&st, mark), (25.0, 35.0));
        let p = placed(&st, mark).expect("a position counted from a layer was not kept");
        let numbers: Vec<_> =
            p.numbers.iter().map(|n| (n.number, n.expr.as_str(), n.from_layer, n.from_anchor)).collect();
        assert_eq!(numbers, [(BoxNumber::X, "0", Some(logo), 4), (BoxNumber::Y, "0", Some(logo), 4)]);
        // The logo moved: Re-apply centers the mark on it again.
        now(&mut st, "transform", json!({ "layers": [logo.0], "x": 100, "y": 50 })).unwrap();
        now(&mut st, "reapply_placement", json!({ "layer": mark.0 })).unwrap();
        assert_eq!(center(&st, mark), (105.0, 55.0), "Re-apply did not follow the logo");
        // Centered on the canvas the same way: nothing kept.
        let on_canvas = json!({ "path": path, "x": 0, "y": 0, "anchor": "center", "from_anchor": "center" });
        let middle = id(&call(&mut st, "place", on_canvas).unwrap());
        assert_eq!(center(&st, middle), (100.0, 50.0));
        assert_eq!(placed(&st, middle), None, "a position counted from the canvas was kept");
        // In another unit: 0.1 in (10 px at 100 ppi) right of the logo's top-right corner,
        // (110, 50), kept in pixels.
        let inches =
            json!({ "path": path, "x": 0.1, "y": 0, "unit": "in", "from_layer": logo.0, "from_anchor": "top-right" });
        let beside = id(&call(&mut st, "place", inches).unwrap());
        let corner = |st: &AppState, l: LayerId| {
            let b = st.active().unwrap().doc().layer(l).unwrap().bounds().unwrap();
            (b.x0, b.y0)
        };
        assert_eq!(corner(&st, beside), (120.0, 50.0), "not 0.1 in from the logo");
        now(&mut st, "transform", json!({ "layers": [logo.0], "x": 30, "y": 20 })).unwrap();
        now(&mut st, "reapply_placement", json!({ "layer": beside.0 })).unwrap();
        assert_eq!(corner(&st, beside), (50.0, 20.0), "Re-apply did not keep it 0.1 in from the logo");
    }

    #[test]
    fn a_layer_placed_by_expressions_naming_the_image_is_placed_so_again() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 200, "height": 100, "resolution": 100 })).unwrap();
        let dir = scratch();
        let path = png_in(&dir, "piece.png", 10, 10);
        let id = |v: &Value| LayerId(v["layer"].as_u64().unwrap());
        let logo = id(&call(&mut st, "place", json!({ "path": path, "name": "Logo", "x": 20, "y": 30 })).unwrap());
        let placed = |st: &AppState, l: LayerId| st.active().unwrap().doc().layer(l).unwrap().placed.clone();
        let left = |st: &AppState, l: LayerId| st.active().unwrap().doc().layer(l).unwrap().bounds().unwrap().x0;
        // x names another layer, so it is kept, the layer by id; y is a length alone, which
        // working out again would not change.
        let mark = id(&call(&mut st, "place", json!({ "path": path, "x": "Logo.right + 5", "y": "0.1in" })).unwrap());
        let p = placed(&st, mark).expect("its placement was not kept");
        assert_eq!((p.layers.clone(), p.numbers.len()), (vec![mark], 1));
        assert_eq!(
            (p.numbers[0].number, p.numbers[0].expr.clone()),
            (BoxNumber::X, format!("layer({}).right + 5", logo.0))
        );
        // The logo moved, Re-apply follows it, as one history state.
        now(&mut st, "transform", json!({ "layers": [logo.0], "x": 50 })).unwrap();
        let states = st.active().unwrap().history.nodes().count();
        now(&mut st, "reapply_placement", json!({ "layer": mark.0 })).unwrap();
        assert_eq!(left(&st, mark), 65.0);
        assert_eq!(st.active().unwrap().history.nodes().count(), states + 1);
        assert_eq!(placed(&st, mark), Some(p.clone()), "re-applied, it is kept as it was");
        // A side given with the other, not in proportion with it: re-applied, the other
        // stays as it is.
        let wide =
            id(&call(&mut st, "place", json!({ "path": path, "width": "Logo.width * 2", "height": 7 })).unwrap());
        now(&mut st, "transform", json!({ "layers": [logo.0], "width": 20 })).unwrap();
        now(&mut st, "reapply_placement", json!({ "layer": wide.0 })).unwrap();
        let b = st.active().unwrap().doc().layer(wide).unwrap().bounds().unwrap();
        assert_eq!((b.width(), b.height()), (40.0, 7.0));
        now(&mut st, "transform", json!({ "layers": [logo.0], "width": 10 })).unwrap();
        // Renamed, the logo is still the layer it names, shown by its new name.
        now(&mut st, "rename", json!({ "layer": logo.0, "name": "Brand mark" })).unwrap();
        now(&mut st, "transform", json!({ "layers": [logo.0], "x": 0 })).unwrap();
        now(&mut st, "reapply_placement", json!({ "layer": mark.0 })).unwrap();
        assert_eq!(left(&st, mark), 15.0);
        let doc = st.active().unwrap().doc().clone();
        let shown = Expr::parse(&p.numbers[0].expr).unwrap().text(&|l| doc.layer(l).map(|l| l.name.clone()));
        assert_eq!(shown, "layer(\"Brand mark\").right + 5");
        // Saved and opened again, it is kept.
        let file = dir.path().join("placed.opal");
        call(&mut st, "save_as", json!({ "path": file.display().to_string() })).unwrap();
        call(&mut st, "close", json!({})).unwrap();
        call(&mut st, "open", json!({ "path": file.display().to_string() })).unwrap();
        assert_eq!(placed(&st, mark), Some(p.clone()), "the placement was not saved");
        // A copy has not been placed.
        let copied = now(&mut st, "duplicate", json!({ "layers": [mark.0] })).unwrap();
        let copy = LayerId(copied["layers"][0].as_u64().unwrap());
        assert_ne!(copy, mark);
        assert_eq!(placed(&st, copy), None, "a copy kept a placement");
        // Placed by the box again, by numbers that name the box itself or nothing of the
        // image, it has no placement to re-apply.
        now(&mut st, "transform", json!({ "layers": [mark.0], "x": "x + 1" })).unwrap();
        assert_eq!(placed(&st, mark), None, "the box named itself, so working it out again would move it again");
        let refused = now(&mut st, "reapply_placement", json!({ "layer": mark.0 })).unwrap_err();
        assert!(refused.contains("not placed by expressions"), "{refused}");
        // The layer it names gone, Re-apply says so, and leaves it as it was.
        now(&mut st, "transform", json!({ "layers": [mark.0], "x": "Brand mark.right" })).unwrap_err();
        now(&mut st, "transform", json!({ "layers": [mark.0], "x": "layer(\"Brand mark\").right" })).unwrap();
        now(&mut st, "delete_layer", json!({ "layers": [logo.0] })).unwrap();
        let before = left(&st, mark);
        // (From the ribbon, with another layer selected: the selection is put back.)
        let sampling = crate::prefs::sampling(&st.prefs, "transform");
        let d = st.active_mut().unwrap();
        d.select_only(copy);
        d.make_active(copy);
        let gone = d.reapply_placement(mark, sampling).unwrap_err();
        assert!(gone.contains("names a layer that is no longer in the image"), "{gone}");
        let d = st.active().unwrap();
        assert!(d.transform.is_none() && left(&st, mark) == before);
        assert!(d.is_selected(copy) && !d.is_selected(mark), "the selection was not put back");
    }

    #[test]
    fn a_placement_keeps_only_what_working_out_again_would_not_move_by_itself() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 200, "height": 100, "resolution": 100 })).unwrap();
        let dir = scratch();
        let path = png_in(&dir, "piece.png", 10, 10);
        let id = |v: &Value| LayerId(v["layer"].as_u64().unwrap());
        let logo = id(&call(&mut st, "place", json!({ "path": path, "name": "Logo", "x": 20, "y": 30 })).unwrap());
        let placed = |st: &AppState, l: LayerId| st.active().unwrap().doc().layer(l).unwrap().placed.clone();
        // Naming the layer it moves, or counting from it, it would move again each time.
        now(&mut st, "transform", json!({ "layers": [logo.0], "x": "Logo.left + 10" })).unwrap();
        assert_eq!(placed(&st, logo), None, "it named the layer it moved");
        let from_itself = json!({ "layers": [logo.0], "x": "canvas.width - 100", "from_layer": logo.0 });
        now(&mut st, "transform", from_itself).unwrap();
        assert_eq!(placed(&st, logo), None, "it counted from the layer it moved");
        // Fitted inside a rectangle, its sides are the rectangle's, not the box's (though
        // its height comes out the rectangle's too).
        let given = json!({ "path": path, "width": "Logo.width * 3", "height": "Logo.height", "fit": "inside" });
        let fitted = id(&call(&mut st, "place", given).unwrap());
        assert_eq!(placed(&st, fitted), None, "a rectangle's sides were kept as the box's");
        // An angle past half a turn is the same angle, and kept.
        let turned =
            id(&call(&mut st, "place", json!({ "path": path, "angle": "180 + atan2(Logo.height, Logo.width)" }))
                .unwrap());
        let p = placed(&st, turned).expect("the angle was not kept");
        assert_eq!(p.numbers.iter().map(|n| n.number).collect::<Vec<_>>(), vec![BoxNumber::Angle]);
        // Only drawn another way where it is, it keeps its placement.
        let sampling = crate::prefs::sampling(&st.prefs, "transform");
        let d = st.active_mut().unwrap();
        d.select_only(turned);
        d.make_active(turned);
        assert!(d.begin_transform(sampling));
        d.set_box_sampling(opal_core::resample::Sampling { method: opal_core::resample::Method::Nearest, ..sampling });
        d.commit_pending();
        assert_eq!(placed(&st, turned), Some(p), "drawing it another way lost its placement");
        // Given what leaves it where it is, the box is kept as given all the same.
        let mark = id(&call(&mut st, "place", json!({ "path": path, "x": 5 })).unwrap());
        let left = |st: &AppState, l: LayerId| st.active().unwrap().doc().layer(l).unwrap().bounds().unwrap().x0;
        let there = format!("Logo.left - {}", left(&st, logo) - left(&st, mark));
        now(&mut st, "transform", json!({ "layers": [mark.0], "x": there })).unwrap();
        assert_eq!(left(&st, mark), 5.0);
        assert!(placed(&st, mark).is_some(), "a placement that moved nothing was dropped");
        // Placed together, they are re-applied together, or not at all: not one of them
        // again by itself once the other has been placed otherwise, and none if one is locked.
        let other = id(&call(&mut st, "place", json!({ "path": path, "x": 100 })).unwrap());
        now(&mut st, "transform", json!({ "layers": [mark.0, other.0], "x": "Logo.right" })).unwrap();
        assert_eq!(placed(&st, mark).unwrap().layers.len(), 2);
        // Open on one of them, the box is not what they were placed as.
        let sampling = crate::prefs::sampling(&st.prefs, "transform");
        let d = st.active_mut().unwrap();
        d.select_only(mark);
        d.make_active(mark);
        assert!(d.begin_transform(sampling));
        assert!(d.box_placement().is_none(), "one of two placed together was offered their placement");
        d.cancel_transform();
        now(&mut st, "toggle_lock", json!({ "layers": [other.0], "locked": true })).unwrap();
        let locked = now(&mut st, "reapply_placement", json!({ "layer": mark.0 })).unwrap_err();
        assert!(locked.contains("is locked"), "{locked}");
        now(&mut st, "toggle_lock", json!({ "layers": [other.0], "locked": false })).unwrap();
        now(&mut st, "transform", json!({ "layers": [other.0], "x": 150 })).unwrap();
        let apart = now(&mut st, "reapply_placement", json!({ "layer": mark.0 })).unwrap_err();
        assert!(apart.contains("placed again since"), "{apart}");
        // A group transformed keeps its placement itself.
        let grouped = now(&mut st, "group_layers", json!({ "layers": [mark.0, other.0] })).unwrap();
        let group = LayerId(grouped["active"].as_u64().unwrap());
        assert!(st.active().unwrap().doc().layer(group).unwrap().is_group());
        now(&mut st, "transform", json!({ "layers": [group.0], "x": "Logo.right" })).unwrap();
        assert!(placed(&st, group).is_some(), "the group has no placement of its own");
        now(&mut st, "transform", json!({ "layers": [logo.0], "x": 0 })).unwrap();
        now(&mut st, "reapply_placement", json!({ "layer": group.0 })).unwrap();
        let b = st.active().unwrap().doc().layer(group).unwrap().bounds().unwrap();
        assert_eq!(b.x0, 10.0, "the group was not placed so again");
    }

    #[test]
    fn re_applying_every_placement_follows_what_each_is_placed_by_and_leaves_loops() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 400, "height": 100, "resolution": 100 })).unwrap();
        let dir = scratch();
        let path = png_in(&dir, "piece.png", 10, 10);
        let id = |v: &Value| LayerId(v["layer"].as_u64().unwrap());
        let place = |st: &mut AppState, name: &str, x: &str| {
            id(&call(st, "place", json!({ "path": path, "name": name, "x": x })).unwrap())
        };
        let left = |st: &AppState, l: LayerId| st.active().unwrap().doc().layer(l).unwrap().bounds().unwrap().x0;
        // A chain: B is placed by A, and C by B; C lies below B, so found first.
        let a = place(&mut st, "A", "0");
        let b = place(&mut st, "B", "A.right + 5");
        let c = place(&mut st, "C", "B.right + 5");
        now(&mut st, "move_down", json!({ "layer": c.0 })).unwrap();
        // A loop: E placed by D, then D by E; and F placed by D.
        let d = place(&mut st, "D", "200");
        let e = place(&mut st, "E", "D.right + 5");
        now(&mut st, "transform", json!({ "layers": [d.0], "x": "E.right + 5" })).unwrap();
        let f = place(&mut st, "F", "D.right + 20");
        now(&mut st, "transform", json!({ "layers": [a.0], "x": 100 })).unwrap();
        now(&mut st, "transform", json!({ "layers": [d.0], "x": 300 })).unwrap();
        // (D placed again by a number, the loop is gone: placed by E alone, then D, again.)
        now(&mut st, "transform", json!({ "layers": [d.0], "x": "E.right + 5" })).unwrap();
        let (d_at, e_at) = (left(&st, d), left(&st, e));
        let states = st.active().unwrap().history.nodes().count();
        let v = now(&mut st, "reapply_all_placements", json!({})).unwrap();
        // B after A, C after B, as one history state.
        assert_eq!([left(&st, b), left(&st, c)], [115.0, 130.0], "not placed in the order they depend on");
        assert_eq!(st.active().unwrap().history.nodes().count(), states + 1);
        // D and E left as they were, and said; F placed by D as D is.
        assert_eq!([left(&st, d), left(&st, e)], [d_at, e_at], "a loop was re-applied");
        assert_eq!(left(&st, f), d_at + 10.0 + 20.0);
        let said = v["notes"].to_string();
        assert!(said.contains("placed relative to one another"), "{said}");
        assert!(said.contains("3 placements re-applied") && said.contains("2 were not"), "{said}");
        // A layer placed in a group that is placed too: placing either moves the other, a
        // loop of its own kind.
        let title = place(&mut st, "Title", "0");
        let logo = place(&mut st, "Logo", "Title.right + 5");
        now(&mut st, "group_layers", json!({ "layers": [logo.0] })).unwrap();
        let card = st.active().unwrap().active_layer().unwrap();
        now(&mut st, "transform", json!({ "layers": [card.0], "x": "canvas.width / 2" })).unwrap();
        now(&mut st, "transform", json!({ "layers": [title.0], "x": 50 })).unwrap();
        let (logo_at, card_at) = (left(&st, logo), left(&st, card));
        let v = now(&mut st, "reapply_all_placements", json!({})).unwrap();
        assert_eq!(
            [left(&st, logo), left(&st, card)],
            [logo_at, card_at],
            "a layer and the group it is in were re-applied"
        );
        assert!(v["notes"].to_string().contains("one holds the other"), "{v}");
        // A placement naming a layer since put into what it places would move it again:
        // refused, not re-applied.
        let pic = place(&mut st, "Pic", "0");
        let row = place(&mut st, "Row", "Pic.right + 10");
        let grouped = now(&mut st, "group_layers", json!({ "layers": [row.0] })).unwrap();
        let group = LayerId(grouped["active"].as_u64().unwrap());
        now(&mut st, "transform", json!({ "layers": [group.0], "x": "Pic.right + 10" })).unwrap();
        let d = st.active_mut().unwrap();
        d.apply("Move", |doc, _| doc.move_layer(pic, opal_core::document::Position { parent: Some(group), index: 0 }))
            .unwrap();
        let refused = now(&mut st, "reapply_placement", json!({ "layer": group.0 })).unwrap_err();
        assert!(refused.contains("moves with it now"), "{refused}");
        // With nothing selected, nothing is selected after.
        let sampling = crate::prefs::sampling(&st.prefs, "transform");
        let d = st.active_mut().unwrap();
        d.set_layer_selection_state((None, std::collections::HashSet::new()));
        d.reapply_all_placements(sampling);
        assert_eq!(
            d.layer_selection_state(),
            (None, std::collections::HashSet::new()),
            "the selection was not left as it was"
        );
    }

    #[test]
    fn a_box_is_put_a_length_from_a_point_of_another_layer() {
        let _turn = crate::background::testing::turn();
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 200, "height": 100, "resolution": 100 })).unwrap();
        let dir = scratch();
        let path = png_in(&dir, "mark.png", 10, 10);
        let mark = call(&mut st, "place", json!({ "path": path, "x": 50, "y": 20 })).unwrap()["layer"].clone();
        let bounds = |st: &AppState, layer: &Value| {
            let id = LayerId(layer.as_u64().unwrap());
            let b = st.active().unwrap().doc().layer(id).unwrap().bounds().unwrap();
            (b.x0, b.y0, b.x1, b.y1)
        };
        // Its top-left corner 0.05 in (5 px) right of the mark's bottom-right corner.
        let given = json!({ "path": path, "x": "0.05in", "y": 0, "from_layer": mark, "from_anchor": "bottom-right" });
        let next = call(&mut st, "place", given).unwrap();
        assert_eq!((next["box"]["x"].clone(), next["box"]["y"].clone()), (json!(5.0), json!(0.0)), "{next}");
        let layer = next["layer"].clone();
        assert_eq!(bounds(&st, &layer), (65.0, 30.0, 75.0, 40.0));
        // Its center on the canvas's, by numbers from the canvas's center.
        let centered = json!({ "layers": [layer], "x": 0, "y": 0, "anchor": "center", "from_anchor": "center" });
        now(&mut st, "transform", centered).unwrap();
        assert_eq!(bounds(&st, &layer), (95.0, 45.0, 105.0, 55.0));
        // Cropped to the mark, by numbers from it.
        let crop = json!({ "from_layer": mark, "x": -1, "y": -1, "width": 12, "height": 12 });
        let c = now(&mut st, "crop", crop).unwrap();
        assert_eq!((c["width"].as_u64(), c["height"].as_u64()), (Some(12), Some(12)));
        let canvas = st.active().unwrap().doc().canvas;
        assert_eq!((canvas.x, canvas.y), (49, 19));
        // A paste read later counts from where the layer was when it was asked for, though
        // the layer has moved since.
        use crate::clipboard::{Pasted, TestClipboard};
        let px = vec![opal_core::tile::pixel_from_f32([1.0; 4]); 4];
        let image = Pasted {
            width: 2,
            height: 2,
            image: RasterImage::from_pixels(2, 2, &px),
            from: None,
            resolution: None,
            warnings: Vec::new(),
        };
        st.clipboard = Box::new(TestClipboard { image: Some(image), slow: true, ..Default::default() });
        let ctx = egui::Context::default();
        let asked = json!({ "from_layer": mark, "x": 0, "y": 0 });
        let Reply::Later(n) = st.call("paste", &args(asked), &ctx) else { panic!("answered at once") };
        now(&mut st, "transform", json!({ "layers": [mark], "x": 150 })).unwrap();
        let pasted = later(&mut st, n).unwrap()["layer"].clone();
        let (x0, y0, _, _) = bounds(&st, &pasted);
        let canvas = st.active().unwrap().doc().canvas;
        assert_eq!((x0 - canvas.x as f64, y0 - canvas.y as f64), (1.0, 1.0), "not from where the mark was");
        // A layer that is not there, or holds nothing, is nothing to count from.
        let none = call(&mut st, "place", json!({ "path": path, "from_layer": 999 })).unwrap_err();
        assert!(none.contains("no layer 999"), "{none}");
        let empty = now(&mut st, "new_layer", json!({})).unwrap()["layer"].clone();
        let nothing = call(&mut st, "place", json!({ "path": path, "from_layer": empty })).unwrap_err();
        assert!(nothing.contains("holds nothing"), "{nothing}");
        assert!(st.active().unwrap().transform.is_none(), "a refused box was left open");
    }

    #[test]
    fn a_place_refused_once_read_leaves_the_user_where_they_went_meanwhile() {
        let mut st = AppState::new();
        for _ in 0..3 {
            now(&mut st, "new", json!({ "width": 40, "height": 20 })).unwrap();
        }
        let [a, b, c] = [st.docs[0].id, st.docs[1].id, st.docs[2].id];
        st.show_doc(a);
        // Held by a dialog while the user goes to another image.
        st.rotate_by = Some(crate::image_ops::RotateBy { degrees: 30.0, grow: true });
        let missing = missing_file();
        let reply = st.call("place", &args(json!({ "document": b.0, "path": missing })), &egui::Context::default());
        st.show_doc(c);
        st.rotate_by = None;
        assert!(answered(&mut st, reply).is_err());
        assert_eq!(st.active_doc, Some(c), "taken back from where the user went");
    }

    #[test]
    fn a_notification_s_layers_and_place_tell_the_user_what_reading_said() {
        let mut st = AppState::new();
        let ctx = egui::Context::default();
        now(&mut st, "new", json!({ "width": 40, "height": 20 })).unwrap();
        let dir = scratch();
        let file = |name: &str| dir.path().join(name);
        let (good, missing) = (png_at(file("good.png"), 10, 10), file("missing.png"));
        let params = args(json!({ "paths": [good, missing] }));
        let reply = st.call_from(&[], false, "open_as_layers", &params, &ctx);
        answered(&mut st, reply).unwrap();
        assert!(st.messages.iter().any(|m| m.body.contains("Left out")), "{:?}", st.messages);
        // Place: a color profile other than sRGB.
        st.messages.clear();
        use image::ImageEncoder;
        let wide = file("wide-gamut.jpg");
        let mut jpeg = Vec::new();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90);
        encoder.set_icc_profile(b"Display P3, as a profile would name it".to_vec()).unwrap();
        image::DynamicImage::ImageRgb8(image::RgbImage::new(8, 8)).write_with_encoder(encoder).unwrap();
        std::fs::write(&wide, jpeg).unwrap();
        let reply = st.call_from(&[], false, "place", &args(json!({ "path": wide })), &ctx);
        answered(&mut st, reply).unwrap();
        assert!(st.messages.iter().any(|m| m.body.contains("color profile")), "{:?}", st.messages);
    }

    #[test]
    fn a_place_refused_once_read_keeps_the_layers_chosen_meanwhile() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 40, "height": 20 })).unwrap();
        now(&mut st, "new", json!({ "width": 40, "height": 20 })).unwrap();
        now(&mut st, "new_layer", json!({ "name": "Upper" })).unwrap();
        let (a, b) = (st.docs[0].id, st.docs[1].id);
        let lower = st.docs[1].doc().layers[0].id;
        st.show_doc(a);
        st.rotate_by = Some(crate::image_ops::RotateBy { degrees: 30.0, grow: true });
        let missing = missing_file();
        let reply = st.call("place", &args(json!({ "document": b.0, "path": missing })), &egui::Context::default());
        // The user, still on b, chooses its lower layer while the file is read.
        st.doc_mut(b).unwrap().select_only(lower);
        st.rotate_by = None;
        assert!(answered(&mut st, reply).is_err());
        assert_eq!(st.active_doc, Some(a), "not put back on the image the user was on");
        assert_eq!(st.doc(b).unwrap().active_layer(), Some(lower), "the layer chosen meanwhile undone");
    }

    #[test]
    fn scripts_trim_by_a_corner_s_colour_and_reveal_all() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 300, "height": 200 })).unwrap();
        // A grey block from (100, 70), 100 by 60, on a layer of its own.
        st.active_mut()
            .unwrap()
            .apply("Paint", |doc, ids| {
                let mut block = opal_core::raster::RasterImage::new();
                for y in 70..130 {
                    for x in 100..200 {
                        block.set_pixel(x, y, opal_core::tile::pixel_from_f32([0.2, 0.2, 0.2, 1.0]));
                    }
                }
                let layer = opal_core::document::Layer::new_raster(ids.layer(), ids.object(), "block", block);
                doc.insert(opal_core::document::Position { parent: None, index: 1 }, layer)?;
                Ok::<(), opal_core::document::TreeError>(())
            })
            .unwrap();
        let trimmed =
            call(&mut st, "trim", json!({ "based_on": "top_left", "tolerance": 3, "bottom": false })).unwrap();
        assert_eq!((trimmed["width"].clone(), trimmed["height"].clone()), (json!(100), json!(130)), "{trimmed}");
        let c = st.active().unwrap().doc().canvas;
        assert_eq!((c.x, c.y), (100, 70));
        // Nothing to trim (no transparent border, all opaque): no failure, but said; no state.
        let states = st.active().unwrap().history.nodes().count();
        let same = call(&mut st, "trim", json!({})).unwrap();
        assert!(same["notes"].to_string().contains(crate::image_ops::NO_BORDER), "{same}");
        assert_eq!(st.active().unwrap().history.nodes().count(), states);
        let revealed = call(&mut st, "reveal_all", json!({})).unwrap();
        assert_eq!((revealed["width"].clone(), revealed["height"].clone()), (json!(300), json!(200)), "{revealed}");
        // An image that is all border is refused, and said why.
        now(&mut st, "new", json!({ "width": 30, "height": 20 })).unwrap();
        let why = call(&mut st, "trim", json!({ "based_on": "top_left" })).unwrap_err();
        assert!(why.contains("all border"), "{why}");
    }

    #[test]
    fn scripts_defringe_and_remove_mattes_from_the_layers_they_name() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 40, "height": 30 })).unwrap();
        let empty = now(&mut st, "new_layer", json!({ "name": "Empty" })).unwrap()["layer"].as_u64().unwrap();
        let why = call(&mut st, "defringe", json!({ "layers": [empty] })).unwrap_err();
        assert!(why.contains("no pixels"), "{why}");
        // The background: a block whose outer two pixels are red, blue within.
        let layer = st.active().unwrap().doc().layers[0].id;
        st.active_mut()
            .unwrap()
            .apply("Block", |doc, _| {
                let l = doc.layer_mut(layer).ok_or(opal_core::document::TreeError::NoSuchLayer(layer))?;
                let mut block = opal_core::raster::RasterImage::new();
                for y in 5..25 {
                    for x in 5..35 {
                        let edge = (x - 5).min(y - 5).min(34 - x).min(24 - y) < 2;
                        let c = if edge { [1.0, 0.0, 0.0, 1.0] } else { [0.0, 0.0, 1.0, 1.0] };
                        block.set_pixel(x, y, opal_core::tile::pixel_from_f32(c));
                    }
                }
                if let opal_core::document::LayerContent::Objects(o) = &mut l.content {
                    o[0].kind = opal_core::document::ObjectKind::Pixels(opal_core::document::PixelObject {
                        image: std::sync::Arc::new(block),
                        offset: [0, 0],
                    });
                }
                Ok::<(), opal_core::document::TreeError>(())
            })
            .unwrap();
        let layer = layer.0;
        let before = st.active().unwrap().history.nodes().count();
        call(&mut st, "defringe", json!({ "layers": [layer], "width": 2 })).unwrap();
        // Two pixels in, blue now.
        let l = st.active().unwrap().doc().layers[0].all_objects();
        let opal_core::document::ObjectKind::Pixels(p) = &l[0].kind else { panic!("pixels") };
        assert!(p.image.pixel(20, 6)[0].to_f32() < 1e-3, "not defringed two pixels in");
        // (Opaque: neither matte changes anything, and neither makes a state.)
        call(&mut st, "remove_black_matte", json!({ "layers": [layer] })).unwrap();
        call(&mut st, "remove_white_matte", json!({ "layers": [layer] })).unwrap();
        let d = st.active().unwrap();
        assert_eq!(d.history.nodes().count(), before + 1);
        assert_eq!(d.history.undo_label(), Some("Defringe"));
        assert!(call(&mut st, "defringe", json!({ "width": 0 })).is_err(), "a width of nought taken");
    }

    #[test]
    fn scripts_measure_read_what_is_measured_and_straighten_by_it() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 400, "height": 300 })).unwrap();
        assert_eq!(now(&mut st, "measurement", json!({})).unwrap(), Value::Null);
        let why = call(&mut st, "straighten", json!({})).unwrap_err();
        assert!(why.starts_with("Straighten: ") && why.contains("Measure a line first"), "{why}");
        // A line rising a tenth of its run, from the canvas's corner.
        let m = now(&mut st, "measure", json!({ "points": [[0, 120], [200, 100]] })).unwrap();
        let t = (0.1_f64).atan().to_degrees();
        assert_eq!(
            (m["start"].clone(), m["end"].clone(), m["width"].clone()),
            (json!([0.0, 120.0]), json!([200.0, 100.0]), json!(200.0))
        );
        assert!(
            (m["angle"].as_f64().unwrap() - t).abs() < 1e-9 && (m["straightening"].as_f64().unwrap() - t).abs() < 1e-9
        );
        assert!(m.get("between").is_none());
        // Straightened, the canvas grown to hold it all: the line level, measured as it is now.
        let canvas = call(&mut st, "straighten", json!({ "crop": false })).unwrap();
        let (s, c) = t.to_radians().sin_cos();
        assert_eq!(canvas["width"].as_f64(), Some((400.0 * c + 300.0 * s).ceil()));
        let level = now(&mut st, "measurement", json!({})).unwrap();
        assert!(level["angle"].as_f64().unwrap().abs() < 1e-9, "{level}");
        assert!(call(&mut st, "straighten", json!({})).unwrap_err().contains("level (or plumb) already"));
        // A protractor: the angle between its arms.
        let p = now(&mut st, "measure", json!({ "points": [[100, 100], [200, 100], [100, 0]] })).unwrap();
        assert_eq!((p["arm"].clone(), p["between"].clone()), (json!([100.0, 0.0]), json!(90.0)));
        // Four points, or a line of no length: refused, the measure as it was.
        assert!(now(&mut st, "measure", json!({ "points": [[0, 0], [1, 1], [2, 2], [3, 3]] })).is_err());
        assert!(now(&mut st, "measure", json!({ "points": [[5, 5], [5, 5]] })).is_err());
        assert_eq!(now(&mut st, "measurement", json!({})).unwrap()["arm"], json!([100.0, 0.0]));
        // The selected layers straightened about the line's middle, the line with them.
        now(&mut st, "measure", json!({ "points": [[50, 60], [150, 50]] })).unwrap();
        call(&mut st, "straighten_layers", json!({})).unwrap();
        let d = st.active().unwrap();
        assert_eq!(d.history.undo_label(), Some(crate::measure_tool::STRAIGHTEN_LAYERS));
        assert!(now(&mut st, "measurement", json!({})).unwrap()["angle"].as_f64().unwrap().abs() < 1e-9);
        call(&mut st, "clear_measurement", json!({})).unwrap();
        assert_eq!(now(&mut st, "measurement", json!({})).unwrap(), Value::Null);
    }

    #[test]
    fn scripts_pin_move_and_remove_color_samplers_and_read_colours() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 40, "height": 30 })).unwrap();
        assert_eq!(now(&mut st, "color_samplers", json!({})).unwrap(), json!([]));
        let one = now(&mut st, "add_color_sampler", json!({ "x": 3, "y": 4, "shown_as": "hsb" })).unwrap();
        assert_eq!((one[0]["number"].clone(), one[0]["at"].clone()), (json!(1), json!([3, 4])));
        let c = &one[0]["color"];
        assert_eq!(
            (c["srgb"].clone(), c["hex"].clone(), c["shown_as"].clone()),
            (json!([255, 255, 255]), json!("#FFFFFF"), json!("hsb"))
        );
        assert_eq!(c["values"][2].as_f64().map(f64::round), Some(100.0));
        // Moved, shown otherwise; another added the tool's way.
        let moved = now(&mut st, "move_color_sampler", json!({ "number": 1, "x": "10 + 5" })).unwrap();
        assert_eq!((moved[0]["at"].clone(), moved[0]["color"]["shown_as"].clone()), (json!([15, 4]), json!("hsb")));
        now(&mut st, "add_color_sampler", json!({ "x": 0, "y": 0 })).unwrap();
        let two = now(&mut st, "move_color_sampler", json!({ "number": 2, "shown_as": "hex" })).unwrap();
        assert_eq!((two[1]["at"].clone(), two[1]["color"]["values"].clone()), (json!([0, 0]), json!("#FFFFFF")));
        // Off the canvas, or a sampler not there: refused.
        assert!(now(&mut st, "add_color_sampler", json!({ "x": 40, "y": 0 })).unwrap_err().contains("off the canvas"));
        assert!(
            now(&mut st, "delete_color_sampler", json!({ "number": 3 })).unwrap_err().contains("no color sampler 3")
        );
        let left = now(&mut st, "delete_color_sampler", json!({ "number": 1 })).unwrap();
        assert_eq!((left.as_array().unwrap().len(), left[0]["at"].clone()), (1, json!([0, 0])));
        // One a crop left off the canvas: shown otherwise all the same, moved only onto it.
        now(&mut st, "add_color_sampler", json!({ "x": 39, "y": 29 })).unwrap();
        call(&mut st, "crop", json!({ "width": 20, "height": 20 })).unwrap();
        let off = now(&mut st, "move_color_sampler", json!({ "number": 2, "shown_as": "lab" })).unwrap();
        assert_eq!(off[1]["color"]["shown_as"], json!("lab"));
        assert!(now(&mut st, "move_color_sampler", json!({ "number": 2, "x": 30 })).is_err());
        // A colour anywhere: at the corner, four of a 3 × 3 square's pixels on the canvas.
        let corner = now(&mut st, "color_at", json!({ "x": 0, "y": 0, "size": "3", "shown_as": "lab" })).unwrap();
        assert!((corner["alpha"].as_f64().unwrap() - 4.0 / 9.0).abs() < 1e-3, "{corner}");
        assert_eq!(corner["shown_as"], json!("lab"));
        call(&mut st, "clear_color_samplers", json!({})).unwrap();
        assert_eq!(now(&mut st, "color_samplers", json!({})).unwrap(), json!([]));
        for _ in 0..crate::color_sampler::MOST {
            now(&mut st, "add_color_sampler", json!({ "x": 1, "y": 1 })).unwrap();
        }
        assert!(
            now(&mut st, "add_color_sampler", json!({ "x": 1, "y": 1 })).unwrap_err().contains("ten color samplers")
        );
        // Kept in the file: saved, the image has nothing more to save; a change to them is
        // one; opened again, they are there.
        call(&mut st, "clear_color_samplers", json!({})).unwrap();
        now(&mut st, "add_color_sampler", json!({ "x": 7, "y": 8, "shown_as": "oklch" })).unwrap();
        let dir = scratch();
        let path = dir.path().join("pinned.opal");
        call(&mut st, "save_as", json!({ "path": path.display().to_string() })).unwrap();
        assert!(!st.active().unwrap().is_dirty(), "unsaved after saving");
        now(&mut st, "move_color_sampler", json!({ "number": 1, "x": 9 })).unwrap();
        assert!(st.active().unwrap().is_dirty(), "a sampler moved is nothing to save");
        call(&mut st, "close", json!({ "discard": true })).unwrap();
        call(&mut st, "open", json!({ "path": path.display().to_string() })).unwrap();
        let read = now(&mut st, "color_samplers", json!({})).unwrap();
        assert_eq!((read[0]["at"].clone(), read[0]["color"]["shown_as"].clone()), (json!([7, 8]), json!("oklch")));
        assert!(!st.active().unwrap().is_dirty(), "unsaved as opened");
    }

    #[test]
    fn what_is_selected_is_saved_and_opened_again_as_it_was() {
        let mut st = AppState::new();
        now(&mut st, "new", json!({ "width": 60, "height": 40 })).unwrap();
        let dir = scratch();
        let file = dir.path().join("selected.opal").display().to_string();
        call(&mut st, "save_as", json!({ "path": file })).unwrap();
        let dirty = |st: &AppState| st.active().unwrap().is_dirty();
        assert!(!dirty(&st));
        // Selecting is a change to save; undone back to the state saved, none.
        let ellipse = json!({ "x": 5, "y": 5, "width": 30, "height": 20, "angle": 20 });
        now(&mut st, "select_ellipse", ellipse).unwrap();
        assert!(dirty(&st), "a selection is no change to save");
        call(&mut st, "undo", json!({})).unwrap();
        assert!(!dirty(&st), "undone back to the state saved, still a change");
        call(&mut st, "redo", json!({})).unwrap();
        // A rectangle taken away, the magic wand's pixels kept where both are, a feather.
        let hole = json!({ "x": 10, "y": 10, "width": 8, "height": 6, "combine": "subtract" });
        now(&mut st, "select_rectangle", hole).unwrap();
        now(&mut st, "magic_wand", json!({ "x": 30, "y": 20, "combine": "intersect" })).unwrap();
        call(&mut st, "feather_selection", json!({ "width": 3 })).unwrap();
        let told = now(&mut st, "selection", json!({})).unwrap();
        assert_eq!(told["steps"].as_array().map(Vec::len), Some(4), "{told}");
        let selected = st.active().unwrap().doc().selection.clone().unwrap();
        call(&mut st, "save", json!({})).unwrap();
        assert!(!dirty(&st), "unsaved once saved");
        // Closed and opened again: selected as it was, steps, mask and all, with the history
        // that made it.
        call(&mut st, "close", json!({})).unwrap();
        call(&mut st, "open", json!({ "path": file })).unwrap();
        let d = st.active().unwrap();
        assert_eq!(d.doc().selection.as_deref(), Some(&*selected), "not selected as it was saved");
        assert!(!d.is_dirty() && d.history.can_undo());
        assert_eq!(now(&mut st, "selection", json!({})).unwrap(), told);
        // Edited as any selection is: Deselect takes it away, a change; Reselect brings it back.
        now(&mut st, "deselect", json!({})).unwrap();
        assert!(dirty(&st));
        assert_eq!(now(&mut st, "reselect", json!({})).unwrap(), told);
    }
}
