//! Tools: what the pointer does on the canvas.

use crate::icons;
use crate::settings::{Def, Init, Kind};
use eframe::egui::Key;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ToolId {
    Move,
    Select,
    Outline,
    Crop,
    Hand,
    Zoom,
    RotateView,
    Measure,
    ColorSampler,
    Object,
    Brush,
    Eraser,
    Fill,
    Wand,
}

/// What the user needs to know about a tool.
pub struct ToolInfo {
    /// Stable identifier, for saved settings.
    pub id: &'static str,
    pub name: &'static str,
    pub icon: char,
    /// The key that selects it.
    pub key: Key,
    pub description: &'static str,
    /// Longer help, for the help pages.
    pub help: &'static str,
    pub settings: &'static [Def],
    /// Its variants, if it has any: shown at the top of the tool settings, never hidden
    /// behind its button (design.md, *No hidden tool groups*).
    pub variants: Option<Variants>,
}

/// A tool's variants: which of its settings chooses one (a choice, its options the variants),
/// and each one's icon, in the order of the options.
pub struct Variants {
    pub key: &'static str,
    pub icons: &'static [char],
}

impl Variants {
    /// The setting that chooses among them, in `settings` (their tool's), and the variants
    /// by id and name.
    pub fn options(
        &self,
        settings: &crate::settings::Settings,
    ) -> Option<(&'static Def, &'static [(&'static str, &'static str)])> {
        let d = settings.defs().iter().find(|d| d.key == self.key)?;
        match d.kind {
            Kind::Choice(options) => Some((d, options)),
            _ => None,
        }
    }

    /// The variant `settings` (their tool's) choose: its place among them, and its name.
    pub fn chosen(&self, settings: &crate::settings::Settings) -> Option<(usize, &'static str)> {
        let (_, options) = self.options(settings)?;
        let chosen = settings.choice(self.key);
        options.iter().position(|(id, _)| *id == chosen).map(|i| (i, options[i].1))
    }
}

impl ToolId {
    /// The icon of the variant `settings` (the tool's) choose, or the tool's own.
    pub fn icon_with(self, settings: &crate::settings::Settings) -> char {
        let info = self.info();
        let chosen = info.variants.as_ref().and_then(|v| v.icons.get(v.chosen(settings)?.0).copied());
        chosen.unwrap_or(info.icon)
    }

    /// The name of the variant `settings` (the tool's) choose, if the tool has variants.
    pub fn variant_with(self, settings: &crate::settings::Settings) -> Option<&'static str> {
        self.info().variants.as_ref()?.chosen(settings).map(|(_, name)| name)
    }

    /// Every tool, in toolbar order.
    pub const ALL: [ToolId; 14] = [
        ToolId::Move,
        ToolId::Select,
        ToolId::Outline,
        ToolId::Object,
        ToolId::Wand,
        ToolId::Brush,
        ToolId::Eraser,
        ToolId::Fill,
        ToolId::Crop,
        ToolId::Measure,
        ToolId::ColorSampler,
        ToolId::Hand,
        ToolId::Zoom,
        ToolId::RotateView,
    ];

    pub fn info(self) -> &'static ToolInfo {
        match self {
            ToolId::Move => &MOVE,
            ToolId::Select => &SELECT,
            ToolId::Outline => &OUTLINE,
            ToolId::Crop => &CROP,
            ToolId::Hand => &HAND,
            ToolId::Zoom => &ZOOM,
            ToolId::RotateView => &ROTATE_VIEW,
            ToolId::Measure => &MEASURE,
            ToolId::ColorSampler => &COLOR_SAMPLER,
            ToolId::Object => &OBJECT,
            ToolId::Brush => &BRUSH,
            ToolId::Eraser => &ERASER,
            ToolId::Fill => &FILL,
            ToolId::Wand => &WAND,
        }
    }
}

pub static MOVE_SETTINGS: &[Def] = &[
    Def {
        key: "move.pick",
        label: "Click selects the layer",
        help: "Clicking or starting a drag selects the topmost layer under the pointer first \
               (Shift+click adds it to the selection, Alt+click picks its group). Off: drags \
               move the selected layers from anywhere.",
        section: "Move",
        kind: Kind::Bool,
        default: Init::Bool(true),
        advanced: false,
    },
    Def {
        key: "move.pick_opacity",
        label: "Counts as under the pointer from",
        help: "How opaque a layer must be at the point clicked to be picked, so a nearly \
               transparent haze does not catch every click. Ctrl+click with other tools picks \
               layers the same way.",
        section: "Move",
        kind: Kind::Float { min: 1.0, max: 100.0, decimals: 0, suffix: "%", log: false },
        default: Init::Float(10.0),
        advanced: true,
    },
    Def {
        key: "move.align_to",
        label: "Align to",
        help: "What Align lines the selected layers up with, and what Distribute spaces them across: \
               the box round the selected layers themselves (with one selected, the canvas; \
               distributing, among themselves, the outermost two staying); the canvas; the box round \
               what is selected; or the active layer, which stays where it is.",
        section: "Align",
        kind: Kind::Choice(&[
            ("layers", "Selected layers"),
            ("canvas", "Canvas"),
            ("selection", "Selection"),
            ("key", "Active layer"),
        ]),
        default: Init::Choice("layers"),
        advanced: false,
    },
];

