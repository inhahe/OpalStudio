//! Dialogs and windows: messages, unsaved-changes questions, New Image, Export,
//! Preferences, About and the widget gallery.

use crate::icons;
use crate::lengths;
use crate::number_field::NumberField;
use crate::prefs::SECTIONS;
use crate::settings::{self, Show};
use crate::state::{AppState, Background, Confirm, ExportKind, MessageKind, NewImage};
use eframe::egui::{self, RichText, ViewportCommand};
use opal_core::expr::Scope;
use opal_core::units::{ResolutionUnit, Unit};
use opal_io::bytes;

/// The largest canvas side (Photoshop's limit, for its large-document format). A layer
/// filling a canvas this size would hold 720 GB, at 8 bytes a pixel: a canvas this large
/// is for content that leaves most of it empty or uniform (whose tiles cost nothing), and
/// work needing more memory than is free is refused (see `memory`).
pub const MAX_SIDE: u32 = 300_000;

pub fn show_all(ctx: &egui::Context, st: &mut AppState) {
    // Only one modal at a time: the first that has something to show.
    if st.confirm.is_some() {
        confirm(ctx, st);
    } else if !st.messages.is_empty() {
        message(ctx, st);
    } else if st.save_run.is_some() {
        save_run(ctx, st);
    } else if st.new_image.is_some() {
        new_image(ctx, st);
    } else if st.export.is_some() {
        export(ctx, st);
    } else if st.resize_image.is_some() {
        resize_image(ctx, st);
    } else if st.resize_canvas.is_some() {
        resize_canvas(ctx, st);
    } else if st.rotate_by.is_some() {
        rotate_by(ctx, st);
    } else if st.trim.is_some() {
        trim(ctx, st);
    } else if st.defringe.is_some() {
        defringe(ctx, st);
    } else if st.save_selection.is_some() {
        save_selection(ctx, st);
    } else if st.load_selection.is_some() {
        load_selection(ctx, st);
    } else if st.modifying.is_some() {
        modifying(ctx, st);
    } else if st.file_info.is_some() {
        crate::file_info::dialog(ctx, st);
    } else if st.ai.offer.is_some() {
        model_offer(ctx, st);
    }
    preferences(ctx, st);
    download_window(ctx, st);
    crate::color_picker::picker(ctx, st);
    about(ctx, st);
    crate::assistant::window(ctx, st);
    gallery(ctx, st);
}

fn message(ctx: &egui::Context, st: &mut AppState) {
    let Some(m) = st.messages.front().cloned() else { return };
    let mut close = false;
    egui::Modal::new(egui::Id::unique("message")).show(ctx, |ui| {
        ui.set_max_width(460.0);
        let (glyph, color) = match m.kind {
            MessageKind::Info => (icons::INFO, st.palette.accent),
            MessageKind::Warning => (icons::WARNING, st.palette.changed),
            MessageKind::Error => (icons::ERROR, ui.visuals().error_fg_color),
        };
        ui.horizontal(|ui| {
            ui.label(crate::theme::icon(glyph, 22.0).color(color));
            ui.heading(&m.title);
        });
        ui.add_space(4.0);
        ui.label(&m.body);
        ui.add_space(8.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("OK").clicked()
                || ui.input(|i| i.key_pressed(egui::Key::Enter) || i.key_pressed(egui::Key::Escape))
            {
                close = true;
            }
        });
    });
    if close {
        st.messages.pop_front();
    }
}

/// An answer to a question about unsaved changes.
enum Answer {
    Save,
    /// The quit question's "Save all to folder…".
    SaveToFolder,
    Discard,
    Cancel,
}

/// How many images without a file the quit question must have to offer "Save all to folder…".
/// For one, the folder would be asked for once, as Save all asks once where to save it, and
/// Save As names the file too: the choice would save nothing.
const FOLDER_FOR: usize = 2;

fn confirm(ctx: &egui::Context, st: &mut AppState) {
    let Some(c) = st.confirm.clone() else { return };
    let names = |ids: &[crate::doc::DocId]| -> Vec<String> {
        ids.iter().filter_map(|id| st.doc(*id)).map(|d| d.title.clone()).collect()
    };
    let mut choice: Option<Answer> = None;
    egui::Modal::new(egui::Id::unique("confirm")).show(ctx, |ui| {
        ui.set_max_width(460.0);
        match &c {
            Confirm::Close(id) => {
                let n = names(&[*id]);
                ui.heading(format!("Save changes to \"{}\"?", n.first().cloned().unwrap_or_default()));
                ui.label("Your changes will be lost if you close it without saving.");
            }
            Confirm::Exit(ids) => {
                ui.heading("Save changes before quitting?");
                ui.label("These images have unsaved changes:");
                for n in names(ids) {
                    ui.label(format!("  • {n}"));
                }
            }
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            match &c {
                Confirm::Close(_) => {
                    if ui.button("Save").clicked() {
                        choice = Some(Answer::Save);
                    }
                }
                Confirm::Exit(ids) => {
                    let save = ui.button("Save all").on_hover_text(
                        "Saves each image that has a file to it, then asks where to save each one that has none.",
                    );
                    if save.clicked() {
                        choice = Some(Answer::Save);
                    }
                    let unfiled = ids.iter().filter(|&&id| st.doc(id).is_some_and(|d| d.path.is_none())).count();
                    if unfiled >= FOLDER_FOR {
                        let to_folder = ui.button("Save all to folder…").on_hover_text(format!(
                            "Saves each image that has a file to it, and the {unfiled} that have none into one folder \
                             you choose, each under its own name."
                        ));
                        if to_folder.clicked() {
                            choice = Some(Answer::SaveToFolder);
                        }
                    }
                }
            }
            if ui.button("Don't save").clicked() {
                choice = Some(Answer::Discard);
            }
            if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                choice = Some(Answer::Cancel);
            }
        });
    });
    let Some(choice) = choice else { return };
    st.confirm = None;
    // Saving closes (or quits) once written; a save that is cancelled or fails stops it (for
    // several documents, at the first one not saved).
    use crate::writer::Then;
    match (c, choice) {
        (Confirm::Close(id), Answer::Save) => st.save_all(&[id], Then::Close, false, false, ctx),
        (Confirm::Close(id), Answer::Discard) => st.close_now(id),
        // Quits once they are written (see `poll_writes`), unless one is not saved.
        (Confirm::Exit(ids), Answer::Save) => st.save_all(&ids, Then::Nothing, true, false, ctx),
        (Confirm::Exit(ids), Answer::SaveToFolder) => st.save_all(&ids, Then::Nothing, true, true, ctx),
        (Confirm::Exit(_), Answer::Discard) => {
            st.exit_confirmed = true;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
        _ => {}
    }
}

/// The save run (see `SaveRun`): goes on with it, and, while it goes on, says which image its
/// Save As dialog asks about, over the canvases, near their top, above that image (the dialog
/// opening over the window's middle); or, saving into a folder, that its dialog asks for the
/// folder, over the canvases' middle. Like any dialog, it keeps the window from being used
/// meanwhile; the image is not dimmed, being what the dialog is about.
fn save_run(ctx: &egui::Context, st: &mut AppState) {
    st.go_on_saving();
    let Some(run) = &st.save_run else { return };
    let Some(&id) = run.left.front() else { return };
    let (title, says, above) = if run.into_folder {
        let says = "Choose the folder in the dialog: each image is saved there under its own name.";
        (crate::state::folder_title(run.left.len()), says, None)
    } else {
        (st.save_as_title(id, Some(run.place())), "Choose where to save it in the dialog.", Some(id))
    };
    let top = save_run_note_top(st, above, ctx.content_rect());
    let id = egui::Id::unique("save-run");
    let area = egui::Modal::default_area(id).anchor(egui::Align2::CENTER_TOP, top - ctx.content_rect().center_top());
    let modal = egui::Modal::new(id).area(area).backdrop_color(egui::Color32::TRANSPARENT);
    modal.show(ctx, |ui| {
        ui.heading(title);
        ui.label(says);
    });
}

