//! Tests of the whole application through its interface: simulated input on the real app,
//! rendered with wgpu as it would be on screen.

use crate::app::OpalApp;
use crate::commands::Cmd;
use crate::file_dialog::testing::saves_asked;
use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

/// Held by each test while it uses the GPU. The harness renders with WARP, Windows' software
/// rasterizer, which crashed (an access violation in its shader compiler) when several
/// tests compiled shaders on their own devices at the same time.
pub(crate) fn gpu_lock() -> std::sync::MutexGuard<'static, ()> {
    static GPU: std::sync::Mutex<()> = std::sync::Mutex::new(());
    GPU.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn harness() -> Harness<'static, OpalApp> {
    harness_of([1400.0, 860.0])
}

/// A harness whose window is `size` points.
fn harness_of(size: [f32; 2]) -> Harness<'static, OpalApp> {
    Harness::builder().with_size(size).with_max_steps(12).wgpu().build_eframe(|cc| OpalApp::for_tests(cc))
}

/// Saves the harness's current rendering as `<name>.png` in the temporary folder (for
/// looking at during development) and returns the image.
fn render(h: &mut Harness<'static, OpalApp>, name: &str) -> image::RgbaImage {
    let img = h.render().expect("the app renders");
    let path = std::env::temp_dir().join(format!("opal-ui-{name}.png"));
    img.save(&path).expect("the rendering saves");
    img
}

#[test]
fn the_new_image_dialog_creates_a_document() {
    let _gpu = gpu_lock();
    let mut h = harness();
    h.run();
    h.get_by_label("New").click();
    h.run();
    h.get_by_label("Create").click();
    h.run();
    let st = h.state().state();
    assert_eq!(st.docs.len(), 1);
    assert_eq!(st.active().unwrap().doc().canvas.width, st.last_new.width);
}

#[test]
fn a_paper_size_makes_an_image_of_its_size_at_its_resolution() {
    let _gpu = gpu_lock();
    let mut h = harness();
    h.state_mut().state_mut().set_unit(opal_core::units::Unit::In);
    h.run();
    h.get_by_label("New").click();
    h.run();
    h.get_by_label("Letter").click();
    h.run();
    render(&mut h, "new-image-letter");
    h.get_by_label("Create").click();
    h.run();
    let d = h.state().state().active().unwrap().doc();
    assert_eq!((d.canvas.width, d.canvas.height, d.resolution), (2550, 3300, 300.0));
    // Resize Image shows it in inches, and how large it prints.
    h.state_mut().state_mut().queue.push(Cmd::ResizeImage);
    h.run();
    assert!(h.query_by_label_contains("prints 8.5 × 11 in").is_some(), "the print size is not told");
    render(&mut h, "resize-image-inches");
}

#[test]
fn the_rulers_take_a_strip_beside_the_view_and_ctrl_r_hides_them() {
    let _gpu = gpu_lock();
    let mut h = harness();
    new_image(&mut h, 400, 300, 100.0);
    h.state_mut().state_mut().set_unit(opal_core::units::Unit::In);
    h.run();
    let view = |h: &Harness<'static, OpalApp>| h.state().state().active().unwrap().view.screen_rect;
    let with = view(&h);
    render(&mut h, "rulers");
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::R);
    h.run();
    assert!(!h.state().state().prefs.bool("canvas.rulers"), "Ctrl+R did not hide them");
    let without = view(&h);
    let inset = crate::rulers::THICK;
    assert_eq!((with.min - without.min), egui::vec2(inset, inset), "the rulers took no strip");
    assert_eq!(with.max, without.max);
}

#[test]
fn counting_from_the_layer_being_moved_counts_from_where_it_was() {
    let _gpu = gpu_lock();
    let mut h = harness();
    new_image(&mut h, 1000, 300, 100.0);
    // A paste put at a fractional place left of the canvas (x -20.3) and applied: a layer
    // whose bounds are fractional.
    put_on_clipboard(&mut h, pasted(50, 40, [1.0, 0.0, 0.0, 1.0]));
    h.event(egui::Event::Paste(String::new()));
    h.run();
    {
        let d = h.state_mut().state_mut().active_mut().unwrap();
        let m = d.transform.as_ref().unwrap().current.then(opal_core::geom::Affine::translate(-495.3, 0.0));
        d.set_box(m, None);
    }
    h.key_press(egui::Key::Enter);
    h.run();
    let layer = h.state().state().active().unwrap().active_layer().unwrap();
    // Counting from its own top-left corner, it is transformed with the fields open, its
    // position given at its center (where shown from a fractional point, a number shown
    // does not come back the same).
    {
        let st = h.state_mut().state_mut();
        st.set_unit(opal_core::units::Unit::In);
        st.prefs.set("transform.reference", crate::settings::Value::Choice("center".into()));
        st.box_numbers = true;
        st.active_mut().unwrap().origin =
            crate::box_fields::Origin { base: crate::box_fields::Base::Layer(layer), point: 0 };
    }
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::T);
    h.run();
    for _ in 0..10 {
        h.key_press(egui::Key::ArrowRight);
    }
    h.run();
    let d = h.state().state().active().unwrap();
    assert!(d.transform.is_some(), "the box did not open");
    assert_eq!(d.origin.base, crate::box_fields::Base::Layer(layer), "the choice was dropped while it moved");
    assert_eq!(d.fit_rect, None, "a rectangle was kept though none was typed");
    // Its center moved 10 px from where it was: 35 px (0.35 in) right of where its top-left
    // corner was, which is what the fields count from.
    let shows = |h: &Harness<'static, OpalApp>, v: f64| {
        h.query_all(
            egui_kittest::kittest::by().predicate(move |n| n.numeric_value().is_some_and(|x| (x - v).abs() < 1e-6)),
        )
        .count()
    };
    assert!(shows(&h, 0.35) >= 1, "not counted from where the layer was");
}

#[test]
fn the_print_size_button_on_a_placed_file_switches_it_and_is_remembered() {
    let _gpu = gpu_lock();
    let mut h = harness();
    new_image(&mut h, 400, 300, 100.0);
    // A 90-pixel file at 300 ppi: 30 pixels at its print size here.
    let path = std::env::temp_dir().join(format!("opal-ui-place-{}.jpg", std::process::id()));
    crate::paste::testing::white_jpeg(&path, 90, 60, Some([300, 300]));
    h.state_mut().state_mut().place_file(&path, None, true).unwrap();
    std::fs::remove_file(&path).ok();
    h.run();
    let width = |h: &Harness<'static, OpalApp>| box_params(h).width;
    assert_eq!(width(&h), 30.0);
    h.get_by_label(&crate::icons::PRINT_SIZE.to_string()).click();
    h.run();
    assert_eq!(width(&h), 90.0, "the button did not switch it to pixel for pixel");
    assert!(!h.state().state().prefs.bool("transform.place_print_size"), "the choice was not remembered");
}

/// In the starting layout, the tool settings (cut short above the layers) show that there is
/// more of them: their scroll bar shows without the pointer on it.
#[test]
fn a_panel_cut_short_shows_its_scroll_bar() {
    let _gpu = gpu_lock();
    let mut h = harness();
    pasting(&mut h);
    h.run();
    // Marks unlike the panel in the strip kept for the bar at the pane's right edge, beside
    // its first rows (where the handle is, nothing scrolled yet).
    let pane = h.state().pane_rect(crate::app::Pane::ToolSettings);
    let strip = h.ctx.global_style().spacing.scroll.allocated_width();
    let panel = h.ctx.global_style().visuals.panel_fill;
    let img = render(&mut h, "scroll-bar");
    let px = |v: f32| (v * h.ctx.pixels_per_point()) as u32;
    let bar = (px(pane.right() - strip)..px(pane.right()))
        .flat_map(|x| (px(pane.top())..px(pane.top() + 40.0)).map(move |y| (x, y)))
        .filter(|&(x, y)| img.get_pixel(x, y)[0].abs_diff(panel.r()) > 30)
        .count();
    assert!(bar > 0, "no scroll bar shows right of the tool settings");
}

/// Asserts that the tool settings show each of `fields` (a name, and the value its field
/// shows) whole, without scrolling.
fn in_the_tool_settings(h: &Harness<'static, OpalApp>, fields: &[(&str, f64)]) {
    let pane = h.state().pane_rect(crate::app::Pane::ToolSettings);
    for &(what, v) in fields {
        let field = h.get(field_showing(v, 1e-6, false)).rect();
        assert!(pane.contains_rect(field), "the {what} field is out of sight: {field:?}, the pane {pane:?}");
    }
}

/// In the starting layout, the tool settings (short there, above the layers) show a paste's
/// position and size without scrolling.
#[test]
fn the_tool_settings_show_a_paste_s_numbers_without_scrolling() {
    let _gpu = gpu_lock();
    let mut h = harness();
    pasting(&mut h);
    h.run();
    let p = box_params(&h);
    in_the_tool_settings(&h, &[("x", p.x), ("y", p.y), ("width", p.width), ("height", p.height)]);
}

/// In the starting layout, in a window maximized on a full-HD screen at 125% (864 points tall,
/// less the taskbar's 48 and the title bar's 31 or so), the tool settings show the crop box's
/// size without scrolling, after the crop tool's own settings.
#[test]
fn the_tool_settings_show_the_crop_box_s_numbers_without_scrolling() {
    let _gpu = gpu_lock();
    let mut h = harness_of([1400.0, 780.0]);
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Crop);
    image_of(&mut h, 400, 300);
    h.run();
    in_the_tool_settings(&h, &[("width", 400.0), ("height", 300.0)]);
}

/// What a tool or the transform box does is said by the status bar, and by the heading of the
/// tool settings on hover, not in them.
#[test]
fn the_status_bar_and_the_heading_say_what_the_canvas_does() {
    use egui_kittest::kittest::by;
    let _gpu = gpu_lock();
    let mut h = harness();
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Crop);
    image_of(&mut h, 400, 300);
    h.run();
    // Where it shows (egui also gives each hover text to screen readers, in a node not drawn).
    let said = |h: &Harness<'static, OpalApp>, does: &str| {
        let shown = by().label_contains(does).predicate(|n| n.bounding_box().is_some());
        h.query_all(shown).map(|n| n.rect()).collect::<Vec<_>>()
    };
    let crop = crate::tools::ToolId::Crop.info().description;
    let pane = h.state().pane_rect(crate::app::Pane::ToolSettings);
    let in_status_bar = |r: &egui::Rect| r.top() > pane.bottom() && r.left() < pane.left();
    let shown = said(&h, crop);
    assert!(shown.len() == 1 && in_status_bar(&shown[0]), "the crop tool's description: {shown:?}");
    // On the heading, it shows on hover.
    h.get(on_side(by().label("Crop").role(egui::accesskit::Role::Label), false)).hover();
    for _ in 0..8 {
        h.step();
    }
    assert_eq!(said(&h, crop).len(), 2, "the heading does not say on hover what the tool does");
    // While a box is open, the canvas moves it, and the status bar says how.
    h.event(egui::Event::PointerGone);
    put_on_clipboard(&mut h, pasted(50, 40, [1.0, 0.0, 0.0, 1.0]));
    h.event(egui::Event::Paste(String::new()));
    h.run();
    let shown = said(&h, crate::transform_ui::HINT);
    assert!(shown.len() == 1 && in_status_bar(&shown[0]), "the box's hint: {shown:?}");
    // And the box's heading says it on hover.
    h.get(on_side(by().label("Paste").role(egui::accesskit::Role::Label), false)).hover();
    for _ in 0..8 {
        h.step();
    }
    assert_eq!(said(&h, crate::transform_ui::HINT).len(), 2, "the box's heading does not say on hover how it is used");
}

/// The window is put all where windows go on its monitor, once: left where it is if it is,
/// moved there if it fits, maximized if not; nothing done while it is minimized; and in the
/// interface's zoom as in none.
#[test]
fn the_window_is_put_where_windows_go_on_its_monitor() {
    use egui::{Rect, ViewportCommand, pos2, vec2};
    let _gpu = gpu_lock();
    // A full-HD screen's room for windows, and a 1440p one's, in physical pixels.
    let full_hd = crate::app::full_hd_work_area;
    fn qhd(_: egui::Pos2) -> Option<Rect> {
        Some(Rect::from_min_max(pos2(0.0, 0.0), pos2(2560.0, 1400.0)))
    }
    // The commands asked for in two frames, on a monitor whose room is `room`, of a window whose
    // content is `content` physical pixels at `at` (its frame's corner: a title bar of 31
    // above, borders of 8 unseen about the rest), in an interface zoomed `zoom`, minimized
    // for the first frame if `minimized`.
    let asked = |content: [f32; 2], at: [f32; 2], room: fn(egui::Pos2) -> Option<Rect>, zoom: f32, minimized: bool| {
        let mut h = harness();
        h.state_mut().set_work_area(room);
        h.ctx.set_zoom_factor(zoom);
        h.run();
        let inner = Rect::from_min_size(pos2(at[0] + 8.0, at[1] + 31.0), content.into());
        let outer = Rect::from_min_max(at.into(), inner.max + vec2(8.0, 8.0));
        let in_points = |r: Rect| Rect::from_min_max(r.min / zoom, r.max / zoom);
        let mut frames = Vec::new();
        for frame in 0..3 {
            let root = h.input_mut().viewports.entry(egui::ViewportId::ROOT).or_default();
            root.outer_rect = Some(in_points(outer));
            root.inner_rect = Some(in_points(inner));
            root.minimized = Some(minimized && frame == 0);
            h.step();
            let output = h.output().viewport_output.get(&egui::ViewportId::ROOT);
            let cmds = output.map(|v| v.commands.clone()).unwrap_or_default();
            frames.push(
                cmds.into_iter()
                    .filter(|c| matches!(c, ViewportCommand::Maximized(_) | ViewportCommand::OuterPosition(_)))
                    .collect::<Vec<_>>(),
            );
        }
        assert!(frames[2].is_empty(), "asked again: {frames:?}");
        if minimized {
            assert!(frames[0].is_empty(), "asked while minimized: {frames:?}");
        }
        frames.into_iter().flatten().collect::<Vec<_>>()
    };
    let start = crate::app::START_SIZE;
    // In the middle of a full-HD screen at 100%: left where it is.
    assert_eq!(asked(start, [232.0, 50.0], full_hd, 1.0, false), []);
    // Cascaded down, its bottom under the taskbar: moved into the middle, once restored.
    let moved = asked(start, [300.0, 150.0], full_hd, 1.0, true);
    let shown = vec2(start[0], start[1] + 31.0);
    let corner = pos2(960.0, 516.0) - shown / 2.0 - vec2(8.0, 0.0);
    assert_eq!(moved, [ViewportCommand::OuterPosition(corner)], "not moved into the room");
    // At 125% (its content a quarter larger): too tall, maximized.
    let large = [start[0] * 1.25, start[1] * 1.25];
    assert_eq!(asked(large, [0.0, 0.0], full_hd, 1.0, false), [ViewportCommand::Maximized(true)]);
    // On a 1440p screen, the interface zoomed 125%: the window fits, and is left.
    assert_eq!(asked(start, [560.0, 200.0], qhd, 1.25, false), [], "the zoom made it not fit");
}

/// What the status bar's row shows in a window `height` points tall, in the order it is read
/// out: the first (its text, which `says` begins, as the test asserts), and the parts after it;
/// each as what it says and where.
fn status_bar(h: &Harness<'static, OpalApp>, height: f32, says: &str) -> (egui::Rect, Vec<(String, egui::Rect)>) {
    use egui_kittest::kittest::{NodeT, by};
    let in_bar = by().predicate(move |n| {
        n.bounding_box().is_some_and(|b| b.y0 > f64::from(height) - 30.0 && b.y1 <= f64::from(height))
    });
    // A label's text is its value.
    let text = |n: &egui_kittest::Node| {
        let a = n.accesskit_node();
        a.label().or(a.value()).unwrap_or_default()
    };
    let mut shown: Vec<(String, egui::Rect)> =
        h.query_all(in_bar).map(|n| (text(&n), n.rect())).filter(|(t, _)| !t.is_empty()).collect();
    assert!(!shown.is_empty(), "the status bar shows nothing");
    let (first, said) = shown.remove(0);
    assert!(first.contains(says), "what is read first is not the text: {first:?}, then {shown:?}");
    (said, shown)
}

/// The text of the status bar while a paste's box is open (its start).
fn box_hint() -> &'static str {
    &crate::transform_ui::HINT[..20]
}

/// In a window as narrow as one can be, what the canvas does is read out first in the status
/// bar, and shows, cut short, left of its parts, which leave it room by leaving out the least
/// needed of them.
#[test]
fn the_status_bar_cuts_short_what_does_not_fit() {
    let _gpu = gpu_lock();
    let mut h = harness_of([720.0, 600.0]);
    pasting(&mut h);
    // In millimetres, the canvas's size is long, and with the pointer's place too the parts do
    // not all fit.
    h.state_mut().state_mut().set_unit(opal_core::units::Unit::Mm);
    h.event(egui::Event::PointerMoved(egui::pos2(250.0, 300.0)));
    h.run();
    assert!(h.state().state().gpu.memory.is_some(), "no GPU memory to leave out");
    assert!(h.state().state().cursor_shown.is_some(), "the pointer is not over the canvas");
    let (hint, parts) = status_bar(&h, 600.0, box_hint());
    assert!(hint.width() >= 155.0, "the parts leave it too little room: {hint:?}");
    for (label, r) in &parts {
        assert!(r.left() >= hint.right(), "{label:?} runs over what the canvas does: {r:?} {hint:?}");
    }
    assert!(!parts.iter().any(|(l, _)| l.starts_with("GPU")), "the least needed part was kept: {parts:?}");
    assert!(parts.iter().any(|(l, _)| l.ends_with("ppi")), "a part more needed was left out: {parts:?}");
}

/// About the width where the status bar's parts no longer all fit, the text keeps its room, no
/// part runs over it, and which parts show holds from frame to frame: a part is as wide
/// wherever it stands (first, or after a separator).
#[test]
fn the_status_bar_holds_about_where_a_part_is_left_out() {
    let _gpu = gpu_lock();
    let mut h = harness();
    pasting(&mut h);
    // Parts of widths that hold: the size in millimetres, the GPU's memory fixed, no scripts and
    // no tiles on disk (whatever other tests do with the tile store).
    h.state_mut().state_mut().set_unit(opal_core::units::Unit::Mm);
    h.state_mut().pin_gpu_memory((212 << 20, 48 << 30));
    h.state_mut().pretend_status(0, 0);
    h.run();
    let gap = h.ctx.global_style().spacing.item_spacing.x;
    let [width, height] = [h.ctx.content_rect().width(), h.ctx.content_rect().height()];
    let room = crate::app::STATUS_TEXT_ROOM;
    // Where they would just fit: the text's start, its room and the gap after it, and the parts
    // from where they begin to the window's edge.
    let (said, parts) = status_bar(&h, height, box_hint());
    assert!(parts.iter().any(|(t, _)| t.starts_with("GPU")), "no GPU part: {parts:?}");
    let left = parts.iter().map(|(_, r)| r.left()).fold(f32::INFINITY, f32::min);
    let fits = said.left() + room + gap + (width - left);
    for i in 0..14 {
        let width = (fits - 20.0 + 2.0 * i as f32).round();
        h.set_size(egui::vec2(width, height));
        h.run();
        let mut seen = Vec::new();
        for _ in 0..3 {
            h.step();
            let (said, parts) = status_bar(&h, height, box_hint());
            let left = parts.iter().map(|(_, r)| r.left()).fold(f32::INFINITY, f32::min);
            assert!(said.right() <= left - gap + 0.5, "at {width}, a part runs over the text: {said:?} {parts:?}");
            let has = left - gap - said.left();
            assert!(has >= room - 0.5, "at {width}, the text has {has} points: {parts:?}");
            seen.push(parts.iter().map(|(t, _)| t.clone()).collect::<Vec<_>>());
        }
        assert!(seen.windows(2).all(|w| w[0] == w[1]), "at {width}, the parts shown change: {seen:?}");
        let gpu = seen[0].iter().any(|t| t.starts_with("GPU"));
        if width >= fits + 4.0 {
            assert!(gpu, "at {width}, where all fit, the GPU part was left out");
        } else if width <= fits - 4.0 {
            assert!(!gpu, "at {width}, where they do not all fit, the GPU part was kept");
        }
    }
}

/// The scripts part is drawn by what the frame read, not by the server read again (which
/// another thread may have changed meanwhile, a script leaving): here the server, there being
/// none, would say none are connected, and so none shut out.
#[test]
fn the_status_bar_s_scripts_part_is_drawn_by_what_the_frame_read() {
    use egui_kittest::kittest::by;
    let _gpu = gpu_lock();
    let mut h = harness();
    let connected = |h: &Harness<'static, OpalApp>| h.query(by().label_contains("A script is connected")).is_some();
    let let_in = |h: &Harness<'static, OpalApp>| h.query(by().label("Let in")).is_some();
    h.state_mut().pretend_status(1, 0);
    h.run();
    assert!(connected(&h), "not drawn as the frame read it");
    assert!(!let_in(&h), "shown as shut out, which it is not");
    // Read gone, it goes.
    h.state_mut().pretend_status(0, 0);
    h.run();
    assert!(!connected(&h) && !let_in(&h), "still shown");
}

/// The status bar is laid out again in the frame only where its parts grow past the room it
/// gave them: narrower, the next frame does.
#[test]
fn the_status_bar_takes_another_pass_only_where_its_parts_grow() {
    let _gpu = gpu_lock();
    let mut h = harness();
    pasting(&mut h);
    h.state_mut().pin_gpu_memory((212 << 20, 48 << 30));
    h.state_mut().pretend_status(0, 0);
    h.state_mut().state_mut().set_unit(opal_core::units::Unit::Mm);
    h.run();
    let passes = |h: &mut Harness<'static, OpalApp>| {
        let before = h.ctx.cumulative_pass_nr();
        h.step();
        h.ctx.cumulative_pass_nr() - before
    };
    assert_eq!(passes(&mut h), 1, "a frame with nothing changed took another pass");
    // In pixels, the canvas's size is shorter: no other pass.
    h.state_mut().state_mut().set_unit(opal_core::units::Unit::Px);
    assert_eq!(passes(&mut h), 1, "parts grown narrower took another pass");
    // In millimetres again, longer: another pass, so that it does not run over the text.
    h.state_mut().state_mut().set_unit(opal_core::units::Unit::Mm);
    assert_eq!(passes(&mut h), 2, "parts grown wider took no other pass");
}

/// The Presets menu beside a tool's name saves its settings under a name, applies them, and
/// deletes them.
#[test]
fn the_presets_menu_saves_applies_and_deletes_a_tool_s_settings() {
    use crate::settings::Value;
    use crate::tools::ToolId;
    use egui_kittest::kittest::by;
    let _gpu = gpu_lock();
    let mut h = harness();
    h.state_mut().state_mut().set_tool(ToolId::Crop);
    image_of(&mut h, 400, 300);
    let guides = |h: &Harness<'static, OpalApp>| h.state().state().tool_settings[&ToolId::Crop].get("crop.guides");
    let set_guides = |h: &mut Harness<'static, OpalApp>, v: &str| {
        let s = h.state_mut().state_mut().tool_settings.get_mut(&ToolId::Crop).unwrap();
        s.set("crop.guides", Value::Choice(v.to_owned()));
    };
    let saved = |h: &Harness<'static, OpalApp>| {
        h.state().state().presets.get(&ToolId::Crop).map(|p| p.keys().cloned().collect::<Vec<_>>()).unwrap_or_default()
    };
    let menu = |h: &mut Harness<'static, OpalApp>| {
        h.get(on_side(by().label("Presets").role(egui::accesskit::Role::Button), false)).click();
        h.run();
    };
    let naming = |h: &Harness<'static, OpalApp>| h.state().state().preset_name.clone();
    let save_as = |h: &mut Harness<'static, OpalApp>| {
        menu(h);
        h.get_by_label("Save as preset…").click();
        h.run();
    };
    set_guides(&mut h, "grid");
    h.run();
    // Saved under a name typed below the heading, which has the keyboard.
    save_as(&mut h);
    // Enter with no name keeps the keyboard there, for one to be typed.
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(h.query(focused()).is_some(), "Enter with no name let go of the keyboard");
    h.get(focused()).type_text("Gri");
    h.run();
    // Meanwhile another field takes the keyboard, and keeps it, and Esc in it leaves the name.
    h.get(field_showing(400.0, 1e-6, false)).click();
    h.run();
    h.get(focused()).type_text("5");
    h.key_press(egui::Key::Escape);
    h.run();
    assert_eq!(naming(&h).as_deref(), Some("Gri"), "the name took the keyboard, or Esc elsewhere dropped it");
    // Save as… again gives the name back the keyboard, as it was typed.
    save_as(&mut h);
    assert_eq!(naming(&h).as_deref(), Some("Gri"), "Save as… again forgot the name being typed");
    h.get(focused()).type_text("d");
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(saved(&h), ["Grid"]);
    assert!(naming(&h).is_none(), "the name is still being asked for");
    // Esc in the name lets it go.
    save_as(&mut h);
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(naming(&h).is_none(), "Esc did not let the name go");
    // Asked for while something else takes the panel from the next frame on (a paste, its box
    // opened at the end of the frame of the click), the name does not take the keyboard when
    // it shows again later. (The click and the paste in one frame: kittest gives each event
    // queued a frame of its own.)
    menu(&mut h);
    put_on_clipboard(&mut h, pasted(20, 20, [1.0, 0.0, 0.0, 1.0]));
    let at = h.get_by_label("Save as preset…").rect().center();
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let events = [egui::Event::PointerMoved(at), button(true), button(false), egui::Event::Paste(String::new())];
    h.input_mut().events.extend(events);
    h.step();
    h.run();
    assert!(h.state().state().active().unwrap().transform.is_some(), "the paste did not open its box");
    h.key_press(egui::Key::Escape);
    h.run();
    assert_eq!(naming(&h).as_deref(), Some(""), "the name was not shown again");
    assert!(h.query(focused()).is_none(), "the name took the keyboard long after it was asked to");
    // A name typed for one tool is let go when another is chosen.
    h.state_mut().state_mut().set_tool(ToolId::Move);
    h.run();
    h.state_mut().state_mut().set_tool(ToolId::Crop);
    h.run();
    assert!(naming(&h).is_none(), "a name typed for the crop tool was kept for another");
    // Applied from the menu.
    set_guides(&mut h, "none");
    h.run();
    menu(&mut h);
    h.get(by().label("Grid").role(egui::accesskit::Role::Button)).click();
    h.run();
    assert_eq!(guides(&h), Value::Choice("grid".to_owned()), "the preset was not applied");
    // Deleted from its submenu.
    menu(&mut h);
    h.get_by_label("Delete a preset").hover();
    h.run();
    h.get_by_label("Delete Grid").click();
    h.run();
    assert!(saved(&h).is_empty(), "the preset was not deleted");
}

/// A grid of a box's points is one stop for Tab, the point chosen, and the arrow keys move the
/// choice within it.
#[test]
fn a_grid_of_points_is_one_tab_stop_and_the_arrows_move_in_it() {
    use egui_kittest::kittest::by;
    let _gpu = gpu_lock();
    let mut h = harness();
    pasting(&mut h);
    h.state_mut().state_mut().box_numbers = true;
    h.run();
    let focus_on = |h: &Harness<'static, OpalApp>| {
        use egui_kittest::kittest::NodeT;
        h.get(focused()).accesskit_node().label().unwrap_or_default()
    };
    let chosen = |h: &Harness<'static, OpalApp>| h.state().state().prefs.choice("transform.reference");
    open_measuring(&mut h, true);
    // From the help button on the line saying how the position is measured (the last of the
    // help buttons by the box: the panel's own is atop it), Tab reaches the point chosen, then
    // the next menu.
    let help = || on_side(by().label(crate::box_fields::HELP_LABEL), true);
    h.query_all(help()).last().unwrap().focus();
    h.run();
    h.key_press(egui::Key::Tab);
    h.run();
    assert_eq!(focus_on(&h), "Box point: Top left");
    h.key_press(egui::Key::ArrowRight);
    h.run();
    h.key_press(egui::Key::ArrowDown);
    h.run();
    assert_eq!(chosen(&h), "center", "the arrows did not move the choice");
    assert_eq!(focus_on(&h), "Box point: Center", "the focus did not move with the choice");
    // At the grid's edge an arrow moves nothing, and the focus stays (egui, given the arrow,
    // would move it on to what lies that way: the header).
    h.key_press(egui::Key::ArrowUp);
    h.run();
    h.key_press(egui::Key::ArrowUp);
    h.run();
    assert_eq!(chosen(&h), "top");
    assert_eq!(focus_on(&h), "Box point: Top", "the focus left the grid at its edge");
    h.key_press(egui::Key::Tab);
    h.run();
    assert_eq!(focus_on(&h), "Measured from", "Tab went through the other points");
    // Shift+Tab goes back to the point chosen, past the others.
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::Tab);
    h.run();
    assert_eq!(focus_on(&h), "Box point: Top", "Shift+Tab went through the other points");
    // Arrows pressed between two frames each count (kittest gives each queued event a frame of
    // its own, so these go into one frame's input directly).
    for _ in 0..2 {
        let down = |pressed| egui::Event::Key {
            key: egui::Key::ArrowDown,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        h.input_mut().events.extend([down(true), down(false)]);
    }
    h.step();
    h.run();
    assert_eq!(chosen(&h), "bottom", "an arrow was lost");
    assert_eq!(focus_on(&h), "Box point: Bottom");
    // From the menu above a grid, the down arrow reaches the point chosen, not one chosen
    // before it.
    let menu = || on_side(by().label("Measured from").role(egui::accesskit::Role::ComboBox), true);
    h.get(menu()).focus();
    h.run();
    h.key_press(egui::Key::Tab);
    h.run();
    assert_eq!(focus_on(&h), "Measured from: Top left");
    h.key_press(egui::Key::ArrowRight);
    h.run();
    h.get(menu()).focus();
    h.run();
    h.key_press(egui::Key::ArrowDown);
    h.run();
    assert_eq!(focus_on(&h), "Measured from: Top", "the down arrow did not reach the point chosen");
}

/// A unit chosen in the menu below a box's numbers shows them in it in the same frame.
#[test]
fn a_unit_chosen_below_a_box_s_numbers_shows_them_in_it_at_once() {
    use egui_kittest::kittest::by;
    use opal_core::units::Unit;
    let _gpu = gpu_lock();
    let mut h = harness();
    pasting(&mut h);
    h.state_mut().state_mut().box_numbers = true;
    h.run();
    let x = box_params(&h).x;
    h.get(on_side(by().label("Units").role(egui::accesskit::Role::ComboBox), true)).click();
    h.run();
    h.get_by_label(Unit::In.name()).click();
    h.step();
    let shown = Unit::In.from_px(x, 100.0);
    assert!(
        h.query(box_field(shown, 1e-6)).is_some(),
        "x is not shown in inches ({shown}) in the frame they were chosen"
    );
}

#[test]
fn a_box_s_field_takes_an_expression_and_says_what_it_comes_to() {
    use egui_kittest::kittest::by;
    let _gpu = gpu_lock();
    let mut h = harness();
    pasting(&mut h);
    // Typed into the numbers by the box (the tool settings show the same).
    h.state_mut().state_mut().box_numbers = true;
    h.run();
    let x = |h: &Harness<'static, OpalApp>| box_params(h).x;
    let at = x(&h);
    open_measuring(&mut h, true);
    // The Measured from label is level with the menu it names, and the grid of points the position
    // counts from lies between the menu and what follows the fields.
    let by_the_box = |b| h.get(on_side(b, true)).rect();
    let label = by_the_box(by().label("Measured from").role(egui::accesskit::Role::Label));
    let menu = by_the_box(by().label("Measured from").role(egui::accesskit::Role::ComboBox));
    assert!(
        (label.center().y - menu.center().y).abs() < 1.0,
        "the Measured from label is not beside its menu: {label:?} {menu:?}"
    );
    let (first, last) =
        (by_the_box(by().label("Measured from: Top left")), by_the_box(by().label("Measured from: Bottom left")));
    let below = by_the_box(by().label("Fit into a rectangle"));
    assert!(
        menu.bottom() <= first.top() && last.bottom() <= below.top(),
        "the Measured from grid reaches into the rows beside it: {menu:?} {first:?} {last:?} {below:?}"
    );
    // A layer's edge, the box's own width, and a bare number in the field's unit (pixels):
    // shown whole, with what it comes to, below the field (which may be too narrow to show
    // it), while what is beside the field stays where it was.
    let beside = h.get(box_field(box_params(&h).y, 1e-6)).rect();
    type_into(&mut h, box_field(at, 1e-6), "Background.right - width - 10");
    let whole = h.query_all(by().label_contains("Background.right - width - 10  = 340 px")).count();
    assert_eq!(whole, 1, "what is typed, and what it comes to, are not shown whole");
    assert_eq!(h.get(box_field(box_params(&h).y, 1e-6)).rect(), beside, "what is beside the field moved");
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(x(&h), 340.0);
    // What cannot be worked out says why, and where; Enter keeps it, to be put right.
    type_into(&mut h, box_field(340.0, 1e-6), "Bakground.right");
    assert!(h.query_all(by().label_contains("no layer called “Bakground”")).count() >= 1, "the error is not shown");
    h.key_press(egui::Key::Enter);
    h.run();
    h.run();
    assert_eq!(x(&h), 340.0, "what could not be worked out moved the box");
    let kept = h.query_all(by().predicate(|n| n.value().as_deref() == Some("Bakground.right"))).count();
    assert!(kept >= 1, "the text was not kept to be put right");
    // Escape leaves the field as it was, and the box open (egui lets go of a field's focus
    // on Esc before the frame's keys are seen).
    h.key_press(egui::Key::Escape);
    h.run();
    let open = |h: &Harness<'static, OpalApp>| h.state().state().active().unwrap().transform.is_some();
    assert!(open(&h), "Esc in a field cancelled the box");
    assert_eq!(x(&h), 340.0);
    // Up brings back what was entered.
    h.get(box_field(340.0, 1e-6)).click();
    h.run();
    h.key_press(egui::Key::ArrowUp);
    h.run();
    let back = h.query_all(by().predicate(|n| n.value().as_deref() == Some("Background.right - width - 10"))).count();
    assert!(back >= 1, "Up did not bring back the last entry");
    h.key_press(egui::Key::Escape);
    h.run();
    // What was entered is kept with the settings, for the next session.
    // (A length's apart in each unit, as a bare number in it is in the unit.)
    let kept = h.state().state().field_entries.get("box.x.px").cloned().unwrap_or_default();
    assert_eq!(kept.first().map(String::as_str), Some("Background.right - width - 10"), "{kept:?}");
}

#[test]
fn a_field_brings_back_what_was_entered_in_an_earlier_session() {
    use egui_kittest::kittest::by;
    let _gpu = gpu_lock();
    let mut h = harness();
    // As loaded from the settings at start.
    let earlier = std::collections::BTreeMap::from([
        ("box.x.px".to_owned(), vec!["canvas.width / 3".to_owned()]),
        ("box.x.in".to_owned(), vec!["2".to_owned()]),
    ]);
    crate::number_field::load_entries(&h.ctx, earlier);
    pasting(&mut h);
    h.state_mut().state_mut().box_numbers = true;
    h.run();
    let at = box_params(&h).x;
    h.get(box_field(at, 1e-6)).click();
    h.run();
    h.key_press(egui::Key::ArrowUp);
    h.run();
    let back = h.query_all(by().predicate(|n| n.value().as_deref() == Some("canvas.width / 3"))).count();
    assert!(back >= 1, "the earlier session's entry did not come back");
    h.key_press(egui::Key::Escape);
    h.run();
}

#[test]
fn a_field_left_untouched_changes_nothing_and_tab_enters_what_was_typed() {
    let _gpu = gpu_lock();
    let mut h = harness();
    let st = h.state_mut().state_mut();
    st.create_image(&crate::state::NewImage {
        width: 400,
        height: 300,
        background: crate::state::Background::White,
        resolution: 300.0,
    });
    st.set_unit(opal_core::units::Unit::In);
    st.box_numbers = true;
    put_on_clipboard(&mut h, pasted(50, 40, [1.0, 0.0, 0.0, 1.0]));
    h.event(egui::Event::Paste(String::new()));
    h.run();
    // At x = 100 px, which shows rounded: 0.333 in.
    {
        let d = h.state_mut().state_mut().active_mut().unwrap();
        let p = d.transform.as_ref().unwrap().params();
        let m = d.transform.as_ref().unwrap().current.then(opal_core::geom::Affine::translate(100.0 - p.x, 0.0));
        d.set_box(m, None);
    }
    h.run();
    let x = |h: &Harness<'static, OpalApp>| box_params(h).x;
    let field = |v: f64| box_field(v, 1e-3);
    // Clicked, and left by Tab with nothing typed: still 100 px, not 0.333 in.
    h.get(field(1.0 / 3.0)).click();
    h.run();
    h.key_press(egui::Key::Tab);
    h.run();
    assert_eq!(x(&h), 100.0, "leaving the field moved the box to what it showed");
    h.key_press(egui::Key::Escape);
    h.run();
    // So too by Enter.
    h.get(field(1.0 / 3.0)).click();
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(x(&h), 100.0, "Enter on what was not typed moved the box");
    // Typed, and left by Tab: what was typed is entered.
    type_into(&mut h, field(1.0 / 3.0), "1");
    h.key_press(egui::Key::Tab);
    h.run();
    assert_eq!(x(&h), 300.0, "Tab threw away what was typed");
}

#[test]
fn an_expression_typed_into_the_box_places_the_layer_so_again() {
    use egui_kittest::kittest::by;
    let _gpu = gpu_lock();
    let mut h = harness();
    new_image(&mut h, 400, 300, 100.0);
    h.state_mut().state_mut().box_numbers = true;
    let x = |h: &Harness<'static, OpalApp>| box_params(h).x;
    // Pasted, its x typed as what names the canvas, entered, and the box applied.
    let paste = |h: &mut Harness<'static, OpalApp>, drag: bool| {
        put_on_clipboard(h, pasted(50, 40, [1.0, 0.0, 0.0, 1.0]));
        h.event(egui::Event::Paste(String::new()));
        h.run();
        let at = x(h);
        type_into(h, box_field(at, 1e-6), "canvas.width - 60");
        h.key_press(egui::Key::Enter);
        h.run();
        assert_eq!(x(h), 340.0);
        if drag {
            let d = h.state_mut().state_mut().active_mut().unwrap();
            let m = d.transform.as_ref().unwrap().current.then(opal_core::geom::Affine::translate(-5.0, 0.0));
            d.set_box(m, None);
        }
        h.key_press(egui::Key::Enter);
        h.run();
        let d = h.state().state().active().unwrap();
        d.active_layer().unwrap()
    };
    let placed =
        |h: &Harness<'static, OpalApp>, l| h.state().state().active().unwrap().doc().layer(l).unwrap().placed.clone();
    let kept = paste(&mut h, false);
    let p = placed(&h, kept).expect("what was typed was not kept");
    assert_eq!((p.numbers.len(), p.numbers[0].expr.as_str()), (1, "canvas.width - 60"));
    // Dragged after it was typed, it no longer says where the box is: not kept.
    let dragged = paste(&mut h, true);
    assert_eq!(placed(&h, dragged), None, "what a drag undid was kept");
    // The canvas wider, the box opened on the first layer says how it was placed, and its
    // Re-apply puts it where that says now.
    {
        let st = h.state_mut().state_mut();
        let resized = st.call(
            "resize_canvas",
            &serde_json::json!({ "width": 500, "anchor": "top-left" }).as_object().unwrap().clone(),
            &egui::Context::default(),
        );
        assert!(matches!(resized, crate::api::Reply::Now(Ok(_))), "{resized:?}");
        let d = st.active_mut().unwrap();
        d.select_only(kept);
        d.make_active(kept);
    }
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::T);
    h.run();
    assert!(h.query_all(by().label("x = canvas.width - 60")).count() >= 1, "the box does not say how it was placed");
    let again = format!("{}  Re-apply", crate::icons::REAPPLY);
    h.get(on_side(by().label(&again), true)).click();
    h.run();
    assert_eq!(x(&h), 440.0, "Re-apply did not work it out again");
}

/// The README's picture, `docs/screenshot.png`: an image of a few layers, and the box placing
/// a pasted badge by an expression being typed into the tool settings. Made again with
/// `OPAL_WRITE_SCREENSHOT=1 cargo test -p opal-app --bin opal-studio the_readme_screenshot -- --ignored`.
#[test]
#[ignore = "makes the README's screenshot (OPAL_WRITE_SCREENSHOT=1, --ignored)"]
fn the_readme_screenshot() {
    use egui_kittest::kittest::by;
    use opal_core::document::{Document, IdGen, Layer, Position};
    use opal_core::raster::RasterImage;
    let _gpu = gpu_lock();
    // Tall enough for the whole of the tool settings.
    let mut h = harness_of([1400.0, 1100.0]);
    // Colors in 8-bit sRGB, straight alpha.
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0));
    let byte = |c: [f32; 3], a: f32| {
        let [r, g, b] = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
        [r, g, b, (a.clamp(0.0, 1.0) * 255.0).round() as u8]
    };
    let hex = |v: u32| [(v >> 16) as f32 / 255.0, ((v >> 8) & 255) as f32 / 255.0, (v & 255) as f32 / 255.0];
    // A sky at dusk, with the sun's glow low on the right.
    let (w, ht) = (1200u32, 800u32);
    let stops = [hex(0x10163a), hex(0x2f3a86), hex(0x8a5a9e), hex(0xe2836a), hex(0xf6c98a)];
    let sky: Vec<[u8; 4]> = (0..w * ht)
        .map(|i| {
            let (x, y) = ((i % w) as f32, (i / w) as f32);
            let t = y / ht as f32 * (stops.len() - 1) as f32;
            let k = (t.floor() as usize).min(stops.len() - 2);
            let base = mix(stops[k], stops[k + 1], t - k as f32);
            let glow = (-((x - 930.0).powi(2) + (y - 640.0).powi(2)) / (2.0 * 170f32.powi(2))).exp();
            byte(mix(base, hex(0xffe3a3), glow * 0.85), 1.0)
        })
        .collect();
    // An opal: a disc whose color turns with the angle and the distance from its middle,
    // a light caught at its upper left.
    let r = 180.0f32;
    let side = (2.0 * r + 4.0) as u32;
    let opal: Vec<[u8; 4]> = (0..side * side)
        .map(|i| {
            let (dx, dy) = ((i % side) as f32 - side as f32 / 2.0, (i / side) as f32 - side as f32 / 2.0);
            let d = dx.hypot(dy);
            let hue = (dy.atan2(dx) / std::f32::consts::TAU + d / r * 0.45).rem_euclid(1.0);
            let ring = [0.0, 1.0 / 3.0, 2.0 / 3.0].map(|o| 0.5 + 0.5 * ((hue + o) * std::f32::consts::TAU).cos());
            let pastel = mix(ring, [1.0, 1.0, 1.0], 0.45 - d / r * 0.15);
            let shine = (-((dx + r * 0.38).powi(2) + (dy + r * 0.38).powi(2)) / (2.0 * (r * 0.28).powi(2))).exp();
            byte(mix(pastel, [1.0, 1.0, 1.0], shine * 0.7), r + 0.5 - d)
        })
        .collect();
    let mut ids = IdGen::default();
    let mut doc = Document::new(w, ht);
    doc.resolution = 300.0;
    let top = |index| Position { parent: None, index };
    let sky = Layer::new_raster(ids.layer(), ids.object(), "Sky", RasterImage::from_srgb8(w, ht, &sky));
    doc.insert(top(0), sky).unwrap();
    let disc = opal_core::document::PixelObject {
        image: RasterImage::from_srgb8(side, side, &opal).into(),
        offset: [250, 210],
    };
    let disc = opal_core::document::Object { id: ids.object(), kind: opal_core::document::ObjectKind::Pixels(disc) };
    doc.insert(top(1), Layer::with_objects(ids.layer(), "Opal", vec![disc])).unwrap();
    {
        let st = h.state_mut().state_mut();
        st.new_untitled(doc, ids, "New image");
        st.set_unit(opal_core::units::Unit::Mm);
    }
    // The tool settings given room for all of them, and the layers what they need.
    h.state_mut().set_pane_share(crate::app::Pane::ToolSettings, 0.72);
    h.state_mut().set_pane_share(crate::app::Pane::Layers, 0.28);
    // A gold badge, pasted.
    let (bw, bh, round) = (300u32, 120u32, 26.0f32);
    let badge: Vec<[u8; 4]> = (0..bw * bh)
        .map(|i| {
            let (x, y) = ((i % bw) as f32 + 0.5, (i / bw) as f32 + 0.5);
            let (qx, qy) = (
                (x - bw as f32 / 2.0).abs() - (bw as f32 / 2.0 - round),
                (y - bh as f32 / 2.0).abs() - (bh as f32 / 2.0 - round),
            );
            let edge = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - round;
            let gold = mix(hex(0xffe08a), hex(0xd98e2b), y / bh as f32);
            let rim = mix(gold, hex(0x8a4b12), ((edge + 6.0) / 6.0).clamp(0.0, 1.0) * 0.8);
            byte(rim, 0.5 - edge)
        })
        .collect();
    let image = RasterImage::from_srgb8(bw, bh, &badge);
    put_on_clipboard(
        &mut h,
        crate::clipboard::Pasted { width: bw, height: bh, image, from: None, resolution: None, warnings: Vec::new() },
    );
    h.event(egui::Event::Paste(String::new()));
    h.run();
    h.run();
    // Its x being typed as what names the opal: what it comes to shows below.
    let at = box_params(&h).x;
    let shown = opal_core::units::Unit::Mm.from_px(at, 300.0);
    type_into(&mut h, field_showing(shown, 1e-2, false), "Opal.right + 5mm");
    // The pointer away, so that it hides none of it.
    h.event(egui::Event::PointerGone);
    for _ in 0..4 {
        h.run();
    }
    // It shows what the expression comes to, not an error.
    assert!(h.query_all(by().label_contains("= 56.9 mm")).count() >= 1, "the preview does not show the value");
    let img = h.render().expect("the app renders");
    let path = match std::env::var_os("OPAL_WRITE_SCREENSHOT") {
        Some(_) => std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/screenshot.png"),
        None => std::env::temp_dir().join("opal-ui-readme.png"),
    };
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    img.save(&path).unwrap();
}

#[test]
fn the_box_s_buttons_stay_in_the_view_however_many_it_has() {
    let _gpu = gpu_lock();
    let mut h = harness();
    let st = h.state_mut().state_mut();
    st.create_image(&crate::state::NewImage {
        width: 400,
        height: 300,
        background: crate::state::Background::White,
        resolution: 100.0,
    });
    // A file placed whose resolution is not the image's has every button there is.
    let path = std::env::temp_dir().join(format!("opal-ui-place-edge-{}.jpg", std::process::id()));
    crate::paste::testing::white_jpeg(&path, 90, 60, Some([300, 300]));
    st.place_file(&path, None, true).unwrap();
    std::fs::remove_file(&path).ok();
    h.run();
    // Moved past the view's right edge: its buttons stop at the edge, all of them inside.
    let d = h.state_mut().state_mut().active_mut().unwrap();
    let right = d.view.screen_rect.right();
    let m = d.transform.as_ref().unwrap().current;
    d.set_box(m.then(opal_core::geom::Affine::translate(4000.0, 0.0)), None);
    h.run();
    h.run();
    let last = h.get_by_label(&crate::icons::INTO_LAYER.to_string()).rect();
    let first = h.get_by_label(&crate::icons::CHECK.to_string()).rect();
    assert!(last.right() <= right, "the last button ends at {} past the view's edge at {right}", last.right());
    assert!(right - last.right() < 40.0, "the buttons stop short of the edge, at {}", last.right());
    assert!(first.left() < last.left());
}

#[test]
fn the_print_size_button_says_why_it_cannot_switch() {
    let _gpu = gpu_lock();
    let mut h = harness();
    let st = h.state_mut().state_mut();
    st.prefs.set("transform.fit_large", crate::settings::Value::Bool(false));
    st.prefs.set("transform.place_print_size", crate::settings::Value::Bool(false));
    st.create_image(&crate::state::NewImage {
        width: 400,
        height: 300,
        background: crate::state::Background::White,
        resolution: opal_core::units::MAX_PPI,
    });
    // At 1 ppi, its print size here is a million times its pixels: as far as a box may
    // scale, so enlarged first, the switch would take it past that.
    let path = std::env::temp_dir().join(format!("opal-ui-place-far-{}.jpg", std::process::id()));
    crate::paste::testing::white_jpeg(&path, 2, 2, Some([1, 1]));
    st.place_file(&path, None, false).unwrap();
    std::fs::remove_file(&path).ok();
    let d = st.active_mut().unwrap();
    let s = d.transform.as_ref().unwrap();
    let [cx, cy] = s.current.apply(s.frame.center());
    let twice = s.current.then(opal_core::geom::Affine::scale(2.0, 2.0).about(cx, cy));
    d.set_box(twice, None);
    h.run();
    h.get_by_label(&crate::icons::PRINT_SIZE.to_string()).click();
    h.run();
    let st = h.state().state();
    assert_eq!(st.active().unwrap().transform.as_ref().unwrap().params().width, 4.0, "it switched");
    assert!(st.notice.as_ref().is_some_and(|n| n.0.contains("cannot be switched")), "{:?}", st.notice);
    assert!(!st.prefs.bool("transform.place_print_size"), "a switch refused was remembered");
}

#[test]
fn the_resolution_in_the_status_bar_opens_resize_image() {
    let _gpu = gpu_lock();
    let mut h = harness();
    new_image(&mut h, 40, 30, 150.0);
    h.run();
    h.get_by_label("150 ppi").click();
    h.run();
    let st = h.state().state();
    assert!(st.resize_image.as_ref().is_some_and(|r| r.resolution == 150.0), "Resize Image did not open");
}

#[test]
fn ribbon_tabs_switch_and_commands_run() {
    let _gpu = gpu_lock();
    let mut h = harness();
    h.state_mut().state_mut().create_image(&crate::state::NewImage {
        width: 64,
        height: 64,
        background: crate::state::Background::Transparent,
        resolution: opal_core::units::DEFAULT_PPI,
    });
    h.run();
    h.get_by_label("Layer").click();
    h.run();
    h.get_by_label("New Layer").click();
    h.run();
    assert_eq!(h.state().state().active().unwrap().doc().layers.len(), 2);
    // Ctrl+Z takes it back.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.run();
    assert_eq!(h.state().state().active().unwrap().doc().layers.len(), 1);
}

#[test]
fn command_search_finds_and_runs_a_command() {
    let _gpu = gpu_lock();
    let mut h = harness();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::K);
    h.run();
    assert!(h.get_by_role(egui::accesskit::Role::TextInput).is_focused(), "Ctrl+K focuses the search box");
    h.get_by_role(egui::accesskit::Role::TextInput).type_text("prefer");
    h.run();
    assert_eq!(h.state().state().ribbon.search, "prefer", "the text went into the search box");
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(h.state().state().prefs_open);
}

#[test]
fn a_white_image_draws_white_on_the_backdrop() {
    let _gpu = gpu_lock();
    let mut h = harness();
    new_image(&mut h, 400, 300, opal_core::units::DEFAULT_PPI);
    h.run();
    let img = render(&mut h, "white-canvas");
    // The middle of the canvas is the white image; just outside it is the backdrop.
    assert_eq!(pixel_at_canvas(&h, &img, 200.0, 150.0), [255, 255, 255]);
    let backdrop = h.state().state().palette.backdrop;
    assert_eq!(pixel_at_canvas(&h, &img, -10.0, 150.0), [backdrop.r(), backdrop.g(), backdrop.b()]);
}

#[test]
fn a_transparent_image_shows_the_checkerboard() {
    let _gpu = gpu_lock();
    let mut h = harness();
    h.state_mut().state_mut().create_image(&crate::state::NewImage {
        width: 400,
        height: 300,
        background: crate::state::Background::Transparent,
        resolution: opal_core::units::DEFAULT_PPI,
    });
    h.run();
    let img = render(&mut h, "transparent-canvas");
    // 8-pixel squares at 100%: white at (2, 2), the second color at (10, 2).
    assert_eq!(pixel_at_canvas(&h, &img, 2.0, 2.0), [255, 255, 255]);
    assert_eq!(pixel_at_canvas(&h, &img, 10.0, 2.0), [204, 204, 204]);
}

#[test]
fn content_beyond_the_canvas_is_dimmed_and_can_be_hidden() {
    let _gpu = gpu_lock();
    let mut h = harness();
    {
        let st = h.state_mut().state_mut();
        st.create_image(&crate::state::NewImage {
            width: 400,
            height: 300,
            background: crate::state::Background::Transparent,
            resolution: opal_core::units::DEFAULT_PPI,
        });
        // A white square left of the canvas, as a layer that extends past its edge would have.
        let d = st.active_mut().unwrap();
        let layer = d.active_layer().unwrap();
        d.apply::<()>("paint", |doc, ids| {
            let mut img = opal_core::raster::RasterImage::new();
            for y in 100..150 {
                for x in -60..-10 {
                    img.set_pixel(x, y, opal_core::tile::pixel_from_f32([1.0; 4]));
                }
            }
            *doc.layer_mut(layer).unwrap() =
                opal_core::document::Layer::new_raster(layer, ids.object(), "Background", img);
            Ok(())
        })
        .unwrap();
    }
    h.run();
    let img = render(&mut h, "off-canvas");
    // 35% of white over the backdrop, mixed in linear light.
    let backdrop = h.state().state().palette.backdrop;
    let b = opal_color::srgb_decode(f64::from(backdrop.r()) / 255.0);
    let want = (opal_color::srgb_encode(b * 0.65 + 0.35) * 255.0).round() as i32;
    let got = pixel_at_canvas(&h, &img, -35.0, 125.0);
    assert!((i32::from(got[0]) - want).abs() <= 2, "got {got:?}, want about {want}");
    // Turned off, it shows nothing.
    h.state_mut().state_mut().queue.push(Cmd::ToggleOffCanvas);
    h.run();
    let img = render(&mut h, "off-canvas-hidden");
    assert_eq!(pixel_at_canvas(&h, &img, -35.0, 125.0), [backdrop.r(), backdrop.g(), backdrop.b()]);
}

/// The rendered color at canvas point `(x, y)` of the active document.
fn pixel_at_canvas(h: &Harness<'static, OpalApp>, img: &image::RgbaImage, x: f32, y: f32) -> [u8; 3] {
    let d = h.state().state().active().unwrap();
    let v = d.view;
    let ppp = img.width() as f32 / 1400.0;
    let px = v.screen_rect.min.to_vec2() * ppp + v.to_screen(egui::vec2(x, y));
    let p = img.get_pixel(px.x as u32, px.y as u32);
    [p[0], p[1], p[2]]
}

#[test]
fn render_the_main_states() {
    let _gpu = gpu_lock();
    // Not checks of their own (the accessibility check runs on every frame), but renderings
    // to look at: they are saved in the temporary folder as opal-ui-*.png.
    let mut h = harness();
    h.run();
    render(&mut h, "start");
    {
        let st = h.state_mut().state_mut();
        st.create_image(&crate::state::NewImage {
            width: 1200,
            height: 800,
            background: crate::state::Background::White,
            resolution: opal_core::units::DEFAULT_PPI,
        });
        st.queue.push(Cmd::NewLayer);
        st.queue.push(Cmd::NewGroup);
        st.ribbon.tab = 2;
    }
    h.run();
    render(&mut h, "layer-tab");
    h.state_mut().state_mut().ribbon.keytips = crate::state::Keytips::Buttons(2);
    h.run();
    render(&mut h, "keytips");
    h.state_mut().state_mut().ribbon.keytips = crate::state::Keytips::Off;
    h.state_mut().state_mut().queue.push(Cmd::ToggleTheme);
    h.run();
    render(&mut h, "light");
    h.state_mut().state_mut().queue.push(Cmd::ToggleTheme);
    h.state_mut().state_mut().prefs_open = true;
    h.run();
    render(&mut h, "preferences");
    h.state_mut().state_mut().prefs_open = false;
    h.state_mut().state_mut().help = Some(crate::state::HelpTopic::Group(2, 0));
    h.run();
    render(&mut h, "help");
    h.state_mut().state_mut().help = None;
    h.set_size(egui::vec2(760.0, 600.0));
    h.run();
    render(&mut h, "narrow");
}

#[test]
fn keytips_open_a_tab_and_run_a_command() {
    let _gpu = gpu_lock();
    let mut h = harness();
    new_image(&mut h, 32, 32, opal_core::units::DEFAULT_PPI);
    h.run();
    // With the keytips shown, H picks the Home tab, and N runs its New Layer.
    h.state_mut().state_mut().ribbon.keytips = crate::state::Keytips::Tabs;
    h.run();
    h.key_press(egui::Key::H);
    h.run();
    assert_eq!(h.state().state().ribbon.keytips, crate::state::Keytips::Buttons(1));
    assert_eq!(h.state().state().ribbon.tab, 1);
    h.key_press(egui::Key::N);
    h.run();
    assert_eq!(h.state().state().ribbon.keytips, crate::state::Keytips::Off);
    assert_eq!(h.state().state().active().unwrap().doc().layers.len(), 2);
}

/// Alt with a tab's letter, which elsewhere opens a menu, opens the tab with its buttons'
/// keytips, rather than choosing the tool of the same letter; and Alt with a tool's letter
/// that is no tab's chooses nothing.
#[test]
fn alt_and_a_tab_s_letter_opens_the_tab_with_its_keytips() {
    use crate::state::Keytips;
    let _gpu = gpu_lock();
    let mut h = harness();
    new_image(&mut h, 32, 32, opal_core::units::DEFAULT_PPI);
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Move);
    h.run();
    // H is the Home tab's letter, and the Hand tool's key.
    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::H);
    h.run();
    assert_eq!(h.state().state().ribbon.tab, 1);
    assert_eq!(h.state().state().ribbon.keytips, Keytips::Buttons(1));
    assert_eq!(h.state().state().tool(), crate::tools::ToolId::Move, "Alt+H chose a tool");
    h.key_press(egui::Key::N);
    h.run();
    assert_eq!(h.state().state().ribbon.keytips, Keytips::Off);
    assert_eq!(h.state().state().active().unwrap().doc().layers.len(), 2);
    // M is the Select tool's key, and no tab's.
    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::M);
    h.run();
    assert_eq!(h.state().state().tool(), crate::tools::ToolId::Move, "Alt+M chose a tool");
    assert_eq!(h.state().state().ribbon.keytips, Keytips::Off);
    // While a tab's buttons show their keytips, Alt with a letter is a button's: F on the
    // Home tab is Zoom to Fit, not the File tab.
    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::H);
    h.run();
    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::F);
    h.run();
    assert_eq!(h.state().state().ribbon.tab, 1, "Alt+F took the File tab over Home's F");
    assert_eq!(h.state().state().ribbon.keytips, Keytips::Off);
}

/// A key held with Alt is not the key: Alt+F1 does not open the help as F1 does (nor
/// Alt+Delete clear, as Delete does).
#[test]
fn a_key_with_alt_is_not_the_key() {
    let _gpu = gpu_lock();
    let mut h = harness();
    new_image(&mut h, 32, 32, opal_core::units::DEFAULT_PPI);
    h.run();
    h.key_press_modifiers(egui::Modifiers::ALT, egui::Key::F1);
    h.run();
    assert_eq!(h.state().state().help, None, "Alt+F1 opened the help");
    h.key_press(egui::Key::F1);
    h.run();
    assert!(h.state().state().help.is_some(), "F1 did not open the help");
}

/// Alt and a tab's letter held a little long opens the tab, and its key's repeats run none
/// of its buttons (the Layer tab's L is Layer via Copy).
#[test]
fn a_tab_s_letter_held_with_alt_runs_none_of_its_buttons() {
    use crate::state::Keytips;
    let _gpu = gpu_lock();
    let mut h = harness();
    new_image(&mut h, 32, 32, opal_core::units::DEFAULT_PPI);
    h.run();
    let layer_tab = crate::ribbon::tab_keytips().iter().position(|&k| k == 'L').expect("a tab with L");
    let held = |repeat| egui::Event::Key {
        key: egui::Key::L,
        physical_key: None,
        pressed: true,
        repeat,
        modifiers: egui::Modifiers::ALT,
    };
    h.event(held(false));
    h.run();
    assert_eq!(h.state().state().ribbon.keytips, Keytips::Buttons(layer_tab));
    for _ in 0..3 {
        h.event(held(true));
        h.run();
    }
    assert_eq!(h.state().state().ribbon.keytips, Keytips::Buttons(layer_tab), "a repeat was taken for a button");
    assert_eq!(h.state().state().active().unwrap().doc().layers.len(), 1);
}

/// The tabs begin over the groups they change, after the tools, which no tab changes; with
/// the tools at a side, at the left.
#[test]
fn the_tabs_begin_after_the_tools() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT, by};
    let _gpu = gpu_lock();
    let mut h = harness();
    h.run();
    let first_tab =
        |h: &Harness<'static, OpalApp>| h.get(by().label(crate::commands::RIBBON[0].name).role(Role::Tab)).rect();
    let tools_right = |h: &Harness<'static, OpalApp>| {
        h.query_all(by().role(Role::RadioButton))
            .filter(|n| n.accesskit_node().label().is_some_and(|l| l.ends_with(" tool")))
            .map(|n| n.rect().right())
            .fold(f32::MIN, f32::max)
    };
    assert!(tools_right(&h) > 0.0, "no tools on the ribbon");
    assert!(
        first_tab(&h).left() > tools_right(&h),
        "the first tab, at {:?}, is over the tools, which end at {}",
        first_tab(&h),
        tools_right(&h)
    );
    render(&mut h, "ribbon-tabs");
    h.state_mut().state_mut().queue.push(Cmd::CycleToolsPlace);
    h.run();
    h.run();
    assert!(first_tab(&h).left() < 20.0, "with the tools at a side, the tabs begin at {:?}", first_tab(&h));
}

// ---- Regression tests for the milestone 0 review ----------------------------------------

fn with_image(h: &mut Harness<'static, OpalApp>, background: crate::state::Background) {
    h.state_mut().state_mut().create_image(&crate::state::NewImage {
        width: 64,
        height: 64,
        background,
        resolution: opal_core::units::DEFAULT_PPI,
    });
    h.run();
}

#[test]
fn shift_shortcuts_run_their_own_command_not_their_ctrl_twin() {
    let _gpu = gpu_lock();
    let mut h = harness();
    with_image(&mut h, crate::state::Background::White);
    // Ctrl+Shift+N is New Layer; Ctrl+N (New image) must not take it.
    h.key_press_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::N);
    h.run();
    assert!(h.state().state().new_image.is_none(), "Ctrl+Shift+N opened the New Image dialog");
    assert_eq!(h.state().state().active().unwrap().doc().layers.len(), 2);
    // Ctrl+Shift+Z is Redo; Ctrl+Z (Undo) must not take it.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::Z);
    h.run();
    assert_eq!(h.state().state().active().unwrap().doc().layers.len(), 2, "Ctrl+Shift+Z did not redo");
}

#[test]
fn clicking_a_layer_name_selects_the_layer() {
    let _gpu = gpu_lock();
    let mut h = harness();
    with_image(&mut h, crate::state::Background::White);
    h.state_mut().state_mut().queue.push(Cmd::NewLayer);
    h.run();
    let bottom = h.state().state().active().unwrap().doc().layers[0].id;
    assert_ne!(h.state().state().active().unwrap().active_layer(), Some(bottom));
    h.get_by_label("Background").click();
    h.run();
    assert_eq!(h.state().state().active().unwrap().active_layer(), Some(bottom));
}

#[test]
fn single_line_ribbon_buttons_do_not_overlap() {
    let _gpu = gpu_lock();
    let mut h = harness();
    h.state_mut().state_mut().queue.push(Cmd::ToggleRibbon);
    h.state_mut().state_mut().ribbon.tab = 0;
    h.run();
    let names = ["New", "Open", "Save", "Save As", "Export", "Close", "Preferences", "Exit"];
    let rects: Vec<egui::Rect> = names.iter().map(|n| h.get_by_label(n).rect()).collect();
    for i in 0..names.len() {
        for j in i + 1..names.len() {
            // Touching edges are fine; sharing area is not.
            let overlap = rects[i].intersect(rects[j]);
            assert!(overlap.width() <= 0.5 || overlap.height() <= 0.5, "{} and {} overlap", names[i], names[j]);
        }
    }
}

#[test]
fn the_shown_tab_is_the_active_document_after_closing_one() {
    let _gpu = gpu_lock();
    let mut h = harness();
    for _ in 0..3 {
        with_image(&mut h, crate::state::Background::White);
    }
    h.state_mut().state_mut().queue.push(Cmd::Close);
    h.run();
    let active = h.state().state().active_doc.expect("a document is still open");
    assert_eq!(h.state().shown_docs(), vec![active], "the panels act on a document that is not on screen");
}

#[test]
fn closing_the_last_image_keeps_the_panel_layout() {
    let _gpu = gpu_lock();
    let mut h = harness();
    with_image(&mut h, crate::state::Background::White);
    // Make the layout differ from the default: widen the documents' share.
    let shares_before = h.state_mut().set_root_share(0.6);
    h.state_mut().state_mut().queue.push(Cmd::Close);
    h.run();
    assert_eq!(h.state().root_share(), shares_before, "closing the last image reset the panels");
    assert!(h.state().shows_welcome());
}

#[test]
fn a_typed_opacity_is_one_history_step() {
    let _gpu = gpu_lock();
    let mut h = harness();
    with_image(&mut h, crate::state::Background::White);
    let states_before = h.state().state().active().unwrap().history.nodes().count();
    let opacity_field = |n: &egui_kittest::kittest::AccessKitNode<'_>| {
        n.role() == egui::accesskit::Role::SpinButton && n.label().as_deref() == Some("Opacity")
    };
    h.get_by(opacity_field).click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    // One key at a time, with frames between, as typing happens.
    h.get_by(opacity_field).type_text("7");
    h.run();
    h.get_by(opacity_field).type_text("5");
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    let d = h.state().state().active().unwrap();
    assert_eq!(d.history.nodes().count(), states_before + 1, "typing 75 made more than one history state");
    assert!((d.doc().layers[0].opacity - 0.75).abs() < 1e-6, "{}", d.doc().layers[0].opacity);
}

#[test]
fn a_changing_pending_edit_asks_for_a_repaint() {
    let _gpu = gpu_lock();
    let mut h = harness();
    with_image(&mut h, crate::state::Background::White);
    let layer = h.state().state().active().unwrap().active_layer().unwrap();
    let set = |h: &mut Harness<'static, OpalApp>, op: f32| {
        h.state_mut().state_mut().active_mut().unwrap().edit_pending("Change opacity", |d| {
            d.layer_mut(layer).unwrap().opacity = op;
        });
    };
    set(&mut h, 0.9);
    let first = h.state().signature();
    set(&mut h, 0.5);
    assert_ne!(h.state().signature(), first, "the second step of a drag would not be shown");
}

// ---- Regression tests for the second (Fable) review ---------------------------------------

#[test]
fn the_status_bar_shows_the_pointer_s_canvas_position() {
    let _gpu = gpu_lock();
    let mut h = harness();
    with_image(&mut h, crate::state::Background::White);
    let v = h.state().state().active().unwrap().view;
    let ppp = h.ctx.pixels_per_point();
    let at = v.screen_rect.min + v.to_screen(egui::vec2(10.5, 20.5)) / ppp;
    h.hover_at(at);
    h.run();
    h.hover_at(at);
    h.run();
    assert!(h.query_by_label("10, 20").is_some(), "the status bar does not show the position");
}

#[test]
fn shortcuts_wait_while_a_dialog_is_open() {
    let _gpu = gpu_lock();
    let mut h = harness();
    with_image(&mut h, crate::state::Background::White);
    h.state_mut().state_mut().queue.push(Cmd::New);
    h.run();
    h.state_mut().state_mut().new_image.as_mut().unwrap().width = 777;
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::N);
    h.key_press_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::N);
    h.run();
    let st = h.state().state();
    assert_eq!(st.new_image.as_ref().map(|n| n.width), Some(777), "Ctrl+N reset the dialog");
    assert_eq!(st.active().unwrap().doc().layers.len(), 1, "Ctrl+Shift+N changed the image behind the dialog");
}

// ---- Milestone 1: paste, transform, move, crop, merge ------------------------------------

/// A `w × h` image of one straight-alpha color, as the clipboard would hand it over.
fn pasted(w: u32, h: u32, rgba: [f32; 4]) -> crate::clipboard::Pasted {
    let px = vec![opal_core::tile::pixel_from_f32(rgba); (w * h) as usize];
    crate::clipboard::Pasted {
        width: w,
        height: h,
        image: opal_core::raster::RasterImage::from_pixels(w, h, &px),
        from: None,
        resolution: None,
        warnings: Vec::new(),
    }
}

/// Opens the box on a 50 × 40 red paste in a new white image, 400 × 300 at 100 ppi (for the
/// next run).
fn pasting(h: &mut Harness<'static, OpalApp>) {
    new_image(h, 400, 300, 100.0);
    put_on_clipboard(h, pasted(50, 40, [1.0, 0.0, 0.0, 1.0]));
    h.event(egui::Event::Paste(String::new()));
}

/// The transform box's numbers (in pixels, of its top-left corner from the canvas's).
fn box_params(h: &Harness<'static, OpalApp>) -> crate::transform::Params {
    h.state().state().active().expect("an image is open").transform.as_ref().expect("the box is open").params()
}

/// Where, across the window, the numbers by the box end and the side panels begin (which
/// take the right 22% of the window: from 1092 in a harness 1400 points wide, as all are
/// that use this; in a narrower one they begin further left). The numbers by the box may
/// reach the view's right edge, just left of it.
const PANELS_LEFT: f64 = 1092.0;

/// What `b` finds among the numbers by the box (left of the side panels) if `by_the_box`,
/// else in the side panels (where the tool settings show the same). `b` is not to have a
/// predicate of its own: this one takes its place.
fn on_side(b: egui_kittest::kittest::By<'_>, by_the_box: bool) -> egui_kittest::kittest::By<'_> {
    b.predicate(move |n| n.bounding_box().is_some_and(|r| (r.x0 < PANELS_LEFT) == by_the_box))
}

/// How the section of a box's numbers that says what its position measures (and opened,
/// changes it) begins: "x, y: box's top left, from canvas's top left".
const MEASURE_TITLE: &str = "x, y: box's";

/// Opens the section of a box's numbers that changes how its position is measured: by the
/// box if `by_the_box`, else in the tool settings.
fn open_measuring(h: &mut Harness<'static, OpalApp>, by_the_box: bool) {
    // (The line, which toggles it as its toggle does: the toggle is read out as the line.)
    let line = egui_kittest::kittest::by().label_contains(MEASURE_TITLE).role(egui::accesskit::Role::Label);
    h.get(on_side(line, by_the_box)).click();
    h.run();
}

/// The field that shows `v`, to within `within`: of the numbers by the box (left of the side
/// panels), or of the tool settings (which show the same), as `by_the_box` says.
fn field_showing(v: f64, within: f64, by_the_box: bool) -> egui_kittest::kittest::By<'static> {
    egui_kittest::kittest::by().predicate(move |n| {
        n.role() == egui::accesskit::Role::SpinButton
            && n.numeric_value().is_some_and(|x| (x - v).abs() < within)
            && n.bounding_box().is_some_and(|b| (b.x0 < PANELS_LEFT) == by_the_box)
    })
}

/// The field of the numbers by the box that shows `v`, to within `within`.
fn box_field(v: f64, within: f64) -> egui_kittest::kittest::By<'static> {
    field_showing(v, within, true)
}

/// The widget with the keyboard focus.
fn focused() -> egui_kittest::kittest::By<'static> {
    egui_kittest::kittest::by().predicate(|n| n.is_focused())
}

/// Types `text` into `field`, in place of what it shows.
fn type_into(h: &mut Harness<'static, OpalApp>, field: egui_kittest::kittest::By<'static>, text: &str) {
    h.get(field).click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get(focused()).type_text(text);
    h.run();
}

fn put_on_clipboard(h: &mut Harness<'static, OpalApp>, p: crate::clipboard::Pasted) {
    h.state_mut().state_mut().clipboard =
        Box::new(crate::clipboard::TestClipboard { image: Some(p), ..Default::default() });
}

fn image_of(h: &mut Harness<'static, OpalApp>, w: u32, ht: u32) {
    new_image(h, w, ht, opal_core::units::DEFAULT_PPI);
    h.run();
}

/// A new white image `w` × `ht` pixels at `ppi` (for the next run).
fn new_image(h: &mut Harness<'static, OpalApp>, w: u32, ht: u32, ppi: f64) {
    h.state_mut().state_mut().create_image(&crate::state::NewImage {
        width: w,
        height: ht,
        background: crate::state::Background::White,
        resolution: ppi,
    });
}

#[test]
fn ctrl_v_opens_the_box_and_enter_places_the_paste_as_one_state() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    put_on_clipboard(&mut h, pasted(50, 40, [1.0, 0.0, 0.0, 1.0]));
    // Ctrl+V reaches the app as a paste event, not as a key.
    h.event(egui::Event::Paste(String::new()));
    h.run();
    let d = h.state().state().active().unwrap();
    assert!(d.transform.is_some(), "the box opened");
    assert_eq!(d.doc().layers.len(), 2, "on a new layer");
    let states = d.history.nodes().count();
    render(&mut h, "paste-box");
    h.key_press(egui::Key::Enter);
    h.run();
    let d = h.state().state().active().unwrap();
    assert!(d.transform.is_none() && d.pending.is_none());
    assert_eq!(d.history.nodes().count(), states + 1);
    assert_eq!(d.history.undo_label(), Some("Paste"));
    let top = &d.doc().layers[1];
    let opal_core::document::ObjectKind::Image(i) = &top.objects()[0].kind else { panic!("an image object") };
    // Centered on the canvas, on whole pixels.
    assert_eq!((i.transform.e, i.transform.f), (175.0, 130.0));
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.run();
    assert_eq!(h.state().state().active().unwrap().doc().layers.len(), 1, "undo takes the paste back");
}

#[test]
fn the_numbers_button_by_the_box_opens_its_fields_in_the_unit_chosen() {
    let _gpu = gpu_lock();
    let mut h = harness();
    pasting(&mut h);
    h.run();
    let angles = |h: &Harness<'static, OpalApp>| h.query_all_by_label("Angle").count();
    let before = angles(&h);
    h.get_by_label(&crate::icons::NUMBERS.to_string()).click();
    h.run();
    assert!(h.state().state().box_numbers, "the button did not open them");
    assert_eq!(angles(&h), before + 1, "the fields are not by the box");
    // In inches, at the image's resolution: the paste is 0.5 in wide.
    h.state_mut().state_mut().set_unit(opal_core::units::Unit::In);
    h.run();
    let shows = |h: &Harness<'static, OpalApp>, v: f64| {
        h.query_all(egui_kittest::kittest::by().predicate(move |n| n.numeric_value() == Some(v))).count()
    };
    // (By the box and in the tool settings, among other numbers that happen to be 0.5.)
    assert!(shows(&h, 0.5) >= 2, "the width is not shown in inches, by the box and in the panel");
    render(&mut h, "paste-numbers");
    // Fitted into a rectangle typed beside them, centered in it, in its own proportions.
    h.state_mut().state_mut().active_mut().unwrap().fit_rect = Some([0.0, 0.0, 100.0, 100.0]);
    h.run();
    // (By the box, which is the last: the tool settings show the same fields.)
    h.query_all_by_label("Fit inside").last().unwrap().click();
    h.run();
    let p = box_params(&h);
    assert_eq!((p.x, p.y, p.width, p.height), (0.0, 10.0, 100.0, 80.0));
    h.query_all_by_label("Fill").last().unwrap().click();
    h.run();
    let p = box_params(&h);
    assert_eq!((p.x, p.y, p.width, p.height), (-12.5, 0.0, 125.0, 100.0));
    // Its position given at its center: filling 100 × 100 from the canvas's corner, the
    // 125 × 100 box's top-left corner is 0.125 in left of it, and its center 0.5 in in.
    assert!(shows(&h, -0.125) >= 1, "the top-left corner is not shown");
    open_measuring(&mut h, true);
    h.query_all_by_label("Box point: Center").last().unwrap().click();
    h.run();
    assert_eq!(h.state().state().prefs.choice("transform.reference"), "center");
    assert_eq!(shows(&h, -0.125), 0, "the top-left corner is still shown");
    assert!(shows(&h, 0.5) >= 2, "the center is not shown");
    // Counted from the canvas's bottom-right corner (4 × 3 in): the center is 3.5 in left of
    // it and 2.5 in above.
    h.query_all_by_label("Measured from: Bottom right").last().unwrap().click();
    h.run();
    assert!(shows(&h, -3.5) >= 1 && shows(&h, -2.5) >= 1, "not counted from the canvas's bottom-right corner");
    // The crop box has them too.
    h.key_press(egui::Key::Enter);
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Crop);
    h.run();
    assert!(shows(&h, 4.0) >= 1, "the crop box's width is not shown");
    render(&mut h, "crop-numbers");
}

/// The Align grid's button for point `name` (as [`crate::box_fields::POINTS`] names it).
fn align_button(name: &str) -> egui_kittest::kittest::By<'static> {
    let label = format!("Align: {name}");
    egui_kittest::kittest::by()
        .predicate(move |n| n.label().as_deref() == Some(label.as_str()))
        .role(egui::accesskit::Role::Button)
}

/// The Align grid puts the box at the point of the canvas clicked (its own point there), on
/// whole pixels, however its position is measured, as x and y typed would; the point whose
/// placing holds is shown chosen; and the one under the pointer shows on the canvas where it
/// would put the box.
#[test]
fn the_align_grid_puts_a_paste_where_it_is_clicked_and_shows_where_first() {
    use egui_kittest::kittest::NodeT;
    let _gpu = gpu_lock();
    let mut h = harness();
    // A 50 × 40 paste, centered on a 400 × 300 canvas; its position measured at its center
    // from the canvas's bottom-right corner, which aligning does not mind.
    pasting(&mut h);
    h.state_mut().state_mut().prefs.set("transform.reference", crate::settings::Value::Choice("center".into()));
    h.run();
    h.state_mut().state_mut().active_mut().unwrap().origin.point = 8;
    h.run();
    let corner = |h: &Harness<'static, OpalApp>| {
        let p = box_params(h);
        (p.x, p.y)
    };
    let chosen = |h: &Harness<'static, OpalApp>, name: &str| {
        h.get(align_button(name)).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
    };
    assert!(chosen(&h, "Center"), "the paste is centered, but Center is not shown so");
    assert!(!chosen(&h, "Top left"));
    // (Only the tool settings show the fields: the numbers by the box are closed.)
    h.get(align_button("Top left")).click();
    h.run();
    assert_eq!(corner(&h), (0.0, 0.0), "not in the top-left corner");
    assert!(chosen(&h, "Top left") && !chosen(&h, "Center"));
    h.get(align_button("Right")).click();
    h.run();
    assert_eq!(corner(&h), (350.0, 130.0), "not against the right side, centered along it");
    h.get(align_button("Bottom")).click();
    h.run();
    assert_eq!(corner(&h), (175.0, 260.0), "not against the bottom, centered along it");
    // Aligned with the canvas, nothing entered (a placement keeps no position from the
    // canvas, plainly): aligning with a layer enters its x and y (see
    // `a_paste_aligned_with_a_layer_keeps_that_as_its_placement`).
    let d = h.state().state().active().unwrap();
    let given = &d.transform.as_ref().unwrap().given;
    assert!(given.is_empty(), "entered aligned with the canvas: {} numbers", given.len());
    // The pointer on Top right: the box shown where it would go (its outline's left side is
    // at x 350), and left where it is.
    h.get(align_button("Top right")).hover();
    h.run();
    let img = render(&mut h, "align-where");
    let accent = h.state().state().palette.accent;
    let v = h.state().state().active().unwrap().view;
    let ppp = h.ctx.pixels_per_point();
    let at = (v.screen_rect.min + v.to_screen(egui::vec2(350.0, 20.0)) / ppp) * ppp;
    let px = img.get_pixel(at.x.round() as u32, at.y.round() as u32);
    let near = |a: u8, b: u8| a.abs_diff(b) < 48;
    assert!(
        near(px[0], accent.r()) && near(px[1], accent.g()) && near(px[2], accent.b()),
        "where it would go is not shown: {px:?}"
    );
    assert_eq!(corner(&h), (175.0, 260.0), "the pointer on it moved the box");
}

/// The canvas marks what a box's position measures (a ring round the box's point among the
/// marks) while the pointer or the focus is on the position, or on how it is measured, and
/// not otherwise (not merely while the numbers are open by the box).
#[test]
fn the_canvas_marks_what_a_box_s_position_measures_while_its_numbers_are_in_use() {
    use egui_kittest::kittest::by;
    let _gpu = gpu_lock();
    let mut h = harness();
    // A 50 × 40 paste centered on a 400 × 300 canvas, its position given at its center: the
    // ring is round (200, 150), on red, and the line to it comes from above.
    let st = h.state_mut().state_mut();
    st.prefs.set("transform.reference", crate::settings::Value::Choice("center".into()));
    pasting(&mut h);
    h.run();
    let canvas_corner = h.state().state().active().unwrap().view.screen_rect.min + egui::vec2(20.0, 20.0);
    let ringed = |h: &mut Harness<'static, OpalApp>, name: &str| {
        let img = render(h, name);
        let v = h.state().state().active().unwrap().view;
        let ppp = h.ctx.pixels_per_point();
        let c = (v.screen_rect.min + v.to_screen(egui::vec2(200.0, 150.0)) / ppp) * ppp;
        let ring = crate::box_fields::MEASURE_COLOR;
        // Along the ring's lower half, which nothing else drawn there crosses.
        (0..=12)
            .filter(|k| {
                let a = std::f32::consts::PI * *k as f32 / 12.0;
                let p = c + egui::vec2(a.cos(), a.sin()) * 8.0 * ppp;
                let px = img.get_pixel(p.x.round() as u32, p.y.round() as u32);
                let near = |a: u8, b: u8| a.abs_diff(b) < 48;
                near(px[0], ring.r()) && near(px[1], ring.g()) && near(px[2], ring.b())
            })
            .count()
    };
    h.hover_at(canvas_corner);
    h.run();
    assert_eq!(ringed(&mut h, "marks-none"), 0, "marked with the numbers out of use");
    h.state_mut().state_mut().box_numbers = true;
    h.run();
    assert_eq!(ringed(&mut h, "marks-open"), 0, "marked merely as the numbers are open by the box");
    // (Only the tool settings show the fields once the numbers by the box are closed.)
    h.state_mut().state_mut().box_numbers = false;
    h.run();
    h.get(by().label_contains("box's center, from canvas's top left").role(egui::accesskit::Role::Label)).hover();
    h.run();
    assert!(ringed(&mut h, "marks-hovered") >= 6, "not marked with the pointer on what the position measures");
    h.hover_at(canvas_corner);
    h.run();
    assert_eq!(ringed(&mut h, "marks-left"), 0, "still marked once the pointer left them");
    // Its center 200 px across from the canvas's corner, in pixels.
    // (The first: the fit rectangle's x, after it, shows the same.)
    h.query_all(field_showing(200.0, 1e-6, false)).next().unwrap().focus();
    h.run();
    assert!(ringed(&mut h, "marks-focused") >= 6, "not marked with the focus on the position");
}

#[test]
fn escape_cancels_a_paste_and_restores_the_selected_layers() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 200, 200);
    let bg = h.state().state().active().unwrap().active_layer().unwrap();
    put_on_clipboard(&mut h, pasted(10, 10, [0.0, 1.0, 0.0, 1.0]));
    h.state_mut().state_mut().queue.push(Cmd::Paste);
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    let d = h.state().state().active().unwrap();
    assert!(d.transform.is_none() && d.pending.is_none());
    assert_eq!(d.doc().layers.len(), 1);
    assert_eq!(d.active_layer(), Some(bg));
    assert!(!d.is_dirty());
}

#[test]
fn dragging_inside_the_box_moves_the_paste() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    put_on_clipboard(&mut h, pasted(100, 100, [0.0, 0.0, 1.0, 1.0]));
    h.state_mut().state_mut().queue.push(Cmd::Paste);
    h.run();
    let (v, start) = {
        let d = h.state().state().active().unwrap();
        (d.view, d.transform.as_ref().unwrap().current)
    };
    let ppp = h.ctx.pixels_per_point();
    let at = |x: f32, y: f32| v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp;
    // From the middle of the box, 30 canvas pixels right, with snapping off.
    h.state_mut().state_mut().prefs.set("transform.snapping", crate::settings::Value::Bool(false));
    h.hover_at(at(200.0, 150.0));
    h.run();
    h.drag_at(at(200.0, 150.0));
    h.run();
    for x in [205.0, 215.0, 230.0] {
        h.hover_at(at(x, 150.0));
        h.run();
    }
    h.drop_at(at(230.0, 150.0));
    h.run();
    let d = h.state().state().active().unwrap();
    let now = d.transform.as_ref().unwrap().current;
    assert!((now.e - start.e - 30.0).abs() <= 1.0, "moved {}", now.e - start.e);
    assert_eq!(now.f, start.f);
}

#[test]
fn copy_then_paste_in_place_puts_it_back_where_it_came_from() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    h.state_mut().state_mut().clipboard = Box::new(crate::clipboard::TestClipboard::default());
    {
        let d = h.state_mut().state_mut().active_mut().unwrap();
        let mut img = opal_core::raster::RasterImage::new();
        for y in 20..30 {
            for x in 40..60 {
                img.set_pixel(x, y, opal_core::tile::pixel_from_f32([1.0, 0.0, 0.0, 1.0]));
            }
        }
        let _ = d.apply("Add", |doc, ids| {
            let l = opal_core::document::Layer::new_raster(ids.layer(), ids.object(), "dot", img);
            doc.insert(opal_core::document::Position { parent: None, index: 1 }, l)
        });
    }
    h.event(egui::Event::Copy);
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::V);
    h.run();
    let d = h.state().state().active().unwrap();
    let s = d.transform.as_ref().expect("the box opened");
    assert_eq!((s.current.e, s.current.f), (40.0, 20.0), "in place");
    assert_eq!((s.frame.width(), s.frame.height()), (20.0, 10.0), "the copy was trimmed to the content");
}

#[test]
fn pasting_with_nothing_open_makes_a_new_image() {
    let _gpu = gpu_lock();
    let mut h = harness();
    h.run();
    put_on_clipboard(&mut h, pasted(33, 44, [0.5, 0.5, 0.5, 1.0]));
    h.event(egui::Event::Paste(String::new()));
    h.run();
    let d = h.state().state().active().expect("a new image");
    assert_eq!((d.doc().canvas.width, d.doc().canvas.height), (33, 44));
}

#[test]
fn transforming_a_pixel_layer_by_whole_pixels_leaves_it_pixels() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 100, 100);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::T);
    h.run();
    {
        let d = h.state_mut().state_mut().active_mut().unwrap();
        let m = d.transform.as_ref().expect("the box opened").current;
        d.set_box(m.then(opal_core::geom::Affine::translate(7.0, -3.0)), None);
    }
    h.key_press(egui::Key::Enter);
    h.run();
    let d = h.state().state().active().unwrap();
    let opal_core::document::ObjectKind::Pixels(p) = &d.doc().layers[0].objects()[0].kind else {
        panic!("a whole-pixel move keeps a pixel layer pixels")
    };
    assert_eq!(p.offset, [7, -3]);
    assert_eq!(d.history.undo_label(), Some("Transform"));
}

#[test]
fn merge_selected_combines_the_selected_layers() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 50, 50);
    h.state_mut().state_mut().queue.push(Cmd::NewLayer);
    h.run();
    let st = h.state_mut().state_mut();
    let d = st.active_mut().unwrap();
    let ids = d.doc().layer_ids();
    d.select_only(ids[0]);
    d.toggle_selected(ids[1]);
    st.queue.push(Cmd::MergeSelected);
    h.run();
    let d = h.state().state().active().unwrap();
    assert_eq!(d.doc().layers.len(), 1);
    assert_eq!(d.history.undo_label(), Some("Merge selected"));
}

#[test]
fn the_crop_tool_crops_to_its_box_on_enter() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 200, 100);
    h.key_press(egui::Key::C);
    h.run();
    {
        let d = h.state_mut().state_mut().active_mut().unwrap();
        let whole = crate::edit_box::EditBox::of(&d.doc().canvas);
        assert_eq!(d.crop_box(), (whole, true), "the box does not appear with the tool, as the canvas");
        d.hold_crop(crate::edit_box::EditBox { center: [50.0, 50.0], size: [60.0, 40.0], angle: 0.0 });
    }
    h.run();
    render(&mut h, "crop-box");
    h.key_press(egui::Key::Enter);
    h.run();
    let c = h.state().state().active().unwrap().doc().canvas;
    assert_eq!((c.x, c.y, c.width, c.height), (20, 30, 60, 40));
}

/// As the Crop tool is first chosen, its box is the whole canvas, untouched: a drag across the
/// image draws the box to crop to (as other editors' crop tools do; with Shift, square), and
/// the pointer there says so; once there is a box of the user's own, a drag inside it moves
/// it. A draw too small to be meant, and a double-click on the image, change nothing.
#[test]
fn a_drag_across_the_image_draws_the_crop_box_and_enter_crops_to_it() {
    use egui::Modifiers;
    use opal_core::geom::IRect;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    h.key_press(egui::Key::C);
    h.run();
    let none = Modifiers::NONE;
    let held =
        |h: &Harness<'static, OpalApp>| h.state().state().active().unwrap().held_crop().map(|b| b.canvas().rect());
    let canvas = |h: &Harness<'static, OpalApp>| h.state().state().active().unwrap().doc().canvas.rect();
    let pointer_over = |h: &mut Harness<'static, OpalApp>, at: [f32; 2]| {
        let v = h.state().state().active().unwrap().view;
        h.hover_at(v.screen_rect.min + v.to_screen(egui::vec2(at[0], at[1])) / h.ctx.pixels_per_point());
        h.run();
        h.output().platform_output.cursor_icon
    };
    assert_eq!(pointer_over(&mut h, [200.0, 150.0]), egui::CursorIcon::Crosshair, "the pointer does not say it draws");
    // A draw with no height (a slip, or a press held still) leaves the box untouched.
    drag_image(&mut h, &[[100.0, 80.0], [105.0, 80.0], [110.0, 80.0]], none);
    assert_eq!(held(&h), None, "a box drawn with no height was kept");
    // A double-click where a drag draws crops nothing, though cropped pixels would be deleted.
    let delete_cropped = |h: &mut Harness<'static, OpalApp>, on| {
        let s = h.state_mut().state_mut().tool_settings.get_mut(&crate::tools::ToolId::Crop).unwrap();
        s.set("crop.delete", crate::settings::Value::Bool(on));
    };
    delete_cropped(&mut h, true);
    double_click_image(&mut h, [200.0, 150.0]);
    h.state_mut().state_mut().finish_edits();
    h.run();
    assert_eq!(h.state().state().active().unwrap().history.undo_label(), None, "the double-click cropped");
    delete_cropped(&mut h, false);
    // With Shift, square; Esc lets it go.
    drag_image(&mut h, &[[100.0, 80.0], [200.0, 130.0], [300.0, 150.0]], Modifiers::SHIFT);
    let square = held(&h).expect("a box drawn");
    assert_eq!(square.width(), square.height(), "not square: {square:?}");
    h.key_press(egui::Key::Escape);
    h.run();
    assert_eq!(held(&h), None, "Esc did not put the box back");
    drag_image(&mut h, &[[100.0, 80.0], [200.0, 150.0], [300.0, 220.0]], none);
    assert_eq!(held(&h), Some(IRect::new(100, 80, 300, 220)), "not the box dragged");
    // Inside the user's own box, a drag moves it.
    assert_eq!(pointer_over(&mut h, [200.0, 150.0]), egui::CursorIcon::Move, "the pointer does not say it moves");
    drag_image(&mut h, &[[200.0, 150.0], [205.0, 155.0], [210.0, 160.0]], none);
    assert_eq!(held(&h), Some(IRect::new(110, 90, 310, 230)), "not moved");
    h.key_press(egui::Key::Enter);
    h.run();
    h.state_mut().state_mut().finish_edits();
    h.run();
    assert_eq!(canvas(&h), IRect::new(110, 90, 310, 230), "not cropped to the box");
    assert_eq!(h.state().state().active().unwrap().history.undo_label(), Some("Crop"));
    // A box of the user's own, the canvas changed under it (the crop undone): let go, the box
    // the canvas as it is now, untouched.
    drag_image(&mut h, &[[150.0, 120.0], [200.0, 150.0], [250.0, 200.0]], none);
    assert!(held(&h).is_some(), "no box drawn");
    command(&mut h, Cmd::Undo);
    h.state_mut().state_mut().finish_edits();
    h.run();
    assert_eq!(canvas(&h), IRect::new(0, 0, 400, 300), "the crop was not undone");
    let (b, untouched) = h.state().state().active().unwrap().crop_box();
    assert!(untouched && b.canvas().rect() == canvas(&h), "the box left behind: {b:?}");
}

/// A crop box is drawn only by a drag meant to draw one (not a press held still, nor a slip,
/// whatever the zoom or ratio); a handle let go where it was pressed leaves the box untouched;
/// Esc is the box's only while it has one of the user's own to put back; and the user's own
/// goes once the image changes under it, though the canvas is as it was.
#[test]
fn a_crop_box_is_not_drawn_by_a_slip_nor_kept_over_an_image_changed_under_it() {
    use egui::Modifiers;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    h.key_press(egui::Key::C);
    h.run();
    let none = Modifiers::NONE;
    let held = |h: &Harness<'static, OpalApp>| h.state().state().active().unwrap().held_crop();
    // Pressed just outside a corner (where a drag turns the box) and let go where it began.
    drag_image(&mut h, &[[-10.0, -10.0], [-20.0, -15.0], [-10.0, -10.0]], none);
    assert_eq!(held(&h), None, "a turn that came back made the box the user's own");
    // A slip across at 400%, where a pixel is four points; and with a ratio, which makes a
    // box of one side alone.
    {
        let v = &mut h.state_mut().state_mut().active_mut().unwrap().view;
        v.zoom = 4.0;
        v.offset = egui::vec2(20.0, 20.0);
    }
    h.run();
    let slip = [[20.0, 20.0], [22.0, 20.0], [24.0, 20.0]];
    drag_image(&mut h, &slip, none);
    assert_eq!(held(&h), None, "a slip at a close zoom drew a box");
    let ratio = |h: &mut Harness<'static, OpalApp>, r: &str| {
        let s = h.state_mut().state_mut().tool_settings.get_mut(&crate::tools::ToolId::Crop).unwrap();
        s.set("crop.aspect", crate::settings::Value::Choice(r.into()));
    };
    ratio(&mut h, "1:1");
    drag_image(&mut h, &slip, none);
    assert_eq!(held(&h), None, "a slip with a ratio drew a box");
    ratio(&mut h, "free");
    // Esc goes elsewhere (a paste being read, say) while the box is untouched.
    assert!(!h.state().state().box_takes_escape(), "the untouched box takes Esc");
    drag_image(&mut h, &[[20.0, 20.0], [30.0, 25.0], [40.0, 30.0]], none);
    assert!(held(&h).is_some(), "no box drawn");
    assert!(h.state().state().box_takes_escape(), "the user's own box does not take Esc");
    // The image flipped under the box: let go, though the canvas is as it was.
    command(&mut h, Cmd::FlipHorizontal);
    h.state_mut().state_mut().finish_edits();
    h.run();
    assert_eq!(held(&h), None, "the box kept over an image flipped under it");
}

#[test]
fn space_keeps_the_crop_box_while_it_scrolls_the_view() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 200, 100);
    h.key_press(egui::Key::C);
    h.run();
    let b = crate::edit_box::EditBox { center: [60.0, 50.0], size: [50.0, 30.0], angle: 0.1 };
    h.state_mut().state_mut().active_mut().unwrap().hold_crop(b);
    h.event(egui::Event::Key {
        key: egui::Key::Space,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.run();
    assert_eq!(h.state().state().active().unwrap().held_crop(), Some(b), "the box was thrown away");
}

#[test]
fn opening_a_dialog_from_the_queue_asks_for_a_repaint() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 64, 64);
    let before = h.state().signature();
    h.state_mut().state_mut().run(Cmd::ResizeImage, &egui::Context::default());
    assert_ne!(h.state().signature(), before, "the dialog would wait for the pointer to move");
}

#[test]
fn a_slow_clipboard_is_read_off_the_interface_thread_and_pasted_when_ready() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    let doc = h.state().state().active_doc;
    h.state_mut().state_mut().clipboard = Box::new(crate::clipboard::TestClipboard {
        image: Some(pasted(20, 10, [1.0; 4])),
        slow: true,
        ..Default::default()
    });
    h.state_mut().state_mut().queue.push(Cmd::Paste);
    h.run();
    // The worker thread delivers in its own time: wait for it, a frame at a time.
    for _ in 0..500 {
        if h.state().state().reading.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run();
    }
    let st = h.state().state();
    assert!(st.reading.is_none(), "the paste never arrived");
    assert_eq!(st.active_doc, doc);
    assert!(st.active().unwrap().transform.is_some(), "the box opened on the document pasted into");
}

#[test]
fn a_move_drag_released_while_space_is_held_ends() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    h.key_press(egui::Key::V);
    h.run();
    let v = h.state().state().active().unwrap().view;
    let ppp = h.ctx.pixels_per_point();
    let at = |x: f32, y: f32| v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp;
    h.hover_at(at(200.0, 150.0));
    h.run();
    h.drag_at(at(200.0, 150.0));
    h.run();
    for x in [210.0, 230.0] {
        h.hover_at(at(x, 150.0));
        h.run();
    }
    assert!(crate::move_tool::moving(h.state().state().active().unwrap()).is_some(), "the drag began");
    let space = |pressed| egui::Event::Key {
        key: egui::Key::Space,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    h.event(space(true));
    h.run();
    h.drop_at(at(230.0, 150.0));
    h.run();
    h.event(space(false));
    h.run();
    let d = h.state().state().active().unwrap();
    assert!(crate::move_tool::moving(d).is_none(), "the drag never ended, so the view stays a preview");
    assert!(d.pending.is_none());
    assert_eq!(d.history.undo_label(), Some("Move"));
}

/// Puts a clipboard on `h` that is read on a worker thread, holding a `w × h` image.
fn slow_clipboard(h: &mut Harness<'static, crate::app::OpalApp>, w: u32, ht: u32) {
    h.state_mut().state_mut().clipboard = Box::new(crate::clipboard::TestClipboard {
        image: Some(pasted(w, ht, [1.0; 4])),
        slow: true,
        ..Default::default()
    });
}

/// Runs frames until the paste being read has come back (or been placed).
fn until_read(h: &mut Harness<'static, crate::app::OpalApp>) {
    for _ in 0..500 {
        if h.state().state().reading.as_ref().is_none_or(|r| r.result.is_some()) {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run();
    }
    panic!("the clipboard was never read");
}

#[test]
fn a_late_paste_waits_for_a_dialog_opened_meanwhile() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    slow_clipboard(&mut h, 20, 10);
    let st = h.state_mut().state_mut();
    st.queue.push(Cmd::Paste);
    st.queue.push(Cmd::ResizeImage);
    h.run();
    until_read(&mut h);
    h.run();
    let st = h.state().state();
    assert!(st.resize_image.is_some());
    assert!(st.active().unwrap().transform.is_none(), "the paste landed behind the dialog");
    h.state_mut().state_mut().resize_image = None;
    h.run();
    let st = h.state().state();
    assert!(st.reading.is_none());
    assert_eq!(st.active().unwrap().pending_label(), Some("Paste"), "placed once the dialog closed");
}

#[test]
fn a_late_paste_waits_for_a_box_opened_meanwhile() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    slow_clipboard(&mut h, 20, 10);
    let st = h.state_mut().state_mut();
    st.queue.push(Cmd::Paste);
    st.queue.push(Cmd::Transform);
    h.run();
    until_read(&mut h);
    h.run();
    let st = h.state().state();
    assert_eq!(st.active().unwrap().pending_label(), Some("Transform"), "the box opened meanwhile was ended");
    assert!(st.notice.as_ref().is_some_and(|n| n.0.contains("transform box closes")), "{:?}", st.notice);
    h.key_press(egui::Key::Escape);
    h.run();
    let st = h.state().state();
    assert!(st.reading.is_none());
    assert_eq!(st.active().unwrap().pending_label(), Some("Paste"));
    assert!(st.notice.is_none(), "the waiting notice stayed up");
}

#[test]
fn a_late_paste_for_a_closed_image_is_dropped() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    slow_clipboard(&mut h, 20, 10);
    let st = h.state_mut().state_mut();
    st.queue.push(Cmd::Paste);
    st.queue.push(Cmd::Close);
    h.run();
    until_read(&mut h);
    h.run();
    let st = h.state().state();
    assert!(st.reading.is_none());
    assert!(st.docs.is_empty(), "a new image was opened");
    assert!(st.notice.as_ref().is_some_and(|n| n.0.contains("closed")), "{:?}", st.notice);
}

#[test]
fn a_paste_read_at_once_replaces_one_still_being_read() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    slow_clipboard(&mut h, 20, 10);
    let ctx = h.ctx.clone();
    let st = h.state_mut().state_mut();
    st.run(Cmd::Paste, &ctx);
    st.clipboard =
        Box::new(crate::clipboard::TestClipboard { image: Some(pasted(7, 5, [1.0; 4])), ..Default::default() });
    st.run(Cmd::Paste, &ctx);
    assert!(st.reading.is_none(), "the earlier paste would land later");
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run();
    }
    let s = h.state().state().active().unwrap().transform.as_ref().unwrap();
    assert_eq!((s.frame.width(), s.frame.height()), (7.0, 5.0));
}

#[test]
fn a_late_paste_leaves_other_notices_up() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    slow_clipboard(&mut h, 20, 10);
    h.state_mut().state_mut().queue.push(Cmd::Paste);
    h.run();
    h.state_mut().state_mut().notify("Copied 300 × 200 pixels.");
    until_read(&mut h);
    h.run();
    let st = h.state().state();
    assert!(st.reading.is_none());
    assert_eq!(st.notice.as_ref().map(|n| n.0.as_str()), Some("Copied 300 × 200 pixels."));
}

#[test]
fn a_late_paste_waits_for_a_crop_box_changed_meanwhile() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    h.key_press(egui::Key::C);
    h.run();
    // A paste asked for with the crop box showing, which has come back.
    let read = |st: &crate::state::AppState| crate::state::Reading {
        rx: std::sync::mpsc::channel().1,
        result: Some(Ok(Some(pasted(20, 10, [1.0; 4])))),
        in_place: false,
        target: st.target_now(st.active_doc),
        notice: String::new(),
        answer: None,
    };
    let st = h.state_mut().state_mut();
    st.reading = Some(read(st));
    // Left as it was, the crop box goes, as it would for a paste read at once.
    h.run();
    assert_eq!(h.state().state().active().unwrap().pending_label(), Some("Paste"));
    h.key_press(egui::Key::Escape);
    h.run();
    // Changed meanwhile, it is the user's work: the paste waits until they are done.
    let st = h.state_mut().state_mut();
    assert_eq!(st.tool(), crate::tools::ToolId::Crop, "the crop tool is no longer chosen");
    st.reading = Some(read(st));
    st.active_mut().unwrap().hold_crop(crate::edit_box::EditBox {
        center: [50.0, 50.0],
        size: [60.0, 40.0],
        angle: 0.0,
    });
    h.run();
    assert!(h.state().state().active().unwrap().transform.is_none(), "the crop box was thrown away");
    h.key_press(egui::Key::V);
    h.run();
    assert_eq!(h.state().state().active().unwrap().pending_label(), Some("Paste"), "placed once the tool changed");
}

#[test]
fn the_history_panel_says_what_history_holds() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 600, 400);
    h.state_mut().state_mut().queue.push(Cmd::FlipHorizontal);
    h.run();
    h.get_by_label(&format!("{}  History", crate::icons::HISTORY)).click();
    h.run();
    // The flip made a copy of every tile: the state before holds them alone.
    let expected = opal_io::bytes(h.state().state().active().unwrap().history.memory());
    assert_ne!(expected, "0 KB");
    assert!(h.query_by_label(&expected).is_some(), "the panel does not show {expected}");
    render(&mut h, "history-panel");
    // Its checkbox is the image's choice of keeping its history in its file.
    assert!(h.state().state().active().unwrap().keeps_history());
    h.get_by_label("Save in file").click();
    h.run();
    assert!(!h.state().state().active().unwrap().keeps_history(), "the checkbox did not choose");
    assert_eq!(crate::commands::checked(h.state().state(), Cmd::SaveHistory), Some(false));
}

#[test]
fn letting_go_of_the_box_draws_exactly_at_once() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 800, 600);
    put_on_clipboard(&mut h, pasted(200, 200, [0.0, 0.0, 1.0, 1.0]));
    // Zoomed out, so drags draw previews; with the chosen method while dragging.
    let st = h.state_mut().state_mut();
    st.prefs.set("transform.draft", crate::settings::Value::Bool(false));
    st.prefs.set("transform.snapping", crate::settings::Value::Bool(false));
    st.active_mut().unwrap().view.zoom = 0.5;
    st.queue.push(Cmd::Paste);
    h.run();
    let v = h.state().state().active().unwrap().view;
    let ppp = h.ctx.pixels_per_point();
    let at = |x: f32, y: f32| v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp;
    h.hover_at(at(400.0, 300.0));
    h.run();
    h.drag_at(at(400.0, 300.0));
    h.run();
    for x in [420.0, 460.0] {
        h.hover_at(at(x, 300.0));
        h.run();
    }
    assert!(h.state().state().active().unwrap().projector.shows_previews(), "the drag draws previews");
    // The frame the button is let go, alone: nothing promises another.
    h.event(egui::Event::PointerButton {
        pos: at(460.0, 300.0),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    assert!(!h.state().state().active().unwrap().projector.shows_previews(), "the previews stay after the drag");
}

/// A paste for document `target` whose reading has come back with `result`, asked for
/// when `target`'s box (if any) and crop box were as they are now.
fn read_back(st: &crate::state::AppState, result: crate::clipboard::ReadResult) -> crate::state::Reading {
    crate::state::Reading {
        rx: std::sync::mpsc::channel().1,
        result: Some(result),
        in_place: false,
        target: st.target_now(st.active_doc),
        notice: String::new(),
        answer: None,
    }
}

#[test]
fn a_new_paste_takes_down_what_the_one_it_replaces_said() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    let ctx = h.ctx.clone();
    let st = h.state_mut().state_mut();
    let mut waiting = read_back(st, Ok(Some(pasted(20, 10, [1.0; 4]))));
    waiting.notice = "The paste will be placed when the transform box closes.".into();
    st.notify(waiting.notice.clone());
    st.reading = Some(waiting);
    st.clipboard =
        Box::new(crate::clipboard::TestClipboard { image: Some(pasted(7, 5, [1.0; 4])), ..Default::default() });
    st.run(Cmd::Paste, &ctx);
    assert!(st.notice.is_none(), "{:?}", st.notice);
}

#[test]
fn a_box_opened_after_the_one_open_when_pasting_is_waited_for() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    h.state_mut().state_mut().queue.push(Cmd::Transform);
    h.run();
    let ctx = h.ctx.clone();
    let st = h.state_mut().state_mut();
    st.reading = Some(read_back(st, Ok(Some(pasted(20, 10, [1.0; 4])))));
    // That box is applied, and another opened, before the paste is placed.
    st.active_mut().unwrap().commit_pending();
    st.run(Cmd::Transform, &ctx);
    h.run();
    let st = h.state().state();
    assert!(st.reading.is_some(), "the paste ended the newer box");
    assert_eq!(st.active().unwrap().pending_label(), Some("Transform"));
}

#[test]
fn a_paste_for_a_closed_image_says_nothing_about_the_clipboard() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    let st = h.state_mut().state_mut();
    // The image closed while its paste's clipboard is still being read.
    let (tell, rx) = std::sync::mpsc::channel();
    st.reading = Some(crate::state::Reading { rx, result: None, ..read_back(st, Ok(None)) });
    st.queue.push(Cmd::Close);
    h.run();
    tell.send(Ok(None)).unwrap();
    h.run();
    let st = h.state().state();
    assert!(st.messages.is_empty(), "a message about a clipboard nobody is pasting from");
    assert!(st.notice.as_ref().is_some_and(|n| n.0.contains("closed")), "{:?}", st.notice);
}

/// Runs frames until the writes asked for are done.
fn until_written(h: &mut Harness<'static, crate::app::OpalApp>) {
    for _ in 0..500 {
        if !h.state().state().writer.busy() {
            h.run();
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run();
    }
    panic!("the writes never finished");
}

#[test]
fn a_save_is_written_off_the_interface_thread_and_marks_the_image_clean() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    let path = std::env::temp_dir().join(format!("opal-save-test-{}.opal", std::process::id()));
    let ctx = h.ctx.clone();
    let st = h.state_mut().state_mut();
    let id = st.active_doc.unwrap();
    st.active_mut().unwrap().path = Some(path.clone());
    st.active_mut().unwrap().saved_at = None;
    assert!(st.save(id, false, crate::writer::Then::Nothing, &ctx));
    until_written(&mut h);
    let st = h.state().state();
    assert!(!st.active().unwrap().is_dirty(), "the image is not marked saved");
    assert!(st.notice.as_ref().is_some_and(|n| n.0.starts_with("Saved")), "{:?}", st.notice);
    let loaded = opal_io::native::load(&path, None).expect("the file reads back");
    assert_eq!(loaded.doc.canvas.width, 300);
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn quitting_waits_for_an_edit_under_way() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 64, 64);
    let st = h.state_mut().state_mut();
    st.edit_wait = std::time::Duration::ZERO;
    let doc = st.active_doc.unwrap();
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let work =
        move |doc: &mut opal_core::document::Document, _: &mut opal_core::document::IdGen, _: &opal_io::Progress| {
            let _ = wait.recv();
            std::sync::Arc::make_mut(&mut doc.layers[0]).name = "Edited".into();
            Ok(())
        };
    st.edit_later(doc, "Rename", crate::memory::Allowance::now(), work, |_, _, ()| {});
    st.queue.push(Cmd::Exit);
    h.run();
    let st = h.state().state();
    assert!(!st.exit_confirmed && st.confirm.is_none(), "quit, or asked, while an edit was under way");
    assert!(st.exit_after_work);
    // Done: applied, so the image has changes, and the quit asks about them.
    drop(go);
    for _ in 0..200 {
        h.run();
        if !h.state().state().editing() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.run();
    let st = h.state().state();
    assert_eq!(st.active().unwrap().doc().layers[0].name, "Edited");
    assert!(matches!(st.confirm, Some(crate::state::Confirm::Exit(_))), "the quit went on without asking");
}

#[test]
fn quitting_waits_for_the_files_being_written() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 64, 64);
    let ctx = h.ctx.clone();
    let (job, release) = held_result(false);
    let st = h.state_mut().state_mut();
    let path = std::env::temp_dir().join("never-written.png");
    st.writer.write(
        crate::writer::Written::Export { path, notes: Vec::new() },
        crate::writer::Then::Nothing,
        job,
        &ctx,
    );
    st.queue.push(Cmd::Exit);
    h.run();
    let st = h.state().state();
    assert!(!st.exit_confirmed, "quit while a file was being written");
    assert!(st.exit_after_work);
    drop(release);
    until_written(&mut h);
    h.run();
    assert!(h.state().state().exit_confirmed, "did not quit once the file was written");
}

#[test]
fn saving_then_closing_closes_once_written_and_asks_again_if_edited_meanwhile() {
    let _gpu = gpu_lock();
    for edit in [false, true] {
        let mut h = harness();
        image_of(&mut h, 64, 64);
        let ctx = h.ctx.clone();
        let (job, release) = held_result(false);
        let st = h.state_mut().state_mut();
        let id = st.active_doc.unwrap();
        let at = st.active().unwrap().history.current();
        let path = std::env::temp_dir().join("never-saved.opal");
        st.active_mut().unwrap().path = Some(path.clone());
        let written = crate::writer::Written::Save {
            doc: id,
            at,
            path,
            before: (None, "Untitled".into()),
            pinned: Vec::new(),
            history: true,
            claim: None,
        };
        st.writer.write(written, crate::writer::Then::Close, job, &ctx);
        if edit {
            st.queue.push(Cmd::NewLayer);
        }
        h.run();
        assert!(h.state().state().doc(id).is_some(), "closed before it was written");
        drop(release);
        until_written(&mut h);
        let st = h.state().state();
        if edit {
            assert!(st.doc(id).is_some(), "the edit made meanwhile was thrown away");
            assert!(matches!(st.confirm, Some(crate::state::Confirm::Close(c)) if c == id), "not asked again");
        } else {
            assert!(st.doc(id).is_none(), "not closed once written");
        }
    }
}

#[test]
fn saving_all_then_quitting_quits_once_every_save_is_written() {
    let _gpu = gpu_lock();
    for fails in [false, true] {
        saving_all_then_quitting(fails);
    }
}

/// Two saves to quit after; with `fails`, the second fails.
fn saving_all_then_quitting(fails: bool) {
    let mut h = harness();
    image_of(&mut h, 64, 64);
    let ctx = h.ctx.clone();
    let (first, release_first) = held_result(false);
    let (second, release_second) = held_result(fails);
    let st = h.state_mut().state_mut();
    let id = st.active_doc.unwrap();
    let at = st.active().unwrap().history.current();
    for job in [first, second] {
        let path = std::env::temp_dir().join("never-saved.opal");
        let written = crate::writer::Written::Save {
            doc: id,
            at,
            path,
            before: (None, "Untitled".into()),
            pinned: Vec::new(),
            history: true,
            claim: None,
        };
        st.writer.write(written, crate::writer::Then::Nothing, job, &ctx);
    }
    // As "Save all" in the quit question leaves it.
    st.exit_after_work = true;
    drop(release_first);
    for _ in 0..50 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run();
    }
    assert!(!h.state().state().exit_confirmed, "quit before the last save was written");
    drop(release_second);
    until_written(&mut h);
    h.run();
    let st = h.state().state();
    if fails {
        assert!(!st.exit_confirmed, "quit although a save failed");
        assert!(st.messages.iter().any(|m| m.title == "Could not save"), "the failure was not said");
    } else {
        assert!(st.exit_confirmed, "did not quit once every save was written");
    }
}

#[test]
fn the_first_drop_of_history_is_said_once_the_status_bar_is_free() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 64, 64);
    {
        let d = h.state_mut().state_mut().active_mut().unwrap();
        // Painting the background: each state's tile is its own.
        let bg = d.doc().layers[0].id;
        for x in 0..3 {
            let _ = d.apply::<()>("Paint", |doc, _| {
                let opal_core::document::LayerContent::Objects(objects) = &mut doc.layer_mut(bg).unwrap().content
                else {
                    panic!()
                };
                let opal_core::document::ObjectKind::Pixels(p) = &mut objects[0].kind else { panic!() };
                std::sync::Arc::make_mut(&mut p.image).set_pixel(x, 0, opal_core::tile::pixel_from_f32([1.0; 4]));
                Ok(())
            });
        }
        // An operation's own notice, given in the frame the states are dropped.
        d.notice = Some("Some of it was clipped.".into());
        d.set_history_budget(0);
        assert!(d.drop_note_due());
    }
    h.run();
    let st = h.state().state();
    assert_eq!(st.notice.as_ref().map(|n| n.0.as_str()), Some("Some of it was clipped."), "the notice was hidden");
    assert!(st.active().unwrap().drop_note_due());
    // Once that notice has had its time, the drop is said.
    let st = h.state_mut().state_mut();
    let long_ago = std::time::Instant::now() - crate::state::NOTICE_SHOWN - std::time::Duration::from_secs(1);
    st.notice.as_mut().unwrap().1 = long_ago;
    h.run();
    let st = h.state().state();
    assert_eq!(st.notice.as_ref().map(|n| n.0.as_str()), Some(crate::doc::DROP_NOTE));
    assert!(!st.active().unwrap().drop_note_due());
}

/// A write that waits until the sender returned is dropped, then fails or not.
fn held_result(fails: bool) -> (crate::writer::Job, std::sync::mpsc::Sender<()>) {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    (
        Box::new(move |_: &opal_io::Progress| {
            let _ = rx.recv();
            if fails { Err("the disk is full".into()) } else { Ok(()) }
        }),
        tx,
    )
}

/// A write a quarter done that waits until the sender returned is dropped, then fails if it
/// was cancelled meanwhile (as a real write stops at its next step), else succeeds.
fn cancellable_write() -> (crate::writer::Job, std::sync::mpsc::Sender<()>) {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    (
        Box::new(move |p: &opal_io::Progress| {
            p.begin(4);
            p.advance(1);
            let _ = rx.recv();
            if p.is_cancelled() { Err("cancelled".into()) } else { Ok(()) }
        }),
        tx,
    )
}

#[test]
fn a_write_under_way_shows_how_far_it_has_got_and_can_be_cancelled() {
    let _gpu = gpu_lock();
    for save in [true, false] {
        let mut h = harness();
        image_of(&mut h, 64, 64);
        // An edit to save, which a cancelled save leaves unsaved.
        h.state_mut().state_mut().queue.push(Cmd::NewLayer);
        h.run();
        let ctx = h.ctx.clone();
        let (job, release) = cancellable_write();
        let st = h.state_mut().state_mut();
        let id = st.active_doc.unwrap();
        assert!(st.active().unwrap().is_dirty());
        let (before, title) = (std::env::temp_dir().join("before.opal"), "before".to_string());
        let dir = std::env::temp_dir();
        if save {
            // As Save As to another file, to be closed once written, and then quit.
            let d = st.active_mut().unwrap();
            let (at, path) = (d.history.current(), dir.join("never-saved.opal"));
            d.path = Some(path.clone());
            d.title = "never-saved".into();
            let written = crate::writer::Written::Save {
                doc: id,
                at,
                path,
                before: (Some(before.clone()), title.clone()),
                pinned: Vec::new(),
                history: true,
                claim: None,
            };
            st.writer.write(written, crate::writer::Then::Close, job, &ctx);
            st.queue.push(Cmd::Exit);
        } else {
            let written = crate::writer::Written::Export { path: dir.join("never-exported.png"), notes: Vec::new() };
            st.writer.write(written, crate::writer::Then::Nothing, job, &ctx);
        }
        let mut shown = false;
        for _ in 0..500 {
            h.run();
            if h.query_by_label("25%").is_some() {
                shown = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(shown, "the status bar does not say how far the write has got");
        if save {
            render(&mut h, "saving");
        }
        h.get_by_label("Cancel").click();
        h.run();
        assert!(h.query_by_label("Cancelling…").is_some(), "not said to be cancelling");
        drop(release);
        until_written(&mut h);
        let st = h.state().state();
        assert!(st.messages.is_empty(), "a cancel reported as a failure: {:?}", st.messages.front().map(|m| &m.title));
        let notice = st.notice.as_ref().map(|n| n.0.as_str()).unwrap_or_default();
        assert!(notice.contains("was cancelled"), "{notice:?}");
        assert!(h.query_by_label("Cancel").is_none(), "still offered once done");
        if save {
            let d = st.doc(id).expect("closed though its save was cancelled");
            assert_eq!((d.path.as_ref(), &d.title), (Some(&before), &title), "the file it had was not given back");
            assert!(d.is_dirty());
            assert!(!st.exit_confirmed && !st.exit_after_work && st.confirm.is_none(), "went on quitting");
        }
    }
}

#[test]
fn an_edit_under_way_shows_in_the_status_bar_and_can_be_cancelled() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 64, 64);
    let st = h.state_mut().state_mut();
    st.edit_wait = std::time::Duration::ZERO;
    let doc = st.active_doc.unwrap();
    // Its work held back until let go, a quarter done.
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let work =
        move |_: &mut opal_core::document::Document, _: &mut opal_core::document::IdGen, p: &opal_io::Progress| {
            p.begin(4);
            p.advance(1);
            let _ = wait.recv();
            Ok(())
        };
    st.edit_later(doc, "Flatten image", crate::memory::Allowance::now(), work, |_, _, ()| {});
    // Nothing shown at first; once it has run a while, how far it has got, and a way to stop it.
    h.run();
    assert!(h.query_by_label("25%").is_none(), "shown at once");
    std::thread::sleep(crate::edits::SHOWN_AFTER);
    h.run();
    assert!(h.query_by_label("25%").is_some(), "the status bar does not say how far the edit has got");
    assert!(h.query_by_label("Flatten image\u{2026}").is_some());
    h.get_by_label("Cancel").click();
    h.run();
    drop(go);
    let st = h.state().state();
    assert!(!st.editing(), "still under way once cancelled");
    assert!(h.query_by_label("Cancel").is_none(), "still offered once cancelled");
}

#[test]
fn f_shows_the_window_full_screen_then_the_image_alone_then_as_usual() {
    use crate::state::ScreenMode;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 64, 64);
    // The ribbon's tabs, the panels' and the status bar's parts, are what the image alone hides.
    let framed = |h: &Harness<'static, OpalApp>| h.query_by_label("Home").is_some();
    let mut seen = Vec::new();
    for _ in 0..3 {
        h.key_press(egui::Key::F);
        h.run();
        seen.push((h.state().state().screen, framed(&h)));
    }
    assert_eq!(
        seen,
        [(ScreenMode::FullScreen, true), (ScreenMode::ImageAlone, false), (ScreenMode::Standard, true)],
        "F does not cycle the screen modes, or the image alone shows the rest"
    );
    // The image alone still takes the tools: a click on it with the zoom zooms in.
    let st = h.state_mut().state_mut();
    st.screen = ScreenMode::ImageAlone;
    st.set_tool(crate::tools::ToolId::Zoom);
    h.run();
    let d = h.state().state().active().unwrap();
    let (before, at) = (d.view.zoom, d.view.screen_rect.center());
    h.hover_at(at);
    h.step();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    h.run();
    assert!(h.state().state().active().unwrap().view.zoom > before, "the image alone took no click");
    // With no status bar, what it would say shows over the image.
    h.state_mut().state_mut().notify("Something to say");
    h.run();
    assert!(h.query_by_label_contains("Something to say").is_some(), "the notice went unseen");
}

#[test]
fn a_failed_write_stops_a_quit_waiting_for_it() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 64, 64);
    let ctx = h.ctx.clone();
    let (job, release) = held_result(true);
    let st = h.state_mut().state_mut();
    let path = std::env::temp_dir().join("never-written.png");
    st.writer.write(
        crate::writer::Written::Export { path, notes: Vec::new() },
        crate::writer::Then::Nothing,
        job,
        &ctx,
    );
    st.queue.push(Cmd::Exit);
    h.run();
    drop(release);
    until_written(&mut h);
    h.run();
    let st = h.state().state();
    assert!(!st.exit_confirmed, "quit, hiding the failure");
    assert!(st.messages.iter().any(|m| m.title == "Could not export"));
}

#[test]
fn a_failure_reported_with_the_last_save_stops_saving_all_then_quitting() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 64, 64);
    let ctx = h.ctx.clone();
    let st = h.state_mut().state_mut();
    let id = st.active_doc.unwrap();
    let at = st.active().unwrap().history.current();
    let mut releases = Vec::new();
    for fails in [true, false] {
        let (job, release) = held_result(fails);
        let path = std::env::temp_dir().join("never-saved.opal");
        let written = crate::writer::Written::Save {
            doc: id,
            at,
            path,
            before: (None, "Untitled".into()),
            pinned: Vec::new(),
            history: true,
            claim: None,
        };
        st.writer.write(written, crate::writer::Then::Nothing, job, &ctx);
        releases.push(release);
    }
    st.exit_after_work = true;
    // Both done before the next frame looks.
    drop(releases);
    std::thread::sleep(std::time::Duration::from_millis(200));
    until_written(&mut h);
    h.run();
    let st = h.state().state();
    assert!(!st.exit_confirmed && st.confirm.is_none(), "went on quitting past a failed save");
    assert!(st.messages.iter().any(|m| m.title == "Could not save"));
}

#[test]
fn a_save_takes_its_file_at_once_and_gives_it_back_if_it_fails() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 64, 64);
    let ctx = h.ctx.clone();
    let dir = std::env::temp_dir();
    let (a, b) = (
        dir.join(format!("opal-a-{}.opal", std::process::id())),
        dir.join(format!("opal-b-{}.opal", std::process::id())),
    );
    let st = h.state_mut().state_mut();
    let id = st.active_doc.unwrap();
    st.active_mut().unwrap().path = Some(a.clone());
    st.save_to(id, b.clone(), crate::writer::Then::Nothing, &ctx);
    assert_eq!(st.active().unwrap().path.as_ref(), Some(&b), "the file chosen is not the image's yet");
    // Saving again before that is written goes to the new file.
    assert!(st.save(id, false, crate::writer::Then::Nothing, &ctx));
    let to: Vec<std::path::PathBuf> = st
        .writer
        .pending()
        .filter_map(|(w, _)| match w {
            crate::writer::Written::Save { path, .. } => Some(path.clone()),
            _ => None,
        })
        .collect();
    assert!(to.iter().all(|p| *p == b), "{to:?}");
    until_written(&mut h);
    std::fs::remove_file(&b).unwrap();
    // A save that fails gives the image its file back.
    let nowhere = dir.join("no such folder").join("x.opal");
    let st = h.state_mut().state_mut();
    st.save_to(id, nowhere, crate::writer::Then::Nothing, &ctx);
    until_written(&mut h);
    let st = h.state().state();
    assert_eq!(st.active().unwrap().path.as_ref(), Some(&b), "the failed file was kept");
    assert!(st.messages.iter().any(|m| m.title == "Could not save"));
}

#[test]
fn closing_waits_its_turn_and_takes_its_question_with_it() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 64, 64);
    image_of(&mut h, 32, 32);
    let ctx = h.ctx.clone();
    let st = h.state_mut().state_mut();
    let (a, b) = (st.docs[0].id, st.docs[1].id);
    // `a` to close once saved: asking to close it again only says so.
    let (job, release) = held_result(false);
    let at = st.doc(a).unwrap().history.current();
    let path = std::env::temp_dir().join("never-saved.opal");
    st.doc_mut(a).unwrap().path = Some(path.clone());
    let written = crate::writer::Written::Save {
        doc: a,
        at,
        path,
        before: (None, "a".into()),
        pinned: Vec::new(),
        history: true,
        claim: None,
    };
    st.writer.write(written, crate::writer::Then::Close, job, &ctx);
    st.request_close(a);
    assert!(st.confirm.is_none(), "asked again about an image closing once saved");
    // A question about `b` on screen, then `a` changed while it was written: its question
    // waits for `b`'s to be answered rather than replacing it.
    st.doc_mut(b).unwrap().saved_at = None;
    st.request_close(b);
    let _ = st.doc_mut(a).unwrap().apply::<()>("Hide", |d, _| {
        let l = d.layers[0].id;
        d.layer_mut(l).unwrap().visible = false;
        Ok(())
    });
    drop(release);
    until_written(&mut h);
    let st = h.state_mut().state_mut();
    assert_eq!(st.confirm, Some(crate::state::Confirm::Close(b)), "the question on screen was replaced");
    // Closing `b` takes its question with it, and `a`'s comes.
    st.close_now(b);
    assert!(st.confirm.is_none());
    h.run();
    assert_eq!(h.state().state().confirm, Some(crate::state::Confirm::Close(a)));
}

#[test]
fn a_close_after_saving_waits_for_the_button_to_be_let_go() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 64, 64);
    let ctx = h.ctx.clone();
    let (job, release) = held_result(false);
    let st = h.state_mut().state_mut();
    let id = st.active_doc.unwrap();
    let at = st.active().unwrap().history.current();
    let path = std::env::temp_dir().join("never-saved.opal");
    st.active_mut().unwrap().path = Some(path.clone());
    let written = crate::writer::Written::Save {
        doc: id,
        at,
        path,
        before: (None, "Untitled".into()),
        pinned: Vec::new(),
        history: true,
        claim: None,
    };
    st.writer.write(written, crate::writer::Then::Close, job, &ctx);
    // Changed while it is written, so closing asks again; meanwhile a drag goes on.
    st.queue.push(Cmd::NewLayer);
    h.run();
    let at = h.state().state().active().unwrap().view.screen_rect.center();
    h.drag_at(at);
    h.run();
    drop(release);
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run();
    }
    assert!(h.state().state().confirm.is_none(), "asked in the middle of a drag");
    h.drop_at(at);
    h.run();
    assert_eq!(h.state().state().confirm, Some(crate::state::Confirm::Close(id)));
}

#[test]
fn quitting_waits_for_a_close_question_on_screen() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 64, 64);
    image_of(&mut h, 32, 32);
    let st = h.state_mut().state_mut();
    let (a, b) = (st.docs[0].id, st.docs[1].id);
    for id in [a, b] {
        st.doc_mut(id).unwrap().saved_at = None;
    }
    st.confirm = Some(crate::state::Confirm::Close(a));
    st.exit_requested = true;
    h.run();
    assert_eq!(h.state().state().confirm, Some(crate::state::Confirm::Close(a)), "the close question was replaced");
    // Answered, the quit asks about what is left.
    h.state_mut().state_mut().close_now(a);
    h.run();
    assert_eq!(h.state().state().confirm, Some(crate::state::Confirm::Exit(vec![b])));
}

#[test]
fn save_all_saves_an_opened_file_where_it_is_and_asks_only_about_an_image_without_one() {
    let _gpu = gpu_lock();
    let mut h = harness();
    let folder = crate::state::testing::folder();
    let dir = folder.path();
    // A file saved last time under the name suggested for a new image, opened again and
    // changed; and a new image, changed.
    let opened = dir.join("Untitled 1.opal");
    crate::state::testing::opal_file(&opened);
    h.state_mut().state_mut().open_path(&opened);
    h.run();
    command(&mut h, Cmd::NewLayer);
    image_of(&mut h, 8, 8);
    command(&mut h, Cmd::NewLayer);
    let st = h.state_mut().state_mut();
    assert_eq!(st.dirty_docs().len(), 2);
    let untitled = st.active_doc.unwrap();
    let new = dir.join("new.opal");
    st.file_answers.push_back(new.clone());
    st.queue.push(Cmd::Exit);
    h.run();
    h.get_by_label("Save all").click();
    h.run();
    until_written(&mut h);
    let st = h.state().state();
    // Asked once, about the new image, by a name of its own (not the opened file's).
    assert_eq!(saves_asked(st), [(untitled, "Untitled 2.opal".to_owned())]);
    let layers = |p: &std::path::Path| opal_io::native::load(p, None).unwrap().doc.layers.len();
    assert_eq!(layers(&opened), 2, "the opened image was not saved to its file");
    assert_eq!(layers(&new), 2);
    assert!(st.exit_confirmed || st.exit_requested, "did not go on quitting");
}

/// What a frame of a save run left: the image active, and whether the frame drew it; the image
/// whose Save As dialog was open at its end, if one was; which of the run's notes (naming
/// the image it asks about) it showed, and whether it showed it over the active image's canvas.
#[derive(Debug)]
struct RunFrame {
    active: Option<crate::doc::DocId>,
    drawn: bool,
    asking: Option<crate::doc::DocId>,
    note: Option<usize>,
    over: bool,
}

/// Steps `h` one frame at a time (at most 30) through a save run, its Save As dialogs staying
/// open, as the system's do, while the window goes on: each is answered once it has stayed open
/// through a whole frame, with the next of `answers` (`None`: cancelled). Returns what each
/// frame left, once the run has ended, or once a dialog has stayed open through a frame and no
/// answer is left for it (it is left open). A message a frame shows is answered as its OK does,
/// its title added to `said`; no question may come in the middle.
fn drive_save_run(
    h: &mut Harness<'static, OpalApp>,
    notes: &[String],
    answers: &[Option<&std::path::Path>],
    said: &mut Vec<String>,
) -> Vec<RunFrame> {
    let mut answers = answers.iter();
    let mut frames: Vec<RunFrame> = Vec::new();
    h.state_mut().state_mut().hold_file_dialogs = true;
    for _ in 0..30 {
        let pass = h.ctx.cumulative_pass_nr();
        h.step();
        let note = notes.iter().position(|n| h.query_by_label(n).is_some());
        let note_rect = note.map(|i| h.get_by_label(&notes[i]).rect());
        let st = h.state_mut().state_mut();
        let canvas = st.active().map(|d| d.view.screen_rect);
        let over = note_rect.zip(canvas).is_some_and(|(n, c)| c.contains_rect(n));
        assert!(st.confirm.is_none(), "a question came in the middle of the save run: {frames:?}");
        let asking = crate::file_dialog::testing::saving(st);
        let drawn = st.active().is_some_and(|d| d.drawn >= pass);
        let through = asking.is_some() && frames.last().is_some_and(|f| f.asking == asking);
        frames.push(RunFrame { active: st.active_doc, drawn, asking, note, over });
        said.extend(st.messages.drain(..).map(|m| m.title));
        if through {
            let Some(answer) = answers.next() else { return frames };
            crate::file_dialog::testing::answer_now(st, answer.map(std::path::Path::to_owned).into_iter().collect());
        } else if st.save_run.is_none() && st.file_dialog.is_none() {
            return frames;
        }
    }
    panic!("the save run never ended: {frames:?}");
}

/// Checks that the run's dialogs asked about `asked`, in turn, and that through every frame a
/// dialog was open, its image was the active one, drawn, under the run's note naming it (the
/// `i`th of the notes), over its canvas.
fn assert_shown_while_asked(frames: &[RunFrame], asked: &[crate::doc::DocId]) {
    let mut order = Vec::new();
    for (k, f) in frames.iter().enumerate() {
        let Some(id) = f.asking else { continue };
        if order.last() != Some(&id) {
            order.push(id);
        }
        if k > 0 && frames[k - 1].asking == Some(id) {
            let i = asked.iter().position(|&a| a == id).unwrap_or_else(|| panic!("asked about {id:?}: {frames:?}"));
            assert_eq!(f.active, Some(id), "image {i} not the active one while asked about: {frames:?}");
            assert!(f.drawn, "image {i} not drawn while asked about: {frames:?}");
            assert_eq!(f.note, Some(i), "image {i}'s note not shown while it was asked about: {frames:?}");
            assert!(f.over, "image {i}'s note not over its canvas: {frames:?}");
        }
    }
    assert_eq!(order, asked, "not asked about in turn: {frames:?}");
}

#[test]
fn save_all_shows_each_image_without_a_file_while_asking_where_to_save_it() {
    let _gpu = gpu_lock();
    let mut h = harness();
    let folder = crate::state::testing::folder();
    let dir = folder.path();
    for sub in ["one", "two"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    // A file opened, and a photograph imported twice: two images of one name, without files.
    let kept = dir.join("kept.opal");
    crate::state::testing::opal_file(&kept);
    let photo = dir.join("photo.png");
    image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 30, 30, 255])).save(&photo).unwrap();
    let mut ids = Vec::new();
    for path in [&kept, &photo, &photo] {
        h.state_mut().state_mut().open_path(path);
        h.run();
        command(&mut h, Cmd::NewLayer);
        ids.push(h.state().state().active_doc.unwrap());
    }
    let [kept_id, first, second] = ids[..] else { unreachable!() };
    let st = h.state_mut().state_mut();
    assert_eq!(st.dirty_docs(), [kept_id, first, second]);
    st.show_doc(kept_id);
    st.queue.push(Cmd::Exit);
    h.run();
    h.get_by_label("Save all").click();
    let notes = ["(1 of 2)", "(2 of 2)"].map(|n| format!("Save \"photo.png\" As {n}"));
    let (one, two) = (dir.join("one").join("photo.opal"), dir.join("two").join("photo.opal"));
    let mut said = Vec::new();
    let frames = drive_save_run(&mut h, &notes, &[Some(&one), Some(&two)], &mut said);
    assert!(said.is_empty(), "said in the middle of the save run: {said:?}");
    // Each asked about in turn, shown meanwhile, the dialog titled as the note; the second
    // suggested a name not the first's file's.
    let st = h.state().state();
    assert_eq!(saves_asked(st), [(first, "photo.opal".to_owned()), (second, "photo 2.opal".to_owned())]);
    let titles: Vec<&str> = st.file_asked.iter().map(|a| a.title.as_str()).collect();
    assert_eq!(titles, notes);
    assert_shown_while_asked(&frames, &[first, second]);
    until_written(&mut h);
    let st = h.state().state();
    assert!(st.exit_confirmed || st.exit_requested, "did not go on quitting");
    for path in [&kept, &one, &two] {
        assert_eq!(opal_io::native::load(path, None).unwrap().doc.layers.len(), 2, "{} not saved", path.display());
    }
}

#[test]
fn a_save_all_cancelled_stops_the_quit_asks_no_more_and_gives_back_the_image_the_user_was_on() {
    let _gpu = gpu_lock();
    let mut h = harness();
    let folder = crate::state::testing::folder();
    let dir = folder.path();
    for size in [8, 16, 24] {
        image_of(&mut h, size, size);
        command(&mut h, Cmd::NewLayer);
    }
    let st = h.state_mut().state_mut();
    let ids = st.dirty_docs();
    assert_eq!(ids.len(), 3);
    // The user on the third, Resize Image open on it, when the quit question is asked (by the
    // window's close button, which no dialog holds up, unlike the commands).
    st.show_doc(ids[2]);
    h.run();
    command(&mut h, Cmd::ResizeImage);
    h.state_mut().state_mut().exit_requested = true;
    h.run();
    h.get_by_label("Save all").click();
    // The first answered, the second cancelled.
    let notes = [1, 2, 3].map(|n| format!("Save \"Untitled {n}\" As ({n} of 3)"));
    let first = dir.join("first.opal");
    let mut said = Vec::new();
    let frames = drive_save_run(&mut h, &notes, &[Some(&first), None], &mut said);
    assert!(said.is_empty(), "said in the middle of the save run: {said:?}");
    assert_shown_while_asked(&frames, &ids[..2]);
    h.run();
    let st = h.state().state();
    assert!(st.save_run.is_none());
    assert!(!st.exit_after_work && !st.exit_requested && !st.exit_confirmed, "went on quitting");
    // Back on the image they were on, its dialog with it, still acting on it.
    assert_eq!(st.active_doc, Some(ids[2]), "not given back the image they were on");
    assert_eq!(h.state().shown_docs(), [ids[2]]);
    assert!(h.query_by_label("Resize image").is_some(), "Resize Image did not come back");
    until_written(&mut h);
    assert!(first.exists(), "the image answered not saved");
}

#[test]
fn a_write_failing_while_save_all_asks_stops_the_quit_but_not_the_saving() {
    let _gpu = gpu_lock();
    let mut h = harness();
    let ctx = h.ctx.clone();
    let folder = crate::state::testing::folder();
    let dir = folder.path();
    for _ in 0..2 {
        image_of(&mut h, 8, 8);
        command(&mut h, Cmd::NewLayer);
    }
    let ids = h.state().state().dirty_docs();
    // An export begun as the quit question is asked, which fails while the first image's
    // dialog is open.
    let (job, release) = held_result(true);
    let export = crate::writer::Written::Export { path: dir.join("never.png"), notes: Vec::new() };
    command(&mut h, Cmd::Exit);
    h.state_mut().state_mut().writer.write(export, crate::writer::Then::Nothing, job, &ctx);
    h.get_by_label("Save all").click();
    let notes = [1, 2].map(|n| format!("Save \"Untitled {n}\" As ({n} of 2)"));
    let mut said = Vec::new();
    let mut frames = drive_save_run(&mut h, &notes, &[], &mut said);
    drop(release);
    until_written(&mut h);
    said.extend(h.state_mut().state_mut().messages.drain(..).map(|m| m.title));
    assert_eq!(said, ["Could not export"]);
    // Both asked about all the same, each shown while it is.
    let (a, b) = (dir.join("a.opal"), dir.join("b.opal"));
    frames.extend(drive_save_run(&mut h, &notes, &[Some(&a), Some(&b)], &mut said));
    assert_shown_while_asked(&frames, &ids);
    until_written(&mut h);
    let st = h.state().state();
    assert_eq!(said, ["Could not export"]);
    assert!(!st.exit_after_work && !st.exit_requested && !st.exit_confirmed, "quit past the failure");
    assert!(st.confirm.is_none(), "asked about quitting again over the failure");
    assert!(a.exists() && b.exists());
}

#[test]
fn save_all_to_folder_is_offered_for_two_images_without_a_file_or_more() {
    let _gpu = gpu_lock();
    let mut h = harness();
    let folder = crate::state::testing::folder();
    let kept = folder.path().join("kept.opal");
    crate::state::testing::opal_file(&kept);
    h.state_mut().state_mut().open_path(&kept);
    h.run();
    command(&mut h, Cmd::NewLayer);
    image_of(&mut h, 8, 8);
    command(&mut h, Cmd::NewLayer);
    // One with a file, one without: the folder would be asked for once, as Save all asks.
    command(&mut h, Cmd::Exit);
    assert!(h.query_by_label("Save all").is_some(), "the quit question did not ask");
    assert!(h.query_by_label("Save all to folder…").is_none(), "offered for one image without a file");
    h.state_mut().state_mut().confirm = None;
    image_of(&mut h, 8, 8);
    command(&mut h, Cmd::NewLayer);
    command(&mut h, Cmd::Exit);
    assert!(h.query_by_label("Save all to folder…").is_some(), "not offered for two");
}

#[test]
fn save_all_to_folder_saves_each_image_without_a_file_there_under_its_own_name_and_quits() {
    let _gpu = gpu_lock();
    let mut h = harness();
    let folder = crate::state::testing::folder();
    let dir = folder.path();
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    // A file opened, and two new images, all changed; the second's name taken in the folder.
    let kept = dir.join("kept.opal");
    crate::state::testing::opal_file(&kept);
    let theirs = out.join("Untitled 2.opal");
    std::fs::write(&theirs, b"theirs").unwrap();
    h.state_mut().state_mut().open_path(&kept);
    h.run();
    command(&mut h, Cmd::NewLayer);
    for _ in 0..2 {
        image_of(&mut h, 8, 8);
        command(&mut h, Cmd::NewLayer);
    }
    let st = h.state_mut().state_mut();
    let [kept_id, one, two] = st.dirty_docs()[..] else { panic!("not three images changed") };
    st.hold_file_dialogs = true;
    st.queue.push(Cmd::Exit);
    h.run();
    h.get_by_label("Save all to folder…").click();
    h.run();
    // One dialog, for the folder, under the run's note saying so; no Save As.
    let st = h.state().state();
    let asked: Vec<_> = st.file_asked.iter().map(|a| (a.title.as_str(), a.picks)).collect();
    assert_eq!(asked, [("Save 2 Images to Folder", crate::file_dialog::Picks::Folder)]);
    assert!(h.query_by_label("Save 2 Images to Folder").is_some(), "the run's note is not shown");
    crate::file_dialog::testing::answer_now(h.state_mut().state_mut(), vec![out.clone()]);
    h.run();
    until_written(&mut h);
    let st = h.state().state();
    // Each took its file there, as Save As gives it, the name taken passed over; the image with
    // a file saved to it.
    let files = [out.join("Untitled 1.opal"), out.join("Untitled 2 2.opal")];
    for (id, file) in [one, two].into_iter().zip(&files) {
        let d = st.doc(id).unwrap();
        assert_eq!(d.path.as_ref(), Some(file));
        assert_eq!(d.title, crate::state::file_title(file), "the tab's title");
    }
    assert_eq!(st.doc(kept_id).unwrap().path.as_deref(), Some(kept.as_path()), "the image with a file moved");
    let layers = |p: &std::path::Path| opal_io::native::load(p, None).unwrap().doc.layers.len();
    for path in [&kept, &files[0], &files[1]] {
        assert_eq!(layers(path), 2, "{} not saved", path.display());
    }
    assert!(std::fs::read(&theirs).unwrap() == b"theirs", "saved over");
    let notice = format!("Saved 2 images to \"{}\".", out.display());
    assert!(st.notices.iter().any(|(text, _)| *text == notice), "not told where: {:?}", st.notices);
    assert!(saves_asked(st).is_empty(), "asked about an image: {:?}", saves_asked(st));
    assert!(st.exit_confirmed || st.exit_requested, "did not go on quitting");
}

#[test]
fn a_save_all_to_folder_cancelled_stops_the_quit_and_gives_back_the_image_the_user_was_on() {
    let _gpu = gpu_lock();
    let mut h = harness();
    for size in [8, 16] {
        image_of(&mut h, size, size);
        command(&mut h, Cmd::NewLayer);
    }
    let st = h.state_mut().state_mut();
    let ids = st.dirty_docs();
    st.show_doc(ids[0]);
    h.run();
    command(&mut h, Cmd::Exit);
    // The folder dialog cancelled (none left to answer it).
    h.get_by_label("Save all to folder…").click();
    h.run();
    h.run();
    let st = h.state().state();
    assert_eq!(st.file_asked.len(), 1, "asked {:?}", st.file_asked);
    assert!(st.save_run.is_none() && st.file_dialog.is_none());
    assert!(!st.exit_after_work && !st.exit_requested && !st.exit_confirmed, "went on quitting");
    assert!(!st.writer.busy() && ids.iter().all(|&id| st.doc(id).unwrap().path.is_none()), "saved");
    assert_eq!(st.active_doc, Some(ids[0]), "not given back the image they were on");
}

#[test]
fn the_close_question_s_save_shows_the_image_gives_back_the_one_the_user_was_on_and_a_quit_waits() {
    let _gpu = gpu_lock();
    let mut h = harness();
    let folder = crate::state::testing::folder();
    let dir = folder.path();
    // Three images, the first changed and closed from its tab while the second is the active
    // one (the last, made last, behind it).
    image_of(&mut h, 8, 8);
    command(&mut h, Cmd::NewLayer);
    image_of(&mut h, 8, 8);
    image_of(&mut h, 8, 8);
    let st = h.state_mut().state_mut();
    let (closed, on) = (st.docs[0].id, st.docs[1].id);
    st.show_doc(on);
    h.run();
    let st = h.state_mut().state_mut();
    assert_eq!((st.active_doc, st.dirty_docs()), (Some(on), vec![closed]));
    st.request_close(closed);
    h.run();
    h.query_all_by_label("Save").last().unwrap().click();
    // Quitting, asked for as it is saved, waits for it.
    h.state_mut().state_mut().exit_requested = true;
    let note = "Save \"Untitled 1\" As".to_owned();
    let to = dir.join("closed.opal");
    let mut said = Vec::new();
    let frames = drive_save_run(&mut h, std::slice::from_ref(&note), &[Some(&to)], &mut said);
    assert!(said.is_empty(), "said in the middle of the save run: {said:?}");
    assert_shown_while_asked(&frames, &[closed]);
    assert_eq!(h.state().state().active_doc, Some(on), "not given back the image they were on");
    until_written(&mut h);
    h.run();
    let st = h.state().state();
    assert!(st.doc(closed).is_none(), "not closed once saved");
    assert_eq!(st.active_doc, Some(on), "not on the image they were on once it closed");
    assert!(st.exit_confirmed, "did not quit once it was closed");
    assert!(to.exists());
}

#[test]
fn a_write_failing_while_a_quit_waits_for_the_close_question_s_save_stops_the_quit() {
    let _gpu = gpu_lock();
    let mut h = harness();
    let ctx = h.ctx.clone();
    let folder = crate::state::testing::folder();
    let dir = folder.path();
    image_of(&mut h, 8, 8);
    command(&mut h, Cmd::NewLayer);
    image_of(&mut h, 8, 8);
    let closed = h.state().state().docs[0].id;
    // An export under way, which fails while the closed image's dialog is open, the window
    // having been closed meanwhile.
    let (job, release) = held_result(true);
    let export = crate::writer::Written::Export { path: dir.join("never.png"), notes: Vec::new() };
    h.state_mut().state_mut().writer.write(export, crate::writer::Then::Nothing, job, &ctx);
    h.state_mut().state_mut().request_close(closed);
    h.run();
    h.query_all_by_label("Save").last().unwrap().click();
    let note = "Save \"Untitled 1\" As".to_owned();
    let mut said = Vec::new();
    drive_save_run(&mut h, std::slice::from_ref(&note), &[], &mut said);
    h.state_mut().state_mut().exit_requested = true;
    h.run();
    drop(release);
    until_written(&mut h);
    said.extend(h.state_mut().state_mut().messages.drain(..).map(|m| m.title));
    assert_eq!(said, ["Could not export"]);
    let to = dir.join("closed.opal");
    drive_save_run(&mut h, std::slice::from_ref(&note), &[Some(&to)], &mut said);
    until_written(&mut h);
    h.run();
    let st = h.state().state();
    assert!(st.doc(closed).is_none(), "not closed once saved");
    assert!(!st.exit_after_work && !st.exit_requested && !st.exit_confirmed, "quit past the failure");
    assert!(to.exists());
}

#[test]
fn an_outline_being_drawn_on_the_image_the_user_is_on_outlasts_a_save_run() {
    let _gpu = gpu_lock();
    let mut h = harness();
    let folder = crate::state::testing::folder();
    // An image changed, in the tabs of the one the user is on, drawing an outline point by
    // point there; the first closed from its tab and saved, which shows it in front instead.
    image_of(&mut h, 64, 64);
    command(&mut h, Cmd::NewLayer);
    image_of(&mut h, 400, 300);
    let st = h.state_mut().state_mut();
    let (closed, on) = (st.docs[0].id, st.docs[1].id);
    st.set_tool(crate::tools::ToolId::Outline);
    h.run();
    for p in [[100.0, 50.0], [200.0, 50.0]] {
        click_image(&mut h, p, egui::Modifiers::NONE);
    }
    let outlining = |h: &Harness<'static, OpalApp>| h.state().state().doc(on).unwrap().outlining.is_some();
    assert!(outlining(&h), "no outline being drawn");
    h.state_mut().state_mut().request_close(closed);
    h.run();
    h.query_all_by_label("Save").last().unwrap().click();
    let note = "Save \"Untitled 1\" As".to_owned();
    let to = folder.path().join("closed.opal");
    let mut said = Vec::new();
    let frames = drive_save_run(&mut h, std::slice::from_ref(&note), &[Some(&to)], &mut said);
    assert!(said.is_empty(), "said in the middle of the save run: {said:?}");
    assert_shown_while_asked(&frames, &[closed]);
    until_written(&mut h);
    h.run();
    let st = h.state().state();
    assert!(st.doc(closed).is_none(), "not closed once saved");
    assert_eq!(st.active_doc, Some(on));
    assert!(outlining(&h), "the outline being drawn was given up");
}

#[test]
fn while_a_file_dialog_is_open_the_window_takes_no_input_and_scripts_and_quitting_wait() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 64, 64);
    command(&mut h, Cmd::NewLayer);
    h.state_mut().state_mut().hold_file_dialogs = true;
    command(&mut h, Cmd::Open);
    assert!(h.state().state().file_dialog.is_some(), "Open asked for no file dialog");
    assert!(h.state().state().scripts_wait(false), "scripts' calls do not wait for it");
    // The window's input is dropped before egui sees it (as eframe passes it on; the harness
    // does not), but what says the window lost the keyboard, and the keys held.
    let pos = egui::pos2(300.0, 300.0);
    let (none, button) = (egui::Modifiers::NONE, egui::PointerButton::Primary);
    let mut raw = egui::RawInput {
        events: vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton { pos, button, pressed: true, modifiers: none },
            egui::Event::Key { key: egui::Key::N, physical_key: None, pressed: true, repeat: false, modifiers: none },
            egui::Event::Text("n".into()),
            egui::Event::WindowFocused(false),
            egui::Event::ModifiersChanged(none),
        ],
        ..Default::default()
    };
    let ctx = h.ctx.clone();
    eframe::App::raw_input_hook(h.state_mut(), &ctx, &mut raw);
    assert_eq!(raw.events, [egui::Event::WindowFocused(false), egui::Event::ModifiersChanged(none)]);
    // Keys egui is given all the same do nothing.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::N);
    h.run();
    assert!(h.state().state().new_image.is_none(), "a key acted while the dialog was open");
    // Quitting (the window closed) waits for it too, then asks.
    h.state_mut().state_mut().exit_requested = true;
    h.run();
    let st = h.state().state();
    assert!(st.confirm.is_none() && !st.exit_confirmed, "quit, or asked, while the dialog was open");
    crate::file_dialog::testing::answer_now(h.state_mut().state_mut(), Vec::new());
    h.run();
    let st = h.state().state();
    assert!(st.file_dialog.is_none());
    assert!(matches!(st.confirm, Some(crate::state::Confirm::Exit(_))), "the quit did not ask once the dialog closed");
    // Closed, the window's input is passed on.
    let mut raw = egui::RawInput { events: vec![egui::Event::Text("n".into())], ..Default::default() };
    eframe::App::raw_input_hook(h.state_mut(), &ctx, &mut raw);
    assert_eq!(raw.events.len(), 1);
}

#[test]
fn export_asks_where_while_the_window_goes_on_and_writes_the_image_it_was_asked_for() {
    let _gpu = gpu_lock();
    let mut h = harness();
    let folder = crate::state::testing::folder();
    image_of(&mut h, 40, 30);
    command(&mut h, Cmd::Export);
    h.state_mut().state_mut().hold_file_dialogs = true;
    h.get_by_label("Export…").click();
    h.run();
    // The Export dialog gone from the window behind the system's.
    let st = h.state().state();
    let asked = st.file_asked.last().expect("asked where to export");
    assert_eq!((asked.title.as_str(), asked.name.as_deref()), ("Export", Some("Untitled 1.png")));
    assert_eq!(
        (asked.picks, asked.filters.as_slice()),
        (crate::file_dialog::Picks::Save, &[("PNG image", &["png"][..])][..])
    );
    assert!(st.export.is_none() && st.file_dialog.is_some());
    assert!(h.query_by_label("Export…").is_none(), "the Export dialog is still shown");
    // Answered without the extension, it is given it.
    crate::file_dialog::testing::answer_now(h.state_mut().state_mut(), vec![folder.path().join("out")]);
    h.run();
    until_written(&mut h);
    let written = image::open(folder.path().join("out.png")).expect("exported");
    assert_eq!((written.width(), written.height()), (40, 30));
}

#[test]
fn commands_after_one_that_asks_for_a_file_dialog_wait_for_its_answer() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 64, 64);
    command(&mut h, Cmd::NewLayer);
    // Save As and Open pressed in one frame, the image without a file.
    let st = h.state_mut().state_mut();
    st.hold_file_dialogs = true;
    st.queue.extend([Cmd::SaveAs, Cmd::Open, Cmd::NewLayer]);
    h.run();
    let st = h.state().state();
    let titles = |st: &crate::state::AppState| st.file_asked.iter().map(|a| a.title.clone()).collect::<Vec<_>>();
    assert_eq!(titles(st), ["Save \"Untitled 1\" As"]);
    assert_eq!(st.queue, [Cmd::Open, Cmd::NewLayer], "the commands after it did not wait");
    assert_eq!(st.active().unwrap().doc().layers.len(), 2);
    // Answered, they run: Open asks in its turn, and what follows it waits again.
    crate::file_dialog::testing::answer_now(h.state_mut().state_mut(), Vec::new());
    h.run();
    let st = h.state().state();
    assert_eq!(titles(st), ["Save \"Untitled 1\" As", "Open"]);
    assert_eq!(st.queue, [Cmd::NewLayer]);
    crate::file_dialog::testing::answer_now(h.state_mut().state_mut(), Vec::new());
    h.run();
    let st = h.state().state();
    assert!(st.queue.is_empty() && st.file_dialog.is_none());
    assert_eq!(st.active().unwrap().doc().layers.len(), 3);
}

#[test]
fn commands_after_one_that_opens_a_dialog_wait_for_it_to_close() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 64, 64);
    // Resize Image and Close pressed in one frame: the image the dialog resizes stays open.
    h.state_mut().state_mut().queue.extend([Cmd::ResizeImage, Cmd::Close]);
    h.run();
    let st = h.state().state();
    assert_eq!((st.docs.len(), &st.queue[..]), (1, &[Cmd::Close][..]), "closed under the dialog");
    assert!(st.resize_image.is_some(), "no dialog");
    // Once it closes, Close runs.
    h.state_mut().state_mut().resize_image = None;
    h.run();
    let st = h.state().state();
    assert!(st.queue.is_empty() && (st.docs.is_empty() || st.confirm.is_some()), "Close never ran");
}

#[test]
fn an_image_shown_then_another_in_one_frame_brings_only_the_last_to_the_front() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 8, 8);
    image_of(&mut h, 8, 8);
    let st = h.state_mut().state_mut();
    let (a, b) = (st.docs[0].id, st.docs[1].id);
    // Shown, then the user put back on the image they were on (a call refused, say).
    st.show_doc(a);
    st.show_doc(b);
    assert_eq!(st.reveal, [b], "the image shown first is still to be brought to the front");
}

#[test]
fn the_images_shown_are_known_with_the_image_alone_on_screen() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 8, 8);
    image_of(&mut h, 8, 8);
    let st = h.state_mut().state_mut();
    let (a, b) = (st.docs[0].id, st.docs[1].id);
    assert_eq!(st.shown, [b]);
    st.screen = crate::state::ScreenMode::ImageAlone;
    h.run();
    h.state_mut().state_mut().show_doc(a);
    h.run();
    assert_eq!(h.state().state().shown, [a], "not as the tabs have it now");
}

#[test]
fn place_puts_the_file_into_the_image_it_was_asked_from() {
    let _gpu = gpu_lock();
    let mut h = harness();
    let folder = crate::state::testing::folder();
    let photo = folder.path().join("photo.png");
    image::RgbaImage::from_pixel(6, 4, image::Rgba([9, 99, 199, 255])).save(&photo).unwrap();
    image_of(&mut h, 64, 64);
    image_of(&mut h, 32, 32);
    let st = h.state_mut().state_mut();
    let (other, asked_from) = (st.docs[0].id, st.docs[1].id);
    st.hold_file_dialogs = true;
    command(&mut h, Cmd::Place);
    // Another image made active while the dialog is open (nothing should do so).
    let st = h.state_mut().state_mut();
    st.show_doc(other);
    crate::file_dialog::testing::answer_now(st, vec![photo]);
    h.run();
    for _ in 0..500 {
        if !h.state().state().reading_files() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run();
    }
    let st = h.state().state();
    assert_eq!(st.active_doc, Some(asked_from));
    assert!(st.doc(asked_from).unwrap().transform.is_some(), "not placed in the image it was asked from");
    assert!(st.doc(other).unwrap().transform.is_none(), "placed in another image");
}

#[test]
fn files_chosen_for_an_image_go_where_they_were_asked_for_or_the_user_is_told_why_not() {
    let _gpu = gpu_lock();
    let mut h = harness();
    let folder = crate::state::testing::folder();
    let photo = folder.path().join("photo.png");
    image::RgbaImage::from_pixel(6, 4, image::Rgba([9, 99, 199, 255])).save(&photo).unwrap();
    let read = |h: &mut Harness<'static, OpalApp>| {
        h.run();
        for _ in 0..500 {
            if !h.state().state().reading_files() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            h.run();
        }
    };
    // Open as Layers with no image open: of a new image, though one is made active while the
    // dialog is open (a file read meanwhile, say).
    h.state_mut().state_mut().hold_file_dialogs = true;
    command(&mut h, Cmd::OpenAsLayers);
    new_image(&mut h, 32, 32, opal_core::units::DEFAULT_PPI);
    let st = h.state_mut().state_mut();
    let meanwhile = st.active_doc.unwrap();
    crate::file_dialog::testing::answer_now(st, vec![photo.clone()]);
    read(&mut h);
    let st = h.state().state();
    assert_eq!(st.docs.len(), 2, "the files chosen were opened nowhere");
    assert_eq!(st.doc(meanwhile).unwrap().doc().layers.len(), 1, "opened as layers of the image made meanwhile");
    // Place into an image closed while its dialog was open (nothing should close it): the
    // user is told.
    command(&mut h, Cmd::Place);
    let st = h.state_mut().state_mut();
    let into = st.active_doc.unwrap();
    st.close_now(into);
    crate::file_dialog::testing::answer_now(st, vec![photo]);
    read(&mut h);
    let st = h.state().state();
    assert!(st.messages.iter().any(|m| m.body.contains("closed")), "nothing said: {:?}", st.messages);
}

#[test]
fn a_button_held_as_a_file_dialog_opened_is_let_go_once_it_closes() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 64, 64);
    let ctx = h.ctx.clone();
    // Held on a panel, and a key asks for the dialog meanwhile.
    let (pos, button) = (egui::pos2(1300.0, 700.0), egui::PointerButton::Primary);
    h.input_mut().events.push(egui::Event::PointerButton {
        pos,
        button,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    assert!(ctx.input(|i| i.pointer.button_down(button)));
    h.state_mut().state_mut().hold_file_dialogs = true;
    command(&mut h, Cmd::Open);
    // (The hook as eframe calls it each frame, which the harness does not.)
    let mut raw = egui::RawInput::default();
    eframe::App::raw_input_hook(h.state_mut(), &ctx, &mut raw);
    // The pointer gone onto the dialog, out of the window (which the hook lets through).
    h.input_mut().events.push(egui::Event::PointerGone);
    h.step();
    // Let go while it is open: unseen. Once it is answered, the next frame lets go of it,
    // where it was held.
    crate::file_dialog::testing::answer_now(h.state_mut().state_mut(), Vec::new());
    h.run();
    assert!(h.state().state().file_dialog.is_none());
    let mut raw = egui::RawInput::default();
    eframe::App::raw_input_hook(h.state_mut(), &ctx, &mut raw);
    let let_go =
        |e: &egui::Event| matches!(e, egui::Event::PointerButton { button: b, pressed: false, .. } if *b == button);
    assert!(raw.events.iter().any(let_go), "the button is still held: {:?}", raw.events);
    let at = |e: &egui::Event| matches!(e, egui::Event::PointerButton { pos: p, .. } if *p == pos);
    assert!(raw.events.iter().all(at), "let go elsewhere than where it was held: {:?}", raw.events);
    // And only once.
    let mut raw = egui::RawInput::default();
    eframe::App::raw_input_hook(h.state_mut(), &ctx, &mut raw);
    assert!(raw.events.is_empty());
}

#[test]
fn the_open_dialog_s_files_are_opened() {
    let _gpu = gpu_lock();
    let mut h = harness();
    let folder = crate::state::testing::folder();
    let photo = folder.path().join("photo.png");
    image::RgbaImage::from_pixel(6, 4, image::Rgba([9, 99, 199, 255])).save(&photo).unwrap();
    h.state_mut().state_mut().file_answers.push_back(photo);
    command(&mut h, Cmd::Open);
    for _ in 0..500 {
        if !h.state().state().reading_files() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run();
    }
    let st = h.state().state();
    let asked = st.file_asked.last().expect("asked which files to open");
    assert_eq!((asked.title.as_str(), asked.picks), ("Open", crate::file_dialog::Picks::Files));
    assert_eq!(asked.filters[0], ("Images and Opal Studio files", &["opal", "png", "jpg", "jpeg"][..]));
    assert_eq!(st.active().map(|d| d.title.as_str()), Some("photo.png"), "not opened");
}

#[test]
fn two_saves_as_that_fail_give_back_the_file_the_image_had() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 64, 64);
    let ctx = h.ctx.clone();
    let dir = std::env::temp_dir();
    let a = dir.join("a.opal");
    let nowhere = dir.join("no such folder");
    let st = h.state_mut().state_mut();
    let id = st.active_doc.unwrap();
    st.active_mut().unwrap().path = Some(a.clone());
    // Both asked for before either is reported.
    st.save_to(id, nowhere.join("b.opal"), crate::writer::Then::Nothing, &ctx);
    st.save_to(id, nowhere.join("c.opal"), crate::writer::Then::Nothing, &ctx);
    until_written(&mut h);
    let st = h.state().state();
    assert_eq!(st.active().unwrap().path.as_ref(), Some(&a), "left with a file that was never written");
    assert_eq!(st.messages.iter().filter(|m| m.title == "Could not save").count(), 2);
}

#[test]
fn a_save_as_failing_while_a_later_one_is_written_passes_its_file_on() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 64, 64);
    let ctx = h.ctx.clone();
    let dir = std::env::temp_dir();
    let (a, b, c) = (dir.join("a.opal"), dir.join("no such folder").join("b.opal"), dir.join("c.opal"));
    let st = h.state_mut().state_mut();
    let id = st.active_doc.unwrap();
    st.active_mut().unwrap().path = Some(a.clone());
    st.save_to(id, b.clone(), crate::writer::Then::Nothing, &ctx);
    // Saved as c before b is reported, the save to c held until b's failure is.
    let (job, release) = held_result(true);
    let at = st.active().unwrap().history.current();
    st.active_mut().unwrap().path = Some(c.clone());
    let written = crate::writer::Written::Save {
        doc: id,
        at,
        path: c,
        before: (Some(b), "b".into()),
        pinned: Vec::new(),
        history: true,
        claim: None,
    };
    st.writer.write(written, crate::writer::Then::Nothing, job, &ctx);
    for _ in 0..20 {
        std::thread::sleep(std::time::Duration::from_millis(5));
        h.run();
    }
    assert_eq!(h.state().state().messages.len(), 1, "b's failure not reported first");
    drop(release);
    until_written(&mut h);
    assert_eq!(h.state().state().active().unwrap().path.as_ref(), Some(&a));
}

#[test]
fn escape_cancels_a_paste_being_read_unless_a_box_takes_it() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 64, 64);
    // A reading still under way (its sender kept, so it never ends).
    let (tx, rx) = std::sync::mpsc::channel();
    let reading = |st: &crate::state::AppState, rx| crate::state::Reading {
        rx,
        result: None,
        in_place: false,
        target: st.target_now(st.active_doc),
        notice: String::new(),
        answer: None,
    };
    let st = h.state_mut().state_mut();
    st.reading = Some(reading(st, rx));
    let notice = |h: &Harness<'static, OpalApp>| h.state().state().notice.as_ref().map(|n| n.0.clone());
    let says_esc = "Reading the clipboard… (Esc cancels the paste)";
    h.run();
    assert_eq!(notice(&h).as_deref(), Some(says_esc));
    // With a box open, Esc is the box's, and the status bar does not say otherwise.
    h.state_mut().state_mut().queue.push(Cmd::Transform);
    h.run();
    assert_eq!(notice(&h).as_deref(), Some("Reading the clipboard…"));
    h.key_press(egui::Key::Escape);
    h.run();
    let st = h.state().state();
    assert!(st.active().unwrap().transform.is_none(), "the box stayed");
    assert!(st.reading.is_some(), "the paste went with the box");
    assert_eq!(notice(&h).as_deref(), Some(says_esc));
    // Then Esc cancels the paste, which never lands.
    h.key_press(egui::Key::Escape);
    h.run();
    let st = h.state().state();
    assert!(st.reading.is_none(), "Esc did not cancel the paste");
    assert_eq!(st.notice.as_ref().map(|n| n.0.as_str()), Some("Paste cancelled."));
    let _ = tx.send(Ok(Some(pasted(10, 10, [1.0; 4]))));
    h.run();
    assert!(h.state().state().active().unwrap().transform.is_none(), "the cancelled paste landed");
}

#[test]
fn a_view_taking_a_while_says_so() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 256, 256);
    h.state_mut().state_mut().active_mut().unwrap().projector.wait = std::time::Duration::ZERO;
    // The background threads held, so the next view cannot be done.
    let held = crate::background::testing::hold(Some(crate::background::pool()));
    h.state_mut().state_mut().queue.push(Cmd::FlipHorizontal);
    h.run();
    assert!(h.query_by_label("Drawing…").is_none(), "said at once");
    std::thread::sleep(std::time::Duration::from_millis(200));
    // The spinner keeps repainting: frames one at a time.
    h.step();
    h.step();
    assert!(h.query_by_label("Drawing…").is_some(), "the view taking a while did not say so");
    render(&mut h, "drawing");
    // The sign takes no presses: a drag begun on it pans the canvas.
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Hand);
    let before = h.state().state().active().unwrap().view.offset;
    let on_sign = h.get_by_label("Drawing…").rect().center();
    let to = on_sign + egui::vec2(-60.0, 40.0);
    h.hover_at(on_sign);
    h.step();
    h.drag_at(on_sign);
    h.step();
    h.hover_at(to);
    h.step();
    h.event(egui::Event::PointerButton {
        pos: to,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    assert_ne!(
        h.state().state().active().unwrap().view.offset,
        before,
        "a drag begun on the sign did not reach the canvas"
    );
    drop(held);
    for _ in 0..200 {
        if h.state().state().active().unwrap().projector.behind_for().is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.run();
    assert!(h.query_by_label("Drawing…").is_none(), "still said once the view was done");
}

#[test]
fn the_export_dialog_says_when_a_jpeg_would_be_too_large() {
    use egui_kittest::kittest::NodeT;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 70_000, 100);
    let st = h.state_mut().state_mut();
    st.last_export = crate::state::ExportKind::Jpeg;
    st.queue.push(Cmd::Export);
    h.run();
    let said = "A JPEG image can be at most 65535 pixels wide and tall: choose PNG, or a smaller size.";
    assert!(h.query_by_label(said).is_some(), "not said");
    assert!(h.get_by_label("Export…").accesskit_node().is_disabled(), "offered all the same");
    // As PNG, it can be.
    h.get_by_label("PNG").click();
    h.run();
    assert!(h.query_by_label(said).is_none());
    assert!(!h.get_by_label("Export…").accesskit_node().is_disabled());
}

#[test]
fn the_largest_canvas_fits_the_window() {
    let mut v = crate::doc::View::default();
    let side = crate::dialogs::MAX_SIDE as f32;
    let viewport = egui::vec2(600.0, 400.0);
    v.fit(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(side, side)), viewport, 1.0);
    assert!(side * v.zoom <= viewport.y, "zoom {} leaves it {} pixels tall", v.zoom, side * v.zoom);
}

#[test]
fn the_console_offers_the_scripts_run_lately() {
    use egui_kittest::kittest::NodeT;
    let _gpu = gpu_lock();
    let mut h = harness();
    // One there (any file will do: none is run), and one gone.
    let here = std::env::current_exe().unwrap();
    let gone = here.with_file_name("no-such-script.py");
    let st = h.state_mut().state_mut();
    st.console.recent = vec![here.clone(), gone.clone()];
    st.scripts_file = Some(std::env::temp_dir().join("opal-ui-recent.json"));
    st.show_console = true;
    h.run();
    // Whether each is there is looked at off the interface thread: once it has been, it shows.
    let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while h.state().state().console.there(&gone) && std::time::Instant::now() < until {
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.run();
    let name = here.file_name().unwrap().to_string_lossy().into_owned();
    let again = format!("{}  Run {name} again", crate::icons::PLAY);
    assert!(!h.get_by_label(&again).accesskit_node().is_disabled(), "the last one is not offered again");
    h.get_by_label(&format!("{}  Recent", crate::icons::HISTORY)).click();
    h.run();
    assert!(!h.get_by_label(&name).accesskit_node().is_disabled());
    assert!(h.get_by_label("no-such-script.py").accesskit_node().is_disabled(), "one gone is offered");
    h.get_by_label("Forget them").click();
    h.run();
    assert!(h.state().state().console.recent.is_empty());
}

// ---- Selections ------------------------------------------------------------------------

/// Makes the rectangle from `(x0, y0)` to `(x1, y1)` what is selected in the active image.
fn select_rect(h: &mut Harness<'static, OpalApp>, [x0, y0, x1, y1]: [f64; 4]) {
    use opal_core::mask::{Combine, Shape, ShapeKind};
    use opal_core::selection::{Selection, Step};
    let shape = Shape {
        kind: ShapeKind::Rectangle,
        center: [(x0 + x1) / 2.0, (y0 + y1) / 2.0],
        size: [x1 - x0, y1 - y0],
        angle: 0.0,
        smooth: true,
    };
    let d = h.state_mut().state_mut().active_mut().expect("an image is open");
    d.set_pixel_selection(Some(Selection::new(Step::Shape { shape, combine: Combine::Replace })), "Select");
    h.run();
}

/// Runs `cmd`, as its button would.
fn command(h: &mut Harness<'static, OpalApp>, cmd: Cmd) {
    h.state_mut().state_mut().queue.push(cmd);
    h.run();
}

/// How much of the active image is selected, if anything is.
fn selected(h: &Harness<'static, OpalApp>) -> Option<opal_core::mask::Extent> {
    h.state().state().active().unwrap().pixel_selection().map(|s| s.mask().extent())
}

#[test]
fn select_all_deselect_and_invert_change_what_is_selected_as_history_states() {
    use opal_core::geom::IRect;
    use opal_core::mask::Extent;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    // By its shortcut: the canvas, outlined round its edge.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run();
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(0, 0, 300, 200))));
    let outline = h.state_mut().state_mut().active_mut().unwrap().selection_outline(opal_core::mask::HALF).unwrap();
    let mut corners = outline[0].clone();
    corners.sort_by(|a, b| a.partial_cmp(b).unwrap());
    assert_eq!(outline.len(), 1);
    assert_eq!(corners, [[0.0, 0.0], [0.0, 200.0], [300.0, 0.0], [300.0, 200.0]]);
    command(&mut h, Cmd::InvertSelection);
    assert_eq!(selected(&h), Some(Extent::Unbounded), "inverted, everything past the canvas");
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::D);
    h.run();
    assert_eq!(selected(&h), None, "Ctrl+D did not deselect");
    assert!(crate::commands::availability(h.state().state(), Cmd::InvertSelection).is_err());
    // Each a state: undone, back through them.
    command(&mut h, Cmd::Undo);
    assert_eq!(selected(&h), Some(Extent::Unbounded));
    command(&mut h, Cmd::Undo);
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(0, 0, 300, 200))));
    assert_eq!(h.state().state().active().unwrap().history.redo_label(), Some("Invert selection"));
}

#[test]
fn clear_erases_what_is_selected_on_the_selected_layers() {
    use opal_core::document::{LayerContent, ObjectKind};
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    let pixel = |h: &Harness<'static, OpalApp>, x: i64, y: i64| {
        let d = h.state().state().active().unwrap();
        let LayerContent::Objects(o) = &d.doc().layers[0].content else { panic!("a pixel layer") };
        let ObjectKind::Pixels(p) = &o[0].kind else { panic!("pixels") };
        opal_core::tile::pixel_to_f32(p.image.pixel(x - p.offset[0], y - p.offset[1]))[3]
    };
    // Nothing selected: refused, saying why.
    let why = crate::commands::availability(h.state().state(), Cmd::Clear).unwrap_err();
    assert!(why.contains("Select an area first"), "{why}");
    // Half of pixel 199 across is selected.
    select_rect(&mut h, [100.0, 50.0, 199.5, 150.0]);
    h.key_press(egui::Key::Delete);
    h.run();
    assert_eq!(pixel(&h, 150, 100), 0.0, "inside is not erased");
    assert_eq!(pixel(&h, 50, 100), 1.0, "outside was erased");
    assert!((pixel(&h, 199, 100) - 0.5).abs() < 0.01, "a pixel half selected is not half erased");
    assert_eq!(h.state().state().active().unwrap().history.undo_label(), Some("Clear"));
}

#[test]
fn copy_and_cut_take_what_is_selected() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    h.state_mut().state_mut().clipboard = Box::new(crate::clipboard::TestClipboard::default());
    let copied = |h: &mut Harness<'static, OpalApp>| match h.state_mut().state_mut().clipboard.read_image() {
        crate::clipboard::Read::Ready(r) => r.unwrap().map(|p| (p.width, p.height)),
        crate::clipboard::Read::Later(_) => panic!("the test clipboard reads at once"),
    };
    select_rect(&mut h, [10.0, 20.0, 40.0, 30.0]);
    h.event(egui::Event::Copy);
    h.run();
    assert_eq!(copied(&mut h), Some((30, 10)), "not trimmed to the selection");
    // Cut: the same, then cleared.
    select_rect(&mut h, [50.0, 60.0, 70.0, 100.0]);
    h.event(egui::Event::Cut);
    h.run();
    assert_eq!(copied(&mut h), Some((20, 40)));
    let d = h.state().state().active().unwrap();
    assert_eq!(d.history.undo_label(), Some("Cut"));
    let flat = opal_core::composite::composite_within(&d.doc().layers, &d.doc().canvas.rect());
    assert_eq!(opal_core::tile::pixel_to_f32(flat.pixel(60, 80))[3], 0.0, "what was cut is still there");
    assert_eq!(opal_core::tile::pixel_to_f32(flat.pixel(45, 80))[3], 1.0);
}

#[test]
fn crop_to_selection_makes_the_canvas_the_rectangle_round_it() {
    use opal_core::document::Canvas;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    // Pixel 110 across is half selected, and so within it.
    select_rect(&mut h, [10.0, 20.0, 110.5, 70.0]);
    command(&mut h, Cmd::CropToSelection);
    let canvas = |h: &Harness<'static, OpalApp>| h.state().state().active().unwrap().doc().canvas;
    assert_eq!(canvas(&h), Canvas { x: 10, y: 20, width: 101, height: 50 });
    // Inverted, it reaches past every edge: nothing to crop to.
    command(&mut h, Cmd::InvertSelection);
    command(&mut h, Cmd::CropToSelection);
    assert_eq!(canvas(&h), Canvas { x: 10, y: 20, width: 101, height: 50 });
}

#[test]
fn the_selection_overlay_shows_what_is_not_selected_under_red() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    select_rect(&mut h, [100.0, 50.0, 200.0, 150.0]);
    let colors = |h: &mut Harness<'static, OpalApp>, name: &str| {
        let img = render(h, name);
        let v = h.state().state().active().unwrap().view;
        let ppp = h.ctx.pixels_per_point();
        let at = |x: f32, y: f32| {
            let p = (v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp) * ppp;
            img.get_pixel(p.x as u32, p.y as u32).0
        };
        (at(30.0, 30.0), at(150.0, 100.0))
    };
    let (outside, inside) = colors(&mut h, "selection-no-overlay");
    assert_eq!((outside, inside), ([255, 255, 255, 255], [255, 255, 255, 255]), "red without the overlay");
    command(&mut h, Cmd::ToggleSelectionOverlay);
    assert_eq!(crate::commands::checked(h.state().state(), Cmd::ToggleSelectionOverlay), Some(true));
    let (outside, inside) = colors(&mut h, "selection-overlay");
    // White under half red outside it, white within it.
    assert!(outside[0] > 245 && (110..150).contains(&outside[1]) && (110..150).contains(&outside[2]), "{outside:?}");
    assert_eq!(inside, [255, 255, 255, 255], "red where it is selected");
    // Past the canvas, nothing is drawn, and nothing is covered.
    let img = render(&mut h, "selection-overlay");
    let v = h.state().state().active().unwrap().view;
    let p = (v.screen_rect.min + v.to_screen(egui::vec2(350.0, 100.0)) / h.ctx.pixels_per_point())
        * h.ctx.pixels_per_point();
    let past = img.get_pixel(p.x as u32, p.y as u32).0;
    assert!(past[0] < 100, "red past the canvas: {past:?}");
}

#[test]
fn the_ants_run_where_the_preference_says() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    // Pixel 10 across is half selected.
    select_rect(&mut h, [10.5, 20.0, 110.0, 70.0]);
    let left = |h: &mut Harness<'static, OpalApp>| {
        h.run();
        let d = h.state().state().active().unwrap();
        let (_, at, lines) = d.outline.as_ref().expect("the outline drawn");
        (*at, lines.iter().flatten().map(|p| p[0]).fold(f64::INFINITY, f64::min))
    };
    assert_eq!(left(&mut h), (opal_core::mask::HALF, 10.0), "round the pixel half selected, at 50%");
    h.state_mut().state_mut().prefs.set("selection.threshold", crate::settings::Value::Float(60.0));
    assert_eq!(left(&mut h).1, 11.0, "round the pixel half selected at 60%");
}

#[test]
fn the_ants_march_while_seen_and_focused_and_keep_no_selection_gone() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    select_rect(&mut h, [10.0, 20.0, 110.0, 70.0]);
    let next = |h: &Harness<'static, OpalApp>| h.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    let step = std::time::Duration::from_millis(crate::canvas::ANTS_STEP_MS);
    assert!(next(&h) <= step, "the ants did not march: {:?}", next(&h));
    // A new shape's, while it is dragged and the pointer stays still, with nothing selected.
    command(&mut h, Cmd::Deselect);
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Select);
    h.run();
    let v = h.state().state().active().unwrap().view;
    let ppp = h.ctx.pixels_per_point();
    let at = |x: f32, y: f32| v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp;
    h.hover_at(at(150.0, 100.0));
    h.run();
    h.drag_at(at(150.0, 100.0));
    h.run();
    h.hover_at(at(200.0, 150.0));
    h.run();
    assert!(matches!(h.state().state().active().unwrap().drag, Some(crate::doc::Drag::Select(_))));
    assert!(next(&h) <= step, "the drag's ants did not march: {:?}", next(&h));
    h.drop_at(at(200.0, 150.0));
    h.run();
    select_rect(&mut h, [10.0, 20.0, 110.0, 70.0]);
    // Scrolled far from the outline, they stop.
    let offset = h.state().state().active().unwrap().view.offset;
    h.state_mut().state_mut().active_mut().unwrap().view.offset = offset + egui::vec2(100_000.0, 0.0);
    h.run();
    assert_eq!(next(&h), std::time::Duration::MAX, "they marched unseen");
    // Back, but the window without the focus: stopped too, until it has it again.
    h.state_mut().state_mut().active_mut().unwrap().view.offset = offset;
    h.input_mut().focused = false;
    h.run();
    assert_eq!(next(&h), std::time::Duration::MAX, "they marched in a window not in use");
    h.input_mut().focused = true;
    h.run();
    assert!(next(&h) <= step);
    // The outline keeps its mask weakly, and nothing once nothing is selected.
    let d = h.state().state().active().unwrap();
    assert_eq!(std::sync::Arc::strong_count(d.pixel_selection().unwrap().mask()), 1, "the outline holds its mask");
    command(&mut h, Cmd::Deselect);
    assert!(h.state().state().active().unwrap().outline.is_none(), "the outline of a selection gone was kept");
}

#[test]
fn the_selection_s_outline_shows_as_marching_ants_on_the_canvas() {
    let _gpu = gpu_lock();
    let mut h = harness();
    h.state_mut().state_mut().create_image(&crate::state::NewImage {
        width: 300,
        height: 200,
        background: crate::state::Background::Transparent,
        resolution: 72.0,
    });
    h.run();
    // The top edge of a selection, on the screen: how many of its pixels are black.
    let black_along_top = |h: &mut Harness<'static, OpalApp>| {
        let d = h.state().state().active().unwrap();
        let (view, min) = (d.view, d.view.screen_rect.min);
        let at = |x: f32, y: f32| min + view.to_screen(egui::vec2(x, y)) / h.ctx.pixels_per_point();
        let (a, b) = (at(100.0, 50.0), at(200.0, 50.0));
        let img = render(h, "ants");
        let ppp = h.ctx.pixels_per_point();
        let y = (a.y * ppp).floor() as u32;
        ((a.x * ppp) as u32 + 2..(b.x * ppp) as u32 - 2)
            .filter(|&x| {
                let p = img.get_pixel(x, y);
                p[0] < 40 && p[1] < 40 && p[2] < 40
            })
            .count()
    };
    assert_eq!(black_along_top(&mut h), 0, "black along the top with nothing selected");
    select_rect(&mut h, [100.0, 50.0, 200.0, 150.0]);
    assert!(black_along_top(&mut h) > 10, "no ants along the selection's top");
}

/// Drags with the Select tool from `from` to `to` (document pixels) on the active image,
/// `held` down as it starts and `then` once it has (and through to its end).
fn select_drag(
    h: &mut Harness<'static, OpalApp>,
    from: [f32; 2],
    to: [f32; 2],
    held: egui::Modifiers,
    then: egui::Modifiers,
) {
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Select);
    h.run();
    let v = h.state().state().active().unwrap().view;
    let ppp = h.ctx.pixels_per_point();
    let at = |[x, y]: [f32; 2]| v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp;
    h.event(egui::Event::ModifiersChanged(held));
    h.hover_at(at(from));
    h.run();
    h.drag_at(at(from));
    h.run();
    for k in [0.25, 0.5, 0.75] {
        h.hover_at(at([from[0] + (to[0] - from[0]) * k, from[1] + (to[1] - from[1]) * k]));
        h.run();
    }
    h.event(egui::Event::ModifiersChanged(then));
    h.hover_at(at(to));
    h.run();
    h.drop_at(at(to));
    h.run();
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run();
}

#[test]
fn the_ants_follow_a_selection_sized_by_its_numbers() {
    use opal_core::geom::IRect;
    use opal_core::mask::Extent;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    let none = egui::Modifiers::NONE;
    select_drag(&mut h, [100.0, 50.0], [160.0, 80.0], none, none);
    h.state_mut().state_mut().box_numbers = true;
    h.run();
    // 60 wide, made 200 wide by its numbers.
    type_into(&mut h, box_field(60.0, 0.01), "200");
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(100, 50, 300, 80))));
    // The ants along its new top edge, past where the old one ended.
    let dark_along_top = |h: &mut Harness<'static, OpalApp>, name: &str| {
        let d = h.state().state().active().unwrap();
        let (view, min) = (d.view, d.view.screen_rect.min);
        let ppp = h.ctx.pixels_per_point();
        let at = |x: f32, y: f32| (min + view.to_screen(egui::vec2(x, y)) / ppp) * ppp;
        let (a, b) = (at(170.0, 50.0), at(290.0, 50.0));
        let img = render(h, name);
        (a.x as u32..b.x as u32).filter(|&x| img.get_pixel(x, a.y.floor() as u32)[0] < 60).count()
    };
    let shown = dark_along_top(&mut h, "ants-sized");
    for _ in 0..3 {
        h.run();
    }
    let later = dark_along_top(&mut h, "ants-sized-later");
    assert!(shown > 10, "no ants along the new top edge at once ({shown}; {later} later)");
    assert!(later > 10, "the ants along the new top edge went ({shown} at once; {later} later)");
}

/// A number typed in a box's field is entered only once the field is left (Enter, Tab, a
/// click elsewhere): meanwhile the field says so, and the canvas outlines the box as it will
/// be once it is.
#[test]
fn a_number_typed_shows_the_box_it_will_make_and_says_enter_applies_it() {
    use egui_kittest::kittest::by;
    use opal_core::geom::IRect;
    use opal_core::mask::Extent;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    let none = egui::Modifiers::NONE;
    select_drag(&mut h, [100.0, 50.0], [160.0, 80.0], none, none);
    h.state_mut().state_mut().box_numbers = true;
    h.run();
    // Its height, 30, made 150 (downward, clear of the numbers beside it).
    type_into(&mut h, box_field(30.0, 0.01), "150");
    let small = Some(Extent::Within(IRect::new(100, 50, 160, 80)));
    assert_eq!(selected(&h), small, "entered before Enter");
    assert!(h.query(by().label_contains("Enter applies it")).is_some(), "the field does not say Enter applies it");
    // The box as it will be: its bottom at y 200.
    let img = render(&mut h, "typed-box");
    let accent = h.state().state().palette.accent;
    let d = h.state().state().active().unwrap();
    let ppp = h.ctx.pixels_per_point();
    let at = (d.view.screen_rect.min + d.view.to_screen(egui::vec2(110.0, 200.0)) / ppp) * ppp;
    let px = img.get_pixel(at.x.round() as u32, at.y.round() as u32);
    let near = |a: u8, b: u8| a.abs_diff(b) < 48;
    assert!(near(px[0], accent.r()) && near(px[1], accent.g()) && near(px[2], accent.b()), "not outlined: {px:?}");
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(100, 50, 160, 200))), "Enter did not apply it");
}

/// A number typed for a sheared transform box outlines the box Enter makes: still sheared,
/// not rebuilt upright from the numbers.
#[test]
fn a_number_typed_for_a_sheared_box_outlines_what_enter_makes() {
    use opal_core::geom::Affine;
    let _gpu = gpu_lock();
    let mut h = harness();
    pasting(&mut h);
    h.run();
    {
        let d = h.state_mut().state_mut().active_mut().unwrap();
        let s = d.transform.as_ref().unwrap();
        let corners = s.corners();
        let [cx, cy] = [0, 1].map(|k| corners.iter().map(|c| c[k]).sum::<f64>() / 4.0);
        let shear = Affine { a: 1.0, b: 0.0, c: 0.5, d: 1.0, e: 0.0, f: 0.0 }.about(cx, cy);
        let m = s.current.then(shear);
        d.set_box(m, None);
    }
    h.state_mut().state_mut().box_numbers = true;
    h.run();
    type_into(&mut h, box_field(50.0, 0.01), "100");
    let doc = h.state().state().active().unwrap().id;
    let outlined = crate::box_fields::outlined_last_pass(&h.ctx, doc).expect("nothing outlined");
    h.key_press(egui::Key::Enter);
    h.run();
    let made = h.state().state().active().unwrap().transform.as_ref().unwrap().corners();
    let near = outlined.iter().zip(&made).all(|(a, b)| (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6);
    assert!(near, "outlined {outlined:?}, but Enter made {made:?}");
}

/// A feather's falloff may be a curve of the user's own: chosen from the Feather dialog's
/// menu, it starts as the shape chosen before it; a point dragged on it changes it; OK keeps
/// it as the feather's.
#[test]
fn a_feather_s_falloff_is_a_curve_drawn_in_its_dialog() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::by;
    use opal_core::modify::Falloff;
    use opal_core::selection::Step;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    let none = egui::Modifiers::NONE;
    select_drag(&mut h, [100.0, 50.0], [300.0, 250.0], none, none);
    h.state_mut().state_mut().queue.push(Cmd::FeatherSelection);
    h.run();
    h.get(by().label("Falloff").role(Role::ComboBox)).click();
    h.run();
    h.get_by_label(crate::dialogs::CUSTOM_FALLOFF).click();
    h.run();
    let falloff = |h: &Harness<'static, OpalApp>| match &h.state().state().modifying.as_ref().unwrap().step {
        Step::Feather { falloff, .. } => falloff.clone(),
        other => panic!("not a feather: {other:?}"),
    };
    assert_eq!(falloff(&h), Falloff::Custom(Falloff::Gaussian.curve()), "not started as the Gaussian");
    // A point at the middle of its width, put in and dragged down to nothing.
    let editor = h.get(by().label(crate::dialogs::FALLOFF_CURVE).role(Role::Canvas)).rect().shrink(4.0);
    let at = |x: f32, y: f32| egui::pos2(editor.left() + x * editor.width(), editor.bottom() - y * editor.height());
    h.drag_at(at(0.5, 0.5));
    h.run();
    for y in [0.4, 0.2, 0.0] {
        h.hover_at(at(0.5, y));
        h.run();
    }
    h.drop_at(at(0.5, 0.0));
    h.run();
    let Falloff::Custom(curve) = falloff(&h) else { panic!("no longer a curve") };
    assert_eq!(curve.points().len(), 7, "{:?}", curve.points());
    assert!(curve.eval(0.5) < 0.01, "{}", curve.eval(0.5));
    render(&mut h, "feather-curve");
    // Linear chosen to compare, then the curve again: the one drawn, not started anew.
    for name in ["Linear", crate::dialogs::CUSTOM_FALLOFF] {
        h.get(by().label("Falloff").role(Role::ComboBox)).click();
        h.run();
        h.get_by_label(name).click();
        h.run();
    }
    assert_eq!(falloff(&h), Falloff::Custom(curve.clone()), "the curve drawn was lost");
    // OK: the feather's, once what it makes is shown (worked out off the interface thread).
    h.get_by_label("OK").click();
    for _ in 0..1000 {
        h.run();
        if h.state().state().modifying.is_none() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let d = h.state().state().active().unwrap();
    let steps = d.pixel_selection().unwrap().steps().to_vec();
    assert!(
        matches!(steps.last(), Some(Step::Feather { falloff: Falloff::Custom(c), .. }) if *c == curve),
        "{steps:?}"
    );
}

/// Select Subject without its model downloaded: a dialog says what the model is, how large,
/// and what its license allows, and Cancel leaves all as it was. Preferences › AI models
/// lists the models, to download or delete, and what a download stopped left, to go on from
/// or delete.
#[test]
fn select_subject_offers_its_model_and_the_preferences_list_the_models() {
    use egui_kittest::kittest::by;
    let _gpu = gpu_lock();
    let mut h = harness();
    let dir = tempfile::tempdir().unwrap();
    let st = h.state_mut().state_mut();
    st.ai = crate::ai::Ai::new(dir.path().to_path_buf());
    let lite = opal_ai::catalog::model("birefnet-lite").unwrap();
    st.ai.store.make(lite).unwrap();
    let part = opal_ai::fetch::part_of(&st.ai.store.path(&lite.files[0]));
    std::fs::write(&part, vec![0u8; 2_000_000]).unwrap();
    image_of(&mut h, 400, 300);
    h.state_mut().state_mut().queue.push(Cmd::SelectSubject);
    h.run();
    assert!(h.query(by().label_contains("Download BiRefNet?")).is_some(), "not offered");
    assert!(h.query(by().label_contains("490 MB")).is_some(), "its size not said");
    assert!(h.query(by().label("MIT")).is_some(), "its license not said");
    render(&mut h, "model-offer");
    h.get_by_label("Cancel").click();
    h.run();
    let st = h.state().state();
    assert!(st.ai.offer.is_none() && st.ai.download.is_none() && st.active().unwrap().pixel_selection().is_none());
    let st = h.state_mut().state_mut();
    st.prefs_open = true;
    st.prefs_section = crate::prefs::SECTIONS.iter().position(|s| *s == "AI models").expect("the section");
    h.run();
    assert!(h.query(by().label("BiRefNet lite")).is_some(), "the models not listed");
    assert!(h.query(by().label("Downloaded 2 MB of 115 MB")).is_some(), "what a download left not said");
    assert!(h.query(by().label_contains("Go on")).is_some(), "it cannot be gone on with");
    render(&mut h, "ai-models");
    // (Below the page's fold, among the other tasks' models: scrolled to, as a hand would.)
    h.get_by_label("Delete").scroll_to_me();
    h.run();
    h.get_by_label("Delete").click();
    h.run();
    assert!(!part.exists(), "what a download left was not deleted");
}

/// A Hugging Face token pasted in Preferences › AI models is kept, not shown again, and
/// forgotten when asked; a gated model's Download waits for one, and its offer takes one.
#[test]
fn a_hugging_face_token_is_kept_and_forgotten_and_a_gated_model_waits_for_one() {
    use egui_kittest::kittest::{NodeT, by};
    let _gpu = gpu_lock();
    let _token = crate::secret::lock();
    crate::secret::pretend(None);
    let mut h = harness();
    let dir = tempfile::tempdir().unwrap();
    let st = h.state_mut().state_mut();
    st.ai = crate::ai::Ai::new(dir.path().to_path_buf());
    st.prefs_open = true;
    st.prefs_section = crate::prefs::SECTIONS.iter().position(|s| *s == "AI models").expect("the section");
    // A download of RMBG-2.0 begun before, and one of BiRefNet lite.
    for id in ["rmbg-2.0", "birefnet-lite"] {
        let m = opal_ai::catalog::model(id).unwrap();
        st.ai.store.make(m).unwrap();
        std::fs::write(opal_ai::fetch::part_of(&st.ai.store.path(&m.files[0])), vec![0u8; 2_000_000]).unwrap();
    }
    h.run();
    let waiting = |h: &Harness<'static, OpalApp>, label: &str| {
        let button = |n: &egui_kittest::Node<'_>| n.accesskit_node().role() == egui::accesskit::Role::Button;
        h.query_all(by().label_contains(label)).filter(|n| button(n) && n.accesskit_node().is_disabled()).count()
    };
    assert_eq!(waiting(&h, "Go on"), 1, "RMBG-2.0's Go on does not wait for a token");
    h.get_by_label("Token").scroll_to_me();
    h.run();
    h.get_by_label("Token").focus();
    h.run();
    h.get(focused()).type_text("hf_test_token");
    h.run();
    h.get_by_label("Keep").click();
    h.run();
    assert_eq!(crate::secret::token(), Ok(Some("hf_test_token".into())));
    assert!(h.query(by().label_contains("A token of yours is kept")).is_some(), "not said to be kept");
    assert!(h.query(by().predicate(|n| n.value().as_deref() == Some("hf_test_token"))).is_none(), "shown again");
    assert_eq!(waiting(&h, "Go on"), 0, "RMBG-2.0's Go on still waits");
    render(&mut h, "ai-models-token");
    h.get_by_label("Forget it").click();
    h.run();
    assert_eq!(crate::secret::token(), Ok(None));
    // Its offer, with no token kept: what it takes, and a field to paste one in; Download with
    // what is not a token keeps the offer, saying why.
    let st = h.state_mut().state_mut();
    st.prefs_open = false;
    let rmbg = opal_ai::catalog::model("rmbg-2.0").unwrap();
    st.ai.offer = Some(crate::ai::Offer { model: rmbg, then: None });
    h.run();
    assert!(h.query(by().label_contains("Download RMBG-2.0?")).is_some(), "not offered");
    assert!(h.query(by().label_contains("allows non-commercial use only")).is_some(), "its license not said");
    assert!(h.query(by().label("its page")).is_some(), "where it is let in not said");
    render(&mut h, "model-offer-gated");
    // Enter on its page's link, which has the keyboard, is the link's, not Download's (a token
    // kept, Download would begin: from nowhere, here).
    crate::secret::pretend(Some("hf_kept"));
    let st = h.state_mut().state_mut();
    st.ai.token_now(true);
    let nowhere = opal_ai::catalog::Hash::Sha256("0");
    st.ai.source = Some(vec![("http://127.0.0.1:9/model.onnx".into(), 1, nowhere)]);
    h.run();
    h.get_by_label("its page").focus();
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    let st = h.state().state();
    assert!(st.ai.offer.is_some() && st.ai.download.is_none(), "Enter on a link answered the offer");
    crate::secret::pretend(None);
    h.state_mut().state_mut().ai.token_now(false);
    h.run();
    h.get_by_label("Token").focus();
    h.run();
    h.get(focused()).type_text("not a token");
    h.run();
    h.get_by_label("Download").click();
    h.run();
    assert!(
        h.state().state().ai.offer.is_some() && h.state().state().ai.download.is_none(),
        "downloaded without a token"
    );
    assert!(h.query(by().label_contains("not a Hugging Face token")).is_some(), "not said why");
    h.get_by_label("Cancel").click();
    h.run();
    let ai = &h.state().state().ai;
    assert!(ai.offer.is_none());
    assert!(ai.token_typed.is_empty() && ai.token_refused.is_none(), "what was typed outlived its dialog");
    crate::secret::pretend(None);
}

/// The toggle of the line saying what x and y measure, its stop for Tab, is read out as the
/// line, and says whether it is open.
#[test]
fn the_line_s_toggle_is_read_out_as_the_line_open_or_not() {
    use egui::accesskit::Role;
    use egui_kittest::kittest::{NodeT, by};
    let _gpu = gpu_lock();
    let mut h = harness();
    pasting(&mut h);
    h.run();
    let expanded = |h: &Harness<'static, OpalApp>| {
        let toggle = h.get(on_side(by().label_contains(MEASURE_TITLE).role(Role::DisclosureTriangle), false));
        toggle.accesskit_node().data().is_expanded()
    };
    assert_eq!(expanded(&h), Some(false));
    open_measuring(&mut h, false);
    assert_eq!(expanded(&h), Some(true));
}

/// The numbers by a box say what they are, and have a help button (as has the line saying
/// what x and y measure, which opened says that choosing its points moves nothing), and a
/// close button that keeps the box as it is.
#[test]
fn the_numbers_by_a_box_have_help_and_a_close_that_keeps_the_box() {
    use egui_kittest::kittest::by;
    use opal_core::geom::IRect;
    use opal_core::mask::Extent;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    let none = egui::Modifiers::NONE;
    select_drag(&mut h, [100.0, 50.0], [160.0, 80.0], none, none);
    h.state_mut().state_mut().box_numbers = true;
    h.run();
    assert!(h.query(by().label("Selection's box")).is_some(), "the numbers do not say whose they are");
    // As wide as the fields, not as the room there is: the line saying what x and y measure
    // on one line, and the panel not over the box.
    let close = h.get(by().label(crate::box_fields::CLOSE_LABEL)).rect();
    let line = h.get(on_side(by().label_contains(MEASURE_TITLE).role(egui::accesskit::Role::Label), true)).rect();
    assert!(line.height() < 24.0, "the line by the box wrapped: {line:?}");
    assert!(close.right() - line.left() < 360.0, "the panel is {} wide", close.right() - line.left());
    let d = h.state().state().active().unwrap();
    let box_right = d.view.screen_rect.min.x + d.view.to_screen(egui::vec2(160.0, 0.0)).x / h.ctx.pixels_per_point();
    assert!(line.left() > box_right, "the panel, from {}, covers the box, to {box_right}", line.left());
    // The help, from the panel's own button and from the line's.
    let helps = || by().label(crate::box_fields::HELP_LABEL);
    assert_eq!(h.query_all(helps()).count(), 2);
    for which in [0, 1] {
        h.state_mut().state_mut().help = None;
        h.run();
        h.query_all(helps()).nth(which).unwrap().click();
        h.run();
        assert_eq!(h.state().state().help, Some(crate::state::HelpTopic::BoxNumbers), "help button {which}");
    }
    h.state_mut().state_mut().help = None;
    h.run();
    // Opened, the line says that choosing points moves nothing.
    open_measuring(&mut h, true);
    assert!(h.query(by().label_contains("never moves it")).is_some(), "no word that choosing moves nothing");
    // Closed, the box stays as it is.
    h.get(by().label(crate::box_fields::CLOSE_LABEL)).click();
    h.run();
    assert!(!h.state().state().box_numbers, "the numbers did not close");
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(100, 50, 160, 80))), "closing changed the selection");
}

#[test]
fn the_box_round_the_last_shape_moves_it_sizes_it_and_takes_its_numbers() {
    use egui::Modifiers;
    use opal_core::geom::IRect;
    use opal_core::mask::Extent;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    // (Not snapping, as the box crosses the canvas's middle: what this tests is how a drag
    // moves and sizes it.)
    h.state_mut().state_mut().prefs.set("transform.snapping", crate::settings::Value::Bool(false));
    let none = Modifiers::NONE;
    let within = |x0, y0, x1, y1| Some(Extent::Within(IRect::new(x0, y0, x1, y1)));
    let label = |h: &Harness<'static, OpalApp>| {
        h.state().state().active().unwrap().history.undo_label().map(str::to_owned).unwrap_or_default()
    };
    select_drag(&mut h, [100.0, 50.0], [200.0, 120.0], none, none);
    assert_eq!(selected(&h), within(100, 50, 200, 120));
    // Dragged from inside, it moves, by whole pixels, as a history state of its own.
    select_drag(&mut h, [150.0, 80.0], [170.4, 89.6], none, none);
    assert_eq!(selected(&h), within(120, 60, 220, 130));
    assert_eq!(label(&h), "Move selection");
    // Over its bottom-right corner, the pointer says it sizes; dragged, the opposite corner
    // stays, and the one dragged goes to the nearest pixel corner.
    let v = h.state().state().active().unwrap().view;
    let ppp = h.ctx.pixels_per_point();
    let at = |[x, y]: [f32; 2]| v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp;
    h.hover_at(at([220.0, 130.0]));
    h.run();
    assert_eq!(h.output().platform_output.cursor_icon, egui::CursorIcon::ResizeNwSe);
    select_drag(&mut h, [220.0, 130.0], [250.3, 160.2], none, none);
    assert_eq!(selected(&h), within(120, 60, 250, 160));
    assert_eq!(label(&h), "Resize selection");
    render(&mut h, "select-box");
    // Esc in the middle of a drag gives it up.
    h.hover_at(at([150.0, 100.0]));
    h.run();
    h.drag_at(at([150.0, 100.0]));
    h.run();
    h.hover_at(at([190.0, 120.0]));
    h.run();
    assert_eq!(selected(&h), within(160, 80, 290, 180), "not moved while dragged");
    h.key_press(egui::Key::Escape);
    h.run();
    h.drop_at(at([190.0, 120.0]));
    h.run();
    assert_eq!(selected(&h), within(120, 60, 250, 160), "Esc did not give the drag up");
    assert_eq!(label(&h), "Resize selection");
    // With Shift held as it begins, a drag inside it adds a new shape instead.
    select_drag(&mut h, [130.0, 70.0], [300.0, 200.0], Modifiers::SHIFT, Modifiers::SHIFT);
    assert_eq!(selected(&h), within(120, 60, 300, 200));
    // The box is the added shape's now; a width typed in its numbers sizes it, about its
    // top-left corner, as an edit not yet a history state of its own.
    h.state_mut().state_mut().box_numbers = true;
    h.run();
    type_into(&mut h, box_field(170.0, 0.01), "100");
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(selected(&h), within(120, 60, 250, 200));
    render(&mut h, "select-box-numbers");
    let d = h.state().state().active().unwrap();
    assert_eq!(d.pending_label(), Some("Edit selection"));
    assert_eq!(d.pixel_selection().unwrap().steps().len(), 2, "the shape was added, not edited");
}

/// The Align grid moves the selection's box, and the crop box, as it does a paste's; choosing
/// how their positions are measured moves neither.
#[test]
fn the_align_grid_moves_the_selection_s_box_and_the_crop_box() {
    use opal_core::geom::IRect;
    use opal_core::mask::Extent;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    let none = egui::Modifiers::NONE;
    let within = |x0, y0, x1, y1| Some(Extent::Within(IRect::new(x0, y0, x1, y1)));
    select_drag(&mut h, [100.0, 50.0], [200.0, 120.0], none, none);
    h.state_mut().state_mut().box_numbers = true;
    h.run();
    open_measuring(&mut h, true);
    h.get_by_label("Box point: Bottom right").click();
    h.run();
    h.get_by_label("Measured from: Bottom right").click();
    h.run();
    assert_eq!(selected(&h), within(100, 50, 200, 120), "choosing how it is measured moved it");
    h.get(align_button("Bottom right")).click();
    h.run();
    assert_eq!(selected(&h), within(300, 230, 400, 300), "not in the canvas's bottom-right corner");
    assert_eq!(h.state().state().active().unwrap().pending_label(), Some("Edit selection"));
    // The crop box, centered (by the box: the tool settings show the same).
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Crop);
    h.run();
    let crop = |h: &Harness<'static, OpalApp>| h.state().state().active().unwrap().held_crop();
    let small = crate::edit_box::EditBox { center: [50.0, 40.0], size: [100.0, 80.0], angle: 0.0 };
    h.state_mut().state_mut().active_mut().unwrap().hold_crop(small);
    h.run();
    open_measuring(&mut h, true);
    h.query_all_by_label("Box point: Center").last().unwrap().click();
    h.run();
    h.query_all_by_label("Measured from: Center").last().unwrap().click();
    h.run();
    assert_eq!(crop(&h), Some(small), "choosing how it is measured moved it");
    h.query_all(align_button("Center")).last().unwrap().click();
    h.run();
    assert_eq!(crop(&h).map(|b| b.center), Some([200.0, 150.0]), "not centered on the canvas");
}

/// The Align grid puts a box by the bounds round it: turned a quarter or flipped, as an
/// upright one, on whole pixels; against a layer, by the bounds of what it holds (and against
/// the canvas, shown so, once that layer is gone), entering x and y from that layer's point
/// for a placement to keep.
#[test]
fn the_align_grid_puts_a_turned_or_flipped_box_by_its_bounds_and_aligns_with_a_layer() {
    use opal_core::geom::Affine;
    let _gpu = gpu_lock();
    let mut h = harness();
    // A first paste placed: a layer holding (175, 130)-(225, 170). Then a 51 × 41 one, open.
    pasting(&mut h);
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    h.state_mut().state_mut().finish_edits();
    h.run();
    let first = h.state().state().active().unwrap().active_layer().unwrap();
    // A layer holding nothing, to align with in vain.
    command(&mut h, Cmd::NewLayer);
    let empty = h.state().state().active().unwrap().active_layer().unwrap();
    assert_ne!(empty, first);
    put_on_clipboard(&mut h, pasted(51, 41, [0.0, 0.0, 1.0, 1.0]));
    h.event(egui::Event::Paste(String::new()));
    h.run();
    let bounds = |h: &Harness<'static, OpalApp>| {
        let c = h.state().state().active().unwrap().transform.as_ref().unwrap().corners();
        let lo = [0, 1].map(|k| c.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min));
        let hi = [0, 1].map(|k| c.iter().map(|p| p[k]).fold(f64::NEG_INFINITY, f64::max));
        let r = |v: f64| (v * 1e6).round() / 1e6;
        [r(lo[0]), r(lo[1]), r(hi[0]), r(hi[1])]
    };
    let turn = |h: &mut Harness<'static, OpalApp>, by: Affine| {
        let d = h.state_mut().state_mut().active_mut().unwrap();
        let s = d.transform.as_ref().unwrap();
        let [a, _, c, _] = s.corners();
        let m = s.current.then(by.about((a[0] + c[0]) / 2.0, (a[1] + c[1]) / 2.0));
        d.set_box(m, None);
        h.run();
    };
    // Flipped, centered: half a pixel up and left, on whole pixels, as unflipped.
    turn(&mut h, Affine::scale(-1.0, 1.0));
    h.get(align_button("Center")).click();
    h.run();
    assert_eq!(bounds(&h), [174.0, 129.0, 225.0, 170.0], "the flipped box is not centered on whole pixels");
    // Turned a quarter: 41 across, 51 down, its bounds in the corner.
    turn(&mut h, Affine::rotate(std::f64::consts::FRAC_PI_2));
    h.get(align_button("Top left")).click();
    h.run();
    assert_eq!(bounds(&h), [0.0, 0.0, 41.0, 51.0], "the turned box is not in the corner by its bounds");
    // Against the first paste's layer, centered on what it holds: (200, 150).
    h.state_mut().state_mut().active_mut().unwrap().align_to = crate::box_fields::Base::Layer(first);
    h.run();
    h.get(align_button("Center")).click();
    h.run();
    assert_eq!(bounds(&h), [179.0, 124.0, 220.0, 175.0], "not centered on the layer");
    let d = h.state().state().active().unwrap();
    let given: Vec<_> =
        d.transform.as_ref().unwrap().given.iter().rev().take(2).map(|g| (g.anchor, g.origin)).collect();
    let from_layer = crate::box_fields::Origin { base: crate::box_fields::Base::Layer(first), point: 4 };
    assert_eq!(given, [(4, from_layer), (4, from_layer)], "not entered from the layer's center");
    // A layer holding nothing: the canvas aligned with, and named, and the choice kept.
    let gone = crate::box_fields::Base::Layer(empty);
    h.state_mut().state_mut().active_mut().unwrap().align_to = gone;
    h.run();
    let menu = egui_kittest::kittest::by().label("Align to").role(egui::accesskit::Role::ComboBox);
    assert_eq!(h.get(menu).value().as_deref(), Some("Canvas"), "the menu does not show the canvas");
    h.get(align_button("Bottom right")).click();
    h.run();
    assert_eq!(bounds(&h), [359.0, 249.0, 400.0, 300.0], "not against the canvas in its stead");
    assert_eq!(h.state().state().active().unwrap().align_to, gone, "the choice was forgotten");
}

/// Aligned with a layer by the Align grid (even where it lies already), a paste keeps that
/// as its placement, its x and y from the layer's point, for Re-apply to follow; aligned with
/// the canvas, it keeps none.
#[test]
fn a_paste_aligned_with_a_layer_keeps_that_as_its_placement() {
    let _gpu = gpu_lock();
    let mut h = harness();
    // A first paste placed: a layer centered on the canvas.
    pasting(&mut h);
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    h.state_mut().state_mut().finish_edits();
    h.run();
    let first = h.state().state().active().unwrap().active_layer().unwrap();
    let paste = |h: &mut Harness<'static, OpalApp>| {
        put_on_clipboard(h, pasted(20, 10, [0.0, 0.0, 1.0, 1.0]));
        h.event(egui::Event::Paste(String::new()));
        h.run();
    };
    let apply = |h: &mut Harness<'static, OpalApp>| {
        h.key_press(egui::Key::Enter);
        h.run();
        h.state_mut().state_mut().finish_edits();
        h.run();
        let d = h.state().state().active().unwrap();
        d.doc().layer(d.active_layer().unwrap()).unwrap().placed.clone()
    };
    // A second, centered on the canvas, so on the first already: centered on the first all
    // the same, which is kept.
    paste(&mut h);
    h.state_mut().state_mut().active_mut().unwrap().align_to = crate::box_fields::Base::Layer(first);
    h.run();
    h.get(align_button("Center")).click();
    h.run();
    let p = apply(&mut h).expect("aligning with a layer was not kept");
    let numbers: Vec<_> = p.numbers.iter().map(|n| (n.number, n.from_layer, n.from_anchor)).collect();
    use opal_core::document::BoxNumber;
    assert_eq!(numbers, [(BoxNumber::X, Some(first), 4), (BoxNumber::Y, Some(first), 4)]);
    // A third, put in the canvas's corner: nothing kept.
    paste(&mut h);
    h.state_mut().state_mut().active_mut().unwrap().align_to = crate::box_fields::Base::Canvas;
    h.run();
    h.get(align_button("Top left")).click();
    h.run();
    assert_eq!(apply(&mut h), None, "aligning with the canvas was kept");
}

/// The Align grid is one stop for Tab; the arrows move the focus within it, and the button
/// with the focus shows where it would put the box, as the pointer does; Enter presses it.
#[test]
fn the_align_grid_is_one_tab_stop_and_the_focus_shows_where() {
    use egui_kittest::kittest::{NodeT, by};
    let _gpu = gpu_lock();
    let mut h = harness();
    pasting(&mut h);
    h.run();
    let focus_on = |h: &Harness<'static, OpalApp>| h.get(focused()).accesskit_node().label().unwrap_or_default();
    // From the menu, Tab reaches the button whose placing holds (the paste is centered).
    h.get(by().label("Align to").role(egui::accesskit::Role::ComboBox)).focus();
    h.run();
    h.key_press(egui::Key::Tab);
    h.run();
    assert_eq!(focus_on(&h), "Align: Center");
    h.key_press(egui::Key::ArrowUp);
    h.run();
    h.key_press(egui::Key::ArrowLeft);
    h.run();
    assert_eq!(focus_on(&h), "Align: Top left", "the arrows did not move the focus");
    // Where it would put the box shows: its outline's right side at x 50.
    let img = render(&mut h, "align-focused");
    let accent = h.state().state().palette.accent;
    let v = h.state().state().active().unwrap().view;
    let ppp = h.ctx.pixels_per_point();
    let at = (v.screen_rect.min + v.to_screen(egui::vec2(50.0, 20.0)) / ppp) * ppp;
    let px = img.get_pixel(at.x.round() as u32, at.y.round() as u32);
    let near = |a: u8, b: u8| a.abs_diff(b) < 48;
    assert!(near(px[0], accent.r()) && near(px[1], accent.g()) && near(px[2], accent.b()), "not shown: {px:?}");
    h.key_press(egui::Key::Enter);
    h.run();
    let p = box_params(&h);
    assert_eq!((p.x, p.y), (0.0, 0.0), "Enter did not put it in the corner");
    // Tab leaves the grid at once, past its other buttons.
    h.key_press(egui::Key::Tab);
    h.run();
    assert!(!focus_on(&h).starts_with("Align:"), "Tab went through the grid: {}", focus_on(&h));
}

#[test]
fn the_box_stands_aside_when_a_drag_combines_and_a_drag_back_where_it_began_makes_no_state() {
    use egui::Modifiers;
    use opal_core::geom::IRect;
    use opal_core::mask::Extent;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    let none = Modifiers::NONE;
    select_drag(&mut h, [100.0, 50.0], [200.0, 120.0], none, none);
    let states = |h: &Harness<'static, OpalApp>| h.state().state().active().unwrap().history.nodes().count();
    let before = states(&h);
    // Moved and brought back where it began: no state.
    let v = h.state().state().active().unwrap().view;
    let ppp = h.ctx.pixels_per_point();
    let at = |x: f32, y: f32| v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp;
    h.hover_at(at(150.0, 80.0));
    h.run();
    h.drag_at(at(150.0, 80.0));
    h.run();
    h.hover_at(at(170.0, 90.0));
    h.run();
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(120, 60, 220, 130))), "not moved while dragged");
    h.hover_at(at(150.0, 80.0));
    h.run();
    h.drop_at(at(150.0, 80.0));
    h.run();
    assert_eq!(states(&h), before, "a drag that came back made a state");
    // With the tool set to add, a plain drag inside the box adds a new shape, and the pointer
    // over it does not offer to move it.
    let s = h.state_mut().state_mut().tool_settings.get_mut(&crate::tools::ToolId::Select).unwrap();
    s.set("select.combine", crate::settings::Value::Choice("add".into()));
    h.hover_at(at(150.0, 80.0));
    h.run();
    assert_ne!(h.output().platform_output.cursor_icon, egui::CursorIcon::Move);
    select_drag(&mut h, [150.0, 80.0], [300.0, 200.0], none, none);
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(100, 50, 300, 200))), "it moved the box");
    assert_eq!(h.state().state().active().unwrap().pixel_selection().unwrap().steps().len(), 2);
}

#[test]
fn a_select_drag_given_up_elsewhere_or_changing_nothing_leaves_no_history_state() {
    use egui::Modifiers;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    let states = |h: &Harness<'static, OpalApp>| h.state().state().active().unwrap().history.nodes().count();
    // With nothing selected, a drag that takes away leaves nothing selected, and no state.
    let before = states(&h);
    select_drag(&mut h, [100.0, 50.0], [200.0, 120.0], Modifiers::ALT, Modifiers::ALT);
    assert_eq!((selected(&h), states(&h)), (None, before), "a state that changed nothing");
    // A drag begun on one image and let go while another is shown is given up.
    let first = h.state().state().active_doc;
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Select);
    h.run();
    let v = h.state().state().active().unwrap().view;
    let ppp = h.ctx.pixels_per_point();
    let at = |x: f32, y: f32| v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp;
    h.hover_at(at(100.0, 50.0));
    h.run();
    h.drag_at(at(100.0, 50.0));
    h.run();
    h.hover_at(at(200.0, 120.0));
    h.run();
    let drag = &h.state().state().active().unwrap().drag;
    assert!(matches!(drag, Some(crate::doc::Drag::Select(_))), "no drag begun");
    image_of(&mut h, 50, 50);
    assert_ne!(h.state().state().active_doc, first);
    h.drop_at(at(20.0, 20.0));
    h.run();
    h.state_mut().state_mut().show_doc(first.unwrap());
    h.run();
    assert_eq!(h.state().state().active_doc, first);
    assert_eq!((selected(&h), states(&h)), (None, before), "the drag was finished on coming back");
}

#[test]
fn the_select_tool_selects_a_rectangle_dragged_on_whole_pixels_and_combines_by_the_keys() {
    use egui::Modifiers;
    use opal_core::geom::IRect;
    use opal_core::mask::Extent;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    // (Not snapping, as the corners cross the canvas's middle: what this tests is where the
    // pointer puts them.)
    h.state_mut().state_mut().prefs.set("transform.snapping", crate::settings::Value::Bool(false));
    let none = Modifiers::NONE;
    // Its corners on the pixels' corners nearest the pointer.
    select_drag(&mut h, [100.3, 50.7], [200.6, 120.2], none, none);
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(100, 51, 201, 120))));
    assert_eq!(h.state().state().active().unwrap().history.undo_label(), Some("Rectangle selection"));
    // Shift as it starts adds another.
    select_drag(&mut h, [300.0, 200.0], [350.0, 250.0], Modifiers::SHIFT, Modifiers::SHIFT);
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(100, 51, 350, 250))));
    // Alt takes away.
    select_drag(&mut h, [290.0, 190.0], [360.0, 260.0], Modifiers::ALT, Modifiers::ALT);
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(100, 51, 201, 120))));
    // Without keys, it replaces.
    select_drag(&mut h, [10.0, 10.0], [20.0, 30.0], none, none);
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(10, 10, 20, 30))));
    // Shift pressed once dragging: a square; Alt: from its middle.
    select_drag(&mut h, [100.0, 100.0], [140.0, 120.0], none, Modifiers::SHIFT);
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(100, 100, 140, 140))), "not a square");
    // (Begun away from the square's box: on it, a drag edits the square.)
    select_drag(&mut h, [300.0, 200.0], [340.0, 220.0], none, Modifiers::ALT);
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(260, 180, 340, 220))), "not from its middle");
    // Alt pressed during the drag, let go after it, was not Alt alone: no keytips.
    assert_eq!(h.state().state().ribbon.keytips, crate::state::Keytips::Off, "the keytips came on");
    // A click selects nothing.
    let v = h.state().state().active().unwrap().view;
    let at = v.screen_rect.min + v.to_screen(egui::vec2(50.0, 50.0)) / h.ctx.pixels_per_point();
    h.hover_at(at);
    h.run();
    h.drag_at(at);
    h.drop_at(at);
    h.run();
    assert_eq!(selected(&h), None, "a click did not deselect");
    let ctx = h.ctx.clone();
    h.state_mut().state_mut().run(crate::commands::Cmd::Reselect, &ctx);
    assert!(selected(&h).is_some(), "Reselect did not bring back what the click took away");
}

#[test]
fn enter_applies_a_transform_selection_box_off_the_interface_thread_its_ants_moving_with_it() {
    use opal_core::geom::{Affine, IRect};
    use opal_core::mask::Extent;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    // Two rectangles: the second's top lies within the box, not along its edge, which the box
    // is drawn over.
    let none = egui::Modifiers::NONE;
    select_drag(&mut h, [100.0, 50.0], [200.0, 120.0], none, none);
    select_drag(&mut h, [250.0, 80.0], [300.0, 140.0], egui::Modifiers::SHIFT, egui::Modifiers::SHIFT);
    let ctx = h.ctx.clone();
    h.state_mut().state_mut().run(crate::commands::Cmd::TransformSelection, &ctx);
    h.run();
    // How many pixels along the second's top, at `y`, are black.
    let ants = |h: &mut Harness<'static, OpalApp>, y: f32| {
        let d = h.state().state().active().unwrap();
        let (view, min) = (d.view, d.view.screen_rect.min);
        let ppp = h.ctx.pixels_per_point();
        let at = |x: f32| min + view.to_screen(egui::vec2(x, y)) / ppp;
        let (a, b) = (at(255.0), at(295.0));
        let img = render(h, "ants");
        let row = (a.y * ppp).floor() as u32;
        ((a.x * ppp) as u32..(b.x * ppp) as u32)
            .filter(|&x| {
                let p = img.get_pixel(x, row);
                p[0] < 40 && p[1] < 40 && p[2] < 40
            })
            .count()
    };
    assert!(ants(&mut h, 80.0) > 10, "no ants along the second rectangle's top");
    // Moved 100 down: the ants go with the box before it is applied.
    h.state_mut().state_mut().active_mut().unwrap().set_box(Affine::translate(0.0, 100.0), None);
    h.run();
    assert!(ants(&mut h, 180.0) > 10, "the ants did not go with the box");
    assert_eq!(ants(&mut h, 80.0), 0, "the ants stayed where the selection was");
    // Enter applies it, worked out off the interface thread.
    h.state_mut().state_mut().edit_wait = std::time::Duration::ZERO;
    let held = crate::background::testing::hold(Some(crate::edits::pool()));
    h.key_press(egui::Key::Enter);
    h.run();
    let off_thread = h.state().state().editing();
    drop(held);
    h.state_mut().state_mut().finish_edits();
    h.run();
    assert!(off_thread, "worked out on the interface thread");
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(100, 150, 300, 240))));
}

#[test]
fn a_layer_s_thumbnail_takes_ctrl_click_and_leaves_its_row_the_other_clicks() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 200, 100);
    h.state_mut().state_mut().prefs.set("ui.layer_thumbs", crate::settings::Value::Choice("large".into()));
    h.run();
    // The thumbnail: just left of the layer's name, 44 points square.
    let name = h.get_by_label("Background").rect();
    let spacing = h.ctx.global_style().spacing.item_spacing.x;
    let at = egui::pos2(name.left() - spacing - 22.0, name.center().y);
    let press = |h: &mut Harness<'static, OpalApp>, button, modifiers, times| {
        h.hover_at(at);
        h.run();
        // All in one frame: the harness runs a frame for each event it queues, a quarter of a
        // second apart, too far for a double-click.
        for _ in 0..times {
            for pressed in [true, false] {
                h.input_mut().events.push(egui::Event::PointerButton { pos: at, button, pressed, modifiers });
            }
        }
        h.step();
        h.run();
    };
    // A double-click: its name to type.
    press(&mut h, egui::PointerButton::Primary, egui::Modifiers::NONE, 2);
    assert!(h.state().state().renaming.is_some(), "the rename did not start");
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.state().state().renaming.is_none(), "the rename stayed open");
    // Ctrl+click: its pixels selected.
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::COMMAND));
    press(&mut h, egui::PointerButton::Primary, egui::Modifiers::COMMAND, 1);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run();
    h.state_mut().state_mut().finish_edits();
    h.run();
    assert_eq!(h.state().state().active().unwrap().history.undo_label(), Some("Select layer's pixels"));
    // A right-click: the layer's menu.
    let menus = |h: &Harness<'static, OpalApp>| h.query_all_by_label_contains("Duplicate").count();
    let before = menus(&h);
    press(&mut h, egui::PointerButton::Secondary, egui::Modifiers::NONE, 1);
    assert!(menus(&h) > before, "no menu opened");
}

#[test]
fn save_selection_names_it_and_the_panel_lists_and_loads_it_back() {
    use opal_core::geom::IRect;
    use opal_core::mask::Extent;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    select_drag(&mut h, [100.0, 50.0], [200.0, 120.0], egui::Modifiers::NONE, egui::Modifiers::NONE);
    let ctx = h.ctx.clone();
    h.state_mut().state_mut().run(crate::commands::Cmd::SaveSelection, &ctx);
    h.run();
    // Named for the first free number; Enter saves it.
    let field = h.get_by_label("Name");
    assert_eq!(field.value().as_deref(), Some("Selection 1"));
    h.key_press(egui::Key::Enter);
    h.run();
    let d = h.state().state().active().unwrap();
    assert_eq!(d.doc().saved.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["Selection 1"]);
    assert_eq!(d.history.undo_label(), Some("Save selection"));
    // Deselected, then loaded back from the panel's list.
    h.state_mut().state_mut().run(crate::commands::Cmd::Deselect, &ctx);
    h.get_by_label(&format!("{}  Selection", crate::icons::SELECT_ALL)).click();
    h.run();
    let row = h.get_by_label("Selection 1").rect();
    let load = h
        .query_all_by_label(&crate::icons::LOAD_SELECTION.to_string())
        .map(|n| n.rect())
        .find(|r| (r.center().y - row.center().y).abs() < 4.0)
        .expect("no button to load it");
    h.hover_at(load.center());
    h.run();
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::PointerButton {
            pos: load.center(),
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.step();
    h.run();
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(100, 50, 200, 120))));
    assert_eq!(h.state().state().active().unwrap().history.undo_label(), Some("Load selection"));
}

/// Clicks the active image at `at` (document pixels), with `held` down: pressed and let go in
/// one frame (the harness runs a frame an event, too far apart for a double-click).
fn click_image(h: &mut Harness<'static, OpalApp>, at: [f32; 2], held: egui::Modifiers) {
    let v = h.state().state().active().unwrap().view;
    let p = v.screen_rect.min + v.to_screen(egui::vec2(at[0], at[1])) / h.ctx.pixels_per_point();
    h.event(egui::Event::ModifiersChanged(held));
    h.hover_at(p);
    h.run();
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: held,
        });
    }
    h.step();
    h.run();
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run();
}

/// Double-clicks on the active image at `at` (document pixels): a click a frame (a quarter of
/// a second apart, within a double-click's time), so that the second is a frame's own, as
/// when a hand double-clicks.
fn double_click_image(h: &mut Harness<'static, OpalApp>, at: [f32; 2]) {
    let v = h.state().state().active().unwrap().view;
    let p = v.screen_rect.min + v.to_screen(egui::vec2(at[0], at[1])) / h.ctx.pixels_per_point();
    h.hover_at(p);
    h.run();
    for _ in 0..2 {
        for pressed in [true, false] {
            h.input_mut().events.push(egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        h.step();
    }
    h.run();
}

/// Drags on the active image along `path` (document pixels), with `held` down.
fn drag_image(h: &mut Harness<'static, OpalApp>, path: &[[f32; 2]], held: egui::Modifiers) {
    let v = h.state().state().active().unwrap().view;
    let ppp = h.ctx.pixels_per_point();
    let at = |[x, y]: [f32; 2]| v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp;
    h.event(egui::Event::ModifiersChanged(held));
    h.hover_at(at(path[0]));
    h.run();
    h.drag_at(at(path[0]));
    h.run();
    for &p in &path[1..] {
        h.hover_at(at(p));
        h.run();
    }
    h.drop_at(at(*path.last().unwrap()));
    h.run();
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run();
}

#[test]
fn the_outline_tool_selects_a_loop_drawn_freehand_or_point_by_point() {
    use opal_core::geom::IRect;
    use opal_core::mask::{Extent, FULL};
    use opal_core::outline::Segment;
    use opal_core::selection::Step;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Outline);
    h.run();
    let none = egui::Modifiers::NONE;
    let label = |h: &Harness<'static, OpalApp>| {
        h.state().state().active().unwrap().history.undo_label().map(str::to_owned).unwrap_or_default()
    };
    let level = |h: &Harness<'static, OpalApp>, x, y| {
        h.state().state().active().unwrap().pixel_selection().map_or(0, |s| s.mask().level_at(x, y))
    };
    // Freehand: round a rectangle, selected once let go.
    drag_image(
        &mut h,
        &[
            [100.0, 50.0],
            [150.0, 50.0],
            [200.0, 50.0],
            [200.0, 100.0],
            [200.0, 150.0],
            [150.0, 150.0],
            [100.0, 150.0],
            [100.0, 100.0],
        ],
        none,
    );
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(100, 50, 200, 150))));
    assert_eq!(label(&h), "Outline selection");
    // Point by point: three clicks, the last taken back, another, and Enter: a triangle,
    // replacing the rectangle.
    for p in [[300.0, 50.0], [380.0, 50.0], [380.0, 120.0]] {
        click_image(&mut h, p, none);
    }
    assert!(h.state().state().active().unwrap().outlining.is_some(), "not drawn point by point");
    h.key_press(egui::Key::Backspace);
    h.run();
    click_image(&mut h, [340.0, 130.0], none);
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(300, 50, 380, 130))));
    assert_eq!([level(&h, 340, 70), level(&h, 375, 115)], [FULL, 0], "not the triangle with its last point taken back");
    // Begun with Shift, closed by a click on its first point: added.
    for p in [[10.0, 200.0], [60.0, 200.0], [60.0, 250.0]] {
        click_image(&mut h, p, if p[0] == 10.0 { egui::Modifiers::SHIFT } else { none });
    }
    click_image(&mut h, [10.0, 200.0], none);
    assert_eq!([level(&h, 50, 210), level(&h, 340, 70)], [FULL, FULL], "not added by the click on its first point");
    // Esc gives one up; a drag from the last point pulls a curve.
    click_image(&mut h, [150.0, 200.0], none);
    click_image(&mut h, [250.0, 200.0], none);
    drag_image(&mut h, &[[250.0, 200.0], [250.0, 230.0], [250.0, 260.0]], none);
    click_image(&mut h, [200.0, 280.0], none);
    h.key_press(egui::Key::Enter);
    h.run();
    let s = h.state().state().active().unwrap().pixel_selection().unwrap().clone();
    let Some(Step::Outline { outline, .. }) = s.steps().last() else { panic!("{:?}", s.steps()) };
    assert!(outline.segments.iter().any(|s| matches!(s, Segment::Curve { .. })), "no curve pulled: {outline:?}");
    click_image(&mut h, [20.0, 20.0], none);
    click_image(&mut h, [60.0, 20.0], none);
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.state().state().active().unwrap().outlining.is_none(), "Esc did not give it up");
    assert_eq!(h.state().state().active().unwrap().pixel_selection().unwrap(), &s, "Esc changed the selection");
}

#[test]
fn an_outline_drawn_point_by_point_survives_backspace_mid_pull_space_and_ctrl_click() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Outline);
    h.run();
    let none = egui::Modifiers::NONE;
    let points = |h: &Harness<'static, OpalApp>| {
        h.state().state().active().unwrap().outlining.as_ref().map(|o| o.segments.len() + 1)
    };
    let v = h.state().state().active().unwrap().view;
    let ppp = h.ctx.pixels_per_point();
    let at = |[x, y]: [f32; 2]| v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp;
    click_image(&mut h, [100.0, 100.0], none);
    click_image(&mut h, [200.0, 100.0], none);
    // A curve pulled from the last point, Backspace pressed with the button still held, and
    // the pull going on: the key waits for the button (said so), the curve pulled.
    h.hover_at(at([200.0, 100.0]));
    h.run();
    h.drag_at(at([200.0, 100.0]));
    h.run();
    h.hover_at(at([220.0, 130.0]));
    h.run();
    h.key_press(egui::Key::Backspace);
    h.run();
    for p in [[240.0, 150.0], [260.0, 170.0]] {
        h.hover_at(at(p));
        h.run();
    }
    h.drop_at(at([260.0, 170.0]));
    h.run();
    assert_eq!(points(&h), Some(2), "the point was taken back mid-pull");
    let said = h.state().state().notice.as_ref().map(|n| n.0.clone());
    assert_eq!(said.as_deref(), Some(crate::app::KEYS_WAIT));
    // Space held to scroll, a drag with it, and let go: the outline waits.
    h.event(egui::Event::Key {
        key: egui::Key::Space,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: none,
    });
    h.run();
    drag_image(&mut h, &[[300.0, 200.0], [320.0, 220.0], [340.0, 240.0]], none);
    h.event(egui::Event::Key {
        key: egui::Key::Space,
        physical_key: None,
        pressed: false,
        repeat: false,
        modifiers: none,
    });
    h.run();
    assert_eq!(points(&h), Some(2), "Space gave the outline up");
    // Ctrl+click picks a layer and adds no point.
    click_image(&mut h, [150.0, 200.0], egui::Modifiers::COMMAND);
    assert_eq!(points(&h), Some(2), "Ctrl+click added a point");
    click_image(&mut h, [150.0, 200.0], none);
    assert_eq!(points(&h), Some(3));
    // A double-click on the first point closes it, and its second click begins no other.
    double_click_image(&mut h, [100.0, 100.0]);
    assert!(h.state().state().active().unwrap().outlining.is_none(), "a double-click's second click began another");
    assert!(h.state().state().active().unwrap().pixel_selection().is_some(), "not closed and selected");
}

#[test]
fn the_outline_tool_edits_the_last_outline_point_by_point() {
    use opal_core::outline::{Join, Outline};
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Outline);
    h.run();
    let none = egui::Modifiers::NONE;
    let edited = |h: &Harness<'static, OpalApp>| -> Outline {
        crate::outline_tool::edited(h.state().state().active().unwrap()).expect("an outline edited").0.clone()
    };
    let picked = |h: &Harness<'static, OpalApp>| crate::outline_tool::picked(h.state().state().active().unwrap());
    let label = |h: &Harness<'static, OpalApp>| {
        h.state().state().active().unwrap().history.undo_label().map(str::to_owned).unwrap_or_default()
    };
    let close = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 0.6 && (a[1] - b[1]).abs() < 0.6;
    // A square drawn point by point and closed: the outline edited.
    for p in [[100.0, 100.0], [200.0, 100.0], [200.0, 200.0], [100.0, 200.0]] {
        click_image(&mut h, p, none);
    }
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(edited(&h).points().len(), 4);
    // A point clicked: picked. Dragged: moved, as a history state.
    click_image(&mut h, [200.0, 100.0], none);
    assert_eq!(picked(&h), vec![1]);
    drag_image(&mut h, &[[200.0, 100.0], [210.0, 105.0], [220.0, 110.0]], none);
    assert!(close(edited(&h).points()[1], [220.0, 110.0]), "{:?}", edited(&h).points());
    assert_eq!(label(&h), "Edit outline");
    // A side clicked: a point added there, picked; Alt+click on it: taken away.
    click_image(&mut h, [210.0, 155.0], none);
    assert_eq!((edited(&h).points().len(), picked(&h), label(&h)), (5, vec![2], "Add point".to_owned()));
    click_image(&mut h, [210.0, 155.0], egui::Modifiers::ALT);
    assert_eq!((edited(&h).points().len(), label(&h)), (4, "Delete points".to_owned()));
    // A double-click on a point: picked by the first click, made smooth by the second.
    double_click_image(&mut h, [100.0, 100.0]);
    assert_eq!((edited(&h).join(0), label(&h)), (Join::Smooth, "Smooth points".to_owned()));
    // Its handle dragged: the other turns to stay in line with it.
    let out = edited(&h).handles(0)[1].expect("pulled out");
    let to = [out[0], out[1] - 20.0];
    drag_image(
        &mut h,
        &[[out[0] as f32, out[1] as f32], [to[0] as f32, (to[1] + 10.0) as f32], [to[0] as f32, to[1] as f32]],
        none,
    );
    let o = edited(&h);
    let [into, out] = o.handles(0).map(|h| h.expect("both handles"));
    let p = o.points()[0];
    let (u, v) = ([into[0] - p[0], into[1] - p[1]], [out[0] - p[0], out[1] - p[1]]);
    assert!(close(out, to), "{out:?}");
    assert!((u[0] * v[1] - u[1] * v[0]).abs() / (u[0].hypot(u[1]) * v[0].hypot(v[1])) < 1e-3, "not in line");
    // Alt+drag from a point: the whole outline moved.
    let before = edited(&h).points();
    drag_image(&mut h, &[[200.0, 200.0], [205.0, 205.0], [210.0, 210.0]], egui::Modifiers::ALT);
    let after = edited(&h).points();
    assert!(before.iter().zip(&after).all(|(a, b)| close([a[0] + 10.0, a[1] + 10.0], *b)), "{after:?}");
    // A point picked and Delete pressed: taken away.
    click_image(&mut h, [110.0, 210.0], none);
    h.key_press(egui::Key::Delete);
    h.run();
    assert_eq!((edited(&h).points().len(), label(&h)), (3, "Delete points".to_owned()));
    // Esc lets go of the points picked; so does a click away, which begins nothing; another does.
    click_image(&mut h, [230.0, 115.0], none);
    assert_eq!(picked(&h).len(), 1);
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(picked(&h).is_empty());
    click_image(&mut h, [230.0, 115.0], none);
    click_image(&mut h, [350.0, 40.0], none);
    assert!(picked(&h).is_empty() && h.state().state().active().unwrap().outlining.is_none());
    click_image(&mut h, [350.0, 40.0], none);
    assert!(h.state().state().active().unwrap().outlining.is_some(), "a click away began nothing");
    h.key_press(egui::Key::Escape);
    h.run();
    // An outline closed by a double-click on its first point: that point not made smooth.
    for p in [[300.0, 200.0], [380.0, 200.0], [380.0, 280.0]] {
        click_image(&mut h, p, none);
    }
    double_click_image(&mut h, [300.0, 200.0]);
    let o = edited(&h);
    assert_eq!((o.points().len(), o.join(0), label(&h)), (3, Join::Sharp, "Outline selection".to_owned()));
    // Shift+drag from its side: another outline added, not the side bent.
    let steps =
        |h: &Harness<'static, OpalApp>| h.state().state().active().unwrap().pixel_selection().unwrap().steps().len();
    let was = steps(&h);
    drag_image(&mut h, &[[340.0, 200.0], [340.0, 150.0], [300.0, 150.0], [300.0, 185.0]], egui::Modifiers::SHIFT);
    assert_eq!(steps(&h), was + 1, "the side bent rather than an outline added");
    // With points picked and a box open, Esc is the box's.
    crate::outline_tool::pick_all(h.state_mut().state_mut().active_mut().unwrap());
    let ctx = h.ctx.clone();
    h.state_mut().state_mut().run(crate::commands::Cmd::TransformSelection, &ctx);
    h.run();
    assert!(h.state().state().active().unwrap().transform.is_some(), "no box");
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.state().state().active().unwrap().transform.is_none(), "Esc let go of the points, not the box");
    assert!(!picked(&h).is_empty());
}

#[test]
fn the_outline_tool_draws_symmetric_outlines_about_a_center_moved_and_turned_on_the_canvas() {
    use crate::tools::ToolId;
    use opal_core::geom::IRect;
    use opal_core::mask::Extent;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    let st = h.state_mut().state_mut();
    st.set_tool(ToolId::Outline);
    st.tool_settings.get_mut(&ToolId::Outline).unwrap().set("outline.symmetry", crate::settings::Value::Float(4.0));
    h.run();
    let none = egui::Modifiers::NONE;
    // A quarter, from up the axis to the next seam, round the canvas's middle (200, 150): a
    // diamond, its step a slice of two points.
    click_image(&mut h, [200.0, 100.0], none);
    click_image(&mut h, [250.0, 150.0], none);
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(150, 100, 250, 200))));
    let slice = crate::outline_tool::edited(h.state().state().active().unwrap()).unwrap().0.clone();
    assert_eq!((slice.point_count(), slice.symmetry.map(|s| s.order)), (2, Some(4)));
    // Its slice's point dragged out: each of its copies goes with it.
    click_image(&mut h, [250.0, 150.0], none);
    drag_image(&mut h, &[[250.0, 150.0], [260.0, 150.0], [270.0, 150.0]], none);
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(130, 80, 270, 220))));
    // Its center dragged from the canvas's middle to (100, 150), not beginning an outline: the
    // outline edited's symmetry moved with it, as a history state.
    drag_image(&mut h, &[[200.0, 150.0], [150.0, 150.0], [100.0, 150.0]], none);
    let d = h.state().state().active().unwrap();
    assert_eq!((d.symmetry_center, d.outlining.is_none()), (Some([100.0, 150.0]), true));
    let moved = crate::outline_tool::edited(d).unwrap().0.symmetry.unwrap();
    assert_eq!((moved.center, d.history.undo_label()), ([100.0, 150.0], Some(crate::outline_tool::MOVE_SYMMETRY)));
    // Its axis's handle (60 points up from the center on screen) turned to the right, with
    // Shift: a quarter turn, to the degree.
    let v = d.view;
    let ppp = h.ctx.pixels_per_point();
    let center = v.screen_rect.min + v.to_screen(egui::vec2(100.0, 150.0)) / ppp;
    let handle = center + egui::vec2(0.0, -60.0);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::SHIFT));
    h.hover_at(handle);
    h.run();
    h.drag_at(handle);
    h.run();
    for p in [center + egui::vec2(40.0, -40.0), center + egui::vec2(60.0, 3.0)] {
        h.hover_at(p);
        h.run();
    }
    h.drop_at(center + egui::vec2(60.0, 3.0));
    h.run();
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run();
    assert_eq!(h.state().state().active().unwrap().symmetry_angle, 90.0);
    // The view turned a quarter clockwise: the handle (the canvas's right) is below the center
    // on screen, and dragged to its left there, points down the canvas: half a turn.
    h.state_mut().state_mut().active_mut().unwrap().view.turn_to(90.0);
    h.run();
    let v = h.state().state().active().unwrap().view;
    let center = v.screen_rect.min + v.to_screen(egui::vec2(100.0, 150.0)) / ppp;
    let handle = center + egui::vec2(0.0, 60.0);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::SHIFT));
    h.hover_at(handle);
    h.run();
    h.drag_at(handle);
    h.run();
    for p in [center + egui::vec2(-40.0, 40.0), center + egui::vec2(-60.0, 3.0)] {
        h.hover_at(p);
        h.run();
    }
    h.drop_at(center + egui::vec2(-60.0, 3.0));
    h.run();
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run();
    assert_eq!(h.state().state().active().unwrap().symmetry_angle.abs(), 180.0);
    h.state_mut().state_mut().active_mut().unwrap().view.turn_to(0.0);
    h.run();
    // A slice begun at the center: a drag from there moves its point, not the center.
    h.key_press(egui::Key::Escape);
    h.run();
    let d = h.state_mut().state_mut().active_mut().unwrap();
    (d.symmetry_center, d.symmetry_angle) = (None, 0.0);
    d.deselect_pixels();
    // (Two points from the center out: copies enclosing nothing, which says so.)
    click_image(&mut h, [200.0, 150.0], none);
    click_image(&mut h, [250.0, 100.0], none);
    h.key_press(egui::Key::Enter);
    h.run();
    let said = h.state().state().notice.as_ref().map(|n| n.0.clone());
    assert_eq!(said.as_deref(), Some(crate::select::NOTHING_SELECTED));
    for p in [[200.0, 150.0], [250.0, 100.0], [260.0, 140.0]] {
        click_image(&mut h, p, none);
    }
    h.key_press(egui::Key::Enter);
    h.run();
    click_image(&mut h, [200.0, 150.0], none);
    drag_image(&mut h, &[[200.0, 150.0], [205.0, 150.0], [210.0, 150.0]], none);
    let d = h.state().state().active().unwrap();
    let slice = crate::outline_tool::edited(d).unwrap().0.clone();
    assert_eq!((slice.start, slice.symmetry.unwrap().center), ([210.0, 150.0], [200.0, 150.0]));
}

#[test]
fn a_right_drag_redraws_a_stretch_of_the_outline_the_nearer_or_with_tab_the_other() {
    use opal_core::geom::IRect;
    use opal_core::mask::Extent;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Outline);
    h.run();
    let none = egui::Modifiers::NONE;
    // A square drawn afresh (nothing selected first, so that its clicks are not on the last).
    let square = |h: &mut Harness<'static, OpalApp>| {
        h.state_mut().state_mut().active_mut().unwrap().deselect_pixels();
        h.run();
        for p in [[100.0, 100.0], [200.0, 100.0], [200.0, 200.0], [100.0, 200.0]] {
            click_image(h, p, none);
        }
        h.key_press(egui::Key::Enter);
        h.run();
    };
    let label = |h: &Harness<'static, OpalApp>| {
        h.state().state().active().unwrap().history.undo_label().map(str::to_owned).unwrap_or_default()
    };
    // What is done in the middle of a drag, once it has gone a number of points: a key pressed
    // (through the input hook, as the app's window gives it), or anything else.
    enum Mid {
        Key(usize, egui::Modifiers, egui::Key),
        Do(usize, fn(&mut Harness<'static, OpalApp>)),
    }
    // A drag with `button` along `path` (document pixels), `mid` done on the way, let go in the
    // frame of its last move.
    let drag = |h: &mut Harness<'static, OpalApp>, button: egui::PointerButton, path: &[[f32; 2]], mid: Option<Mid>| {
        let v = h.state().state().active().unwrap().view;
        let ppp = h.ctx.pixels_per_point();
        let at = |[x, y]: [f32; 2]| v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp;
        h.hover_at(at(path[0]));
        h.run();
        h.input_mut().events.push(egui::Event::PointerButton {
            pos: at(path[0]),
            button,
            pressed: true,
            modifiers: none,
        });
        h.run();
        for (k, &p) in path[1..path.len() - 1].iter().enumerate() {
            h.hover_at(at(p));
            h.run();
            match mid {
                Some(Mid::Key(after, modifiers, key)) if after == k => {
                    // Into the frame's input itself, as the window gives it to the hook.
                    let mut raw = std::mem::take(h.input_mut());
                    for pressed in [true, false] {
                        raw.events.push(egui::Event::Key {
                            key,
                            physical_key: None,
                            pressed,
                            repeat: false,
                            modifiers,
                        });
                    }
                    crate::outline_tool::take_reshape_keys(&mut h.state_mut().state_mut().docs, &mut raw);
                    *h.input_mut() = raw;
                    h.run();
                }
                Some(Mid::Do(after, f)) if after == k => {
                    f(h);
                    h.run();
                }
                _ => {}
            }
        }
        let last = at(*path.last().unwrap());
        h.hover_at(last);
        h.input_mut().events.push(egui::Event::PointerButton { pos: last, button, pressed: false, modifiers: none });
        h.run();
    };
    let bump: [[f32; 2]; 5] = [[125.0, 100.0], [135.0, 80.0], [150.0, 70.0], [165.0, 80.0], [175.0, 100.0]];
    square(&mut h);
    // A bump drawn up off the top side: the top between its ends redrawn.
    drag(&mut h, egui::PointerButton::Secondary, &bump, None);
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(100, 70, 200, 200))));
    assert_eq!(label(&h), crate::outline_tool::RESHAPE);
    // With Tab: the other stretch, the rest of the square, redrawn: the bump alone left.
    square(&mut h);
    drag(&mut h, egui::PointerButton::Secondary, &bump, Some(Mid::Key(1, none, egui::Key::Tab)));
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(125, 70, 175, 100))));
    // (Tab was the redrawing's alone: no widget has the keyboard.)
    assert_eq!(h.ctx.memory(|m| m.focused()), None);
    // Keys that would change the image do nothing mid-drag, and the status bar says why: Delete
    // neither the picked points' nor Clear's, Ctrl+Z no undo, M no other tool.
    let held = [
        (none, egui::Key::Delete),
        (egui::Modifiers::COMMAND, egui::Key::Z),
        (none, egui::Key::M),
        (none, egui::Key::F),
    ];
    for (modifiers, key) in held {
        square(&mut h);
        h.state_mut().state_mut().notice = None;
        drag(&mut h, egui::PointerButton::Secondary, &bump, Some(Mid::Key(1, modifiers, key)));
        assert_eq!(selected(&h), Some(Extent::Within(IRect::new(100, 70, 200, 200))), "{key:?}");
        assert_eq!(label(&h), crate::outline_tool::RESHAPE);
        let said = h.state().state().notice.as_ref().map(|n| n.0.clone());
        assert_eq!(said.as_deref(), Some(crate::app::KEYS_WAIT));
        assert_eq!(h.state().state().tool(), crate::tools::ToolId::Outline);
        assert_eq!(h.state().state().screen, crate::state::ScreenMode::Standard);
        h.state_mut().state_mut().active_mut().unwrap().undo();
        h.run();
        assert_ne!(label(&h), "Clear");
    }
    // A key that does nothing, or the repeats of R held for R+drag: held back without a word.
    let repeat: fn(&mut Harness<'static, OpalApp>) = |h| {
        let modifiers = egui::Modifiers::NONE;
        h.input_mut().events.push(egui::Event::Key {
            key: egui::Key::R,
            physical_key: None,
            pressed: true,
            repeat: true,
            modifiers,
        });
    };
    for mid in [Mid::Key(1, none, egui::Key::Q), Mid::Do(1, repeat)] {
        square(&mut h);
        h.state_mut().state_mut().notice = None;
        drag(&mut h, egui::PointerButton::Secondary, &bump, Some(mid));
        assert_eq!(label(&h), crate::outline_tool::RESHAPE);
        assert_eq!(h.state().state().notice, None);
    }
    // Let go away from it: nothing redrawn, and said why.
    square(&mut h);
    let was = selected(&h);
    drag(&mut h, egui::PointerButton::Secondary, &[[125.0, 100.0], [140.0, 60.0], [160.0, 40.0]], None);
    assert_eq!(selected(&h), was);
    let said = h.state().state().notice.as_ref().map(|n| n.0.clone());
    assert_eq!(said.as_deref(), Some(crate::outline_tool::LET_GO_ON_IT));
    // Esc mid-drag gives it up, without a word; the points picked wait for it, and stay picked.
    square(&mut h);
    click_image(&mut h, [200.0, 100.0], none);
    let was = selected(&h);
    h.state_mut().state_mut().notice = None;
    drag(&mut h, egui::PointerButton::Secondary, &bump, Some(Mid::Key(2, none, egui::Key::Escape)));
    assert_eq!(selected(&h), was);
    assert_ne!(label(&h), crate::outline_tool::RESHAPE);
    assert_eq!(crate::outline_tool::picked(h.state().state().active().unwrap()), vec![1]);
    assert_eq!(h.state().state().notice, None);
    // The selection undone mid-drag (as nothing the user can do then may, but as anything changing
    // it would): given up, the undo kept.
    square(&mut h);
    let undo: fn(&mut Harness<'static, OpalApp>) = |h| {
        h.state_mut().state_mut().active_mut().unwrap().undo();
    };
    drag(&mut h, egui::PointerButton::Secondary, &bump, Some(Mid::Do(2, undo)));
    assert_eq!(selected(&h), None);
    // How near it must be let go is the tool's Reach: 12 screen points off the outline is too far
    // at 7, near enough at 20.
    let v = h.state().state().active().unwrap().view;
    let per_pixel =
        (v.to_screen(egui::vec2(1.0, 0.0)) - v.to_screen(egui::vec2(0.0, 0.0))).x / h.ctx.pixels_per_point();
    let short: [[f32; 2]; 5] = [bump[0], bump[1], bump[2], bump[3], [175.0, 100.0 - 12.0 / per_pixel]];
    square(&mut h);
    let was = selected(&h);
    drag(&mut h, egui::PointerButton::Secondary, &short, None);
    assert_eq!(selected(&h), was);
    let reach = crate::settings::Value::Float(20.0);
    h.state_mut().state_mut().tool_settings.get_mut(&crate::tools::ToolId::Outline).unwrap().set("outline.near", reach);
    square(&mut h);
    drag(&mut h, egui::PointerButton::Secondary, &short, None);
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(100, 70, 200, 200))));
    // R held, a left-drag does the same (for touchpads).
    square(&mut h);
    h.event(egui::Event::Key { key: egui::Key::R, physical_key: None, pressed: true, repeat: false, modifiers: none });
    h.run();
    drag(&mut h, egui::PointerButton::Primary, &bump, None);
    h.event(egui::Event::Key { key: egui::Key::R, physical_key: None, pressed: false, repeat: false, modifiers: none });
    h.run();
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(100, 70, 200, 200))));
    // Another tool chosen mid-drag (not by its key): given up, nothing redrawn once the outline
    // tool is back.
    square(&mut h);
    let was = selected(&h);
    let select: fn(&mut Harness<'static, OpalApp>) =
        |h| h.state_mut().state_mut().set_tool(crate::tools::ToolId::Select);
    drag(&mut h, egui::PointerButton::Secondary, &bump, Some(Mid::Do(2, select)));
    assert_eq!(h.state().state().tool(), crate::tools::ToolId::Select);
    h.key_press(egui::Key::L);
    h.run();
    assert_eq!(selected(&h), was);
    // The view's keys act mid-drag, not held back: Ctrl+= zooms in. (Last, as the drag goes on
    // where it was on the screen, now off the outline.)
    square(&mut h);
    h.state_mut().state_mut().notice = None;
    let zoom = h.state().state().active().unwrap().view.zoom;
    drag(&mut h, egui::PointerButton::Secondary, &bump, Some(Mid::Key(1, egui::Modifiers::COMMAND, egui::Key::Equals)));
    assert!(h.state().state().active().unwrap().view.zoom > zoom);
    let said = h.state().state().notice.as_ref().map(|n| n.0.clone());
    assert_ne!(said.as_deref(), Some(crate::app::KEYS_WAIT));
    // And Ctrl+R, the rulers.
    let rulers = h.state().state().prefs.bool("canvas.rulers");
    drag(&mut h, egui::PointerButton::Secondary, &bump, Some(Mid::Key(1, egui::Modifiers::COMMAND, egui::Key::R)));
    assert_ne!(h.state().state().prefs.bool("canvas.rulers"), rulers);
}

#[test]
fn esc_gives_up_any_drag_and_keys_wait_for_one_outliving_its_button() {
    use crate::tools::ToolId;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 200, 100);
    let none = egui::Modifiers::NONE;
    let key = |key, pressed| egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: none };
    // A drag from `from` to `to` (document pixels), the button left held.
    let begin = |h: &mut Harness<'static, OpalApp>, from: [f32; 2], to: [f32; 2]| {
        let (v, ppp) = (h.state().state().active().unwrap().view, h.ctx.pixels_per_point());
        let at = |[x, y]: [f32; 2]| v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp;
        h.hover_at(at(from));
        h.run();
        h.drag_at(at(from));
        h.run();
        for k in 1..=3 {
            let t = k as f32 / 3.0;
            h.hover_at(at([from[0] + (to[0] - from[0]) * t, from[1] + (to[1] - from[1]) * t]));
            h.run();
        }
        at(to)
    };
    // The Move tool's: Esc mid-drag puts the layers back, and lets go of nothing more.
    h.state_mut().state_mut().set_tool(ToolId::Move);
    h.run();
    let at = begin(&mut h, [100.0, 50.0], [130.0, 50.0]);
    assert!(h.state().state().active().unwrap().pending.is_some(), "nothing moved");
    // A paste being read meanwhile: Esc is its first, as the status bar says.
    let st = h.state_mut().state_mut();
    st.reading = Some(crate::state::Reading {
        rx: std::sync::mpsc::channel().1,
        result: None,
        in_place: false,
        target: st.target_now(st.active_doc),
        notice: String::new(),
        answer: None,
    });
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.state().state().reading.is_none(), "the paste not given up");
    assert!(h.state().state().active().unwrap().pending.is_some(), "the move given up instead");
    h.key_press(egui::Key::Escape);
    h.run();
    h.drop_at(at);
    h.run();
    let d = h.state().state().active().unwrap();
    assert!(d.drag.is_none() && d.pending.is_none(), "the move kept");
    assert_ne!(d.history.undo_label(), Some(crate::move_tool::MOVE));
    // On the crop box: Esc mid-drag gives the box up, the drag with it (not put back as dragged).
    h.state_mut().state_mut().set_tool(ToolId::Crop);
    h.run();
    let b = crate::edit_box::EditBox { center: [60.0, 50.0], size: [50.0, 30.0], angle: 0.0 };
    h.state_mut().state_mut().active_mut().unwrap().hold_crop(b);
    h.run();
    let at = begin(&mut h, [60.0, 50.0], [80.0, 50.0]);
    h.key_press(egui::Key::Escape);
    h.run();
    h.drop_at(at);
    h.run();
    let d = h.state().state().active().unwrap();
    assert!(d.drag.is_none());
    // (The fresh one is the canvas, untouched: no box of the user's own.)
    assert_eq!(d.held_crop(), None, "the box dragged kept, not the tool's fresh one");
    // The symmetry's center dragged: Esc puts it back where it was.
    let st = h.state_mut().state_mut();
    st.set_tool(ToolId::Outline);
    st.tool_settings.get_mut(&ToolId::Outline).unwrap().set("outline.symmetry", crate::settings::Value::Float(4.0));
    h.run();
    let at = begin(&mut h, [100.0, 50.0], [120.0, 60.0]);
    assert!(h.state().state().active().unwrap().symmetry_center.is_some(), "the center not dragged");
    h.key_press(egui::Key::Escape);
    h.run();
    h.drop_at(at);
    h.run();
    assert_eq!(h.state().state().active().unwrap().symmetry_center, None);
    // A point of an outline dragged, Space held, and the button let go of first: the drag waits
    // for Space, and Delete then is neither Clear nor the points'.
    h.state_mut()
        .state_mut()
        .tool_settings
        .get_mut(&ToolId::Outline)
        .unwrap()
        .set("outline.symmetry", crate::settings::Value::Float(1.0));
    h.run();
    for p in [[20.0, 20.0], [80.0, 20.0], [80.0, 80.0], [20.0, 80.0]] {
        click_image(&mut h, p, none);
    }
    h.key_press(egui::Key::Enter);
    h.run();
    let at = begin(&mut h, [80.0, 20.0], [90.0, 20.0]);
    h.event(key(egui::Key::Space, true));
    h.run();
    h.drop_at(at);
    h.run();
    h.state_mut().state_mut().notice = None;
    h.key_press(egui::Key::Delete);
    h.run();
    let said = h.state().state().notice.as_ref().map(|n| n.0.clone());
    assert_eq!(said.as_deref(), Some(crate::app::KEYS_WAIT));
    // R tapped meanwhile waits likewise: not the Rotate View tool part-way.
    h.event(key(egui::Key::R, true));
    h.run();
    h.event(key(egui::Key::R, false));
    h.run();
    assert_eq!(h.state().state().tool(), ToolId::Outline, "R chose its tool part-way");
    h.event(key(egui::Key::Space, false));
    h.run();
    let d = h.state().state().active().unwrap();
    assert_eq!(d.history.undo_label(), Some(crate::outline_tool::EDIT));
    assert_eq!(crate::outline_tool::edited(d).map(|(o, _)| o.point_count()), Some(4));
}

#[test]
fn a_symmetric_outline_is_redrawn_from_any_of_its_copies() {
    use crate::tools::ToolId;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    let st = h.state_mut().state_mut();
    st.set_tool(ToolId::Outline);
    st.tool_settings.get_mut(&ToolId::Outline).unwrap().set("outline.symmetry", crate::settings::Value::Float(4.0));
    h.run();
    let none = egui::Modifiers::NONE;
    // A diamond round the canvas's middle (200, 150), its slice the side from the top to the
    // right.
    click_image(&mut h, [200.0, 100.0], none);
    click_image(&mut h, [250.0, 150.0], none);
    h.key_press(egui::Key::Enter);
    h.run();
    // A right-drag bulging out its lower left side, the slice's copy half a turn round.
    let v = h.state().state().active().unwrap().view;
    let ppp = h.ctx.pixels_per_point();
    let at = |[x, y]: [f32; 2]| v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp;
    let path = [[187.5, 187.5], [170.0, 196.0], [147.0, 203.0], [150.0, 185.0], [162.5, 162.5]];
    h.hover_at(at(path[0]));
    h.run();
    let button = egui::PointerButton::Secondary;
    h.input_mut().events.push(egui::Event::PointerButton { pos: at(path[0]), button, pressed: true, modifiers: none });
    h.run();
    for &p in &path[1..] {
        h.hover_at(at(p));
        h.run();
    }
    let last = at(path[4]);
    h.input_mut().events.push(egui::Event::PointerButton { pos: last, button, pressed: false, modifiers: none });
    h.run();
    // The slice bulges out as that copy does, half a turn back: past its top right corner.
    let d = h.state().state().active().unwrap();
    assert_eq!(d.history.undo_label(), Some(crate::outline_tool::RESHAPE));
    let slice = crate::outline_tool::edited(d).unwrap().0;
    assert_eq!(slice.symmetry.map(|s| s.order), Some(4));
    assert!(slice.points().iter().any(|p| p[0] > 250.0 && p[1] < 100.0), "{:?}", slice.points());
}

#[test]
fn a_symmetric_outline_is_edited_on_any_of_its_copies() {
    use crate::tools::ToolId;
    use opal_core::geom::IRect;
    use opal_core::mask::Extent;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    let st = h.state_mut().state_mut();
    st.set_tool(ToolId::Outline);
    st.tool_settings.get_mut(&ToolId::Outline).unwrap().set("outline.symmetry", crate::settings::Value::Float(4.0));
    h.run();
    let none = egui::Modifiers::NONE;
    // A diamond round the canvas's middle (200, 150), its slice the side from the top to the
    // right.
    click_image(&mut h, [200.0, 100.0], none);
    click_image(&mut h, [250.0, 150.0], none);
    h.key_press(egui::Key::Enter);
    h.run();
    // A click on the bottom corner, the slice's right one a quarter turn on: that point picked.
    click_image(&mut h, [200.0, 200.0], none);
    assert_eq!(crate::outline_tool::picked(h.state().state().active().unwrap()), vec![1]);
    // Dragged down there: the slice's point out to the right, as that copy sees it, each copy
    // following.
    drag_image(&mut h, &[[200.0, 200.0], [200.0, 210.0], [200.0, 220.0]], none);
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(130, 80, 270, 220))));
    // Alt+drag from the left corner, a copy's: the whole outline moved as dragged, down.
    drag_image(&mut h, &[[130.0, 150.0], [130.0, 155.0], [130.0, 160.0]], egui::Modifiers::ALT);
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(130, 90, 270, 230))));
}

#[test]
fn ctrl_shift_brackets_bring_to_front_as_the_keys_arrive_and_the_box_aligns_from_its_fields() {
    use opal_core::document::{Layer, Position};
    use opal_core::geom::IRect;
    use opal_core::raster::RasterImage;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    // Two more layers; the lower of them selected.
    let mut ids = Vec::new();
    let red = opal_core::tile::pixel_from_f32([1.0, 0.0, 0.0, 1.0]);
    h.state_mut()
        .state_mut()
        .active_mut()
        .unwrap()
        .apply("Layers", |doc, made| {
            for r in [IRect::new(10, 10, 50, 30), IRect::new(100, 60, 120, 100)] {
                let id = made.layer();
                let n = doc.layers.len();
                doc.insert(
                    Position { parent: None, index: n },
                    Layer::new_raster(id, made.object(), "L", RasterImage::filled(&r, red)),
                )?;
                ids.push(id);
            }
            Ok::<(), opal_core::document::TreeError>(())
        })
        .unwrap();
    h.state_mut().state_mut().active_mut().unwrap().select_only(ids[0]);
    h.run();
    // Ctrl+Shift+] comes as Ctrl+Shift+}: to the front all the same.
    h.key_press_modifiers(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::CloseCurlyBracket);
    h.run();
    let top = h.state().state().active().unwrap().doc().layers.last().unwrap().id;
    assert_eq!(top, ids[0]);
    // With the box open, the tool settings align it: its Align grid's Left puts it against
    // the canvas's left side (and no other Align to stands beside it).
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Move);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::T);
    h.run();
    assert!(h.state().state().active().unwrap().transform.is_some(), "no box");
    let menus = egui_kittest::kittest::by().label("Align to").role(egui::accesskit::Role::ComboBox);
    assert_eq!(h.query_all(menus).count(), 1, "two menus called Align to");
    h.get(align_button("Left")).scroll_to_me();
    h.run();
    h.get(align_button("Left")).click();
    h.run();
    let s = h.state().state().active().unwrap().transform.as_ref().unwrap();
    let left = s.frame.corners().map(|p| s.current.apply(p)[0]).into_iter().fold(f64::MAX, f64::min);
    assert_eq!(left, 0.0);
}

#[test]
fn the_selection_panel_lists_the_steps_and_takes_one_away() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    select_drag(&mut h, [100.0, 50.0], [200.0, 120.0], egui::Modifiers::NONE, egui::Modifiers::NONE);
    select_drag(&mut h, [250.0, 50.0], [300.0, 120.0], egui::Modifiers::SHIFT, egui::Modifiers::SHIFT);
    h.get_by_label(&format!("{}  Selection", crate::icons::SELECT_ALL)).click();
    h.run();
    let first = h.get_by_label_contains("Rectangle 100 × 70 px at 100 px, 50 px").rect();
    assert!(
        h.query_by_label_contains("Rectangle 50 × 70 px at 250 px, 50 px").is_some(),
        "the second step is not listed"
    );
    // Its own row's button takes the first away: the second is all there is.
    let remove = h
        .query_all_by_label(&crate::icons::DELETE.to_string())
        .map(|n| n.rect())
        .find(|r| (r.center().y - first.center().y).abs() < 4.0)
        .expect("no button to take it away");
    h.hover_at(remove.center());
    h.run();
    h.input_mut().events.push(egui::Event::PointerButton {
        pos: remove.center(),
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    });
    h.input_mut().events.push(egui::Event::PointerButton {
        pos: remove.center(),
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
    h.run();
    use opal_core::geom::IRect;
    use opal_core::mask::Extent;
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(250, 50, 300, 120))));
    assert!(h.query_by_label_contains("Rectangle 100 × 70 px").is_none(), "the step taken away is still listed");
}

#[test]
fn single_rows_and_columns_are_selected_the_canvas_across_by_a_click_or_a_drag() {
    use crate::tools::ToolId;
    use egui_kittest::kittest::by;
    use opal_core::geom::IRect;
    use opal_core::mask::{Extent, FULL};
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    h.state_mut().state_mut().set_tool(ToolId::Select);
    h.run();
    let none = egui::Modifiers::NONE;
    let within = |x0, y0, x1, y1| Some(Extent::Within(IRect::new(x0, y0, x1, y1)));
    let label = |h: &Harness<'static, OpalApp>| {
        h.state().state().active().unwrap().history.undo_label().map(str::to_owned).unwrap_or_default()
    };
    let level = |h: &Harness<'static, OpalApp>, x, y| {
        h.state().state().active().unwrap().pixel_selection().unwrap().mask().level_at(x, y)
    };
    h.get(on_side(by().label("Single row").role(egui::accesskit::Role::RadioButton), false)).click();
    h.run();
    // Dragged, the row the pointer is let go on: the pixel under it, not the nearest corner.
    select_drag(&mut h, [100.4, 50.6], [250.2, 120.7], none, none);
    assert_eq!(selected(&h), within(0, 120, 400, 121));
    assert_eq!(label(&h), "Single row selection");
    // A drag from the middle of its top edge, where its box's handle would be, makes a row of
    // its own, rather than sizing it.
    select_drag(&mut h, [200.0, 120.5], [200.0, 140.5], none, none);
    assert_eq!(selected(&h), within(0, 140, 400, 141));
    // Clicked (pressed and let go at once), with Shift: another row added.
    let click = |h: &mut Harness<'static, OpalApp>, [x, y]: [f32; 2], held: egui::Modifiers| {
        let v = h.state().state().active().unwrap().view;
        let at = v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / h.ctx.pixels_per_point();
        h.event(egui::Event::ModifiersChanged(held));
        h.hover_at(at);
        h.run();
        h.drag_at(at);
        h.drop_at(at);
        h.run();
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        h.run();
    };
    click(&mut h, [30.0, 200.5], egui::Modifiers::SHIFT);
    assert_eq!([level(&h, 5, 200), level(&h, 399, 140), level(&h, 5, 150)], [FULL, FULL, 0]);
    // A column, the canvas down, replacing them.
    h.get(on_side(by().label("Single column").role(egui::accesskit::Role::RadioButton), false)).click();
    h.run();
    click(&mut h, [300.5, 20.0], none);
    assert_eq!(selected(&h), within(300, 0, 301, 300));
    assert_eq!(label(&h), "Single column selection");
}

#[test]
fn the_select_tool_s_variant_is_chosen_atop_its_settings_and_an_ellipse_drawn() {
    use crate::tools::ToolId;
    use egui_kittest::kittest::by;
    use opal_core::geom::IRect;
    use opal_core::mask::{Extent, FULL};
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    h.state_mut().state_mut().set_tool(ToolId::Select);
    h.run();
    // A button a variant, not a setting listed below too.
    h.get(on_side(by().label("Ellipse").role(egui::accesskit::Role::RadioButton), false)).click();
    h.run();
    let settings = |h: &Harness<'static, OpalApp>| h.state().state().tool_settings(ToolId::Select).clone();
    assert_eq!(settings(&h).choice("select.shape"), "ellipse");
    assert_eq!(ToolId::Select.icon_with(&settings(&h)), crate::icons::ELLIPSE, "the tool's button shows the rectangle");
    assert!(h.query(on_side(by().label("Shape"), false)).is_none(), "the variant is listed as a setting too");
    // (Not snapping, as the ellipse's corner crosses the canvas's middle.)
    h.state_mut().state_mut().prefs.set("transform.snapping", crate::settings::Value::Bool(false));
    select_drag(&mut h, [100.0, 100.0], [200.0, 160.0], egui::Modifiers::NONE, egui::Modifiers::NONE);
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(100, 100, 200, 160))));
    assert_eq!(h.state().state().active().unwrap().history.undo_label(), Some("Ellipse selection"));
    let level = |h: &Harness<'static, OpalApp>, x, y| {
        h.state().state().active().unwrap().pixel_selection().unwrap().mask().level_at(x, y)
    };
    assert_eq!([level(&h, 150, 130), level(&h, 101, 101)], [FULL, 0], "not an ellipse");
    // Esc partway gives the drag up.
    let (v, ppp) = (h.state().state().active().unwrap().view, h.ctx.pixels_per_point());
    let at = |x: f32, y: f32| v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp;
    h.hover_at(at(10.0, 10.0));
    h.run();
    h.drag_at(at(10.0, 10.0));
    h.run();
    h.hover_at(at(50.0, 50.0));
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    h.hover_at(at(60.0, 60.0));
    h.run();
    h.drop_at(at(60.0, 60.0));
    h.run();
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(100, 100, 200, 160))), "Esc did not give the drag up");
}

#[test]
fn file_info_edits_what_describes_the_image_and_a_template_fills_it_in() {
    use egui_kittest::kittest::by;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 40, 30);
    let ctx = h.ctx.clone();
    h.state_mut().state_mut().run(crate::commands::Cmd::FileInfo, &ctx);
    h.run();
    type_into(&mut h, by().label("Title"), "Harbour");
    type_into(&mut h, by().label("Creators"), "Ann; Bob");
    type_into(&mut h, by().label("Copyright notice"), "© Ann");
    type_into(&mut h, by().label("Keywords"), "sea; boat");
    // Kept as a template, by name.
    type_into(&mut h, by().label("Name"), "Mine");
    h.get_by_label("Save as template").click();
    h.run();
    h.get_by_label("OK").click();
    h.run();
    let st = h.state().state();
    let d = st.active().unwrap();
    let desc = opal_io::metadata::description(&d.doc().metadata);
    assert_eq!((desc.title.as_str(), desc.copyright.as_str()), ("Harbour", "© Ann"));
    assert_eq!(
        (desc.creators.clone(), desc.keywords.clone()),
        (vec!["Ann".to_owned(), "Bob".to_owned()], vec!["sea".to_owned(), "boat".to_owned()])
    );
    assert_eq!(d.history.undo_label(), Some("File info"));
    let t = st.metadata_templates.get("Mine").expect("the template not kept");
    assert_eq!((t.creators.len(), t.copyright.as_str()), (2, "© Ann"));
    // Another image: the template fills its creators and copyright, its title left as typed.
    image_of(&mut h, 20, 20);
    h.state_mut().state_mut().run(crate::commands::Cmd::FileInfo, &ctx);
    h.run();
    type_into(&mut h, by().label("Title"), "Quay");
    h.get_by_label("Template").click();
    h.run();
    h.get_by_label("Mine").click();
    h.run();
    h.get_by_label("OK").click();
    h.run();
    let desc = opal_io::metadata::description(&h.state().state().active().unwrap().doc().metadata);
    assert_eq!((desc.title.as_str(), desc.copyright.as_str(), desc.creators.len()), ("Quay", "© Ann", 2));
    // Nothing changed, nothing made.
    let before = h.state().state().active().unwrap().history.current();
    h.state_mut().state_mut().run(crate::commands::Cmd::FileInfo, &ctx);
    h.run();
    h.get_by_label("OK").click();
    h.run();
    assert_eq!(h.state().state().active().unwrap().history.current(), before);
}

#[test]
fn a_file_dropped_on_the_window_is_read_in_the_background_and_opened() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 40, 30);
    let path = std::env::temp_dir().join(format!("opal-ui-dropped-{}.png", std::process::id()));
    image::RgbaImage::from_pixel(7, 5, image::Rgba([1, 2, 3, 255])).save(&path).unwrap();
    /// A file dropped, as the window's integration hands one over.
    #[derive(Debug)]
    struct Dropped(std::path::PathBuf);
    impl egui::DroppedFile for Dropped {
        fn path(&self) -> &std::path::Path {
            &self.0
        }
        fn bytes(&self) -> Result<Vec<u8>, String> {
            std::fs::read(&self.0).map_err(|e| e.to_string())
        }
    }
    h.input_mut().dropped_files.push(std::sync::Arc::new(Dropped(path.clone())));
    for _ in 0..400 {
        h.run();
        if h.state().state().docs.len() == 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let st = h.state().state();
    let c = st.active().unwrap().doc().canvas;
    assert_eq!((st.docs.len(), c.width, c.height), (2, 7, 5), "not opened");
    std::fs::remove_file(&path).ok();
}

#[test]
fn file_infos_caption_takes_enter_and_ok_with_nothing_changed_changes_nothing() {
    use egui_kittest::kittest::by;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 40, 30);
    // Keywords as another program may write them, spaces round one.
    let d = h.state_mut().state_mut().active_mut().unwrap();
    let described =
        opal_io::metadata::Description { keywords: vec![" sea ".into(), "boat".into()], ..Default::default() };
    let meta = opal_io::metadata::with_description(&d.doc().metadata, &described);
    d.apply("Described", |doc, _| {
        doc.metadata = meta;
        Ok::<(), String>(())
    })
    .unwrap();
    let before = h.state().state().active().unwrap().history.current();
    let ctx = h.ctx.clone();
    h.state_mut().state_mut().run(crate::commands::Cmd::FileInfo, &ctx);
    h.run();
    h.get_by_label("OK").click();
    h.run();
    assert_eq!(h.state().state().active().unwrap().history.current(), before, "OK with nothing changed changed it");
    // Enter in the caption begins a line rather than closing the dialog.
    h.state_mut().state_mut().run(crate::commands::Cmd::FileInfo, &ctx);
    h.run();
    type_into(&mut h, by().label("Caption"), "Boats");
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(h.state().state().file_info.is_some(), "Enter in the caption closed File Info");
    assert!(h.state().state().dialog_open(), "File Info not counted a dialog");
    h.get(focused()).type_text("at dusk");
    h.run();
    h.get_by_label("OK").click();
    h.run();
    let caption = opal_io::metadata::description(&h.state().state().active().unwrap().doc().metadata).caption;
    assert_eq!(caption, "Boats\nat dusk");
}

/// The images' ids, in the order they were opened.
fn doc_ids(h: &Harness<'static, OpalApp>) -> Vec<crate::doc::DocId> {
    h.state().state().docs.iter().map(|d| d.id).collect()
}

/// Whether two rectangles overlap by more than a point (panes side by side share an edge).
fn overlap(a: egui::Rect, b: egui::Rect) -> bool {
    a.shrink(1.0).intersects(b.shrink(1.0))
}

#[test]
fn tile_all_shows_every_image_where_their_tabs_were_and_consolidate_puts_them_back() {
    use crate::app::Pane;
    let _gpu = gpu_lock();
    let mut h = harness();
    for _ in 0..3 {
        image_of(&mut h, 200, 150);
    }
    let ids = doc_ids(&h);
    let active = h.state().state().active_doc.unwrap();
    let tabs = h.state().pane_rect(Pane::Document(active));
    h.state_mut().state_mut().queue.push(Cmd::TileImages);
    h.run();
    let mut shown = h.state().shown_docs();
    shown.sort_by_key(|d| d.0);
    assert_eq!(shown, ids, "not every image is shown");
    let panes: Vec<egui::Rect> = ids.iter().map(|&d| h.state().pane_rect(Pane::Document(d))).collect();
    render(&mut h, "tiled");
    for (i, a) in panes.iter().enumerate() {
        assert!(tabs.expand(1.0).contains_rect(*a), "pane {i} {a:?} is outside where the tabs were {tabs:?}");
        for b in &panes[i + 1..] {
            assert!(!overlap(*a, *b), "{a:?} and {b:?} overlap");
        }
    }
    // Two in the first row, one below: the first row's side by side.
    assert!(panes[1].min.x >= panes[0].max.x - 1.0 && panes[2].min.y >= panes[0].max.y - 1.0, "{panes:?}");
    // Each shows in the middle of its pane what it showed in the middle of the tabs.
    for &d in &ids {
        let (middle, _) = middle_of(&h, d);
        assert!((middle - egui::vec2(100.0, 75.0)).length() <= 1.0, "{d:?} shows {middle:?} in its middle");
    }
    // An image opened goes into the tabs of the active one, whichever that is.
    for (&d, &pane) in ids.iter().zip(&panes) {
        h.hover_at(pane.center());
        h.run();
        h.drag_at(pane.center());
        h.run();
        h.drop_at(pane.center());
        h.run();
        assert_eq!(h.state().state().active_doc, Some(d), "clicking its image did not make it active");
        image_of(&mut h, 200, 150);
        let opened = *doc_ids(&h).last().unwrap();
        assert_eq!(h.state().pane_rect(Pane::Document(opened)), pane, "the image opened beside {d:?} went elsewhere");
    }
    assert_eq!(h.state().shown_docs().len(), 3, "an image opened took a pane of its own");
    h.state_mut().state_mut().queue.push(Cmd::TabImages);
    h.run();
    let active = h.state().state().active_doc.unwrap();
    assert_eq!(h.state().shown_docs(), vec![active], "the active image is not the one shown");
    assert_eq!(h.state().pane_rect(Pane::Document(active)), tabs, "not put back where the tabs were");
}

/// The point of its image (counted from its canvas's corner) the image `id` shows in the
/// middle of its view, and its zoom.
fn middle_of(h: &Harness<'static, OpalApp>, id: crate::doc::DocId) -> (egui::Vec2, f32) {
    let d = h.state().state().doc(id).unwrap();
    let corner = egui::vec2(d.doc().canvas.x as f32, d.doc().canvas.y as f32);
    (d.view.to_canvas(d.view.viewport * 0.5) - corner, d.view.zoom)
}

#[test]
fn locked_views_follow_the_active_image_and_match_does_so_once() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    image_of(&mut h, 400, 300);
    let [other, active] = doc_ids(&h)[..] else { panic!("two images") };
    h.state_mut().state_mut().queue.push(Cmd::TileImages);
    h.run();
    let same = |h: &Harness<'static, OpalApp>| {
        let ((a, za), (b, zb)) = (middle_of(h, active), middle_of(h, other));
        za == zb && (a - b).length() <= 1.0
    };
    let zoom_in = |h: &mut Harness<'static, OpalApp>| {
        h.state_mut().state_mut().queue.push(Cmd::ZoomIn);
        h.run();
        h.run();
    };
    zoom_in(&mut h);
    assert!(!same(&h), "the views already matched");
    // Locked, they match at once, and again whenever the active one moves.
    h.state_mut().state_mut().queue.push(Cmd::LockViews);
    h.run();
    assert!(same(&h), "not matched when locked");
    assert_eq!(crate::commands::checked(h.state().state(), Cmd::LockViews), Some(true));
    zoom_in(&mut h);
    assert!(same(&h), "not kept matched when zoomed");
    h.state_mut().state_mut().active_mut().unwrap().view.offset += egui::vec2(-40.0, 25.0);
    h.run();
    assert!(same(&h), "not kept matched when scrolled");
    // Unlocked, they part.
    h.state_mut().state_mut().queue.push(Cmd::LockViews);
    h.run();
    zoom_in(&mut h);
    assert!(!same(&h), "still locked");
    // Matched once.
    h.state_mut().state_mut().queue.push(Cmd::MatchViews);
    h.run();
    assert!(same(&h), "Match Zoom and Location did not");
    zoom_in(&mut h);
    assert!(!same(&h), "matching once locked them");
}

#[test]
fn before_and_after_shows_a_state_left_of_a_line_dragged_across_the_view() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    // White, then red all over.
    put_on_clipboard(&mut h, pasted(400, 300, [1.0, 0.0, 0.0, 1.0]));
    h.state_mut().state_mut().queue.push(Cmd::Paste);
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    let colors = |h: &mut Harness<'static, OpalApp>, name: &str| {
        let img = render(h, name);
        [pixel_at_canvas(h, &img, 100.0, 150.0), pixel_at_canvas(h, &img, 300.0, 150.0)]
    };
    let (white, red) = ([255, 255, 255], [255, 0, 0]);
    assert_eq!(colors(&mut h, "after"), [red, red]);
    h.state_mut().state_mut().queue.push(Cmd::BeforeAfter);
    h.run();
    h.run();
    assert_eq!(crate::commands::checked(h.state().state(), Cmd::BeforeAfter), Some(true));
    assert_eq!(colors(&mut h, "before-and-after"), [white, red], "the state it was made as is not left of the line");
    // The line dragged right of the second point: both are as they were.
    let line = h.get_by_label("Before and after").rect().center();
    let v = h.state().state().active().unwrap().view;
    let to = egui::pos2(v.screen_rect.min.x + v.to_screen(egui::vec2(350.0, 0.0)).x / h.ctx.pixels_per_point(), line.y);
    h.hover_at(line);
    h.run();
    h.drag_at(line);
    h.run();
    h.hover_at(to);
    h.run();
    h.drop_at(to);
    h.run();
    assert_eq!(colors(&mut h, "before-and-after-dragged"), [white, white], "the line was not dragged");
    // Esc ends it.
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(h.state().state().active().unwrap().compare.is_none(), "Esc did not end it");
    assert_eq!(colors(&mut h, "after-again"), [red, red]);
    // The History panel compares with any state: here the paste's own, as the image is.
    h.state_mut().show(crate::app::Pane::History);
    h.run();
    let current = h.state().state().active().unwrap().history.current();
    history_row(&h, "Paste").click_secondary();
    h.run();
    h.get_by_label("Compare with This State").click();
    h.run();
    h.run();
    let compare = h.state().state().active().unwrap().compare.as_ref().map(|c| c.node);
    assert_eq!(compare, None, "the state the image is in was compared with");
    history_row(&h, "New image").click_secondary();
    h.run();
    h.get_by_label("Compare with This State").click();
    h.run();
    h.run();
    let d = h.state().state().active().unwrap();
    assert_eq!(d.compare.as_ref().map(|c| c.node), Some(d.history.root()));
    assert_eq!(d.history.current(), current, "comparing went to the state");
    assert_eq!(colors(&mut h, "compared-from-history"), [white, red]);
    // The state dropped from the history (to keep within its memory) ends it: here the
    // paste, undone and left on a branch of its own by another paste.
    let pasted_state = h.state().state().active().unwrap().history.current();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
    h.run();
    put_on_clipboard(&mut h, pasted(400, 300, [0.0, 0.0, 1.0, 1.0]));
    h.state_mut().state_mut().queue.push(Cmd::Paste);
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    {
        let d = h.state_mut().state_mut().active_mut().unwrap();
        d.compare = Some(crate::doc::Compare::new(pasted_state));
        d.revision += 1;
    }
    h.run();
    let blue = [0, 0, 255];
    assert_eq!(colors(&mut h, "compared-with-a-branch"), [red, blue]);
    h.state_mut().state_mut().active_mut().unwrap().history.set_budget(0);
    assert!(!h.state().state().active().unwrap().history.contains(pasted_state), "the state was not dropped");
    h.run();
    assert!(h.state().state().active().unwrap().compare.is_none(), "still compared with a state dropped");
    assert_eq!(colors(&mut h, "compared-state-dropped"), [blue, blue]);
}

/// The History panel's row for the state labelled `label`.
fn history_row<'a>(h: &'a Harness<'static, OpalApp>, label: &'a str) -> egui_kittest::Node<'a> {
    let panel = h.state().pane_rect(crate::app::Pane::History);
    h.query_all_by_label(label).find(|n| panel.contains(n.rect().center())).expect("the row is in the History panel")
}

#[test]
fn a_reference_opens_in_a_pane_of_its_own_beside_the_image_being_edited() {
    use crate::app::Pane;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    image_of(&mut h, 400, 300);
    let editing = h.state().state().active_doc.unwrap();
    let tabs = h.state().pane_rect(Pane::Document(editing));
    let dir = std::env::temp_dir().join(format!("opal-ui-reference-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("look.png");
    image::RgbaImage::from_pixel(60, 40, image::Rgba([20, 90, 200, 255])).save(&path).unwrap();
    let ctx = h.ctx.clone();
    h.state_mut().state_mut().open_reference(path, &ctx);
    crate::opening::testing::wait(h.state_mut().state_mut());
    h.run();
    h.run();
    let _ = std::fs::remove_dir_all(&dir);
    let reference = *doc_ids(&h).last().unwrap();
    assert_eq!(h.state().state().doc(reference).unwrap().title, "look.png");
    assert_eq!(h.state().state().active_doc, Some(editing), "the image being edited is no longer the active one");
    let mut shown = h.state().shown_docs();
    shown.sort_by_key(|d| d.0);
    assert_eq!(shown, vec![editing, reference], "not both shown");
    let (left, right) = (h.state().pane_rect(Pane::Document(editing)), h.state().pane_rect(Pane::Document(reference)));
    render(&mut h, "reference");
    assert!(right.min.x >= left.max.x - 1.0, "not at the right: {left:?} {right:?}");
    assert!(tabs.expand(1.0).contains_rect(left) && tabs.expand(1.0).contains_rect(right), "not where the tabs were");
    assert!(right.width() < left.width(), "the reference takes more room than the image");
    // The other image is in the tabs of the one being edited.
    h.state_mut().state_mut().active_doc = Some(doc_ids(&h)[0]);
    h.state_mut().state_mut().reveal = vec![doc_ids(&h)[0]];
    h.run();
    h.run();
    let mut shown = h.state().shown_docs();
    shown.sort_by_key(|d| d.0);
    assert_eq!(shown, vec![doc_ids(&h)[0], reference], "the reference was not left beside the others");
}

/// The color the rendering `img` has where the active image's view (turned or not) shows the
/// screen point `at` (points).
fn color_on_screen(h: &Harness<'static, OpalApp>, img: &image::RgbaImage, at: egui::Pos2) -> [u8; 4] {
    let p = at * h.ctx.pixels_per_point();
    img.get_pixel(p.x as u32, p.y as u32).0
}

#[test]
fn the_rotate_view_tool_turns_the_view_and_esc_puts_it_straight() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 100);
    // Its left end selected, the overlay on: the rest shows red, which tells the ends apart.
    select_rect(&mut h, [0.0, 0.0, 50.0, 100.0]);
    command(&mut h, Cmd::ToggleSelectionOverlay);
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::RotateView);
    h.run();
    // A quarter turn swept clockwise round the view's middle, Shift held: 90° exactly.
    let middle = h.state().state().active().unwrap().view.screen_rect.center();
    let round = |deg: f32| middle + egui::Vec2::angled(deg.to_radians()) * 150.0;
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::SHIFT));
    h.hover_at(round(0.0));
    h.run();
    h.drag_at(round(0.0));
    h.run();
    for deg in [20.0, 50.0, 88.0] {
        h.hover_at(round(deg));
        h.run();
    }
    h.drop_at(round(88.0));
    h.run();
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run();
    assert_eq!(h.state().state().active().unwrap().view.angle(), 90.0);
    // The strip stands down the view, its left end at the top; beside it, the backdrop, red
    // nowhere past the canvas.
    let img = render(&mut h, "view-turned");
    let (top, bottom, beside) = (
        color_on_screen(&h, &img, middle + egui::vec2(0.0, -175.0)),
        color_on_screen(&h, &img, middle + egui::vec2(0.0, 175.0)),
        color_on_screen(&h, &img, middle + egui::vec2(150.0, 0.0)),
    );
    assert_eq!(top, [255, 255, 255, 255], "the selected end is not at the top");
    assert!(bottom[0] > 245 && bottom[1] < 160, "the other end is not at the bottom: {bottom:?}");
    assert!(beside[0] < 100, "something drawn beside the strip: {beside:?}");
    // (The overlay's tiles reach past the canvas's far side, here to the strip's left.)
    let left = color_on_screen(&h, &img, middle + egui::vec2(-150.0, 0.0));
    assert!(left[0] < 100, "something drawn beside the strip: {left:?}");
    // Esc, with the tool, puts it straight.
    h.key_press(egui::Key::Escape);
    h.run();
    assert_eq!(h.state().state().active().unwrap().view.angle(), 0.0);
}

#[test]
fn the_view_turns_by_steps_and_a_typed_angle_and_back() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    let angle = |h: &Harness<'static, OpalApp>| h.state().state().active().unwrap().view.angle();
    assert!(crate::commands::availability(h.state().state(), Cmd::ResetRotation).is_err(), "straight already");
    command(&mut h, Cmd::RotateViewRight);
    command(&mut h, Cmd::RotateViewRight);
    assert_eq!(angle(&h), 30.0);
    for _ in 0..3 {
        command(&mut h, Cmd::RotateViewLeft);
    }
    assert_eq!(angle(&h), -15.0);
    // While it is turned, the status bar shows by how much.
    let shows = |h: &Harness<'static, OpalApp>, v: f64| {
        h.query_all(
            egui_kittest::kittest::by().predicate(move |n| n.numeric_value().is_some_and(|x| (x - v).abs() < 1e-6)),
        )
        .count()
    };
    assert!(shows(&h, -15.0) >= 1, "the status bar does not show the angle");
    // The tool's settings take an angle typed in.
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::RotateView);
    h.run();
    type_into(&mut h, egui_kittest::kittest::by().label("Angle"), "30+15");
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(angle(&h), 45.0);
    // Its corners where the view turns them: the top-left one, 150 by 100 pixels from the
    // middle, turned 45° clockwise, is 35 left of it and 177 up; the canvas just below it,
    // the backdrop just above.
    let img = render(&mut h, "view-45");
    let v = h.state().state().active().unwrap().view;
    let ppp = h.ctx.pixels_per_point();
    let corner = v.screen_rect.min + v.to_screen(egui::Vec2::ZERO) / ppp;
    let middle = v.screen_rect.min + v.to_screen(egui::vec2(150.0, 100.0)) / ppp;
    let from_middle = corner - middle;
    assert!((from_middle - egui::vec2(-35.4, -176.8)).length() < 1.0, "{from_middle:?}");
    assert_eq!(color_on_screen(&h, &img, corner + egui::vec2(0.0, 6.0)), [255, 255, 255, 255]);
    assert!(color_on_screen(&h, &img, corner + egui::vec2(0.0, -6.0))[0] < 100, "the canvas past its corner");
    command(&mut h, Cmd::ResetRotation);
    assert_eq!(angle(&h), 0.0);
    assert_eq!(shows(&h, 45.0), 0, "an angle still shown");
}

#[test]
fn a_selection_drawn_on_a_turned_view_is_where_the_pointer_went() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    h.state_mut().state_mut().active_mut().unwrap().view.turn_to(90.0);
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Select);
    h.run();
    drag_image(&mut h, &[[100.0, 20.0], [150.0, 40.0], [200.0, 60.0]], egui::Modifiers::NONE);
    let Some(opal_core::mask::Extent::Within(b)) = selected(&h) else { panic!("nothing selected") };
    assert!(
        (b.x0 - 100).abs() <= 1 && (b.y0 - 20).abs() <= 1 && (b.x1 - 200).abs() <= 1 && (b.y1 - 60).abs() <= 1,
        "selected {b:?}"
    );
}

#[test]
fn r_held_turns_the_view_with_any_tool_and_tapped_chooses_rotate_view() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Select);
    h.run();
    let r = |h: &mut Harness<'static, OpalApp>, pressed: bool| {
        let modifiers = egui::Modifiers::NONE;
        h.event(egui::Event::Key { key: egui::Key::R, physical_key: None, pressed, repeat: false, modifiers });
        h.run();
    };
    // Held while dragging round the middle: the view turns, and the Select tool stays.
    let middle = h.state().state().active().unwrap().view.screen_rect.center();
    let round = |deg: f32| middle + egui::Vec2::angled(deg.to_radians()) * 150.0;
    r(&mut h, true);
    h.hover_at(round(0.0));
    h.run();
    h.drag_at(round(0.0));
    h.run();
    for deg in [20.0, 40.0, 60.0] {
        h.hover_at(round(deg));
        h.run();
    }
    h.drop_at(round(60.0));
    h.run();
    r(&mut h, false);
    let st = h.state().state();
    assert!((st.active().unwrap().view.angle() - 60.0).abs() < 1.0, "turned {}", st.active().unwrap().view.angle());
    assert_eq!(st.tool(), crate::tools::ToolId::Select, "the tool changed");
    assert!(selected(&h).is_none(), "the drag selected");
    // Tapped, it chooses the Rotate View tool.
    r(&mut h, true);
    r(&mut h, false);
    assert_eq!(h.state().state().tool(), crate::tools::ToolId::RotateView);
}

#[test]
fn a_turned_view_scrolls_as_the_pointer_and_the_fingers_move() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    h.state_mut().state_mut().active_mut().unwrap().view.turn_to(90.0);
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Hand);
    h.run();
    // Where the canvas's middle is on the screen.
    let at = |h: &Harness<'static, OpalApp>| {
        let v = h.state().state().active().unwrap().view;
        v.screen_rect.min + v.to_screen(egui::vec2(150.0, 100.0)) / h.ctx.pixels_per_point()
    };
    let near = |a: egui::Pos2, b: egui::Pos2| (a - b).length() < 1.0;
    // Dragged with the hand, it goes where the pointer goes.
    let start = at(&h);
    h.hover_at(start);
    h.run();
    h.drag_at(start);
    h.run();
    h.hover_at(start + egui::vec2(40.0, 25.0));
    h.run();
    h.drop_at(start + egui::vec2(40.0, 25.0));
    h.run();
    assert!(near(at(&h), start + egui::vec2(40.0, 25.0)), "{:?} {:?}", at(&h), start);
    // Scrolled with two fingers over it, it goes as they do.
    let start = at(&h);
    h.hover_at(start);
    h.run();
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(-30.0, 10.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: egui::Modifiers::NONE,
    });
    h.run();
    assert!(near(at(&h), start + egui::vec2(-30.0, 10.0)), "{:?} {:?}", at(&h), start);
}

#[test]
fn a_turned_view_draws_all_of_the_image_it_shows() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 1200, 1200);
    command(&mut h, Cmd::Zoom100);
    h.state_mut().state_mut().active_mut().unwrap().view.turn_to(45.0);
    h.run();
    // Points the turned view shows away from the line its corners make in the canvas: drawn
    // as the rest is.
    let img = render(&mut h, "view-45-large");
    for [x, y] in [[600.0, 330.0], [600.0, 870.0], [330.0, 600.0], [870.0, 600.0]] {
        assert_eq!(pixel_at_canvas(&h, &img, x, y), [255, 255, 255], "not drawn at {x}, {y}");
    }
}

/// Opens a 60 × 40 PNG as a reference (read and used, not yet pinned: the next frame does).
fn open_reference_now(h: &mut Harness<'static, OpalApp>, name: &str) {
    let dir = std::env::temp_dir().join(format!("opal-ui-reference-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("{name}.png"));
    image::RgbaImage::from_pixel(60, 40, image::Rgba([20, 90, 200, 255])).save(&path).unwrap();
    let ctx = h.ctx.clone();
    h.state_mut().state_mut().open_reference(path, &ctx);
    crate::opening::testing::wait(h.state_mut().state_mut());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn images_beside_a_reference_are_tiled_and_another_pinned_the_panels_kept_as_they_were() {
    use crate::app::Pane;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    image_of(&mut h, 400, 300);
    // The panels made narrower than they start.
    h.state_mut().set_root_share(0.85);
    h.run();
    let layers = h.state().pane_rect(Pane::Layers);
    open_reference_now(&mut h, "one");
    h.run();
    // (egui_tiles has joined the reference's row into the row the panels are in.)
    open_reference_now(&mut h, "two");
    h.run();
    let ids = doc_ids(&h);
    let shown = h.state().shown_docs();
    assert!(
        shown.contains(&ids[1]) && shown.contains(&ids[2]) && shown.contains(&ids[3]),
        "the second reference not pinned beside: {shown:?}"
    );
    command(&mut h, Cmd::TileImages);
    h.run();
    assert_eq!(h.state().shown_docs().len(), 4, "not every image tiled");
    assert_eq!(h.state().pane_rect(Pane::Layers), layers, "the panels put back as they start");
}

#[test]
fn an_image_made_as_a_reference_is_pinned_goes_beside_the_one_being_edited() {
    use crate::app::Pane;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    let editing = h.state().state().active_doc.unwrap();
    let place = h.state().pane_rect(Pane::Document(editing));
    open_reference_now(&mut h, "pinned");
    // The frame that pins it; then, before the next, an image made.
    h.step();
    image_of(&mut h, 200, 100);
    let made = *doc_ids(&h).last().unwrap();
    let reference = doc_ids(&h)[1];
    let (made_at, reference_at) =
        (h.state().pane_rect(Pane::Document(made)), h.state().pane_rect(Pane::Document(reference)));
    assert!(made_at.left() < place.center().x && made_at != reference_at, "with the reference: {made_at:?}");
}

#[test]
fn esc_during_a_drag_on_a_compared_image_gives_up_the_drag_not_the_comparing() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    put_on_clipboard(&mut h, pasted(40, 30, [1.0, 0.0, 0.0, 1.0]));
    command(&mut h, Cmd::Paste);
    h.key_press(egui::Key::Enter);
    h.run();
    command(&mut h, Cmd::BeforeAfter);
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Select);
    h.run();
    let v = h.state().state().active().unwrap().view;
    let ppp = h.ctx.pixels_per_point();
    let at = |x: f32, y: f32| v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp;
    h.hover_at(at(50.0, 50.0));
    h.run();
    h.drag_at(at(50.0, 50.0));
    h.run();
    h.hover_at(at(150.0, 120.0));
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    h.drop_at(at(150.0, 120.0));
    h.run();
    assert!(selected(&h).is_none(), "the drag went on");
    assert!(h.state().state().active().unwrap().compare.is_some(), "Esc ended the comparing");
}

#[test]
fn locked_views_follow_whichever_image_is_scrolled() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    image_of(&mut h, 400, 300);
    let [other, active] = doc_ids(&h)[..] else { panic!("two images") };
    command(&mut h, Cmd::TileImages);
    command(&mut h, Cmd::LockViews);
    // Two fingers over the image not active: it moves, and so does the active one.
    let v = h.state().state().doc(other).unwrap().view;
    h.hover_at(v.screen_rect.center());
    h.run();
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(-30.0, 10.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: egui::Modifiers::NONE,
    });
    h.run();
    h.run();
    assert_eq!(h.state().state().active_doc, Some(active));
    let (a, b) = (middle_of(&h, active), middle_of(&h, other));
    assert_ne!(b.0, middle_of_before(v), "the image scrolled did not move");
    assert!((a.0 - b.0).length() <= 1.0 && a.1 == b.1, "the active one did not follow: {a:?} {b:?}");
}

/// The point of its image a view shows in its middle.
fn middle_of_before(v: crate::doc::View) -> egui::Vec2 {
    v.to_canvas(v.viewport * 0.5)
}

#[test]
fn before_and_after_says_so_while_the_state_it_shows_is_drawn() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 256, 256);
    put_on_clipboard(&mut h, pasted(40, 30, [1.0, 0.0, 0.0, 1.0]));
    command(&mut h, Cmd::Paste);
    h.key_press(egui::Key::Enter);
    h.run();
    // The background threads held, so the state's first view cannot be done.
    let held = crate::background::testing::hold(Some(crate::background::pool()));
    h.state_mut().state_mut().queue.push(Cmd::BeforeAfter);
    h.step();
    // (Its projector made, not waiting for what it cannot do, as tests' otherwise do.)
    let d = h.state_mut().state_mut().active_mut().unwrap();
    d.compare.as_mut().expect("comparing").projector.wait = std::time::Duration::ZERO;
    // The frame that asks for its first view, which falls behind; then a while.
    h.step();
    std::thread::sleep(std::time::Duration::from_millis(200));
    h.step();
    h.step();
    assert!(h.query_by_label("Drawing…").is_some(), "the state being drawn did not say so");
    drop(held);
    let compared = |h: &Harness<'static, OpalApp>| {
        h.state().state().active().unwrap().compare.as_ref().and_then(|c| c.projector.behind_for())
    };
    for _ in 0..400 {
        if compared(&h).is_none() {
            break;
        }
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.run();
    assert!(h.query_by_label("Drawing…").is_none(), "still said once the state was drawn");
}

#[test]
fn an_image_opened_as_tile_all_is_asked_for_is_tiled_with_the_rest() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    image_of(&mut h, 400, 300);
    // In the same frame: an image made, and Tile All.
    new_image(&mut h, 200, 150, 72.0);
    h.state_mut().state_mut().queue.push(Cmd::TileImages);
    h.run();
    assert_eq!(h.state().shown_docs().len(), 3, "the image made was not tiled");
}

#[test]
fn the_trim_dialog_trims_by_a_corner_s_colour_from_the_sides_chosen_and_remembers_them() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    // A red block in the middle: 100 × 60 from (100, 70).
    put_on_clipboard(&mut h, pasted(100, 60, [1.0, 0.0, 0.0, 1.0]));
    command(&mut h, Cmd::Paste);
    h.key_press(egui::Key::Enter);
    h.run();
    command(&mut h, Cmd::Trim);
    assert!(h.state().state().dialog_open(), "no dialog");
    h.get_by_label("The top-left pixel's colour").click();
    h.run();
    h.get_by_label("Bottom").click();
    h.run();
    h.get_by_label("Trim").click();
    h.run();
    h.state_mut().state_mut().finish_edits();
    h.run();
    let d = h.state().state().active().unwrap();
    assert_eq!(d.doc().canvas.rect(), opal_core::geom::IRect::new(100, 70, 200, 200), "not trimmed as asked");
    assert_eq!(d.history.undo_label(), Some("Trim"));
    // Asked for again, it starts as it was left.
    command(&mut h, Cmd::Trim);
    let spec = h.state().state().trim.clone().expect("the dialog");
    assert_eq!((spec.by, spec.sides), (crate::image_ops::TrimBy::TopLeft, [true, false, true, true]));
    h.key_press(egui::Key::Escape);
    h.run();
}

#[test]
fn a_dialog_a_command_opens_at_the_end_of_a_frame_shows_without_waiting_for_input() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 40, 30);
    for (cmd, shows) in [(Cmd::FileInfo, "Caption"), (Cmd::SaveSelection, "Name")] {
        if cmd == Cmd::SaveSelection {
            select_rect(&mut h, [0.0, 0.0, 10.0, 10.0]);
        }
        command(&mut h, cmd);
        assert!(h.query_by_label(shows).is_some(), "{cmd:?}'s dialog not shown");
        h.key_press(egui::Key::Escape);
        h.run();
    }
}

#[test]
fn the_defringe_dialog_takes_a_width_and_remembers_it() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 300, 200);
    // Red, its outer pixels blue: a fringe to set right.
    let mut p = pasted(100, 60, [1.0, 0.0, 0.0, 1.0]);
    for (x, y) in (0..100).flat_map(|x| [(x, 0), (x, 59)]).chain((0..60).flat_map(|y| [(0, y), (99, y)])) {
        p.image.set_pixel(x, y, opal_core::tile::pixel_from_f32([0.0, 0.0, 1.0, 1.0]));
    }
    put_on_clipboard(&mut h, p);
    command(&mut h, Cmd::Paste);
    h.key_press(egui::Key::Enter);
    h.run();
    command(&mut h, Cmd::Defringe);
    type_into(&mut h, egui_kittest::kittest::by().label("Width"), "3");
    h.get_by_label("Defringe").click();
    h.run();
    h.state_mut().state_mut().finish_edits();
    h.run();
    assert_eq!(h.state().state().active().unwrap().history.undo_label(), Some("Defringe"));
    command(&mut h, Cmd::Defringe);
    assert_eq!(h.state().state().defringe, Some(3.0), "the width not remembered");
    h.key_press(egui::Key::Escape);
    h.run();
}

/// R pressed (`true`) or let go, no modifier held.
fn r_key(h: &mut Harness<'static, OpalApp>, pressed: bool) {
    let modifiers = egui::Modifiers::NONE;
    h.event(egui::Event::Key { key: egui::Key::R, physical_key: None, pressed, repeat: false, modifiers });
    h.run();
}

/// A drag on the view round its middle, from `from` to `to` degrees (clockwise from the right),
/// 150 points out, in steps, let go at its end.
fn drag_round(h: &mut Harness<'static, OpalApp>, from: f32, to: f32) {
    let middle = h.state().state().active().unwrap().view.screen_rect.center();
    let round = |deg: f32| middle + egui::Vec2::angled(deg.to_radians()) * 150.0;
    h.hover_at(round(from));
    h.run();
    h.drag_at(round(from));
    h.run();
    for k in 1..=4 {
        h.hover_at(round(from + (to - from) * k as f32 / 4.0));
        h.run();
    }
    h.drop_at(round(to));
    h.run();
}

#[test]
fn r_held_over_a_box_turns_the_view_and_leaves_the_box_where_it_was() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    // The crop box.
    h.key_press(egui::Key::C);
    h.run();
    let crop = h.state().state().active().unwrap().held_crop();
    r_key(&mut h, true);
    drag_round(&mut h, 0.0, 40.0);
    r_key(&mut h, false);
    let d = h.state().state().active().unwrap();
    assert!((d.view.angle() - 40.0).abs() < 1.0, "not turned: {}", d.view.angle());
    assert_eq!(d.held_crop(), crop, "the crop box moved");
    // A paste's box.
    command(&mut h, Cmd::ResetRotation);
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Move);
    put_on_clipboard(&mut h, pasted(50, 40, [1.0, 0.0, 0.0, 1.0]));
    command(&mut h, Cmd::Paste);
    let placed = h.state().state().active().unwrap().transform.as_ref().unwrap().current;
    r_key(&mut h, true);
    drag_round(&mut h, 0.0, 40.0);
    r_key(&mut h, false);
    let d = h.state().state().active().unwrap();
    assert!((d.view.angle() - 40.0).abs() < 1.0, "not turned with a box open: {}", d.view.angle());
    assert_eq!(d.transform.as_ref().unwrap().current, placed, "the box moved");
    // Esc part-way through such a turn: the turn given up, not the box; what is left of the
    // drag does nothing.
    let middle = h.state().state().active().unwrap().view.screen_rect.center();
    let round = |deg: f32| middle + egui::Vec2::angled(deg.to_radians()) * 150.0;
    r_key(&mut h, true);
    h.hover_at(round(0.0));
    h.run();
    h.drag_at(round(0.0));
    h.run();
    h.hover_at(round(20.0));
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    for deg in [30.0, 50.0] {
        h.hover_at(round(deg));
        h.run();
    }
    h.drop_at(round(50.0));
    h.run();
    r_key(&mut h, false);
    let d = h.state().state().active().unwrap();
    assert!((d.view.angle() - 40.0).abs() < 1.0, "the turn not given up: {}", d.view.angle());
    assert_eq!(d.transform.as_ref().map(|t| t.current), Some(placed), "Esc ended the box");
    h.key_press(egui::Key::Escape);
    h.run();
}

#[test]
fn r_or_ctrl_r_pressed_during_another_drag_leaves_it_going() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Select);
    h.run();
    let rulers = h.state().state().prefs.bool("canvas.rulers");
    let v = h.state().state().active().unwrap().view;
    let ppp = h.ctx.pixels_per_point();
    let at = |x: f32, y: f32| v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp;
    h.hover_at(at(50.0, 50.0));
    h.run();
    h.drag_at(at(50.0, 50.0));
    h.run();
    h.hover_at(at(100.0, 80.0));
    h.run();
    // Ctrl+R (the rulers), then R, part-way.
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::R);
    h.run();
    r_key(&mut h, true);
    h.hover_at(at(150.0, 120.0));
    h.run();
    h.drop_at(at(150.0, 120.0));
    h.run();
    r_key(&mut h, false);
    assert_eq!(h.state().state().active().unwrap().view.angle(), 0.0, "turned");
    assert_ne!(h.state().state().prefs.bool("canvas.rulers"), rulers, "Ctrl+R did nothing");
    assert!(matches!(selected(&h), Some(opal_core::mask::Extent::Within(_))), "the drag was given up");
    // R held, a tap (pressed and let go in one frame): the Select tool's click, which would
    // deselect, not taken.
    r_key(&mut h, true);
    click_image(&mut h, [300.0, 250.0], egui::Modifiers::NONE);
    r_key(&mut h, false);
    assert!(matches!(selected(&h), Some(opal_core::mask::Extent::Within(_))), "the tap deselected");
    assert_eq!(h.state().state().tool(), crate::tools::ToolId::Select, "R let go after a tap chose Rotate View");
    // Ctrl and R still held (Ctrl+R pressed a moment before) as a drag begins: not R alone.
    let ctrl = egui::Modifiers::COMMAND;
    h.event(egui::Event::ModifiersChanged(ctrl));
    h.event(egui::Event::Key { key: egui::Key::R, physical_key: None, pressed: true, repeat: false, modifiers: ctrl });
    h.run();
    h.hover_at(at(200.0, 150.0));
    h.run();
    h.drag_at(at(200.0, 150.0));
    h.run();
    for k in 1..=3 {
        h.hover_at(at(200.0 + 30.0 * k as f32, 150.0 + 20.0 * k as f32));
        h.run();
    }
    h.drop_at(at(290.0, 210.0));
    h.run();
    h.event(egui::Event::Key { key: egui::Key::R, physical_key: None, pressed: false, repeat: false, modifiers: ctrl });
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run();
    assert_eq!(h.state().state().active().unwrap().view.angle(), 0.0, "turned with Ctrl held");
}

#[test]
fn a_turn_dragged_is_given_up_by_esc_and_ends_with_its_button() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    put_on_clipboard(&mut h, pasted(40, 30, [1.0, 0.0, 0.0, 1.0]));
    command(&mut h, Cmd::Paste);
    h.key_press(egui::Key::Enter);
    h.run();
    command(&mut h, Cmd::BeforeAfter);
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::RotateView);
    h.run();
    // Esc part-way: the turn given up, Before and After going on.
    let middle = h.state().state().active().unwrap().view.screen_rect.center();
    let round = |deg: f32| middle + egui::Vec2::angled(deg.to_radians()) * 150.0;
    h.hover_at(round(0.0));
    h.run();
    h.drag_at(round(0.0));
    h.run();
    h.hover_at(round(30.0));
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    h.hover_at(round(40.0));
    h.run();
    h.drop_at(round(40.0));
    h.run();
    let d = h.state().state().active().unwrap();
    assert_eq!(d.view.angle(), 0.0, "the turn not given up");
    assert!(d.compare.is_some(), "Esc ended Before and After");
    // R let go before the button: the drag ends with the button; one under way later is not
    // turned by an R pressed in it.
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Hand);
    r_key(&mut h, true);
    h.hover_at(round(0.0));
    h.run();
    h.drag_at(round(0.0));
    h.run();
    h.hover_at(round(20.0));
    h.run();
    r_key(&mut h, false);
    h.drop_at(round(20.0));
    h.run();
    let turned = h.state().state().active().unwrap().view.angle();
    assert!(h.state().state().active().unwrap().drag.is_none(), "the turn outlived its button");
    // A turn given up with Esc, the button still down: the Hand tool takes nothing of it.
    let offset = h.state().state().active().unwrap().view.offset;
    r_key(&mut h, true);
    h.drag_at(round(0.0));
    h.run();
    h.hover_at(round(10.0));
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    r_key(&mut h, false);
    for deg in [30.0, 60.0] {
        h.hover_at(round(deg));
        h.run();
    }
    h.drop_at(round(60.0));
    h.run();
    let v = h.state().state().active().unwrap().view;
    assert_eq!((v.angle(), v.offset), (turned, offset), "the rest of the drag turned or scrolled the view");
    h.drag_at(round(60.0));
    h.run();
    h.hover_at(round(70.0));
    h.run();
    r_key(&mut h, true);
    h.hover_at(round(90.0));
    h.run();
    h.drop_at(round(90.0));
    h.run();
    r_key(&mut h, false);
    assert_eq!(h.state().state().active().unwrap().view.angle(), turned, "turned by an R pressed part-way");
}

#[test]
fn r_held_long_or_with_another_key_chooses_nothing_and_shift_steps_wrap_round() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Select);
    h.run();
    // Held past a tap.
    r_key(&mut h, true);
    std::thread::sleep(std::time::Duration::from_millis(600));
    r_key(&mut h, false);
    assert_eq!(h.state().state().tool(), crate::tools::ToolId::Select, "a long hold chose the tool");
    // V pressed while R is held: the Move tool, which stays.
    r_key(&mut h, true);
    h.key_press(egui::Key::V);
    h.run();
    r_key(&mut h, false);
    assert_eq!(h.state().state().tool(), crate::tools::ToolId::Move, "R let go after V chose Rotate View");
    // Steps of 25°: from 175°, 20° more with Shift is -175°, a multiple, not -160°.
    {
        let st = h.state_mut().state_mut();
        st.tool_settings
            .get_mut(&crate::tools::ToolId::RotateView)
            .unwrap()
            .set("rotate_view.step", crate::settings::Value::Float(25.0));
        st.active_mut().unwrap().view.turn_to(175.0);
        st.set_tool(crate::tools::ToolId::RotateView);
    }
    h.run();
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::SHIFT));
    drag_round(&mut h, 0.0, 20.0);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    h.run();
    assert_eq!(h.state().state().active().unwrap().view.angle(), -175.0);
    // An angle typed past half a turn goes round.
    type_into(&mut h, egui_kittest::kittest::by().label("Angle"), "270");
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(h.state().state().active().unwrap().view.angle(), -90.0);
    // And past a whole turn.
    type_into(&mut h, egui_kittest::kittest::by().label("Angle"), "450");
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(h.state().state().active().unwrap().view.angle(), 90.0);
}

#[test]
fn the_status_bar_s_angle_is_dragged_through_straight() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    command(&mut h, Cmd::RotateViewRight);
    let field = h
        .query_all(
            egui_kittest::kittest::by().predicate(|n| n.numeric_value().is_some_and(|v| (v - 15.0).abs() < 1e-6)),
        )
        .map(|n| n.rect())
        .find(|r| r.top() > 800.0)
        .expect("the status bar's angle");
    let at = field.center();
    h.hover_at(at);
    h.run();
    h.drag_at(at);
    h.run();
    // Half a degree a point: 60 points left is 30° less.
    for k in 1..=6 {
        h.hover_at(at - egui::vec2(10.0 * k as f32, 0.0));
        h.run();
    }
    h.drop_at(at - egui::vec2(60.0, 0.0));
    h.run();
    let angle = h.state().state().active().unwrap().view.angle();
    assert!((angle + 15.0).abs() < 1.0, "stopped at {angle}");
    // Typed past half a turn there: round, too.
    h.query_all(
        egui_kittest::kittest::by()
            .predicate(move |n| n.numeric_value().is_some_and(|v| (v - f64::from(angle)).abs() < 1e-3)),
    )
    .find(|n| n.rect().top() > 800.0)
    .expect("the status bar's angle")
    .click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get(focused()).type_text("270");
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(h.state().state().active().unwrap().view.angle(), -90.0);
    // Past a whole turn: round again.
    h.query_all(egui_kittest::kittest::by().predicate(|n| n.numeric_value().is_some_and(|v| (v + 90.0).abs() < 1e-3)))
        .find(|n| n.rect().top() > 800.0)
        .expect("the status bar's angle")
        .click();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get(focused()).type_text("450");
    h.run();
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(h.state().state().active().unwrap().view.angle(), 90.0);
}

#[test]
fn a_paste_is_centred_on_what_a_turned_view_shows() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 4000, 3000);
    // At full size, (1500, 1200) in the view's middle, a quarter turn round: all it shows
    // the canvas.
    {
        let v = &mut h.state_mut().state_mut().active_mut().unwrap().view;
        v.zoom = 1.0;
        v.offset = v.viewport * 0.5 - egui::vec2(1500.0, 1200.0);
        v.turn_to(90.0);
    }
    h.run();
    put_on_clipboard(&mut h, pasted(50, 40, [1.0, 0.0, 0.0, 1.0]));
    command(&mut h, Cmd::Paste);
    let t = h.state().state().active().unwrap().transform.as_ref().unwrap().current;
    assert_eq!((t.e, t.f), (1475.0, 1180.0), "not centred on what is shown");
    h.key_press(egui::Key::Escape);
    h.run();
    // Turned 45°, the view's middle off the canvas's corner: what it shows of the canvas is a
    // corner's triangle, which the paste goes on.
    {
        let v = &mut h.state_mut().state_mut().active_mut().unwrap().view;
        v.turn_to(0.0);
        v.offset = v.viewport * 0.5 - egui::vec2(-200.0, -200.0);
        v.turn_to(45.0);
    }
    h.run();
    command(&mut h, Cmd::Paste);
    let d = h.state().state().active().unwrap();
    let t = d.transform.as_ref().unwrap().current;
    let middle = d.view.to_screen(egui::vec2(t.e as f32 + 25.0, t.f as f32 + 20.0));
    assert!(
        egui::Rect::from_min_size(egui::Pos2::ZERO, d.view.viewport).contains(middle.to_pos2()),
        "pasted out of view: {t:?}"
    );
    assert!(t.e >= 0.0 && t.f >= 0.0, "pasted off the canvas: {t:?}");
    h.key_press(egui::Key::Escape);
    h.run();
}

#[test]
fn match_views_asked_for_with_an_image_behind_a_tab_waits_until_it_is_shown() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    image_of(&mut h, 400, 300);
    let [other, active] = doc_ids(&h)[..] else { panic!("two images") };
    h.state_mut().state_mut().queue.push(Cmd::TileImages);
    h.run();
    // A third, a tab in front of `active`, which is then zoomed in; `other` not.
    image_of(&mut h, 400, 300);
    h.run();
    assert!(!h.state().state().shown.contains(&active), "the third not in front of it");
    h.state_mut().state_mut().doc_mut(active).unwrap().view.zoom *= 2.0;
    // Shown and matched at once, as a script's call naming it does (between frames: the
    // image shown in the next one's panes, after its views are looked at).
    let st = h.state_mut().state_mut();
    st.show_doc(active);
    st.match_views = true;
    h.run();
    h.run();
    let (a, b) = (middle_of(&h, active), middle_of(&h, other));
    assert!(a.1 == b.1 && (a.0 - b.0).length() <= 1.0, "not matched: {a:?} {b:?}");
}

#[test]
fn the_measure_tool_measures_moves_what_it_measured_and_draws_a_protractor_s_arm() {
    use crate::tools::ToolId;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    h.state_mut().state_mut().set_tool(ToolId::Measure);
    h.run();
    let (none, shift, alt) = (egui::Modifiers::NONE, egui::Modifiers::SHIFT, egui::Modifiers::ALT);
    let measured = |h: &Harness<'static, OpalApp>| h.state().state().active().unwrap().measured();
    let ends = |h: &Harness<'static, OpalApp>| measured(h).map(|m| (m.start, m.end));
    // Measured between whole pixels' corners.
    drag_image(&mut h, &[[100.2, 199.7], [200.0, 150.0], [299.8, 100.3]], none);
    assert_eq!(ends(&h), Some(([100.0, 200.0], [300.0, 100.0])));
    let m = measured(&h).unwrap();
    assert!((m.angle() - (0.5_f64).atan().to_degrees()).abs() < 1e-9 && m.arm.is_none());
    render(&mut h, "measure");
    // Its end dragged; then the line, all of it.
    drag_image(&mut h, &[[300.0, 100.0], [300.0, 130.0], [300.0, 150.0]], none);
    assert_eq!(ends(&h), Some(([100.0, 200.0], [300.0, 150.0])));
    drag_image(&mut h, &[[200.0, 175.0], [205.0, 175.0], [210.0, 170.0]], none);
    assert_eq!(ends(&h), Some(([110.0, 195.0], [310.0, 145.0])));
    // A Ctrl+drag is the layer picker's: nothing measured.
    let ctrled = measured(&h);
    drag_image(&mut h, &[[20.0, 20.0], [60.0, 40.0], [90.0, 60.0]], egui::Modifiers::COMMAND);
    assert_eq!(measured(&h), ctrled, "measured with Ctrl held");
    // Measured anew with Shift: along a multiple of 45°.
    drag_image(&mut h, &[[50.0, 50.0], [100.0, 55.0], [150.0, 58.0]], shift);
    assert_eq!(ends(&h), Some(([50.0, 50.0], [150.0, 50.0])));
    // Alt+drag from its start: a protractor's second arm, a quarter turn from the line.
    drag_image(&mut h, &[[50.0, 50.0], [50.0, 100.0], [50.0, 150.0]], alt);
    let m = measured(&h).unwrap();
    assert_eq!((m.arm, m.between()), (Some([50.0, 150.0]), Some(90.0)));
    render(&mut h, "measure-protractor");
    // A click measures nothing: what was measured stays; so too an end dragged onto the other.
    // Esc part-way gives a drag up.
    click_image(&mut h, [300.0, 250.0], none);
    assert_eq!(measured(&h), Some(m));
    drag_image(&mut h, &[[150.0, 50.0], [100.0, 50.0], [50.0, 50.0]], none);
    assert_eq!(measured(&h), Some(m));
    let v = h.state().state().active().unwrap().view;
    let ppp = h.ctx.pixels_per_point();
    let at = |x: f32, y: f32| v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp;
    h.hover_at(at(150.0, 50.0));
    h.run();
    h.drag_at(at(150.0, 50.0));
    h.run();
    h.hover_at(at(250.0, 90.0));
    h.run();
    assert_ne!(measured(&h), Some(m), "the end did not follow");
    h.key_press(egui::Key::Escape);
    h.run();
    h.drop_at(at(250.0, 90.0));
    h.run();
    assert_eq!(measured(&h), Some(m), "not given up");
    // Space pressed part-way makes the tool the hand: likewise.
    h.hover_at(at(150.0, 50.0));
    h.run();
    h.drag_at(at(150.0, 50.0));
    h.run();
    h.hover_at(at(250.0, 90.0));
    h.run();
    let space = |pressed| egui::Event::Key {
        key: egui::Key::Space,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: none,
    };
    h.event(space(true));
    h.run();
    assert!(h.state().state().active().unwrap().drag.is_none() && measured(&h) == Some(m), "not given up for Space");
    h.drop_at(at(250.0, 90.0));
    h.run();
    h.event(space(false));
    h.run();
    assert_eq!(measured(&h), Some(m));
    // A length and an angle typed: the end moves, along the line, then round its start.
    type_into(&mut h, egui_kittest::kittest::by().label("Length"), "40");
    h.key_press(egui::Key::Enter);
    h.run();
    assert_eq!(ends(&h), Some(([50.0, 50.0], [90.0, 50.0])));
    type_into(&mut h, egui_kittest::kittest::by().label("Angle"), "90");
    h.key_press(egui::Key::Enter);
    h.run();
    let m = measured(&h).unwrap();
    assert!((m.end[0] - 50.0).abs() < 1e-9 && (m.end[1] - 10.0).abs() < 1e-9, "{m:?}");
    // Esc with a menu open closes it, and leaves what is measured.
    h.get_by_label("Units").click();
    h.run();
    assert!(egui::Popup::is_any_open(&h.ctx), "the menu not open");
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(measured(&h).is_some(), "Esc for the menu removed the measure");
    assert!(!egui::Popup::is_any_open(&h.ctx), "the menu left open");
    // The end typed onto the start: a line of no length, refused (nothing to divide by).
    let before = measured(&h);
    let start = measured(&h).unwrap().start;
    for (k, v) in start.iter().enumerate() {
        h.query_all(egui_kittest::kittest::by().label("End").predicate(|n| n.numeric_value().is_some()))
            .nth(k)
            .expect("the end's field")
            .click();
        h.run();
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        h.get(focused()).type_text(&v.to_string());
        h.run();
        h.key_press(egui::Key::Enter);
        h.run();
    }
    let m = measured(&h).unwrap();
    assert!(m.measures(), "a line of no length kept: {m:?}");
    assert_eq!(m.start, before.unwrap().start);
    // Another tool: not drawn, but kept. Esc with the tool: gone.
    h.state_mut().state_mut().set_tool(ToolId::Select);
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    assert!(measured(&h).is_some(), "another tool's Esc removed it");
    h.state_mut().state_mut().set_tool(ToolId::Measure);
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    assert_eq!(measured(&h), None);
}

#[test]
fn the_color_sampler_tool_pins_points_whose_colour_the_info_panel_shows() {
    use crate::tools::ToolId;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    h.state_mut().state_mut().set_tool(ToolId::ColorSampler);
    h.run();
    h.run();
    let none = egui::Modifiers::NONE;
    let pixels = |h: &Harness<'static, OpalApp>| h.state().state().active().unwrap().sampler_pixels();
    // A click pins one, which the Info panel (brought to the front) shows.
    click_image(&mut h, [50.5, 60.5], none);
    assert_eq!(pixels(&h), vec![[50, 60]]);
    h.run();
    assert!(h.query_by_label("#1").is_some(), "not in the Info panel");
    assert!(h.query_all_by_label_contains("Red 255").next().is_some(), "its colour not shown");
    // Taken off its middle and let go: where it was; dragged so, it keeps where it was taken.
    let v = h.state().state().active().unwrap().view;
    let ppp = h.ctx.pixels_per_point();
    let at = |x: f32, y: f32| v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp;
    h.hover_at(at(55.5, 60.5));
    h.run();
    h.drag_at(at(55.5, 60.5));
    h.run();
    h.drop_at(at(55.5, 60.5));
    h.run();
    assert_eq!(pixels(&h), vec![[50, 60]], "jumped to the pointer");
    drag_image(&mut h, &[[55.5, 60.5], [65.0, 60.5], [75.5, 60.5]], none);
    assert_eq!(pixels(&h), vec![[70, 60]]);
    drag_image(&mut h, &[[70.5, 60.5], [60.0, 60.0], [50.5, 60.5]], none);
    // Dragged, it moves; Esc part-way gives the drag up.
    drag_image(&mut h, &[[50.5, 60.5], [90.0, 70.0], [120.5, 80.5]], none);
    assert_eq!(pixels(&h), vec![[120, 80]]);
    let v = h.state().state().active().unwrap().view;
    let ppp = h.ctx.pixels_per_point();
    let at = |x: f32, y: f32| v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp;
    h.hover_at(at(120.5, 80.5));
    h.run();
    h.drag_at(at(120.5, 80.5));
    h.run();
    h.hover_at(at(200.0, 100.0));
    h.run();
    assert_eq!(pixels(&h), vec![[200, 100]]);
    h.key_press(egui::Key::Escape);
    h.run();
    h.drop_at(at(200.0, 100.0));
    h.run();
    assert_eq!(pixels(&h), vec![[120, 80]], "not given up");
    // Ctrl+click picks a layer, as with every tool: no sampler.
    click_image(&mut h, [200.5, 150.5], egui::Modifiers::COMMAND);
    assert_eq!(pixels(&h), vec![[120, 80]], "pinned with Ctrl held");
    // Off the canvas: a click places none, and a drag keeps one on it.
    click_image(&mut h, [-20.5, 50.5], none);
    assert_eq!(pixels(&h), vec![[120, 80]], "placed off the canvas");
    drag_image(&mut h, &[[120.5, 80.5], [20.0, 80.0], [-40.0, 80.5]], none);
    assert_eq!(pixels(&h), vec![[0, 80]], "dragged off the canvas");
    drag_image(&mut h, &[[0.5, 80.5], [60.0, 80.0], [120.5, 80.5]], none);
    assert_eq!(pixels(&h), vec![[120, 80]]);
    // An edit in progress changing it: shown as it was, then as it is.
    {
        let d = h.state_mut().state_mut().active_mut().unwrap();
        let bg = d.doc().layers[0].id;
        d.edit_pending("Hide", |doc| doc.layer_mut(bg).unwrap().visible = false);
    }
    // (The panel keeps what it read a moment while the image changes: see `color_sampler::FRESH`.)
    std::thread::sleep(crate::color_sampler::FRESH);
    h.run();
    assert!(h.query_all_by_label_contains("Red 255 → 0").next().is_some(), "before and after not shown");
    render(&mut h, "color-samplers");
    h.state_mut().state_mut().active_mut().unwrap().discard_pending("Hide");
    h.run();
    // Ten at most: the eleventh is refused, saying so.
    for k in 1..10 {
        click_image(&mut h, [20.5 + 30.0 * k as f32, 200.5], none);
    }
    assert_eq!(pixels(&h).len(), 10);
    click_image(&mut h, [20.5, 250.5], none);
    assert_eq!(pixels(&h).len(), 10);
    let said = h.state().state().notice.as_ref().map(|n| n.0.clone());
    assert_eq!(said.as_deref(), Some(crate::color_sampler::FULL));
    // Alt+click removes one; Clear Color Samplers, all.
    click_image(&mut h, [120.5, 80.5], egui::Modifiers::ALT);
    assert_eq!(pixels(&h).len(), 9);
    assert!(!pixels(&h).contains(&[120, 80]));
    // The Info panel's button removes one too.
    h.run();
    let first = pixels(&h)[0];
    h.query_all_by_label(&crate::icons::CLOSE.to_string())
        .filter(|n| n.rect().left() > 1000.0 && n.rect().top() > 400.0)
        .min_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .expect("the first sampler's remove button")
        .click();
    h.run();
    assert_eq!(pixels(&h).len(), 8);
    assert!(!pixels(&h).contains(&first), "not the first removed");
    command(&mut h, Cmd::ClearColorSamplers);
    assert!(pixels(&h).is_empty());
}

#[test]
fn the_pointer_s_place_and_colour_are_the_image_s_it_is_over() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 200, 100);
    image_of(&mut h, 200, 100);
    let [first, second] = doc_ids(&h)[..] else { panic!("two images") };
    // The active one's canvas moved, so that its pixels are counted otherwise.
    h.state_mut()
        .state_mut()
        .doc_mut(second)
        .unwrap()
        .apply("Move canvas", |doc, _| {
            doc.canvas.x = 100;
            Ok::<(), String>(())
        })
        .unwrap();
    command(&mut h, Cmd::TileImages);
    h.run();
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::ColorSampler);
    h.run();
    assert_eq!(h.state().state().active_doc, Some(second));
    let v = h.state().state().doc(first).unwrap().view;
    let at = v.screen_rect.min + v.to_screen(egui::vec2(10.5, 20.5)) / h.ctx.pixels_per_point();
    h.hover_at(at);
    h.run();
    h.run();
    let title = h.state().state().doc(first).unwrap().title.clone();
    assert!(
        h.query_by_label(&format!("10, 20 in {title}")).is_some(),
        "the Info panel's pointer not the image's it is over"
    );
    assert!(h.query_by_label("10, 20").is_some(), "the status bar's pointer not the image's it is over");
}

/// The AI Object tool: a click selects what its model finds there (on a thread of its own, so
/// frames pass meanwhile: stepped one by one, as the tool settings may show a spinner), Alt+click
/// marks what is not part of it, a drag draws a box round it, the tool settings say how to end
/// it, Enter ends it, and another tool ends it too.
#[test]
fn the_ai_object_tool_selects_what_is_clicked_and_shows_what_is_pointed_at() {
    use crate::tools::ToolId;
    let _gpu = gpu_lock();
    let mut h = harness();
    let dir = tempfile::tempdir().unwrap();
    h.state_mut().state_mut().ai = crate::ai::Ai::new(dir.path().to_path_buf());
    crate::object_tool::tests::keep_fixtures(h.state().state());
    image_of(&mut h, 400, 300);
    h.state_mut().state_mut().set_tool(ToolId::Object);
    h.run();
    let screen = |h: &Harness<'static, OpalApp>, [x, y]: [f32; 2]| {
        let v = h.state().state().active().unwrap().view;
        v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / h.ctx.pixels_per_point()
    };
    let click = |h: &mut Harness<'static, OpalApp>, at: [f32; 2], held: egui::Modifiers| {
        let p = screen(h, at);
        h.event(egui::Event::ModifiersChanged(held));
        h.hover_at(p);
        h.step();
        for pressed in [true, false] {
            let e =
                egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: held };
            h.input_mut().events.push(e);
        }
        h.step();
        h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
        h.step();
    };
    let pointing = |h: &Harness<'static, OpalApp>| h.state().state().active().unwrap().pointing.clone();
    let until_found = |h: &mut Harness<'static, OpalApp>| {
        for _ in 0..1000 {
            h.step();
            if pointing(h).is_some_and(|p| p.asked == p.serial && !p.finding()) {
                h.step();
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("never found");
    };
    let steps = |h: &Harness<'static, OpalApp>| {
        let d = h.state().state().active().unwrap().pixel_selection().cloned();
        d.map_or(0, |s| s.steps().len())
    };
    click(&mut h, [200.0, 150.0], egui::Modifiers::NONE);
    until_found(&mut h);
    assert_eq!(steps(&h), 1, "nothing selected");
    assert!(h.query_by_label_contains("Enter or Esc ends this object").is_some(), "the tool settings say nothing");
    click(&mut h, [20.0, 20.0], egui::Modifiers::ALT);
    until_found(&mut h);
    let p = pointing(&h).expect("pointing ended");
    assert_eq!(p.points.iter().map(|&(_, inside)| inside).collect::<Vec<_>>(), [true, false]);
    // A box dragged round it.
    let (from, to) = (screen(&h, [50.0, 40.0]), screen(&h, [350.0, 260.0]));
    h.hover_at(from);
    h.step();
    h.drag_at(from);
    h.step();
    for p in [screen(&h, [200.0, 150.0]), to] {
        h.hover_at(p);
        h.step();
    }
    h.drop_at(to);
    h.step();
    until_found(&mut h);
    let f = pointing(&h).unwrap().frame.expect("no box");
    assert!((f[0] - 50.0).abs() < 1.0 && (f[3] - 260.0).abs() < 1.0, "{f:?}");
    assert_eq!(steps(&h), 1, "the box began another object");
    // A drag too short for a box (a hand's shake) is a click where it began.
    let (a, b) = (screen(&h, [120.0, 100.0]), screen(&h, [120.0, 100.0]) + egui::vec2(8.0, 3.0));
    h.hover_at(a);
    h.step();
    h.drag_at(a);
    h.step();
    h.hover_at(b);
    h.step();
    h.drop_at(b);
    h.step();
    until_found(&mut h);
    let p = pointing(&h).unwrap();
    assert_eq!((p.points.len(), p.frame), (3, Some(f)), "a shaky click taken for a box");
    // Esc while a box is dragged gives the box up, the object kept.
    let (from, to) = (screen(&h, [60.0, 60.0]), screen(&h, [300.0, 250.0]));
    h.hover_at(from);
    h.step();
    h.drag_at(from);
    h.step();
    h.hover_at(to);
    h.step();
    h.key_press(egui::Key::Escape);
    h.step();
    h.drop_at(to);
    h.step();
    h.step();
    let p = pointing(&h).expect("Esc ended the object, not the box");
    assert_eq!(p.frame, Some(f), "the box given up was used");
    h.run();
    render(&mut h, "ai-object");
    h.key_press(egui::Key::Enter);
    h.run();
    assert!(pointing(&h).is_none(), "Enter did not end it");
    assert_eq!(steps(&h), 1, "what it selected went with it");
    // Shift begins another, added; another tool ends it.
    click(&mut h, [200.0, 150.0], egui::Modifiers::SHIFT);
    until_found(&mut h);
    assert_eq!(steps(&h), 2, "Shift did not add another");
    h.state_mut().state_mut().set_tool(ToolId::Select);
    h.run();
    assert!(pointing(&h).is_none(), "still pointing with another tool");
}

/// A notice too long for the status bar is shown whole above it, and closed; the notices
/// given are listed behind a button.
#[test]
fn a_long_notice_is_shown_whole_and_notices_are_listed() {
    use egui_kittest::kittest::by;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    let long = "This notice is far too long for the status bar to show it all at once, so the editor shows it whole above the bar, wrapped, where it can be read before it fades away, and closed.";
    h.state_mut().state_mut().notify("A short one.");
    h.state_mut().state_mut().notify(long);
    h.run();
    // (The status bar's text, cut short, is the whole of it too, to be read out.)
    let whole = format!("{}  {long}", crate::icons::INFO);
    assert_eq!(h.query_all(by().label(&whole)).count(), 2, "not shown whole");
    render(&mut h, "notice-whole");
    // Faded: gone from above the bar too.
    h.state_mut().state_mut().notice = None;
    h.run();
    assert_eq!(h.query_all(by().label(&whole)).count(), 0, "left above the bar");
    // The list: both, newest first.
    h.get_by_label("Recent notices").click();
    h.run();
    assert!(h.query(by().label(long)).is_some() && h.query(by().label("A short one.")).is_some(), "not listed");
    render(&mut h, "notices-list");
}

/// A model downloaded from its offer is watched in a window of its own, which says once it is
/// ready, and is closed.
#[test]
fn a_model_downloading_from_its_offer_is_watched_till_it_is_ready() {
    use egui_kittest::kittest::by;
    let _gpu = gpu_lock();
    let mut h = harness();
    let dir = tempfile::tempdir().unwrap();
    let st = h.state_mut().state_mut();
    st.ai = crate::ai::Ai::new(dir.path().to_path_buf());
    crate::ai::tests::serve(st, None);
    // What a download before left: not counted as coming in this one.
    let model = st.model_for(opal_ai::catalog::Task::Subject);
    st.ai.store.make(model).unwrap();
    std::fs::write(opal_ai::fetch::part_of(&st.ai.store.path(&model.files[0])), vec![0u8; 100]).unwrap();
    image_of(&mut h, 400, 300);
    h.state_mut().state_mut().queue.push(Cmd::SelectSubject);
    h.run();
    h.get_by_label("Download").click();
    h.step();
    assert_eq!(h.state().state().ai.watching.as_ref().map(|w| w.from), Some(100), "not watched as gone on with");
    for _ in 0..600 {
        h.step();
        let st = h.state().state();
        if st.ai.download.is_none() && st.ai.store.has(st.model_for(opal_ai::catalog::Task::Subject)) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    h.step();
    assert!(h.query(by().label_contains("is downloaded and ready")).is_some(), "not said");
    h.get_by_label("OK").click();
    h.step();
    assert!(h.state().state().ai.watching.is_none(), "not closed");
}

/// The Magic Wand: U chooses it; a click selects what is like the pixel clicked, Shift+click
/// adds to it, and a click while a box is open says why it does nothing.
#[test]
fn the_magic_wand_selects_what_is_like_the_pixel_clicked() {
    use crate::tools::ToolId;
    use opal_core::mask::FULL;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    // White, a black square from (100, 100) to (200, 200), and a grey one apart from it.
    let px: Vec<_> = (0..400 * 300)
        .map(|i| {
            let (x, y) = (i % 400, i / 400);
            let c = match (
                (100..200).contains(&x) && (100..200).contains(&y),
                (300..350).contains(&x) && (50..100).contains(&y),
            ) {
                (true, _) => 0.0,
                (_, true) => 0.2,
                _ => 1.0,
            };
            opal_core::tile::pixel_from_f32([c, c, c, 1.0])
        })
        .collect();
    let raster = opal_core::raster::RasterImage::from_pixels(400, 300, &px);
    let d = h.state_mut().state_mut().active_mut().unwrap();
    let layer = d.active_layer().unwrap();
    let _ = d.apply("Picture", |doc, ids| {
        *doc.layer_mut(layer).unwrap() =
            opal_core::document::Layer::new_raster(layer, ids.object(), "Background", raster);
        Ok::<(), ()>(())
    });
    h.run();
    h.key_press(egui::Key::U);
    h.run();
    assert_eq!(h.state().state().tool(), ToolId::Wand);
    let level = |h: &Harness<'static, OpalApp>, x: i64, y: i64| {
        h.state().state().active().unwrap().pixel_selection().map_or(0, |s| s.mask().level_at(x, y))
    };
    let finish = |h: &mut Harness<'static, OpalApp>| {
        h.state_mut().state_mut().finish_edits();
        h.run();
    };
    click_image(&mut h, [150.0, 150.0], egui::Modifiers::NONE);
    finish(&mut h);
    assert_eq!([level(&h, 150, 150), level(&h, 50, 50), level(&h, 320, 70)], [FULL, 0, 0]);
    click_image(&mut h, [320.0, 70.0], egui::Modifiers::SHIFT);
    finish(&mut h);
    assert_eq!([level(&h, 150, 150), level(&h, 320, 70), level(&h, 50, 50)], [FULL, FULL, 0]);
    render(&mut h, "wand");
    // A box open (a paste's): the click is the box's, and the status bar says so.
    put_on_clipboard(&mut h, pasted(20, 20, [1.0, 0.0, 0.0, 1.0]));
    h.event(egui::Event::Paste(String::new()));
    h.run();
    h.state_mut().state_mut().set_tool(ToolId::Wand);
    h.run();
    click_image(&mut h, [30.0, 30.0], egui::Modifiers::NONE);
    let notice = h.state().state().notice.as_ref().map(|(n, _)| n.clone()).unwrap_or_default();
    assert!(notice.contains("A box is open"), "{notice}");
    // A drag is the box's (it moves it): nothing said.
    h.state_mut().state_mut().notice = None;
    drag_image(&mut h, &[[200.0, 150.0], [210.0, 155.0], [220.0, 160.0]], egui::Modifiers::NONE);
    assert!(h.state().state().notice.is_none(), "{:?}", h.state().state().notice);
}

/// The Brush: B chooses it, a drag paints the primary color as one history state, Esc gives a
/// stroke up, Shift+click paints a straight line from where the last ended, Alt+click picks a
/// color; [ and ] size its tip; D and X reset and swap the colors; a swatch opens the picker.
/// The Fill tool fills what is like the pixel clicked.
#[test]
fn the_brush_paints_and_the_fill_tool_fills() {
    use crate::tools::ToolId;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    h.key_press(egui::Key::B);
    h.run();
    assert_eq!(h.state().state().tool(), ToolId::Brush);
    let shows = |h: &Harness<'static, OpalApp>, x: i64, y: i64| {
        let d = h.state().state().active().unwrap();
        let px = opal_core::composite::flatten(&d.doc().layers, &opal_core::geom::IRect::new(x, y, x + 1, y + 1));
        opal_core::tile::pixel_to_f32(px[0])
    };
    let states = |h: &Harness<'static, OpalApp>| h.state().state().active().unwrap().history.nodes().count();
    let before = states(&h);
    drag_image(&mut h, &[[50.0, 50.0], [150.0, 50.0], [250.0, 50.0]], egui::Modifiers::NONE);
    assert!(shows(&h, 150, 50)[0] < 0.01, "not painted black");
    assert_eq!(states(&h), before + 1, "not one state");
    // Esc while painting: given up.
    let (v, ppp) = (h.state().state().active().unwrap().view, h.ctx.pixels_per_point());
    let at = |x: f32, y: f32| v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp;
    h.hover_at(at(50.0, 200.0));
    h.run();
    h.drag_at(at(50.0, 200.0));
    h.run();
    h.hover_at(at(200.0, 200.0));
    h.run();
    h.key_press(egui::Key::Escape);
    h.run();
    h.drop_at(at(200.0, 200.0));
    h.run();
    assert!(shows(&h, 120, 200)[0] > 0.99, "a stroke given up was kept");
    assert_eq!(states(&h), before + 1);
    // Shift+click: a straight line from where the last ended (250, 50).
    click_image(&mut h, [250.0, 150.0], egui::Modifiers::SHIFT);
    assert!(shows(&h, 250, 100)[0] < 0.01, "no line drawn");
    // [ and ] size the tip.
    let size = |h: &Harness<'static, OpalApp>| h.state().state().tool_settings(ToolId::Brush).f64("brush.size");
    let was = size(&h);
    h.key_press(egui::Key::CloseBracket);
    h.run();
    assert!(size(&h) > was);
    // (A pixel at least each time: small tips are not stuck.)
    h.state_mut()
        .state_mut()
        .tool_settings
        .get_mut(&ToolId::Brush)
        .unwrap()
        .set("brush.size", crate::settings::Value::Float(2.0));
    h.key_press(egui::Key::OpenBracket);
    h.run();
    assert_eq!(size(&h), 1.0);
    h.key_press(egui::Key::CloseBracket);
    h.run();
    assert_eq!(size(&h), 2.0);
    h.state_mut()
        .state_mut()
        .tool_settings
        .get_mut(&ToolId::Brush)
        .unwrap()
        .set("brush.size", crate::settings::Value::Float(was));
    // X swaps the colors, D puts them back; Alt+click picks the color shown.
    h.key_press(egui::Key::X);
    h.run();
    assert_eq!(h.state().state().colors[0], [1.0, 1.0, 1.0, 1.0]);
    h.key_press(egui::Key::D);
    h.run();
    assert_eq!(h.state().state().colors[0], [0.0, 0.0, 0.0, 1.0]);
    click_image(&mut h, [350.0, 250.0], egui::Modifiers::ALT);
    assert_eq!(h.state().state().colors[0], [1.0, 1.0, 1.0, 1.0], "the white not picked");
    h.key_press(egui::Key::D);
    h.run();
    // A swatch opens the picker, its parts named.
    // (In the Tools group, and in the Brush's settings.)
    h.get_all_by_label("Secondary color").next().expect("a swatch").click();
    h.run();
    assert!(h.query_by_label("Hue").is_some() && h.query_by_label("Hex").is_some(), "no picker");
    render(&mut h, "brush");
    // Hex typed in: what is typed stays until it is a color.
    h.get_by_label("Hex").focus();
    h.run();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get(focused()).type_text("00F");
    h.run();
    let hex = |h: &Harness<'static, OpalApp>| h.get_by_label("Hex").value().unwrap_or_default();
    assert_eq!(hex(&h), "00F", "the text typed thrown away");
    h.get(focused()).type_text("F00");
    h.run();
    assert_eq!(h.state().state().colors[1], [0.0, 1.0, 0.0, 1.0]);
    // Changed elsewhere (a script, X, D, a pick): the picker follows.
    h.state_mut().state_mut().colors[1] = [0.0, 0.0, 1.0, 1.0];
    h.run();
    assert_eq!(hex(&h), "0000FF");
    let hsv = h.state().state().picker_hsv;
    assert!((hsv[0] - 2.0 / 3.0).abs() < 1e-3 && hsv[1] == 1.0 && hsv[2] == 1.0, "{hsv:?}");
    h.state_mut().state_mut().picking = None;
    h.run();
    // The Fill tool: the white joined to the pixel clicked, filled black.
    h.key_press(egui::Key::G);
    h.run();
    click_image(&mut h, [350.0, 250.0], egui::Modifiers::NONE);
    h.state_mut().state_mut().finish_edits();
    h.run();
    assert!(shows(&h, 350, 250)[0] < 0.01, "not filled");
}

// ---- Snapping: sticky, everywhere something snaps -------------------------------------

/// Adds a layer of opaque red over `[x0, y0, x1, y1]` (document pixels) at the top of the
/// active image, selected.
fn add_block(h: &mut Harness<'static, OpalApp>, [x0, y0, x1, y1]: [i64; 4]) -> opal_core::document::LayerId {
    let d = h.state_mut().state_mut().active_mut().unwrap();
    let mut img = opal_core::raster::RasterImage::new();
    for y in y0..y1 {
        for x in x0..x1 {
            img.set_pixel(x, y, opal_core::tile::pixel_from_f32([1.0, 0.0, 0.0, 1.0]));
        }
    }
    let mut added = None;
    d.apply("Add", |doc, ids| {
        let l = opal_core::document::Layer::new_raster(ids.layer(), ids.object(), "block", img);
        added = Some(l.id);
        let index = doc.layers.len();
        doc.insert(opal_core::document::Position { parent: None, index }, l)
    })
    .expect("the layer is added");
    let id = added.unwrap();
    d.select_only(id);
    h.run();
    id
}

/// How far (document pixels) the pointer must go past a line before what is stuck to it lets
/// go, on the active image's view.
fn snapping_distance(h: &Harness<'static, OpalApp>) -> f32 {
    let st = h.state().state();
    let points = st.prefs.f64("transform.snap_distance") as f32;
    points * h.ctx.pixels_per_point() / st.active().unwrap().view.zoom
}

/// Drags with the primary button on the active image from `path[0]` through the rest of
/// `path` (document pixels), a frame or more at each, then lets go at the last: what `look`
/// sees after each step but the first.
fn drag_along<T>(
    h: &mut Harness<'static, OpalApp>,
    path: &[[f32; 2]],
    look: impl Fn(&Harness<'static, OpalApp>) -> T,
) -> Vec<T> {
    let v = h.state().state().active().unwrap().view;
    let ppp = h.ctx.pixels_per_point();
    let at = |[x, y]: [f32; 2]| v.screen_rect.min + v.to_screen(egui::vec2(x, y)) / ppp;
    h.hover_at(at(path[0]));
    h.run();
    h.drag_at(at(path[0]));
    h.run();
    let mut seen = Vec::new();
    for &p in &path[1..] {
        h.hover_at(at(p));
        h.run();
        seen.push(look(h));
    }
    h.drop_at(at(path[path.len() - 1]));
    h.run();
    seen
}

/// A 40 × 40 paste on a 400 × 300 image, its box put at (220, 200), dragged by its middle
/// right toward x = 300 (where the caller has put a line): to 30 right; to 38 (its right edge
/// 2 short of the line); to 43 (past it); to 39 + the snapping distance (still within it);
/// and to 42 + it. Where the box's left edge was after each, and the vertical lines shown.
fn paste_box_dragged_toward_300(h: &mut Harness<'static, OpalApp>) -> (f32, Vec<(f64, Vec<f64>)>) {
    put_on_clipboard(h, pasted(40, 40, [0.0, 1.0, 0.0, 1.0]));
    h.state_mut().state_mut().queue.push(Cmd::Paste);
    h.run();
    h.state_mut().state_mut().active_mut().unwrap().set_box(opal_core::geom::Affine::translate(220.0, 200.0), None);
    h.run();
    let tol = snapping_distance(h);
    assert!(tol > 3.0 && tol < 15.0, "a snapping distance the steps do not allow for: {tol}");
    let path =
        [[240.0, 220.0], [270.0, 220.0], [278.0, 220.0], [283.0, 220.0], [279.0 + tol, 220.0], [282.0 + tol, 220.0]];
    let seen = drag_along(h, &path, |h| {
        let s = h.state().state().active().unwrap().transform.as_ref().unwrap();
        assert_eq!(s.current.f, 200.0, "the box moved up or down");
        (s.current.e, s.guides.xs.clone())
    });
    (tol, seen)
}

#[test]
fn a_paste_box_sticks_to_another_layer_s_edge_it_crosses_and_lets_go_past_it() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    add_block(&mut h, [300, 40, 340, 100]);
    let (tol, seen) = paste_box_dragged_toward_300(&mut h);
    let let_go = f64::from(262.0 + tol).round();
    assert_eq!(seen, [(250.0, vec![]), (258.0, vec![]), (260.0, vec![300.0]), (260.0, vec![300.0]), (let_go, vec![])]);
}

#[test]
fn a_paste_box_sticks_to_the_selection_s_edge() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    select_rect(&mut h, [300.0, 40.0, 340.0, 100.0]);
    let (tol, seen) = paste_box_dragged_toward_300(&mut h);
    let let_go = f64::from(262.0 + tol).round();
    let left: Vec<f64> = seen.iter().map(|(e, _)| *e).collect();
    assert_eq!(left, [250.0, 258.0, 260.0, 260.0, let_go]);
    assert_eq!(seen[2].1, [300.0], "the selection's left edge not shown");
}

#[test]
fn transform_selection_s_box_does_not_stick_to_the_selection_it_moves() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    select_rect(&mut h, [210.0, 50.0, 250.0, 90.0]);
    command(&mut h, Cmd::TransformSelection);
    // Right 12, then back over where it began to 5 left: its own edges are no lines to stop on.
    let seen = drag_along(&mut h, &[[230.0, 70.0], [242.0, 70.0], [225.0, 70.0]], |h| {
        h.state().state().active().unwrap().transform.as_ref().unwrap().current.e
    });
    assert_eq!(seen, [12.0, -5.0]);
}

#[test]
fn the_move_tool_sticks_what_it_moves_to_a_layer_s_edge_it_crosses() {
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    add_block(&mut h, [300, 40, 340, 100]);
    let moved = add_block(&mut h, [210, 200, 250, 240]);
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Move);
    h.run();
    let tol = snapping_distance(&h);
    assert!(tol > 3.0 && tol < 15.0, "a snapping distance the steps do not allow for: {tol}");
    // Its right edge, at 250, right toward the other's left at 300: 30; 47 (3 short, no jump);
    // 53 (past it: on it); 52 + the snapping distance (let go: with the pointer).
    let path = [[230.0, 220.0], [260.0, 220.0], [277.0, 220.0], [283.0, 220.0], [282.0 + tol, 220.0]];
    let seen = drag_along(&mut h, &path, |h| match &h.state().state().active().unwrap().drag {
        Some(crate::doc::Drag::Move(m)) => (m.shown.unwrap_or([0, 0]), m.guides.xs.clone()),
        _ => panic!("not moving"),
    });
    let let_go = f64::from(52.0 + tol).round() as i64;
    assert_eq!(seen, [([30, 0], vec![]), ([47, 0], vec![]), ([50, 0], vec![300.0]), ([let_go, 0], vec![])]);
    let d = h.state().state().active().unwrap();
    let b = d.doc().layer(moved).unwrap().bounds().unwrap();
    assert_eq!((b.x0, b.y0), (210.0 + let_go as f64, 200.0), "moved as shown");
}

#[test]
fn a_rectangle_drawn_sticks_its_corner_to_a_layer_s_edges() {
    use opal_core::geom::IRect;
    use opal_core::mask::Extent;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    // A pasted image's edges, say: 300..340 across, 40..100 down.
    add_block(&mut h, [300, 40, 340, 100]);
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Select);
    h.run();
    let tol = snapping_distance(&h);
    assert!(tol > 3.0 && tol < 15.0, "a snapping distance the steps do not allow for: {tol}");
    // From (250, 140) up and right: its corner 3 short of the layer's bottom left corner (no
    // jump); past it (on it, both ways); then right 2 past the snapping distance (let go)
    // and up 1 within it (held).
    let path = [[250.0, 140.0], [280.0, 120.0], [297.0, 103.0], [303.0, 97.0], [302.0 + tol, 101.0 - tol]];
    let seen = drag_along(&mut h, &path, |h| match &h.state().state().active().unwrap().drag {
        Some(crate::doc::Drag::Select(s)) => (s.to, s.guides.clone()),
        _ => panic!("not drawing a selection"),
    });
    let right = f64::from(302.0 + tol).round();
    let to: Vec<[f64; 2]> = seen.iter().map(|(to, _)| *to).collect();
    assert_eq!(to, [[280.0, 120.0], [297.0, 103.0], [300.0, 100.0], [right, 100.0]]);
    assert_eq!((seen[2].1.xs.clone(), seen[2].1.ys.clone()), (vec![300.0], vec![100.0]), "the lines not shown");
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(250, 100, right as i64, 140))));
}

#[test]
fn the_selection_s_box_sticks_to_a_layer_s_edge_and_not_to_its_own() {
    use opal_core::geom::IRect;
    use opal_core::mask::Extent;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    add_block(&mut h, [260, 40, 300, 100]);
    select_rect(&mut h, [210.0, 50.0, 230.0, 90.0]);
    h.state_mut().state_mut().set_tool(crate::tools::ToolId::Select);
    h.run();
    // Its right side dragged right 7, less than the snapping distance from where it began (its
    // own edge, no line to stay on), back to 227, then to 3 short of the layer's left edge at
    // 260 (no jump), and past it (on it).
    assert!(snapping_distance(&h) > 7.5, "a snapping distance the steps do not allow for");
    let path = [[230.0, 70.0], [237.0, 70.0], [227.0, 70.0], [257.0, 70.0], [263.0, 70.0]];
    let seen = drag_along(&mut h, &path, |h| match selected(h) {
        Some(Extent::Within(r)) => r.x1,
        other => panic!("{other:?} selected"),
    });
    assert_eq!(seen, [237, 227, 257, 260]);
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(210, 50, 260, 90))));
}

#[test]
fn ctrl_while_drawing_a_selection_turns_snapping_off_or_on() {
    use egui::Modifiers;
    use opal_core::geom::IRect;
    use opal_core::mask::Extent;
    let _gpu = gpu_lock();
    let mut h = harness();
    image_of(&mut h, 400, 300);
    add_block(&mut h, [300, 40, 340, 100]);
    // Pressed once the drag has begun, as the corner crosses the layer's: not stopped on it.
    select_drag(&mut h, [250.0, 140.0], [303.0, 97.0], Modifiers::NONE, Modifiers::COMMAND);
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(250, 97, 303, 140))));
    command(&mut h, Cmd::Deselect);
    // With snapping off in the preferences, Ctrl turns it on.
    h.state_mut().state_mut().prefs.set("transform.snapping", crate::settings::Value::Bool(false));
    select_drag(&mut h, [250.0, 140.0], [303.0, 97.0], Modifiers::NONE, Modifiers::COMMAND);
    assert_eq!(selected(&h), Some(Extent::Within(IRect::new(250, 100, 300, 140))));
}