pub static SELECT_SETTINGS: &[Def] = &[
    Def {
        key: "select.shape",
        label: "Shape",
        help: "What a drag draws: a rectangle or an ellipse; or a single row or column of pixels, \
               the canvas across, where the pointer is let go (a click is enough).",
        section: "Select",
        kind: Kind::Choice(&[
            ("rectangle", "Rectangle"),
            ("ellipse", "Ellipse"),
            ("row", "Single row"),
            ("column", "Single column"),
        ]),
        default: Init::Choice("rectangle"),
        advanced: false,
    },
    Def {
        key: "select.combine",
        label: "Combine",
        help: "How what a drag draws combines with what is selected: replacing it, added to it, \
               taken away from it, or keeping only what is in both. Keys held as a drag starts \
               choose for that drag: Shift adds, Alt takes away, both keep only what is in both.",
        section: "Select",
        kind: Kind::Choice(&[
            ("replace", "Replace"),
            ("add", "Add"),
            ("subtract", "Subtract"),
            ("intersect", "Intersect"),
        ]),
        default: Init::Choice("replace"),
        advanced: false,
    },
    Def {
        key: "select.smooth",
        label: "Smooth edges",
        help: "A pixel the edge crosses is selected as much of it as the shape covers. Off: each \
               pixel is selected or not, by its middle.",
        section: "Select",
        kind: Kind::Bool,
        default: Init::Bool(true),
        advanced: false,
    },
];

pub static OUTLINE_SETTINGS: &[Def] = &[
    Def {
        key: "outline.combine",
        label: "Combine",
        help: "How what an outline encloses combines with what is selected: replacing it, added to it, \
               taken away from it, or keeping only what is in both. Keys held as it begins choose for \
               that outline: Shift adds, Alt takes away, both keep only what is in both.",
        section: "Outline",
        kind: Kind::Choice(&[
            ("replace", "Replace"),
            ("add", "Add"),
            ("subtract", "Subtract"),
            ("intersect", "Intersect"),
        ]),
        default: Init::Choice("replace"),
        advanced: false,
    },
    Def {
        key: "outline.smooth",
        label: "Smooth edges",
        help: "A pixel the outline crosses is selected as much of it as the outline encloses. Off: each \
               pixel is selected or not, by its middle.",
        section: "Outline",
        kind: Kind::Bool,
        default: Init::Bool(true),
        advanced: false,
    },
    Def {
        key: "outline.near",
        label: "Reach",
        help: "How near a press must be (in screen points) to a point, a handle, a side or the \
               symmetry's handles to be on it: to close an outline on its first point, pull a curve \
               from its last, edit it, or redraw a stretch of it.",
        section: "Outline",
        kind: Kind::Float { min: 3.0, max: 20.0, decimals: 0, suffix: " pt", log: false },
        default: Init::Float(7.0),
        advanced: true,
    },
    Def {
        key: "outline.symmetry",
        label: "Symmetry",
        help: "How many copies of what is drawn are turned round the symmetry's center (1 for none): an \
               outline drawn then is one slice of the whole, which its copies complete. The center and its \
               axis are shown on the image, and dragged to move and turn them.",
        section: "Symmetry",
        kind: Kind::Float {
            min: 1.0,
            max: opal_core::symmetry::MOST_ORDER as f64,
            decimals: 0,
            suffix: "",
            log: false,
        },
        default: Init::Float(1.0),
        advanced: false,
    },
    Def {
        key: "outline.mirror",
        label: "Mirror",
        help: "What is drawn is mirrored across the symmetry's axis too (with Symmetry above 1, a kaleidoscope \
               of twice as many parts): draw from the axis to the next seam.",
        section: "Symmetry",
        kind: Kind::Bool,
        default: Init::Bool(false),
        advanced: false,
    },
];

static OUTLINE: ToolInfo = ToolInfo {
    id: "outline",
    name: "Outline",
    icon: icons::OUTLINE,
    key: Key::L,
    description: "Drag round what to select, or click from point to point (Shift adds, Alt takes away).",
    help: "Drag round what to select: the loop closes, and is selected, when you let go. Or click: \
           each click is a point, joined to the last by a straight side; a drag from the last point \
           bends that side into a curve, and a drag elsewhere draws a stretch freehand. Enter, a \
           double-click, or a click on the first point closes the loop and selects what it encloses; \
           Backspace takes the last point back, and Esc gives the loop up. A loop crossing itself \
           selects each of its lobes. Holding Shift as it begins adds to what is selected, Alt takes \
           away, and both keep only what is in both (or choose with Combine).",
    settings: OUTLINE_SETTINGS,
    variants: None,
};