/// Where the top middle of the save run's note goes, in a window whose content is `window`,
/// asking about image `above` if it asks about one: a little below the top of the highest
/// canvas shown (an image's pane may be in the window's lower half, under the dialog), above
/// the middle of the image's own canvas, as last drawn (never drawn yet, as it is the frame it
/// is brought to the front, or asking about none, the window's middle). With no canvas shown,
/// about where the ribbon ends.
fn save_run_note_top(st: &AppState, above: Option<crate::doc::DocId>, window: egui::Rect) -> egui::Pos2 {
    const BELOW_CANVAS_TOP: f32 = 16.0;
    const BELOW_RIBBON: f32 = 120.0;
    let canvas = |id: &crate::doc::DocId| st.doc(*id).map(|d| d.view.screen_rect).filter(|r| r.is_positive());
    let own = above.as_ref().and_then(canvas);
    let x = own.map_or(window.center().x, |r| r.center().x);
    let top = own.into_iter().chain(st.shown.iter().filter_map(canvas)).map(|r| r.top()).reduce(f32::min);
    egui::pos2(x, top.map_or(window.top() + BELOW_RIBBON, |t| t + BELOW_CANVAS_TOP))
}

/// A size the New Image dialog offers: its name, its width and height in `unit`, and the
/// resolution it is made at.
struct Preset {
    name: &'static str,
    size: [f64; 2],
    unit: Unit,
    ppi: f64,
}

const fn preset(name: &'static str, w: f64, h: f64, unit: Unit, ppi: f64) -> Preset {
    Preset { name, size: [w, h], unit, ppi }
}

/// The sizes the New Image dialog offers, by row.
const PRESETS: &[(&str, &[Preset])] = &[
    (
        "Screen",
        &[
            preset("HD", 1920.0, 1080.0, Unit::Px, 72.0),
            preset("4K", 3840.0, 2160.0, Unit::Px, 72.0),
            preset("Square", 2048.0, 2048.0, Unit::Px, 72.0),
        ],
    ),
    (
        "Paper",
        &[
            preset("A5", 148.0, 210.0, Unit::Mm, 300.0),
            preset("A4", 210.0, 297.0, Unit::Mm, 300.0),
            preset("A3", 297.0, 420.0, Unit::Mm, 300.0),
            preset("Letter", 8.5, 11.0, Unit::In, 300.0),
            preset("Legal", 8.5, 14.0, Unit::In, 300.0),
            preset("Tabloid", 11.0, 17.0, Unit::In, 300.0),
        ],
    ),
    (
        "Photo",
        &[
            preset("4 × 6", 4.0, 6.0, Unit::In, 300.0),
            preset("5 × 7", 5.0, 7.0, Unit::In, 300.0),
            preset("8 × 10", 8.0, 10.0, Unit::In, 300.0),
        ],
    ),
];

fn new_image(ctx: &egui::Context, st: &mut AppState) {
    let Some(mut spec) = st.new_image.clone() else { return };
    let (mut unit, mut per) = (st.unit(), st.resolution_unit());
    let mut done: Option<bool> = None;
    egui::Modal::new(egui::Id::unique("new-image")).show(ctx, |ui| {
        ui.heading("New image");
        ui.add_space(4.0);
        egui::Grid::new("new-image-grid").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
            ui.label("Width");
            ui.horizontal(|ui| {
                lengths::side(ui, &mut spec.width, Scope::bare(unit, spec.resolution), "new.width");
                lengths::unit_menu(ui, &mut unit, "new-image-unit");
            });
            ui.end_row();
            ui.label("Height");
            ui.horizontal(|ui| {
                lengths::side(ui, &mut spec.height, Scope::bare(unit, spec.resolution), "new.height");
                if ui
                    .small_button(crate::theme::icon(icons::SWAP, 13.0))
                    .on_hover_text("Swap width and height")
                    .clicked()
                {
                    std::mem::swap(&mut spec.width, &mut spec.height);
                }
            });
            ui.end_row();
            ui.label("Resolution");
            ui.horizontal(|ui| {
                let before = spec.resolution;
                // A size shown in a unit of length stays that size; one in pixels, those pixels.
                let scope = Scope::bare(unit, spec.resolution);
                if lengths::resolution(ui, &mut spec.resolution, &mut per, "new-image-ppi", scope) && unit != Unit::Px {
                    let id = egui::Id::unique("new-image-print");
                    hold_print_size(ui, id, (&mut spec.width, &mut spec.height), before, spec.resolution);
                }
            });
            ui.end_row();
            for (row, presets) in PRESETS {
                ui.label(*row);
                ui.horizontal_wrapped(|ui| {
                    for &Preset { name, size: [w, h], unit: in_unit, ppi } in *presets {
                        let (pw, ph) =
                            (lengths::whole_side(in_unit.to_px(w, ppi)), lengths::whole_side(in_unit.to_px(h, ppi)));
                        let tip = if in_unit == Unit::Px {
                            format!("{pw} × {ph} px")
                        } else {
                            format!("{w} × {h} {in_unit} at {ppi} pixels/inch: {pw} × {ph} px")
                        };
                        if ui.small_button(name).on_hover_text(tip).clicked() {
                            (spec.width, spec.height, spec.resolution) = (pw, ph, ppi);
                        }
                    }
                });
                ui.end_row();
            }
            ui.label("Background");
            ui.horizontal(|ui| {
                ui.radio_value(&mut spec.background, Background::White, "White");
                ui.radio_value(&mut spec.background, Background::Transparent, "Transparent");
            });
            ui.end_row();
        });
        let note = size_note(spec.width, spec.height, crate::memory::free());
        ui.label(RichText::new(note).small().color(st.palette.weak_text));
        let print = lengths::print_note(spec.width, spec.height, spec.resolution, unit, per);
        ui.label(RichText::new(print).small().color(st.palette.weak_text));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.button("Create").clicked() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                done = Some(true);
            }
            if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                done = Some(false);
            }
        });
    });
    remember_units(st, unit, per);
    match done {
        Some(true) => {
            st.new_image = None;
            st.create_image(&NewImage {
                width: spec.width.clamp(1, MAX_SIDE),
                height: spec.height.clamp(1, MAX_SIDE),
                ..spec
            });
        }
        Some(false) => st.new_image = None,
        None => st.new_image = Some(spec),
    }
}

/// Makes `unit` and `per` the units lengths and resolutions are shown in, if a dialog
/// changed them.
fn remember_units(st: &mut AppState, unit: Unit, per: ResolutionUnit) {
    if unit != st.unit() {
        st.set_unit(unit);
    }
    if per != st.resolution_unit() {
        st.set_resolution_unit(per);
    }
}

/// Changes `size` with the resolution, from `before` to `after` pixels per inch, so that it
/// prints as large. It works from the print size it had when the resolution began to
/// change (kept under `id`), not from the size made of it at each step, so that rounding to
/// whole pixels does not add up over a drag; a size or resolution changed since otherwise
/// is taken afresh.
fn hold_print_size(ui: &egui::Ui, id: egui::Id, size: (&mut u32, &mut u32), before: f64, after: f64) {
    let (w, h) = size;
    // The print size, and the pixel size and resolution last made of it.
    let held: Option<([f64; 2], [u32; 2], f64)> = ui.data(|d| d.get_temp(id));
    let print = match held {
        Some((print, made, at)) if made == [*w, *h] && at == before => print,
        _ => [f64::from(*w) / before, f64::from(*h) / before],
    };
    (*w, *h) = (lengths::whole_side(print[0] * after), lengths::whole_side(print[1] * after));
    ui.data_mut(|d| d.insert_temp(id, (print, [*w, *h], after)));
}

