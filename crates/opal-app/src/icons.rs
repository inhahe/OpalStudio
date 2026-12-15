//! Icons: glyphs of Microsoft's Fluent UI System Icons font (MIT; `assets/fonts`), the
//! 20-pixel regular set. The codepoints come from the font's map,
//! `FluentSystemIcons-Regular.json`, in the fluentui-system-icons repository.

pub const UNDO: char = '\u{f199}';
pub const REDO: char = '\u{f16e}';
pub const OPEN: char = '\u{f42e}';
pub const SAVE: char = '\u{f67f}';
pub const SAVE_AS: char = '\u{ea48}';
pub const EXPORT: char = '\u{f0280}';
pub const NEW: char = '\u{e4db}';
pub const CLOSE: char = '\u{f369}';
pub const SETTINGS: char = '\u{f6a9}';
pub const LAYER: char = '\u{f4cb}';
pub const LAYER_ADD: char = '\u{f0402}';
pub const DELETE: char = '\u{f34c}';
pub const COPY: char = '\u{f32b}';
pub const GROUP: char = '\u{f41c}';
pub const MERGE: char = '\u{e7f7}';
pub const STACK: char = '\u{f792}';
pub const EYE: char = '\u{e5f2}';
pub const EYE_OFF: char = '\u{e5f5}';
pub const LOCK: char = '\u{e78f}';
pub const UNLOCK: char = '\u{e795}';
pub const ARROW_UP: char = '\u{f19b}';
pub const ARROW_DOWN: char = '\u{f148}';
pub const ALIGN_LEFT: char = '\u{e033}';
/// Items stacked on a vertical line: their horizontal centers lined up.
pub const ALIGN_HORIZONTAL_CENTERS: char = '\u{e02b}';
pub const ALIGN_RIGHT: char = '\u{e039}';
pub const ALIGN_TOP: char = '\u{e04a}';
/// Items side by side on a horizontal line: their vertical centers lined up.
pub const ALIGN_VERTICAL_CENTERS: char = '\u{e025}';
pub const ALIGN_BOTTOM: char = '\u{e01f}';
/// Two side by side, far apart.
pub const DISTRIBUTE_HORIZONTAL: char = '\u{e041}';
/// Two stacked, far apart.
pub const DISTRIBUTE_VERTICAL: char = '\u{e040}';
/// Three side by side, evenly.
pub const SPACE_HORIZONTAL: char = '\u{e042}';
/// Three stacked, evenly.
pub const SPACE_VERTICAL: char = '\u{e043}';
pub const TO_FRONT: char = '\u{e9ae}';
pub const TO_BACK: char = '\u{e9ac}';
pub const REVERSE: char = '\u{f18a}';
/// Squares overlapping: layers, all selected.
pub const SELECT_LAYERS: char = '\u{eb96}';
pub const DESELECT_LAYERS: char = '\u{e4c7}';
pub const ZOOM_IN: char = '\u{f8c4}';
pub const ZOOM_OUT: char = '\u{f8c6}';
pub const ZOOM_FIT: char = '\u{ee8c}';
pub const FULL_SCREEN: char = '\u{e684}';
pub const ZOOM_100: char = '\u{f70a}';
pub const HAND: char = '\u{e6db}';
/// A page turned (rotate_right): the Rotate View tool.
pub const ROTATE_VIEW: char = '\u{ea39}';
pub const ROTATE_VIEW_LEFT: char = '\u{f13f}';
pub const ROTATE_VIEW_RIGHT: char = '\u{f13d}';
/// North up (compass_true_north): the view put straight.
pub const STRAIGHT_VIEW: char = '\u{f0a24}';
/// A crop turned (crop_arrow_rotate): Straighten, which turns the image and crops it.
pub const STRAIGHTEN: char = '\u{f05e9}';
/// A turned rectangle put level (align_straighten): Straighten Layers.
pub const STRAIGHTEN_LAYERS: char = '\u{f01b6}';
/// dismiss_circle: Clear Measurement.
pub const CLEAR_MEASUREMENT: char = '\u{f36d}';
/// A target (target): the Color Sampler tool.
pub const COLOR_SAMPLER: char = '\u{f781}';
/// A target struck out (target_dismiss): Clear Color Samplers.
pub const CLEAR_SAMPLERS: char = '\u{f036c}';
pub const HELP: char = '\u{f63d}';
pub const SEARCH: char = '\u{f68f}';
pub const INFO: char = '\u{f4a3}';
pub const KEYBOARD: char = '\u{f4b8}';
pub const CHEVRON_UP: char = '\u{f2b6}';
pub const CHEVRON_DOWN: char = '\u{f2a3}';
pub const CHEVRON_RIGHT: char = '\u{f2b0}';
pub const HISTORY: char = '\u{f47e}';
pub const OPTIONS: char = '\u{f587}';
pub const PANEL_LEFT: char = '\u{e8b0}';
pub const RESET: char = '\u{f19f}';
pub const RENAME: char = '\u{f669}';
pub const WARNING: char = '\u{f869}';
pub const ERROR: char = '\u{f3f1}';
pub const MOON: char = '\u{f87d}';
pub const BORDER: char = '\u{e19c}';
pub const WRENCH: char = '\u{ee86}';
pub const BOOK: char = '\u{e178}';
pub const DOCK: char = '\u{e4d0}';
pub const CHECK: char = '\u{f294}';
pub const SWAP: char = '\u{f18d}';
pub const PASTE: char = '\u{f2d5}';
pub const PASTE_IN_PLACE: char = '\u{e356}';
pub const COPY_MERGED: char = '\u{f380}';
pub const TRANSFORM: char = '\u{f697}';
/// A step done again (arrow_clockwise_dashes): not Re-apply Placement's repeat arrows.
pub const TRANSFORM_AGAIN: char = '\u{e0ae}';
pub const TRANSFORM_AGAIN_COPY: char = '\u{e422}';
pub const MOVE: char = '\u{f8e5}';
pub const CROP: char = '\u{e42b}';
pub const CROP_TO_CONTENT: char = '\u{e42c}';
/// Shrinking in (resize_small): Trim.
pub const TRIM: char = '\u{ea19}';
/// Arrows out to every corner (arrow_expand_all): Reveal All.
pub const REVEAL_ALL: char = '\u{f0623}';
pub const RESIZE_IMAGE: char = '\u{ea14}';
pub const RESIZE_CANVAS: char = '\u{eb25}';
pub const ROTATE_CW: char = '\u{f185}';
pub const ROTATE_CCW: char = '\u{f187}';
pub const ROTATE_180: char = '\u{f190}';
pub const ROTATE_BY: char = '\u{e71e}';
pub const FLIP_H: char = '\u{e62c}';
pub const FLIP_V: char = '\u{e632}';
pub const MERGE_SELECTED: char = '\u{f760}';
pub const MERGE_VISIBLE: char = '\u{eaa2}';
pub const STAMP: char = '\u{e71a}';
pub const RASTERIZE: char = '\u{f462}';
/// An edge drawn inside (border_inside): Defringe.
pub const DEFRINGE: char = '\u{f03af}';
/// No dark (weather_moon_off): Remove Black Matte.
pub const REMOVE_BLACK_MATTE: char = '\u{ee47}';
/// A low sun (weather_sunny_low): Remove White Matte.
pub const REMOVE_WHITE_MATTE: char = '\u{ee52}';
pub const GROUP_LAYERS: char = '\u{f465}';
pub const FIT: char = '\u{f689}';
pub const FILL: char = '\u{ea4f}';
pub const LINK: char = '\u{f4e4}';
pub const SNAP: char = '\u{e6c4}';
pub const RULER: char = '\u{f67c}';
/// ic_fluent_highlight_20_regular.
pub const OVERLAY: char = '\u{f47c}';
/// ic_fluent_arrow_expand_20_regular.
pub const GROW: char = '\u{e0c5}';
/// ic_fluent_blur_20_regular.
pub const FEATHER: char = '\u{f8fa}';
pub const NUMBERS: char = '\u{e748}';
pub const PRINT_SIZE: char = '\u{f62a}';
pub const PLACE: char = '\u{e97d}';
/// Images stacked: several opened as layers of one.
pub const OPEN_AS_LAYERS: char = '\u{f018e}';
pub const REAPPLY: char = '\u{ef33}';
pub const REAPPLY_ALL: char = '\u{f171}';
pub const INTO_LAYER: char = '\u{e0dc}';
pub const SCRIPT: char = '\u{f2ef}';
pub const CONSOLE: char = '\u{ee6f}';
pub const PLAY: char = '\u{f605}';
pub const STOP: char = '\u{f72a}';
pub const BROOM: char = '\u{f201}';
pub const BOT: char = '\u{e1b8}';
pub const KEY: char = '\u{f4b6}';
pub const SELECT_ALL: char = '\u{ea86}';
pub const DESELECT: char = '\u{ea85}';
pub const INVERT_SELECTION: char = '\u{ea99}';
pub const RESELECT: char = '\u{f19f}';
pub const SMOOTH: char = '\u{f0398}';
pub const BORDER_SELECTION: char = '\u{e1ac}';
pub const TRANSFORM_SELECTION: char = '\u{ea88}';
pub const SAVE_SELECTION: char = '\u{f1e8}';
pub const LOAD_SELECTION: char = '\u{f1f5}';
pub const SAVED_SELECTIONS: char = '\u{e193}';
pub const OUTLINE: char = '\u{e756}';
pub const LAYER_PIXELS: char = '\u{f697}';
/// A picture with a sparkle: what a model finds in it (Select Subject).
pub const SELECT_SUBJECT: char = '\u{f01f1}';
/// The Brush tool, and its Paint variant.
pub const BRUSH: char = '\u{f592}';
/// The Brush's Pencil variant.
pub const PENCIL: char = '\u{e8d7}';
/// The Eraser tool.
pub const ERASER: char = '\u{e5ec}';
/// The Fill tool.
pub const FILL_TOOL: char = '\u{f595}';
/// The Magic Wand tool.
pub const WAND: char = '\u{ee37}';
/// Select › Fill with Primary Color.
pub const FILL_PRIMARY: char = '\u{f2f9}';
/// Select › Fill with Secondary Color.
pub const FILL_SECONDARY: char = '\u{f2f5}';
/// Reset Colors: black and white.
pub const RESET_COLORS: char = '\u{f2bd}';
/// The AI Object tool: a pointer clicking.
pub const SELECT_OBJECT: char = '\u{e445}';
pub const DOWNLOAD: char = '\u{f150}';
pub const CUT: char = '\u{f33a}';
pub const CLEAR: char = '\u{e5e4}';
pub const RECTANGLE: char = '\u{ea09}';
pub const ELLIPSE: char = '\u{e8a2}';
pub const SINGLE_ROW: char = '\u{eb59}';
pub const SINGLE_COLUMN: char = '\u{eb60}';
// Each of these tells a command from another on its tab that had the same icon (see the test
// `ribbon::tests::no_two_commands_on_a_tab_look_alike`).
/// A door left by (door_arrow_right): not Close's cross.
pub const EXIT: char = '\u{e568}';
/// Squares, one added (add_square_multiple): not Copy's.
pub const DUPLICATE: char = '\u{e009}';
/// A copy of a marquee's contents (copy_select): not New Layer's.
pub const LAYER_VIA_COPY: char = '\u{e424}';
/// A marquee cut out (screen_cut): not Cut's scissors.
pub const LAYER_VIA_CUT: char = '\u{ea77}';
/// A group packed into one (folder_zip): not New Group's.
pub const MERGE_GROUP: char = '\u{f435}';
/// A tag: what the file says of the image.
pub const FILE_INFO: char = '\u{f77c}';
/// Comparing images: panes in a grid (slide_grid), back in tabs (tab_desktop_multiple),
/// views matched (arrow_sync_checkmark) and linked (link_square), a view split before and
/// after (column_double_compare), a reference pinned (pin).
pub const TILE_IMAGES: char = '\u{eb17}';
pub const TAB_IMAGES: char = '\u{f750}';
pub const MATCH_VIEWS: char = '\u{e111}';
pub const LOCK_VIEWS: char = '\u{e777}';
pub const BEFORE_AFTER: char = '\u{e3cb}';
pub const OPEN_REFERENCE: char = '\u{f601}';