/// The settings of a tool that paints strokes (`prefix`: `brush` or `eraser`, its settings'
/// keys' first part; `section`, its name).
macro_rules! stroke_settings {
    ($prefix:literal, $section:literal, $size:literal, $hardness:literal) => {
        [
            Def {
                key: concat!($prefix, ".size"),
                label: "Size",
                help: "The tip's diameter, in pixels. [ and ] make it smaller and larger.",
                section: $section,
                kind: Kind::Float { min: 1.0, max: 5000.0, decimals: 0, suffix: " px", log: true },
                default: Init::Float($size),
                advanced: false,
            },
            Def {
                key: concat!($prefix, ".hardness"),
                label: "Hardness",
                help: "How much of the tip, from its middle, is wholly paint; the rest fades to its edge.",
                section: $section,
                kind: Kind::Float { min: 0.0, max: 100.0, decimals: 0, suffix: "%", log: false },
                default: Init::Float($hardness),
                advanced: false,
            },
            Def {
                key: concat!($prefix, ".opacity"),
                label: "Opacity",
                help: "The most a stroke covers what it passes over, however often it passes.",
                section: $section,
                kind: Kind::Float { min: 1.0, max: 100.0, decimals: 0, suffix: "%", log: false },
                default: Init::Float(100.0),
                advanced: false,
            },
            Def {
                key: concat!($prefix, ".flow"),
                label: "Flow",
                help: "How much each dab of the tip adds: below 100%, paint builds up as the stroke \
                       passes again, to its opacity at most.",
                section: $section,
                kind: Kind::Float { min: 1.0, max: 100.0, decimals: 0, suffix: "%", log: false },
                default: Init::Float(100.0),
                advanced: false,
            },
            Def {
                key: concat!($prefix, ".spacing"),
                label: "Spacing",
                help: "How far apart the tip's dabs are laid along the stroke, as a share of its size: \
                       more is quicker, and beaded once dabs no longer overlap.",
                section: $section,
                kind: Kind::Float { min: 1.0, max: 200.0, decimals: 0, suffix: "%", log: false },
                default: Init::Float(10.0),
                advanced: true,
            },
        ]
    };
}

const BRUSH_STROKE: [Def; 5] = stroke_settings!("brush", "Brush", 30.0, 80.0);
const ERASER_STROKE: [Def; 5] = stroke_settings!("eraser", "Eraser", 50.0, 80.0);

pub static BRUSH_SETTINGS: &[Def] = &[
    Def {
        key: "brush.variant",
        label: "Variant",
        help: "Paint: the tip's edge smooth. Pencil: each pixel painted or not, for pixel art and \
               hard-edged lines.",
        section: "Brush",
        kind: Kind::Choice(&[("paint", "Paint"), ("pencil", "Pencil")]),
        default: Init::Choice("paint"),
        advanced: false,
    },
    BRUSH_STROKE[0],
    BRUSH_STROKE[1],
    BRUSH_STROKE[2],
    BRUSH_STROKE[3],
    BRUSH_STROKE[4],
];

static BRUSH: ToolInfo = ToolInfo {
    id: "brush",
    name: "Brush",
    icon: icons::BRUSH,
    key: Key::B,
    description: "Drag to paint with the primary color; Shift+click paints a straight line, Alt+click picks a color.",
    help: "Drag across the active layer to paint with the primary color (the swatches in the Tools \
           group; a click on one changes it, D makes them black and white, X swaps them). Each \
           stroke is one history state; Esc while painting gives it up. Shift+click paints a \
           straight line from where the last stroke ended; Alt+click picks the color the image \
           shows there. [ and ] make the tip smaller and larger. Paint goes only where something \
           is selected, if anything is. Size, hardness, opacity, flow and spacing are in the tool \
           settings; the Pencil variant paints each pixel or not, its edge hard.",
    settings: BRUSH_SETTINGS,
    variants: Some(Variants { key: "brush.variant", icons: &[icons::BRUSH, icons::PENCIL] }),
};

pub static ERASER_SETTINGS: &[Def] = &ERASER_STROKE;

static ERASER: ToolInfo = ToolInfo {
    id: "eraser",
    name: "Eraser",
    icon: icons::ERASER,
    key: Key::E,
    description: "Drag to erase the active layer's pixels to transparency.",
    help: "Drag across the active layer to erase what it shows there, to transparency, as much as \
           the tip covers. Each stroke is one history state; Esc while erasing gives it up. \
           Shift+click erases a straight line from where the last stroke ended. [ and ] make the \
           tip smaller and larger. Only what is selected is erased, if anything is.",
    settings: ERASER_SETTINGS,
    variants: None,
};