/// What the New Image dialog says of a `width × height` canvas: its pixels, and the memory
/// a layer covering it takes, which on a large canvas may be more than `free` has room for.
fn size_note(width: u32, height: u32, free: Option<crate::memory::Free>) -> String {
    let pixels = u64::from(width) * u64::from(height);
    let full = pixels * 8;
    let mut note =
        format!("{:.1} megapixels; a layer covering it all takes about {} of memory", pixels as f64 / 1e6, bytes(full));
    if let Some(free) = free
        && let Err(short) = free.check(crate::memory::Need::tiles(full))
    {
        let room = if short.disk { "free in memory and on disk" } else { "free" };
        note += &format!(
            " (more than the {} {room}: fill only part of it; a white background costs next to nothing)",
            bytes(short.have)
        );
    }
    note
}

fn export(ctx: &egui::Context, st: &mut AppState) {
    let Some(mut spec) = st.export.clone() else { return };
    let mut done: Option<bool> = None;
    let palette = st.palette;
    let (mut unit, per) = (st.unit(), st.resolution_unit());
    egui::Modal::new(egui::Id::unique("export")).show(ctx, |ui| {
        ui.heading("Export");
        ui.label(
            "Writes the canvas, with the visible layers combined, to an image file. The image itself keeps its layers.",
        );
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Format");
            ui.radio_value(&mut spec.kind, ExportKind::Png, "PNG");
            ui.radio_value(&mut spec.kind, ExportKind::Jpeg, "JPEG");
        });
        ui.add_space(4.0);
        if let Some(d) = st.doc(spec.doc) {
            let (doc, c, ppi) = (d.doc(), d.doc().canvas, d.doc().resolution);
            egui::Grid::new("export-size").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                let size = (&mut spec.width, &mut spec.height);
                size_fields(ui, size, &mut spec.keep_aspect, (c.width, c.height), &mut unit, ppi, Some(doc));
            });
            if (spec.width, spec.height) != (c.width, c.height) {
                ui.label(
                    RichText::new(
                        "Resized as it is written, with the resampling below; the image itself stays as it is.",
                    )
                    .small()
                    .color(palette.weak_text),
                );
            }
            let note = format!(
                "The file records the image's resolution. {}",
                lengths::print_note(spec.width, spec.height, ppi, unit, per)
            );
            ui.label(RichText::new(note).small().color(palette.weak_text));
        }
        let changed = settings::settings_ui(ui, &mut st.prefs, Show::Section("Export"), &palette, "export");
        if changed {
            st.settings_touched();
        }
        let max = opal_io::image_files::JPEG_MAX_SIDE;
        let too_large = spec.kind == ExportKind::Jpeg && spec.width.max(spec.height) > max;
        if too_large {
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!(
                    "A JPEG image can be at most {max} pixels wide and tall: choose PNG, or a smaller size."
                ))
                .color(ui.visuals().error_fg_color),
            );
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui.add_enabled(!too_large, egui::Button::new("Export…")).clicked() {
                done = Some(true);
            }
            if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                done = Some(false);
            }
        });
    });
    remember_units(st, unit, per);
    match done {
        Some(true) => {
            st.export = None;
            st.export_to_file(&spec);
            // Remember the format for next time.
            st.last_export = spec.kind;
        }
        Some(false) => st.export = None,
        None => st.export = Some(spec),
    }
}

/// Width and height fields of `size`, in `unit` at `ppi` and in percent of `original`, kept
/// in proportion while `keep` is set, with a menu of the units. For a two-column grid.
fn size_fields(
    ui: &mut egui::Ui,
    size: (&mut u32, &mut u32),
    keep: &mut bool,
    original: (u32, u32),
    unit: &mut Unit,
    ppi: f64,
    doc: Option<&opal_core::document::Document>,
) {
    let (w, h) = size;
    let (ow, oh) = (f64::from(original.0), f64::from(original.1));
    let before = (*w, *h);
    fn percent<'a>(pct: &'a mut f64, scope: Scope<'a>, name: &'static str) -> NumberField<'a> {
        NumberField::number(pct, scope).range(0.01..=10_000.0).suffix("%").decimals(0, 2).remember(name)
    }
    ui.label("Width");
    ui.horizontal(|ui| {
        let scope = lengths::image_scope(doc, *unit, ppi);
        lengths::side(ui, w, scope, "size.width");
        let mut pct = f64::from(*w) / ow * 100.0;
        if ui.add(percent(&mut pct, scope, "size.width-percent")).changed() {
            *w = lengths::whole_side(ow * pct / 100.0);
        }
        lengths::unit_menu(ui, unit, "size-unit");
    });
    ui.end_row();
    ui.label("Height");
    ui.horizontal(|ui| {
        let scope = lengths::image_scope(doc, *unit, ppi);
        lengths::side(ui, h, scope, "size.height");
        let mut pct = f64::from(*h) / oh * 100.0;
        if ui.add(percent(&mut pct, scope, "size.height-percent")).changed() {
            *h = lengths::whole_side(oh * pct / 100.0);
        }
    });
    ui.end_row();
    ui.label("");
    ui.checkbox(keep, "Keep the aspect ratio");
    ui.end_row();
    if *keep {
        if *w != before.0 {
            *h = lengths::whole_side(f64::from(*w) * oh / ow);
        } else if *h != before.1 {
            *w = lengths::whole_side(f64::from(*h) * ow / oh);
        }
    }
}

/// OK and Cancel (also Enter and Esc): `Some(true)` for OK.
pub(crate) fn ok_cancel(ui: &mut egui::Ui, ok: &str) -> Option<bool> {
    ok_cancel_unless(ui, ok, false)
}

/// [`ok_cancel`], Enter not OK while `typing_lines` (a field of several lines has the
/// keyboard, where Enter begins a line).
pub(crate) fn ok_cancel_unless(ui: &mut egui::Ui, ok: &str, typing_lines: bool) -> Option<bool> {
    let mut done = None;
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        // (Enter on a button or link that has the keyboard is that one's: a click on it.)
        let free = ui.memory(|m| m.focused().is_none());
        if ui.button(ok).clicked() || (!typing_lines && free && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
            done = Some(true);
        }
        if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            done = Some(false);
        }
    });
    done
}

fn resize_image(ctx: &egui::Context, st: &mut AppState) {
    let Some(mut spec) = st.resize_image.clone() else { return };
    // The image, borrowed apart from the preferences the dialog changes.
    let active = st.active_doc;
    let Some(doc) = st.docs.iter().find(|d| Some(d.id) == active).map(|d| d.doc()) else {
        st.resize_image = None;
        return;
    };
    let (c, locked) = (doc.canvas, crate::commands::locked_layer(doc));
    let palette = st.palette;
    let (mut unit, mut per) = (st.unit(), st.resolution_unit());
    let (mut done, mut touched) = (None, false);
    egui::Modal::new(egui::Id::unique("resize-image")).show(ctx, |ui| {
        ui.heading("Resize image");
        ui.label("Scales everything in the image to a new size, or gives it a new resolution.");
        ui.add_space(4.0);
        egui::Grid::new("resize-image-size").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
            let size = (&mut spec.width, &mut spec.height);
            let original = (c.width, c.height);
            size_fields(ui, size, &mut spec.keep_aspect, original, &mut unit, spec.resolution, Some(doc));
            ui.label("Resolution");
            ui.horizontal(|ui| {
                let before = spec.resolution;
                let scope = lengths::image_scope(Some(doc), unit, spec.resolution);
                if lengths::resolution(ui, &mut spec.resolution, &mut per, "resize-ppi", scope) && spec.keep_print_size
                {
                    let id = egui::Id::unique("resize-print");
                    hold_print_size(ui, id, (&mut spec.width, &mut spec.height), before, spec.resolution);
                }
            });
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut spec.keep_print_size, "Keep the print size").on_hover_text(
                "On, a new resolution changes the size in pixels with it, so the image prints as large as \
                 before. Off, the pixels stay as they are, and the image prints larger or smaller.",
            );
            ui.end_row();
        });
        let print = lengths::print_note(spec.width, spec.height, spec.resolution, unit, per);
        ui.label(RichText::new(print).small().color(palette.weak_text));
        if let Some(name) = &locked
            && (spec.width, spec.height) != (c.width, c.height)
        {
            let why = format!("\"{name}\" is locked: only the resolution can change while it is.");
            ui.label(RichText::new(why).color(ui.visuals().error_fg_color));
        }
        ui.add_space(4.0);
        touched = settings::settings_ui(ui, &mut st.prefs, Show::Section("Resize"), &palette, "resize");
        let note = if st.prefs.bool("resize.resample") {
            "Pixel layers will be resampled at the new size now: a smaller image takes less memory and a \
             smaller file, and enlarging it again later cannot bring the detail back."
        } else {
            "Layers keep their pixels and are drawn at the new size, so resizing back later loses nothing; \
             the file stays as large as it was."
        };
        ui.label(RichText::new(note).small().color(palette.weak_text));
        done = ok_cancel(ui, "Resize");
    });
    if touched {
        st.settings_touched();
    }
    remember_units(st, unit, per);
    match done {
        Some(true) => {
            st.resize_image = None;
            let resample = st.prefs.bool("resize.resample");
            st.resize_image(&spec, resample);
        }
        Some(false) => st.resize_image = None,
        None => st.resize_image = Some(spec),
    }
}

fn resize_canvas(ctx: &egui::Context, st: &mut AppState) {
    let Some(mut spec) = st.resize_canvas.clone() else { return };
    let Some(doc) = st.active().map(|d| d.doc()) else {
        st.resize_canvas = None;
        return;
    };
    let (c, ppi) = (doc.canvas, doc.resolution);
    let palette = st.palette;
    let mut unit = st.unit();
    let mut done = None;
    egui::Modal::new(egui::Id::unique("resize-canvas")).show(ctx, |ui| {
        ui.heading("Resize canvas");
        ui.label("Changes the canvas, not what is on it: nothing past its new edges is removed.");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.radio_value(&mut spec.by_margins, false, "New size");
            ui.radio_value(&mut spec.by_margins, true, "Add to each side");
            ui.add_space(8.0);
            lengths::unit_menu(ui, &mut unit, "canvas-unit");
        });
        ui.add_space(4.0);
        if spec.by_margins {
            egui::Grid::new("resize-canvas-margins").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                let sides = [
                    ("Left", "canvas.left"),
                    ("Top", "canvas.top"),
                    ("Right", "canvas.right"),
                    ("Bottom", "canvas.bottom"),
                ];
                for (i, (name, field)) in sides.into_iter().enumerate() {
                    ui.label(name);
                    let side = i64::from(MAX_SIDE);
                    let scope = lengths::image_scope(Some(doc), unit, ppi);
                    lengths::whole(ui, &mut spec.margins[i], scope, -side..=side, field);
                    ui.end_row();
                }
            });
            ui.label(RichText::new("Negative numbers cut that side.").small().color(palette.weak_text));
        } else {
            egui::Grid::new("resize-canvas-size").num_columns(2).spacing([10.0, 8.0]).show(ui, |ui| {
                ui.label("Width");
                lengths::side(ui, &mut spec.width, lengths::image_scope(Some(doc), unit, ppi), "canvas.width");
                ui.end_row();
                ui.label("Height");
                lengths::side(ui, &mut spec.height, lengths::image_scope(Some(doc), unit, ppi), "canvas.height");
                ui.end_row();
                ui.label("Anchor").on_hover_text("Where the old canvas sits in the new one.");
                let mut i = usize::from(spec.anchor[1]) * 3 + usize::from(spec.anchor[0]);
                crate::box_fields::reference_grid(ui, &mut i, Some("Anchor"), "canvas-anchor");
                spec.anchor = [(i % 3) as u8, (i / 3) as u8];
                ui.end_row();
            });
        }
        let n = spec.canvas(&c);
        let (w, h) = (f64::from(n.width), f64::from(n.height));
        let mut size = format!("{} × {} px", n.width, n.height);
        if unit != Unit::Px {
            size += &format!(" ({})", lengths::show_size(w, h, unit, ppi));
        }
        ui.label(RichText::new(format!("The canvas will be {size}.")).small().color(palette.weak_text));
        done = ok_cancel(ui, "Resize");
    });
    if unit != st.unit() {
        st.set_unit(unit);
    }
    match done {
        Some(true) => {
            st.resize_canvas = None;
            st.resize_canvas(&spec);
        }
        Some(false) => st.resize_canvas = None,
        None => st.resize_canvas = Some(spec),
    }
}

fn defringe(ctx: &egui::Context, st: &mut AppState) {
    let Some(mut width) = st.defringe else { return };
    let palette = st.palette;
    let doc = st.active().map(|d| d.doc());
    let ppi = doc.map_or(opal_core::units::DEFAULT_PPI, |d| d.resolution);
    let scope = lengths::image_scope(doc, st.unit(), ppi);
    let mut done = None;
    egui::Modal::new(egui::Id::unique("defringe")).show(ctx, |ui| {
        ui.heading("Defringe the layers");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let label = ui.label("Width");
            let field = NumberField::number(&mut width, scope).range(1.0..=200.0).decimals(0, 0).suffix(" px");
            ui.add(field.remember("defringe.width")).labelled_by(label.id);
        });
        ui.label(
            RichText::new("Edge pixels this close to transparency take the colour of those further in.")
                .small()
                .color(palette.weak_text),
        );
        done = ok_cancel(ui, "Defringe");
    });
    match done {
        Some(true) => {
            st.defringe = None;
            st.last_defringe = width;
            st.matte(crate::layer_ops::Matting::Defringe(width.round() as u32));
        }
        Some(false) => st.defringe = None,
        None => st.defringe = Some(width),
    }
}

fn trim(ctx: &egui::Context, st: &mut AppState) {
    use crate::image_ops::TrimBy;
    let Some(mut spec) = st.trim.clone() else { return };
    let palette = st.palette;
    let doc = st.active().map(|d| d.doc());
    let ppi = doc.map_or(opal_core::units::DEFAULT_PPI, |d| d.resolution);
    let scope = lengths::image_scope(doc, st.unit(), ppi);
    let mut done = None;
    egui::Modal::new(egui::Id::unique("trim")).show(ctx, |ui| {
        ui.heading("Trim the canvas");
        ui.add_space(4.0);
        ui.label("Trim away a border of");
        for (by, name) in [
            (TrimBy::Transparent, "Transparent pixels"),
            (TrimBy::TopLeft, "The top-left pixel's colour"),
            (TrimBy::BottomRight, "The bottom-right pixel's colour"),
        ] {
            ui.radio_value(&mut spec.by, by, name);
        }
        ui.horizontal(|ui| {
            let label = ui.label("Tolerance");
            let field = NumberField::number(&mut spec.tolerance, scope).range(0.0..=255.0).decimals(0, 0);
            ui.add(field.remember("trim.tolerance")).labelled_by(label.id);
            ui.label(RichText::new("of 255, any channel").color(palette.weak_text));
        });
        ui.add_space(4.0);
        ui.label("From");
        ui.horizontal(|ui| {
            for (side, name) in ["Top", "Bottom", "Left", "Right"].into_iter().enumerate() {
                ui.checkbox(&mut spec.sides[side], name);
            }
        });
        ui.label(
            RichText::new("Only the canvas changes: Reveal All brings back what is trimmed.")
                .small()
                .color(palette.weak_text),
        );
        done = ok_cancel(ui, "Trim");
    });
    match done {
        Some(true) => {
            st.trim = None;
            st.last_trim = spec.clone();
            st.trim(&spec);
        }
        Some(false) => st.trim = None,
        None => st.trim = Some(spec),
    }
}