pub static FILL_SETTINGS: &[Def] = &[
    Def {
        key: "fill.match_tolerance",
        label: "Tolerance",
        help: "How far a colour may be from the one clicked and still match wholly, as a share of the way \
               from black to white (or from opaque to transparent). Colours are compared as the eye \
               sees them, near-blacks too: the 2/255 grey left where something was painted out of a \
               black background is 2% from black.",
        section: "Fill",
        kind: Kind::Float { min: 0.0, max: 100.0, decimals: 1, suffix: "%", log: false },
        default: Init::Float(10.0),
        advanced: false,
    },
    Def {
        key: "fill.softness",
        label: "Softness",
        help: "How far beyond the tolerance a colour still matches in part, the less the farther it is, \
               so that edges where colours blend are soft. 0 makes them hard.",
        section: "Fill",
        kind: Kind::Float { min: 0.0, max: 100.0, decimals: 1, suffix: "%", log: false },
        default: Init::Float(5.0),
        advanced: true,
    },
    Def {
        key: "fill.contiguous",
        label: "Contiguous",
        help: "Fill only what is joined to the pixel clicked; off, every pixel like it, anywhere.",
        section: "Fill",
        kind: Kind::Bool,
        default: Init::Bool(true),
        advanced: false,
    },
    Def {
        key: "fill.sample",
        label: "Look at",
        help: "What decides which pixels are like the one clicked: the active layer as it would \
               show alone (a pasted image kept whole too), or the image as it shows, all its layers \
               together. The fill goes on the active layer either way.",
        section: "Fill",
        kind: Kind::Choice(&[("layer", "The active layer"), ("image", "The image")]),
        default: Init::Choice("layer"),
        advanced: false,
    },
    Def {
        key: "fill.opacity",
        label: "Opacity",
        help: "How much the fill covers what it fills.",
        section: "Fill",
        kind: Kind::Float { min: 1.0, max: 100.0, decimals: 0, suffix: "%", log: false },
        default: Init::Float(100.0),
        advanced: false,
    },
];

static FILL: ToolInfo = ToolInfo {
    id: "fill",
    name: "Fill",
    icon: icons::FILL_TOOL,
    key: Key::G,
    description: "Click to fill what is like the pixel clicked with the primary color.",
    help: "Click on the image to fill, on the active layer, what is like the pixel clicked with the \
           primary color: the pixels within the tolerance of its color wholly, those a little \
           further in part (Softness), joined to it (or anywhere, with Contiguous off), on the \
           canvas and within the selection, if anything is selected. What is like it is decided \
           by the active layer as it shows alone, or by the image as it shows (Look at), as the \
           Magic Wand decides. One history state. Alt+click picks a color; Select › Fill with Primary \
           Color (Alt+Backspace) fills what is selected instead.",
    settings: FILL_SETTINGS,
    variants: None,
};

pub static WAND_SETTINGS: &[Def] = &[
    Def {
        key: "wand.tolerance",
        label: "Tolerance",
        help: "How far a colour may be from the one clicked and still match wholly, as a share of the way \
               from black to white (or from opaque to transparent). Colours are compared as the eye \
               sees them, near-blacks too: the 2/255 grey left where something was painted out of a \
               black background is 2% from black.",
        section: "Magic Wand",
        kind: Kind::Float { min: 0.0, max: 100.0, decimals: 1, suffix: "%", log: false },
        default: Init::Float(10.0),
        advanced: false,
    },
    Def {
        key: "wand.contiguous",
        label: "Contiguous",
        help: "Select only what is joined to the pixel clicked; off, every pixel like it, anywhere.",
        section: "Magic Wand",
        kind: Kind::Bool,
        default: Init::Bool(true),
        advanced: false,
    },
    Def {
        key: "wand.sample",
        label: "Look at",
        help: "What decides which pixels are like the one clicked: the active layer as it would \
               show alone (a pasted image kept whole too), or the image as it shows, all its layers \
               together.",
        section: "Magic Wand",
        kind: Kind::Choice(&[("layer", "The active layer"), ("image", "The image")]),
        default: Init::Choice("layer"),
        advanced: false,
    },
    Def {
        key: "wand.combine",
        label: "Combine",
        help: "How what is selected combines with what was selected before: replacing it, added to \
               it, taken away from it, or keeping only what is in both. Keys held as you click \
               choose for that click: Shift adds, Alt takes away, both keep only what is in both.",
        section: "Magic Wand",
        kind: Kind::Choice(&[
            ("replace", "Replace"),
            ("add", "Add"),
            ("subtract", "Subtract"),
            ("intersect", "Intersect"),
        ]),
        default: Init::Choice("replace"),
        advanced: false,
    },
    Def {
        key: "wand.softness",
        label: "Softness",
        help: "How far beyond the tolerance a colour still matches in part, the less the farther it is, \
               so that edges where colours blend are soft. 0 makes them hard.",
        section: "Magic Wand",
        kind: Kind::Float { min: 0.0, max: 100.0, decimals: 1, suffix: "%", log: false },
        default: Init::Float(5.0),
        advanced: true,
    },
    Def {
        key: "wand.sample_size",
        label: "Sample",
        help: "The colour matched: the pixel clicked's, or the mean of the pixels round it (in a \
               noisy photograph, the colour of the area rather than of one grain).",
        section: "Magic Wand",
        kind: Kind::Choice(&[
            ("1", "Point"),
            ("3", "3 × 3 average"),
            ("5", "5 × 5 average"),
            ("11", "11 × 11 average"),
        ]),
        default: Init::Choice("1"),
        advanced: true,
    },
];