fn rotate_by(ctx: &egui::Context, st: &mut AppState) {
    let Some(mut spec) = st.rotate_by.clone() else { return };
    let palette = st.palette;
    let doc = st.active().map(|d| d.doc());
    let ppi = doc.map_or(opal_core::units::DEFAULT_PPI, |d| d.resolution);
    let scope = lengths::image_scope(doc, st.unit(), ppi);
    let mut done = None;
    egui::Modal::new(egui::Id::unique("rotate-by")).show(ctx, |ui| {
        ui.heading("Rotate by angle");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label("Angle");
            ui.add(
                NumberField::angle(&mut spec.degrees, scope).range(-360.0..=360.0).speed(0.25).remember("rotate.angle"),
            );
            ui.label(RichText::new("clockwise").color(palette.weak_text));
        });
        ui.checkbox(&mut spec.grow, "Grow the canvas so nothing is cut off");
        ui.label(
            RichText::new("Layers keep their pixels, so turning again later loses nothing.")
                .small()
                .color(palette.weak_text),
        );
        done = ok_cancel(ui, "Rotate");
    });
    match done {
        Some(true) => {
            st.rotate_by = None;
            if spec.degrees != 0.0 {
                st.rotate_by(&spec);
            }
        }
        Some(false) => st.rotate_by = None,
        None => st.rotate_by = Some(spec),
    }
}

/// Save Selection: the name to save what is selected under, a name taken already saying the
/// one saved under it is replaced.
fn save_selection(ctx: &egui::Context, st: &mut AppState) {
    let Some(mut spec) = st.save_selection.clone() else { return };
    let palette = st.palette;
    let taken = st.active().is_some_and(|d| d.doc().saved_selection(&spec.name).is_some());
    let named = opal_core::document::SavedSelection::name_of(&spec.name).is_some();
    let mut done = None;
    egui::Modal::new(egui::Id::unique("save-selection")).show(ctx, |ui| {
        ui.heading("Save selection");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let label = ui.label("Name");
            let field = ui.add(egui::TextEdit::singleline(&mut spec.name).desired_width(220.0)).labelled_by(label.id);
            if !field.has_focus() && !field.lost_focus() && ui.memory(|m| m.focused().is_none()) {
                field.request_focus();
            }
        });
        let note = match (named, taken) {
            (false, _) => Some("Give it a name.".to_owned()),
            (true, true) => Some(format!("The selection saved as \"{}\" is replaced.", spec.name.trim())),
            (true, false) => None,
        };
        if let Some(note) = note {
            ui.label(RichText::new(note).small().color(palette.weak_text));
        }
        ui.label(
            RichText::new("Kept in the image, and in its file; Load Selection brings it back.")
                .small()
                .color(palette.weak_text),
        );
        done = ok_cancel(ui, "Save");
    });
    match done {
        Some(true) if named => {
            st.save_selection = None;
            st.save_selection(&spec.name);
        }
        Some(false) => st.save_selection = None,
        _ => st.save_selection = Some(spec),
    }
}

/// Load Selection: which saved selection, how it combines with what is selected, and whether
/// it is inverted first.
fn load_selection(ctx: &egui::Context, st: &mut AppState) {
    use opal_core::mask::Combine;
    let Some(mut spec) = st.load_selection.clone() else { return };
    let names: Vec<String> =
        st.active().map(|d| d.doc().saved.iter().map(|s| s.name.clone()).collect()).unwrap_or_default();
    let anything = st.active().is_some_and(|d| d.pixel_selection().is_some());
    let mut done = None;
    egui::Modal::new(egui::Id::unique("load-selection")).show(ctx, |ui| {
        ui.heading("Load selection");
        ui.add_space(4.0);
        egui::Grid::new("load-selection-grid").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
            ui.label("Selection");
            egui::ComboBox::from_id_salt("load-selection-name").selected_text(spec.name.clone()).show_ui(ui, |ui| {
                for n in &names {
                    ui.selectable_value(&mut spec.name, n.clone(), n);
                }
            });
            ui.end_row();
            ui.label("With what is selected");
            ui.add_enabled_ui(anything, |ui| {
                ui.horizontal(|ui| {
                    for (c, name) in [
                        (Combine::Replace, "Replace"),
                        (Combine::Add, "Add"),
                        (Combine::Subtract, "Subtract"),
                        (Combine::Intersect, "Intersect"),
                    ] {
                        ui.radio_value(&mut spec.combine, c, name);
                    }
                });
            });
            ui.end_row();
        });
        ui.checkbox(&mut spec.invert, "Invert it");
        done = ok_cancel(ui, "Load");
    });
    match done {
        Some(true) => {
            st.load_selection = None;
            let combine = if anything { spec.combine } else { Combine::Replace };
            st.load_selection(&spec.name, combine, spec.invert);
        }
        Some(false) => st.load_selection = None,
        None => st.load_selection = Some(spec),
    }
}

/// A modifier's dialog (Grow or Shrink, Feather, Smooth, Border), adding the step or, from the
/// selection panel, changing one: what it sets shows at once, on the image.
fn modifying(ctx: &egui::Context, st: &mut AppState) {
    let Some(m) = st.modifying.as_ref() else { return };
    let (set, keeping, failed) = (m.step.clone(), m.keeping(), m.failed().map(str::to_owned));
    let ok = if m.changes_a_step() { "Change" } else { "OK" };
    let palette = st.palette;
    let doc = st.doc(m.doc()).map(|d| d.doc());
    let ppi = doc.map_or(opal_core::units::DEFAULT_PPI, |d| d.resolution);
    let scope = lengths::image_scope(doc, st.unit(), ppi);
    let mut step = set.clone();
    let mut done = None;
    egui::Modal::new(egui::Id::unique("modify-selection")).show(ctx, |ui| {
        ui.add_enabled_ui(!keeping, |ui| modifier_fields(ui, &mut step, scope, palette));
        if let Some(why) = failed {
            ui.add_space(4.0);
            ui.label(RichText::new(why).color(ui.visuals().error_fg_color));
        }
        if keeping {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Working it out\u{2026}");
            });
            if ui.button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                done = Some(false);
            }
        } else {
            done = ok_cancel(ui, ok);
        }
    });
    st.answer_modifying(step, done, ctx);
}