static WAND: ToolInfo = ToolInfo {
    id: "wand",
    name: "Magic Wand",
    icon: icons::WAND,
    key: Key::U,
    description: "Click to select what is like the pixel clicked (Shift adds, Alt takes away).",
    help: "Click on the image to select the pixels alike in colour to the one clicked: those within \
           the Tolerance of it wholly, and those across the Softness beyond it in part, so that \
           edges where colours blend stay soft; joined to it, or anywhere with Contiguous off. \
           What is alike is judged by the active layer as it would show alone (a pasted image kept \
           whole too), or by the image as it shows (Look at). Colours are compared as the eye sees \
           them, near-blacks too. Shift+click adds to what is selected, Alt+click takes away, and \
           both keep only what is in both (or choose with Combine). One history state; the \
           selection keeps it as a step of its recipe. Delete then clears what is selected to \
           transparency.",
    settings: WAND_SETTINGS,
    variants: None,
};

pub static OBJECT_SETTINGS: &[Def] = &[
    Def {
        key: "object.combine",
        label: "Combine",
        help: "How an object selected combines with what was selected before it: replacing it, added \
           to it, taken away from it, or keeping only what is in both. Keys held as it begins \
           choose for that object: Shift adds, Alt takes away, both keep only what is in both.",
        section: "AI Object",
        kind: Kind::Choice(&[
            ("replace", "Replace"),
            ("add", "Add"),
            ("subtract", "Subtract"),
            ("intersect", "Intersect"),
        ]),
        default: Init::Choice("replace"),
        advanced: false,
    },
    Def {
        key: "object.clean",
        label: "Clean up",
        help: "Specks of the object and pinholes in it smaller than this share of the picture the model \
               looks at (round a small object, a square of the canvas) are taken away. Where the model is unsure (a flat area with faint traces in it), its answer has a \
               fine grid of its own, which the edge would otherwise follow speck by speck. 0 keeps \
               everything it found.",
        section: "AI Object",
        kind: Kind::Float { min: 0.0, max: 5.0, decimals: 2, suffix: "%", log: false },
        default: Init::Float(0.1),
        advanced: true,
    },
];

static OBJECT: ToolInfo = ToolInfo {
    id: "object",
    name: "AI Object",
    icon: icons::SELECT_OBJECT,
    key: Key::W,
    description: "Click an object to select it, as a model finds it; click more of it, Alt+click what is \
                  not, or drag a box round it.",
    help: "Click on an object and it is selected, as an AI model (SAM 2.1, run on this computer) \
           finds it, edges and all. Click more of it to add what was missed, or Alt+click what is \
           not part of it to take that away; drag a box round it to say where it is. Each click \
           changes the selection, one history state each. Shift+click begins another object, \
           added to what is selected; Alt as the first click takes the object away, and Shift with \
           Alt keeps only what is in both (or choose with Combine). Enter or Esc ends the object \
           (what it selected stays); Backspace takes its last point back. The model looks at the \
           image once (a moment, or seconds on the processor), then answers each click at once, \
           until the image changes. It is downloaded the first time it is used, once you agree to \
           it; Preferences › AI models chooses its size.",
    settings: OBJECT_SETTINGS,
    variants: None,
};

static SELECT: ToolInfo = ToolInfo {
    id: "select",
    name: "Select",
    icon: icons::RECTANGLE,
    key: Key::M,
    description: "Drag to select a rectangle or an ellipse, or click for a single row or column \
                  (Shift adds, Alt takes away); drag its box to move, size or turn it.",
    help: "Drag across the canvas to select a rectangle or an ellipse, or click for a single row \
           or column of pixels the canvas across (choose which at the top of the tool settings; \
           a row or column follows the pointer while it is held). Edges fall on whole pixels. \
           Holding Shift as the drag starts adds to what is selected, Alt takes away, and both \
           keep only what is in both (or choose with Combine); pressing Shift once dragging \
           makes it a square or a circle, and Alt draws it from its middle. The corner you drag \
           stops on the edges and centers of the canvas, the layers and the selection as it \
           reaches them, until you drag on past (Ctrl while dragging turns snapping off or on). \
           Esc while dragging gives up the drag; a click without a drag selects nothing, but a \
           row or column. The last shape selected keeps a box, while a rectangle or an ellipse \
           is chosen: drag inside it to move it, a handle to size it (Shift keeps its \
           proportions), or just outside a corner to turn it, snapping as the transform box does \
           (Alt turns it off or on); the button under it gives its exact position, size and \
           angle, in any unit.",
    settings: SELECT_SETTINGS,
    variants: Some(Variants {
        key: "select.shape",
        icons: &[icons::RECTANGLE, icons::ELLIPSE, icons::SINGLE_ROW, icons::SINGLE_COLUMN],
    }),
};

pub static CROP_SETTINGS: &[Def] = &[
    Def {
        key: "crop.aspect",
        label: "Aspect ratio",
        help: "Free lets the box take any shape (Shift while dragging keeps its current one, or \
               draws a new one square); the others keep it in proportion.",
        section: "Crop",
        kind: Kind::Choice(&[
            ("free", "Free"),
            ("original", "As the image"),
            ("1:1", "1:1 (square)"),
            ("4:3", "4:3"),
            ("3:2", "3:2"),
            ("16:9", "16:9"),
            ("5:4", "5:4"),
            ("custom", "Custom"),
        ]),
        default: Init::Choice("free"),
        advanced: false,
    },
    Def {
        key: "crop.portrait",
        label: "Portrait",
        help: "Turn the ratio so the box is taller than it is wide.",
        section: "Crop",
        kind: Kind::Bool,
        default: Init::Bool(false),
        advanced: false,
    },
    Def {
        key: "crop.custom_w",
        label: "Custom ratio width",
        help: "With a custom aspect ratio: its width part (for 7:5, the 7).",
        section: "Crop",
        kind: Kind::Float { min: 0.01, max: 10_000.0, decimals: 2, suffix: "", log: true },
        default: Init::Float(7.0),
        advanced: true,
    },
    Def {
        key: "crop.custom_h",
        label: "Custom ratio height",
        help: "With a custom aspect ratio: its height part (for 7:5, the 5).",
        section: "Crop",
        kind: Kind::Float { min: 0.01, max: 10_000.0, decimals: 2, suffix: "", log: true },
        default: Init::Float(5.0),
        advanced: true,
    },
    Def {
        key: "crop.guides",
        label: "Guides",
        help: "Lines across the box to compose by.",
        section: "Crop",
        kind: Kind::Choice(&[("thirds", "Rule of thirds"), ("grid", "Grid"), ("none", "None")]),
        default: Init::Choice("thirds"),
        advanced: false,
    },
    Def {
        key: "crop.delete",
        label: "Delete cropped pixels",
        help: "Off: cropping only moves the canvas, so enlarging it again brings back what was \
               cropped away. On: pixels outside the new canvas are removed (images and other \
               editable content keep theirs).",
        section: "Crop",
        kind: Kind::Bool,
        default: Init::Bool(false),
        advanced: false,
    },
    Def {
        key: "crop.shade",
        label: "Shade outside",
        help: "How dark what falls outside the box is drawn.",
        section: "Crop",
        kind: Kind::Float { min: 0.0, max: 100.0, decimals: 0, suffix: "%", log: false },
        default: Init::Float(60.0),
        advanced: true,
    },
];

static CROP: ToolInfo = ToolInfo {
    id: "crop",
    name: "Crop",
    icon: icons::CROP,
    key: Key::C,
    description: "Drag across the image to choose what to keep, or drag the box's edges; drag outside a \
                  corner to straighten. Enter crops.",
    help: "A box covers the canvas: drag across the image to draw the box to keep, or drag its corners \
           or edges to resize it. Once you have drawn or changed it, drag inside it to move it, or \
           outside it to draw a new one. Dragging just outside a corner turns it, to \
           straighten a tilted photo: the image is turned to match when you crop. Enter, the \
           Crop button or a double-click inside the box crops; Esc puts the box back. Cropping \
           only moves the canvas, so nothing is lost unless Delete cropped pixels is set; a box \
           larger than the canvas enlarges it.",
    settings: CROP_SETTINGS,
    variants: None,
};

static MOVE: ToolInfo = ToolInfo {
    id: "move",
    name: "Move",
    icon: icons::MOVE,
    key: Key::V,
    description: "Drag to move the selected layers; click to select the layer under the pointer.",
    help: "Dragging moves the selected layers by whole pixels; their edges and centers stop on \
           the edges and centers of the canvas, other layers and the selection as they reach \
           them, until you drag on past (Alt while dragging turns snapping off or on; Shift \
           keeps the move horizontal, vertical or diagonal). Clicking selects the topmost \
           layer under the pointer; Shift+click adds it to the selection, Alt+click selects its \
           group, and right-clicking lists every layer there. With any tool, the arrow keys \
           move the selected layers by a pixel, and Ctrl+click selects the layer under the \
           pointer. To scale or rotate, use Transform (Ctrl+T).",
    settings: MOVE_SETTINGS,
    variants: None,
};