/// The modifier dialog's fields for `step`, lengths read in `scope`.
fn modifier_fields(
    ui: &mut egui::Ui,
    step: &mut opal_core::selection::Step,
    scope: Scope<'_>,
    palette: crate::theme::Palette,
) {
    use opal_core::modify::{Falloff, MAX_DISTANCE, Reach, Side};
    use opal_core::selection::Step;
    // A menu of `options`, each with its name, the one `value` is marked.
    fn choice<T: PartialEq + Copy>(ui: &mut egui::Ui, label: &str, salt: &str, value: &mut T, options: &[(T, &str)]) {
        let named = ui.label(label);
        let shown = options.iter().find(|(v, _)| v == value).map_or("", |(_, name)| *name);
        let menu = egui::ComboBox::from_id_salt(salt).selected_text(shown).show_ui(ui, |ui| {
            for (v, name) in options {
                ui.selectable_value(value, *v, *name);
            }
        });
        let _ = menu.response.labelled_by(named.id);
        ui.end_row();
    }
    match step {
        Step::Grow { by, corners } => {
            ui.heading("Grow or shrink the selection");
            ui.add_space(4.0);
            egui::Grid::new("grow").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                ui.label("By");
                ui.add(lengths::length_field(by, scope, -MAX_DISTANCE..=MAX_DISTANCE, 2).remember("select.grow"));
                ui.end_row();
                let options = [(Reach::Round, "Round"), (Reach::Square, "Square"), (Reach::Diamond, "Diamond")];
                choice(ui, "Corners", "grow-corners", corners, &options);
            });
            ui.label(RichText::new("Less than 0 shrinks it.").small().color(palette.weak_text));
        }
        Step::Feather { width, side, falloff } => {
            ui.heading("Feather the selection");
            ui.add_space(4.0);
            egui::Grid::new("feather").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                ui.label("Width");
                ui.add(lengths::length_field(width, scope, 0.0..=MAX_DISTANCE, 2).remember("select.feather"));
                ui.end_row();
                let sides = [(Side::Inward, "Inward"), (Side::Outward, "Outward"), (Side::Centered, "Centered")];
                choice(ui, "Falls off", "feather-side", side, &sides);
                let named = ui.label("Falloff");
                falloff_menu(ui, falloff, named.id);
                ui.end_row();
            });
            if let Falloff::Custom(curve) = falloff {
                ui.add_space(4.0);
                let opts = crate::curve_editor::Options::large("feather-curve", FALLOFF_CURVE);
                if crate::curve_editor::curve_editor(ui, curve, &opts).changed() {
                    ui.data_mut(|d| d.insert_temp(drawn_falloff_id(), curve.clone()));
                }
                ui.label(
                    RichText::new(
                        "Across the falloff, from its outer edge (left) to its inner edge (right): how selected \
                         each pixel is (up).",
                    )
                    .small()
                    .color(palette.weak_text),
                );
                // Ends not at 0 and 1 reach past the falloff, far off too: said, as a slip of a
                // pixel would otherwise select the whole plane faintly, unseen.
                let percent = |v: f64| crate::number_field::show_number(v * 100.0, 0..=1);
                let (outer, inner) = (curve.eval(0.0), curve.eval(1.0));
                let warn = |ui: &mut egui::Ui, text: String| {
                    ui.label(RichText::new(text).small().color(palette.changed));
                };
                if outer > 0.0 {
                    let text = format!(
                        "Its left end is at {}%: all outside the falloff, as far as there is, is that much selected.",
                        percent(outer)
                    );
                    warn(ui, text);
                }
                if inner < 1.0 {
                    let text = format!(
                        "Its right end is at {}%: all inside the falloff is only that much selected.",
                        percent(inner)
                    );
                    warn(ui, text);
                }
            }
        }
        Step::Smooth { radius } => {
            ui.heading("Smooth the selection");
            ui.add_space(4.0);
            egui::Grid::new("smooth").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                ui.label("Radius");
                ui.add(lengths::length_field(radius, scope, 0.0..=MAX_DISTANCE, 2).remember("select.smooth"));
                ui.end_row();
            });
            ui.label(
                RichText::new("Pinholes, notches, specks and spurs narrower than twice it go; corners round.")
                    .small()
                    .color(palette.weak_text),
            );
        }
        Step::Border { width, side } => {
            ui.heading("Border the selection");
            ui.add_space(4.0);
            egui::Grid::new("border").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                ui.label("Width");
                ui.add(lengths::length_field(width, scope, 0.0..=MAX_DISTANCE, 2).remember("select.border"));
                ui.end_row();
                let sides = [(Side::Inward, "Inward"), (Side::Outward, "Outward"), (Side::Centered, "Centered")];
                choice(ui, "Lies", "border-side", side, &sides);
            });
        }
        _ => {}
    }
}

/// What a feather's falloff of the user's own is called in its menu.
pub const CUSTOM_FALLOFF: &str = "Custom curve";

/// What the editor of a feather's falloff curve is read out as.
pub const FALLOFF_CURVE: &str = "Falloff curve";

/// Where the curve last drawn in a Feather dialog is kept, for the session.
fn drawn_falloff_id() -> egui::Id {
    egui::Id::unique("feather-drawn-curve")
}

/// A menu of a feather's falloffs, labeled by `named`: Gaussian, linear, or a curve of the
/// user's own, which starts as the curve last drawn (switching away and back keeps it), else
/// as the shape chosen before it.
fn falloff_menu(ui: &mut egui::Ui, falloff: &mut opal_core::modify::Falloff, named: egui::Id) {
    use opal_core::modify::Falloff;
    let shown = match falloff {
        Falloff::Gaussian => "Gaussian",
        Falloff::Linear => "Linear",
        Falloff::Custom(_) => CUSTOM_FALLOFF,
    };
    let menu = egui::ComboBox::from_id_salt("feather-falloff").selected_text(shown).show_ui(ui, |ui| {
        for (f, name) in [(Falloff::Gaussian, "Gaussian"), (Falloff::Linear, "Linear")] {
            if ui.selectable_label(*falloff == f, name).clicked() {
                *falloff = f;
            }
        }
        let custom = matches!(falloff, Falloff::Custom(_));
        if ui.selectable_label(custom, CUSTOM_FALLOFF).clicked() && !custom {
            let drawn = ui.data(|d| d.get_temp::<opal_core::curve::Curve>(drawn_falloff_id()));
            *falloff = Falloff::Custom(drawn.unwrap_or_else(|| falloff.curve()));
        }
    });
    let _ = menu.response.labelled_by(named);
}

/// The offer to download a model a command needs, before anything is downloaded: what it is
/// and what it is for, how large, what its license allows, and where it will be kept.
fn model_offer(ctx: &egui::Context, st: &mut AppState) {
    use crate::ai::megabytes;
    let Some(offer) = st.ai.offer else { return };
    let (m, weak) = (offer.model, st.palette.weak_text);
    let begun = st.ai.store.begun(m);
    let dir = st.ai.store.dir().display().to_string();
    let mut answer = None;
    let mut token_kept = true;
    egui::Modal::new(egui::Id::unique("model-offer")).show(ctx, |ui| {
        ui.set_max_width(480.0);
        ui.heading(format!("{}  Download {}?", icons::DOWNLOAD, m.name));
        ui.add_space(4.0);
        ui.label(format!("{} uses {}, a model that runs on this computer. {}", m.task.name(), m.name, m.about));
        let rest = if begun > 0 {
            format!(" ({} of it came before: the rest is fetched)", megabytes(begun))
        } else {
            String::new()
        };
        ui.label(format!("It is downloaded once: {}{rest}.", megabytes(m.bytes())));
        ui.horizontal_wrapped(|ui| {
            ui.label("Its license,");
            ui.hyperlink_to(m.license.name, m.license.url);
            ui.label(format!("allows {}.", m.license.allows));
        });
        ui.label(
            RichText::new(format!(
                "It is kept in {dir} until you delete it (Preferences › AI models). From {}.",
                m.source
            ))
            .small()
            .color(weak),
        );
        if let Some(page) = m.gated {
            ui.add_space(8.0);
            gated_ui(ui, page);
            token_kept = token_ui(ui, st, false);
        }
        answer = ok_cancel(ui, "Download");
    });
    // (Download keeps the token pasted first: refused, the offer stays, saying why.)
    let begin = answer == Some(true) && (token_kept || keep_token(st));
    if begin || answer == Some(false) {
        forget_typed(st);
        st.ai.offer = None;
    }
    if begin {
        // (What a download before left, which this one goes on from: not counted as coming now.)
        let from = st.ai.store.begun(m);
        st.download_model(m, offer.then);
        // Begun (not refused, a download stopped still ending): watched in a window of its own.
        if st.ai.download.as_ref().is_some_and(|d| std::ptr::eq(d.model, m) && !d.stopping()) {
            st.ai.watching = Some(crate::ai::Watch { model: m, began: std::time::Instant::now(), from });
        }
    }
}

/// The download begun from a model's offer, in a window of its own while the user watches it
/// (`AppState::ai`'s `watching`): how much has come, how fast and how long is left, Stop and
/// Hide (the status bar shows it still); then, the model in place, that it is ready (and that
/// Select Subject runs, if it waits to); not downloaded, the window goes (a message says why,
/// unless it was stopped).
fn download_window(ctx: &egui::Context, st: &mut AppState) {
    use crate::ai::megabytes;
    let Some(w) = st.ai.watching.as_ref() else { return };
    let (m, weak) = (w.model, st.palette.weak_text);
    let downloading = st.ai.download.as_ref().filter(|d| std::ptr::eq(d.model, m));
    let ready = downloading.is_none() && st.ai.store.has(m);
    let waits = st.ai.pending.iter().any(|(p, _)| std::ptr::eq(*p, m));
    let (mut open, mut close, mut stop) = (true, false, false);
    let window = egui::Window::new(format!("{}  {}", icons::DOWNLOAD, m.name))
        .id(egui::Id::unique("model-download"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .default_pos(ctx.content_rect().center() - egui::vec2(170.0, 70.0));
    window.show(ctx, |ui| {
        ui.set_width(340.0);
        match downloading {
            _ if ready => {
                ui.label(RichText::new(format!("{} is downloaded and ready.", m.name)).strong());
                if waits {
                    ui.label("Select Subject runs on the image it was asked for once that image is free.");
                }
                ui.add_space(4.0);
                close = ui.button("OK").clicked();
            }
            Some(d) if d.stopping() => {
                ui.label("Stopping the download…");
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            }
            Some(d) => {
                let (done, of, f) = d.progress();
                ui.add(egui::ProgressBar::new(f).text(format!("{}%", (f * 100.0).floor())));
                ui.label(format!("Downloading: {} of {}", megabytes(done), megabytes(of)));
                // How fast, and how long is left, once it has been going a moment.
                let (secs, came) = (w.began.elapsed().as_secs_f64(), done.saturating_sub(w.from) as f64);
                if secs >= 1.0 && came > 0.0 {
                    let rate = came / secs;
                    let left = of.saturating_sub(done) as f64 / rate;
                    let said = format!("{}/s, about {} left", megabytes(rate as u64), time_left(left));
                    ui.label(RichText::new(said).color(weak));
                }
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let tip = "Stop the download; what came is kept, and the next download goes on from it.";
                    stop = ui.button("Stop").on_hover_text(tip).clicked();
                    let tip = "Close this window; the download goes on, shown in the status bar.";
                    close = ui.button("Hide").on_hover_text(tip).clicked();
                });
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            }
            // Ended, and not downloaded: the message says why (`downloaded`).
            None => close = true,
        }
    });
    if stop {
        st.stop_download();
    }
    if close || !open {
        st.ai.watching = None;
    }
}

/// `secs` seconds, in words: "40 s", "3 min 20 s", "1 h 5 min".
fn time_left(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min {} s", s / 60, s % 60),
        _ => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}

/// The models (Preferences › AI models): each with what it is for, its size and license, and
/// whether it is downloaded (or being), to download or delete; and where they are kept.
fn models_ui(ui: &mut egui::Ui, st: &mut AppState) {
    use crate::ai::megabytes;
    let weak = st.palette.weak_text;
    let token_kept = st.ai.token_kept() == Ok(true);
    // (A gated model's download asks for a token, begun or not.)
    let needs_token = "Keep a Hugging Face token of yours below first.";
    ui.add_space(12.0);
    ui.label(RichText::new("Models").strong());
    let mut asked: Option<(&'static opal_ai::catalog::Model, bool)> = None;
    // One after another, each's words wrapped at the page's width.
    for m in opal_ai::catalog::MODELS {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(m.name).strong());
            ui.label(RichText::new(format!("({})", m.task.name())).color(weak));
        });
        ui.label(RichText::new(m.about).small().color(weak));
        ui.horizontal_wrapped(|ui| {
            ui.hyperlink_to(RichText::new(format!("{} license", m.license.name)).small(), m.license.url);
            ui.label(RichText::new(format!("(allows {})", m.license.allows)).small().color(weak));
        });
        if let Some(page) = m.gated {
            gated_ui(ui, page);
        }
        let downloading = st.ai.download.as_ref().filter(|d| std::ptr::eq(d.model, m));
        ui.horizontal(|ui| match downloading {
            Some(d) => {
                let (done, of, _) = d.progress();
                ui.label(format!("Downloading: {} of {}", megabytes(done), megabytes(of)));
            }
            None if st.ai.store.has(m) => {
                ui.label(format!("Downloaded, {}", megabytes(m.bytes())));
                let tip = "Take it off this computer; it can be downloaded again.";
                if ui.button("Delete").on_hover_text(tip).clicked() {
                    asked = Some((m, false));
                }
            }
            // A download stopped or cut off: what came, to go on from or take away.
            None => match st.ai.store.begun(m) {
                0 => {
                    ui.label(RichText::new(format!("{}, not downloaded", megabytes(m.bytes()))).color(weak));
                    let download = egui::Button::new(format!("{}  Download", icons::DOWNLOAD));
                    let download = ui.add_enabled(m.gated.is_none() || token_kept, download);
                    if download.on_disabled_hover_text(needs_token).clicked() {
                        asked = Some((m, true));
                    }
                }
                begun => {
                    ui.label(format!("Downloaded {} of {}", megabytes(begun), megabytes(m.bytes())));
                    let go_on = egui::Button::new(format!("{}  Go on", icons::DOWNLOAD));
                    let go_on = ui.add_enabled(m.gated.is_none() || token_kept, go_on);
                    if go_on.on_disabled_hover_text(needs_token).clicked() {
                        asked = Some((m, true));
                    }
                    if ui.button("Delete").on_hover_text("Take away what was downloaded.").clicked() {
                        asked = Some((m, false));
                    }
                }
            },
        });
        ui.separator();
    }
    ui.label(RichText::new(format!("Kept in {}", st.ai.store.dir().display())).small().color(weak));
    ui.add_space(12.0);
    ui.label(RichText::new("Hugging Face token").strong());
    token_ui(ui, st, true);
    match asked {
        Some((m, true)) => st.download_model(m, None),
        Some((m, false)) => st.delete_model(m),
        None => {}
    }
}

/// What it takes to download a gated model, whose page is `page`.
fn gated_ui(ui: &mut egui::Ui, page: &str) {
    ui.horizontal_wrapped(|ui| {
        ui.label("It is downloaded with your Hugging Face account, once that account has accepted its terms on");
        ui.hyperlink_to("its page", page);
        ui.label("(signed in there), with a token of it.");
    });
}

/// Wipes the Hugging Face token typed but not kept, and why it was refused: once the dialog
/// it was typed in is closed, it is not kept even in memory.
fn forget_typed(st: &mut AppState) {
    zeroize::Zeroize::zeroize(&mut st.ai.token_typed);
    st.ai.token_refused = None;
}

/// Keeps the Hugging Face token pasted; whether it is kept (if not, why is shown by the field).
fn keep_token(st: &mut AppState) -> bool {
    match crate::secret::keep(&st.ai.token_typed) {
        Ok(()) => {
            forget_typed(st);
            st.ai.token_now(true);
            true
        }
        Err(why) => {
            st.ai.token_refused = Some(why);
            false
        }
    }
}

/// The user's Hugging Face token (see `secret`): whether one is kept, to forget; or else a
/// field to paste one in, kept by its button (or by Enter, if `enter_keeps`: else the dialog
/// it is in takes Enter), and why none could be read, if that is so. Whether one is kept.
fn token_ui(ui: &mut egui::Ui, st: &mut AppState, enter_keeps: bool) -> bool {
    let weak = st.palette.weak_text;
    let kept = st.ai.token_kept();
    if kept == Ok(true) {
        let mut kept = true;
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("A token of yours is kept {}.", crate::secret::KEPT_IN));
            let tip = "Take it away: no gated model is downloaded again till you keep another.";
            if ui.button("Forget it").on_hover_text(tip).clicked() {
                match crate::secret::forget() {
                    Ok(()) => {
                        st.ai.token_now(false);
                        kept = false;
                    }
                    Err(why) => st.message(
                        MessageKind::Error,
                        "Hugging Face token",
                        format!("It could not be forgotten: {why}."),
                    ),
                }
            }
        });
        return kept;
    }
    if let Err(why) = kept {
        ui.colored_label(ui.visuals().error_fg_color, format!("Your token could not be read: {why}."));
    }
    let mut kept_now = false;
    ui.horizontal(|ui| {
        let label = ui.label("Token");
        let field = egui::TextEdit::singleline(&mut st.ai.token_typed).password(true).hint_text("hf_…");
        let field = ui.add(field.desired_width(240.0)).labelled_by(label.id);
        if field.changed() {
            st.ai.token_refused = None;
        }
        let entered = enter_keeps && field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.add_enabled(!st.ai.token_typed.trim().is_empty(), egui::Button::new("Keep")).clicked() || entered {
            kept_now = keep_token(st);
        }
    });
    if let Some(why) = &st.ai.token_refused {
        ui.colored_label(ui.visuals().error_fg_color, why);
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new("Make one at").small().color(weak));
        ui.hyperlink_to(RichText::new("huggingface.co/settings/tokens").small(), crate::ai::TOKENS_PAGE);
        ui.label(
            RichText::new(format!(
                "(of the Read type; a fine-grained one needs read access to public gated repositories). It \
                 is kept {}, not in the preferences, and sent to Hugging Face alone, when a gated model is \
                 downloaded.",
                crate::secret::KEPT_IN
            ))
            .small()
            .color(weak),
        );
    });
    kept_now
}