static HAND: ToolInfo = ToolInfo {
    id: "hand",
    name: "Hand",
    icon: icons::HAND,
    key: Key::H,
    description: "Drag to move the view around the image.",
    help: "Drag anywhere on the canvas to scroll the view. You can also scroll the view with \
           any tool by holding Space and dragging, or by dragging with the middle mouse \
           button.",
    settings: &[],
    variants: None,
};

pub static ZOOM_SETTINGS: &[Def] = &[
    Def {
        key: "zoom.drag",
        label: "Drag to zoom",
        help: "Dragging right zooms in and dragging left zooms out, around the point where the \
               drag started. Off: dragging does nothing; click to zoom.",
        section: "Zoom",
        kind: Kind::Bool,
        default: Init::Bool(true),
        advanced: false,
    },
    Def {
        key: "zoom.drag_speed",
        label: "Drag zoom speed",
        help: "How much the zoom doubles per 100 points of dragging.",
        section: "Zoom",
        kind: Kind::Float { min: 10.0, max: 400.0, decimals: 0, suffix: "%", log: true },
        default: Init::Float(100.0),
        advanced: true,
    },
    Def {
        key: "zoom.steps",
        label: "Clicks zoom by",
        help: "Preset levels: each click moves to the next of 100%, 150%, 200%, 300% and so on \
               (and the same steps below 100%). Factor: each click multiplies or divides the \
               zoom by the factor below.",
        section: "Zoom",
        kind: Kind::Choice(&[("presets", "Preset levels"), ("factor", "Factor")]),
        default: Init::Choice("presets"),
        advanced: true,
    },
    Def {
        key: "zoom.factor",
        label: "Zoom factor",
        help: "How much one click zooms when clicks zoom by a factor.",
        section: "Zoom",
        kind: Kind::Float { min: 1.05, max: 4.0, decimals: 2, suffix: "×", log: false },
        default: Init::Float(2.0),
        advanced: true,
    },
];

static ZOOM: ToolInfo = ToolInfo {
    id: "zoom",
    name: "Zoom",
    icon: icons::ZOOM_IN,
    key: Key::Z,
    description: "Click to zoom in, Alt+click to zoom out, or drag to zoom smoothly.",
    help: "Click to zoom in around the point clicked; hold Alt and click to zoom out. Drag \
           right or left to zoom in or out smoothly around where the drag started. With any \
           tool, the mouse wheel zooms around the pointer (see Preferences › Navigation).",
    settings: ZOOM_SETTINGS,
    variants: None,
};

pub static ROTATE_VIEW_SETTINGS: &[Def] = &[Def {
    key: "rotate_view.step",
    label: "Steps of",
    help: "How far the view turns at a time: dragging with Shift held turns it to whole steps, \
           and the View tab's Rotate View Left and Right turn it a step.",
    section: "Rotate View",
    kind: Kind::Float { min: 1.0, max: 90.0, decimals: 0, suffix: "°", log: false },
    default: Init::Float(15.0),
    advanced: false,
}];

static ROTATE_VIEW: ToolInfo = ToolInfo {
    id: "rotate_view",
    name: "Rotate View",
    icon: icons::ROTATE_VIEW,
    key: Key::R,
    description: "Drag to turn the view (not the image); Shift turns it in steps. Esc puts it straight.",
    help: "Drag round the middle of the view to turn it, as you would turn a drawing on a desk: \
           the image itself does not change. Hold Shift to turn it in steps (15° unless the \
           tool's settings say otherwise). Type an angle in the tool's settings, or press Esc \
           (or Reset there) to put it straight again. The View tab's Rotate View Left and Right \
           turn it a step at a time, and Reset Rotation puts it straight. With any other tool, \
           hold R and drag to turn the view for as long as R is held (with the outline tool, \
           R+drag redraws the outline instead); tap R to choose this tool.",
    settings: ROTATE_VIEW_SETTINGS,
    variants: None,
};

pub static MEASURE_SETTINGS: &[Def] = &[Def {
    key: "measure.crop",
    label: "Crop when straightening",
    help: "Straighten crops the turned image to the largest rectangle of its shape within what was \
           there, so no corner is left empty. Off: the canvas grows to hold all of it.",
    section: "Measure",
    kind: Kind::Bool,
    default: Init::Bool(true),
    advanced: false,
}];

static MEASURE: ToolInfo = ToolInfo {
    id: "measure",
    name: "Measure",
    icon: icons::RULER,
    key: Key::N,
    description: "Drag to measure a distance and an angle; Alt+drag from an end for a protractor.",
    help: "Drag across the image to measure between two points: the tool settings show the \
           length, the angle (counterclockwise from the right, as a protractor reads it), the \
           width and height, in the unit you choose there, and take numbers typed in. Drag an \
           end to move it, or the line to move it all; Shift keeps to multiples of 45°. Alt+drag \
           from an end draws a protractor's second arm, and the angle between the two shows. \
           What is measured stays on the image until the next measure (Esc or Clear \
           Measurement removes it), and goes with the image turned or resized. Straighten turns \
           the image so the line is level, or plumb, whichever is nearer; Straighten Layers \
           turns the selected layers instead.",
    settings: MEASURE_SETTINGS,
    variants: None,
};