fn preferences(ctx: &egui::Context, st: &mut AppState) {
    if !st.prefs_open {
        return;
    }
    let mut open = true;
    let mut changed = false;
    let palette = st.palette;
    egui::Window::new(format!("{}  Preferences", icons::SETTINGS))
        .open(&mut open)
        .default_pos(ctx.content_rect().center())
        .pivot(egui::Align2::CENTER_CENTER)
        .default_size([560.0, 420.0])
        .collapsible(false)
        .show(ctx, |ui| {
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(130.0);
                    for (i, s) in SECTIONS.iter().enumerate() {
                        let n =
                            st.prefs.defs().iter().filter(|d| d.section == *s && st.prefs.is_changed(d.key)).count();
                        let label = if n > 0 { format!("{s}  ●") } else { (*s).to_owned() };
                        ui.selectable_value(&mut st.prefs_section, i, label);
                    }
                    ui.add_space(12.0);
                    if ui.button("Reset all").on_hover_text("Put every preference back to its default").clicked() {
                        st.prefs.reset_all();
                        changed = true;
                    }
                });
                ui.separator();
                ui.vertical(|ui| {
                    let section = SECTIONS[st.prefs_section.min(SECTIONS.len() - 1)];
                    ui.heading(section);
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        changed |= settings::settings_ui(ui, &mut st.prefs, Show::Section(section), &palette, section);
                        if section == "AI models" {
                            models_ui(ui, st);
                        }
                    });
                });
            });
        });
    st.prefs_open = open;
    if !open {
        forget_typed(st);
    }
    if changed {
        st.apply_prefs(ctx);
        st.settings_touched();
    }
}

fn about(ctx: &egui::Context, st: &mut AppState) {
    if !st.about_open {
        return;
    }
    let mut open = true;
    egui::Window::new("About Opal Studio")
        .open(&mut open)
        .default_pos(ctx.content_rect().center())
        .pivot(egui::Align2::CENTER_CENTER)
        .collapsible(false)
        .resizable(false)
        .show(ctx, |ui| {
            ui.heading(format!("Opal Studio {}", env!("CARGO_PKG_VERSION")));
            ui.label("A 2D graphics editor. Free software under the GNU General Public License, version 3 or later.");
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "Built with egui, wgpu and the image crate. Icons: Microsoft Fluent UI System Icons (MIT).",
                )
                .small(),
            );
            ui.add_space(6.0);
            egui::Grid::new("about").num_columns(2).show(ui, |ui| {
                ui.label("Graphics");
                ui.label(format!("{} ({})", st.gpu.adapter, st.gpu.backend));
                ui.end_row();
                ui.label("GPU memory");
                ui.label(match st.gpu.memory {
                    Some((used, budget)) => format!("{} used of {} available", bytes(used), bytes(budget)),
                    None => "not reported on this system".to_owned(),
                });
                ui.end_row();
                ui.label("Canvas textures");
                ui.label(st.gpu.textures.to_string());
                ui.end_row();
                ui.label("Settings");
                ui.label(
                    crate::config::settings_path()
                        .map_or("(no settings folder)".to_owned(), |p| p.display().to_string()),
                );
                ui.end_row();
            });
        });
    st.about_open = open;
}

fn gallery(ctx: &egui::Context, st: &mut AppState) {
    if !st.gallery_open {
        return;
    }
    let mut open = true;
    egui::Window::new("Widget gallery")
        .open(&mut open)
        .default_pos(ctx.content_rect().center())
        .pivot(egui::Align2::CENTER_CENTER)
        .default_size([380.0, 560.0])
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| st.gallery.ui(ui));
        });
    st.gallery_open = open;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_save_run_s_note_keeps_to_the_top_of_the_canvases_above_the_image_asked_about() {
        use crate::state::{Background, NewImage};
        let mut st = AppState::new();
        for _ in 0..4 {
            st.create_image(&NewImage { width: 8, height: 8, background: Background::White, resolution: 72.0 });
        }
        let window = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1400.0, 860.0));
        // Tiled two by two below the ribbon, the image asked about bottom right: the note goes
        // above it, at the canvases' top, not at its own (the window's middle, where the
        // system's dialog opens).
        let corners = [[0.0, 130.0, 700.0, 495.0], [700.0, 130.0, 1400.0, 495.0], [0.0, 495.0, 700.0, 860.0]];
        let rects = corners.iter().chain([&[700.0, 495.0, 1400.0, 860.0]]);
        for (d, &[x0, y0, x1, y1]) in st.docs.iter_mut().zip(rects) {
            d.view.screen_rect = egui::Rect::from_min_max(egui::pos2(x0, y0), egui::pos2(x1, y1));
        }
        let ids: Vec<_> = st.docs.iter().map(|d| d.id).collect();
        st.shown.clone_from(&ids);
        assert_eq!(save_run_note_top(&st, Some(ids[3]), window), egui::pos2(1050.0, 146.0));
        // Never drawn yet (a tab behind another, brought to the front this frame): the window's
        // middle, not another image's column.
        st.docs[3].view.screen_rect = egui::Rect::NOTHING;
        st.shown.pop();
        assert_eq!(save_run_note_top(&st, Some(ids[3]), window), egui::pos2(700.0, 146.0));
    }

    #[test]
    fn time_left_is_said_in_words() {
        assert_eq!(
            (time_left(0.4), time_left(40.0), time_left(200.0)),
            ("0 s".into(), "40 s".into(), "3 min 20 s".into())
        );
        assert_eq!(time_left(3900.0), "1 h 5 min");
    }

    #[test]
    fn a_canvas_larger_than_memory_allows_says_so() {
        use crate::memory::Free;
        let plain = size_note(1000, 1000, Some(Free::memory(1 << 30)));
        assert_eq!(plain, "1.0 megapixels; a layer covering it all takes about 8 MB of memory");
        let huge = size_note(MAX_SIDE, MAX_SIDE, Some(Free::memory(16_000_000_000)));
        assert!(huge.contains("720.0 GB") && huge.contains("more than the 16.0 GB free:"), "{huge}");
        // With room on disk for tiles past memory.
        let disk = Some(Free { memory: 16_000_000_000, reclaimable: 0, disk: 100_000_000_000, resident: 0 });
        let note = size_note(MAX_SIDE, MAX_SIDE, disk);
        assert!(note.contains("more than the 116.0 GB free in memory and on disk"), "{note}");
        assert!(!size_note(30_000, 30_000, disk).contains("more than"), "7.2 GB fits");
        assert!(!size_note(MAX_SIDE, MAX_SIDE, None).contains("free"), "said without knowing");
    }

    #[test]
    fn a_held_print_size_is_taken_afresh_once_the_resolution_changed_otherwise() {
        let ctx = egui::Context::default();
        let id = egui::Id::unique("held-print-test");
        let (mut w, mut h) = (2550, 3300);
        let step = |w: &mut u32, h: &mut u32, before: f64, after: f64| {
            let mut out =
                ctx.run_ui(Default::default(), |ui| hold_print_size(ui, id, (&mut *w, &mut *h), before, after));
            out.textures_delta.clear();
        };
        // Held from 300 to 150 ppi: 8.5 × 11 in.
        step(&mut w, &mut h, 300.0, 150.0);
        assert_eq!((w, h), (1275, 1650));
        // Then, not held, from 150 to 100: the pixels stay, and it prints 12.75 × 16.5 in.
        // Held again from 100 to 200: that print size, not the 8.5 × 11 held before.
        step(&mut w, &mut h, 100.0, 200.0);
        assert_eq!((w, h), (2550, 3300));
    }
}