pub static COLOR_SAMPLER_SETTINGS: &[Def] = &[
    Def {
        key: "sampler.size",
        label: "Sample size",
        help: "How much of the image each sampler reads: the one pixel, or the average of a square \
               about it, which evens out noise and grain.",
        section: "Color Sampler",
        kind: Kind::Choice(crate::color_sampler::SIZES),
        default: Init::Choice("1"),
        advanced: false,
    },
    Def {
        key: "sampler.model",
        label: "New samplers show",
        help: "How a sampler placed now shows its colour in the Info panel; each one's menu there \
               changes it.",
        section: "Color Sampler",
        kind: Kind::Choice(crate::color_sampler::SHOWN),
        default: Init::Choice("srgb"),
        advanced: false,
    },
    Def {
        key: "sampler.pointer",
        label: "The pointer's colour",
        help: "How the Info panel shows the colour under the pointer.",
        section: "Color Sampler",
        kind: Kind::Choice(crate::color_sampler::SHOWN),
        default: Init::Choice("srgb"),
        advanced: true,
    },
];

static COLOR_SAMPLER: ToolInfo = ToolInfo {
    id: "color_sampler",
    name: "Color Sampler",
    icon: icons::COLOR_SAMPLER,
    key: Key::I,
    description: "Click to pin a point whose colour the Info panel shows; drag one to move it, Alt+click to remove it.",
    help: "Click on the image to pin a sampler there (ten at most): the Info panel shows its \
           colour, in sRGB or any other model you choose for it, and while an edit is shown \
           before it is applied (a box dragged, an adjustment previewed), the colour as it was \
           beside it. Drag a sampler to move it; Alt+click it to remove it. Samplers are kept \
           in the image's file, and go with the image turned or resized; they are not part \
           of its history. The Info panel also shows the colour under the pointer.",
    settings: COLOR_SAMPLER_SETTINGS,
    variants: None,
};

/// The preset zoom levels the zoom commands and clicks step through.
pub const ZOOM_PRESETS: &[f32] = &[
    1.0 / 128.0,
    1.0 / 64.0,
    1.0 / 32.0,
    1.0 / 16.0,
    1.0 / 12.0,
    1.0 / 8.0,
    1.0 / 6.0,
    1.0 / 4.0,
    1.0 / 3.0,
    1.0 / 2.0,
    2.0 / 3.0,
    1.0,
    1.5,
    2.0,
    3.0,
    4.0,
    6.0,
    8.0,
    12.0,
    16.0,
    24.0,
    32.0,
    48.0,
    64.0,
    96.0,
    128.0,
];

/// The next preset zoom level above (`up`) or below `zoom`.
pub fn next_preset(zoom: f32, up: bool) -> f32 {
    let eps = 1e-4;
    if up {
        ZOOM_PRESETS.iter().copied().find(|&z| z > zoom * (1.0 + eps)).unwrap_or(zoom)
    } else {
        ZOOM_PRESETS.iter().rev().copied().find(|&z| z < zoom * (1.0 - eps)).unwrap_or(zoom)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_select_tool_s_ways_of_combining_are_the_core_s() {
        let def = super::SELECT_SETTINGS.iter().find(|d| d.key == "select.combine").expect("the setting");
        let crate::settings::Kind::Choice(options) = def.kind else { panic!("a choice") };
        let ids: Vec<&str> = options.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, opal_core::mask::Combine::NAMES);
    }

    use super::*;

    #[test]
    fn presets_step_in_both_directions() {
        assert_eq!(next_preset(1.0, true), 1.5);
        assert_eq!(next_preset(1.0, false), 2.0 / 3.0);
        assert_eq!(next_preset(1.2, true), 1.5);
        assert_eq!(next_preset(1.2, false), 1.0);
        assert_eq!(next_preset(128.0, true), 128.0);
        assert_eq!(next_preset(1.0 / 128.0, false), 1.0 / 128.0);
    }

    #[test]
    fn tool_keys_are_unique() {
        let mut keys: Vec<Key> = ToolId::ALL.iter().map(|t| t.info().key).collect();
        keys.sort_by_key(|k| format!("{k:?}"));
        keys.dedup();
        assert_eq!(keys.len(), ToolId::ALL.len());
    }

    #[test]
    fn tool_setting_defaults_fit_their_kinds() {
        for t in ToolId::ALL {
            for d in t.info().settings {
                assert!(d.accepts(&d.default_value()), "{}'s default does not fit its kind", d.key);
            }
        }
    }
}
