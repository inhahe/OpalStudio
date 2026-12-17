//! The canvas: one document's view, its navigation, and handing tiles to the GPU.

use crate::commands::Cmd;
use crate::doc::{DocId, Drag};
use crate::gpu::{CanvasCallback, TileDraw, ViewUniforms};
use crate::settings::Settings;
use crate::state::AppState;
use crate::theme;
use crate::tools::{self, ToolId};
use crate::widgets::menu_command;
use eframe::egui::{
    self, Color32, CursorIcon, Event, Key, MouseWheelUnit, PointerButton, Pos2, Rect, RichText, Sense, Shape, Stroke,
    Vec2,
};
use eframe::egui_wgpu;
use opal_core::composite::MAX_LEVEL;
use opal_core::document::LayerId;
use opal_core::geom::IRect;
use opal_core::tile::{TILE_SIZE, Tile, TileCoord};
use std::sync::Arc;

/// Device pixels a wheel "line" scrolls when the wheel scrolls the view.
const LINE_PX: f32 = 48.0;

/// Where a zoom drag started: the anchor (device pixels) and the zoom then.
#[derive(Clone, Copy)]
struct ZoomDrag {
    anchor: Vec2,
    zoom: f32,
}

/// The preferences the canvas uses, read once per frame.
struct CanvasPrefs {
    fit_max: f32,
    wheel_zooms: bool,
    wheel_step: f32,
    sharper: bool,
    sharp_from: f32,
    off_canvas: f32,
    checker_size: f32,
    checker_a: Color32,
    checker_b: Color32,
    border: bool,
}

impl CanvasPrefs {
    fn read(p: &Settings) -> CanvasPrefs {
        CanvasPrefs {
            fit_max: (p.f64("nav.fit_max") / 100.0) as f32,
            wheel_zooms: p.choice("nav.wheel") == "zoom",
            wheel_step: (p.f64("nav.wheel_step") / 100.0) as f32,
            sharper: p.choice("canvas.zoomed_out") == "sharper",
            sharp_from: (p.f64("canvas.sharp_from") / 100.0) as f32,
            off_canvas: if p.bool("canvas.off_canvas_shown") {
                (p.f64("canvas.off_canvas") / 100.0) as f32
            } else {
                0.0
            },
            checker_size: p.f64("canvas.checker_size") as f32,
            checker_a: p.color("canvas.checker_a"),
            checker_b: p.color("canvas.checker_b"),
            border: p.bool("canvas.border"),
        }
    }
}

/// The pyramid level to show at `zoom`: 0 at 100% and above; below, the level whose pixels
/// are just smaller than a screen pixel (`sharper`) or just larger.
pub fn level_for(zoom: f32, sharper: bool) -> u32 {
    if zoom >= 1.0 {
        return 0;
    }
    let l = (1.0 / zoom).log2();
    let l = if sharper { (l + 1e-4).floor() } else { (l - 1e-4).ceil() };
    (l.max(0.0) as u32).min(MAX_LEVEL)
}

/// Shows document `id`'s canvas in all the space `ui` has left.
pub fn canvas_ui(ui: &mut egui::Ui, st: &mut AppState, id: DocId) {
    let ctx = ui.ctx().clone();
    let ppp = ctx.pixels_per_point();
    // The rulers, if shown, take a strip along the top and the left; the view the rest.
    let avail = ui.available_rect_before_wrap();
    let rulers = st.prefs.bool("canvas.rulers");
    let inset = if rulers { crate::rulers::THICK } else { 0.0 };
    // Align the viewport with device pixels, so 100% zoom maps pixels one to one.
    let min_px = ((avail.min.to_vec2() + Vec2::splat(inset)) * ppp).round();
    let max_px = (avail.max.to_vec2() * ppp).round();
    let rect = Rect::from_min_max((min_px / ppp).to_pos2(), (max_px / ppp).to_pos2());
    let response = ui.allocate_rect(rect, Sense::click_and_drag());
    let vp = max_px - min_px;
    if vp.x < 1.0 || vp.y < 1.0 {
        return;
    }
    if response.clicked() || response.drag_started() || response.secondary_clicked() {
        st.active_doc = Some(id);
    }
    if response.is_pointer_button_down_on() {
        st.canvas_held_now = true;
    }

    let prefs = CanvasPrefs::read(&st.prefs);
    let cache_budget = crate::prefs::bytes(&st.prefs, "canvas.cache");
    // Tile textures may take half the GPU memory the system allows the process (or 1 GB
    // where it does not say).
    let texture_budget = (st.gpu.memory.map_or(1 << 30, |(_, budget)| budget / 2) / crate::gpu::TEXTURE_BYTES) as usize;
    let zs = st.tool_settings(ToolId::Zoom).clone();
    let turn_step = st.tool_settings(ToolId::RotateView).f64("rotate_view.step") as f32;
    let new_sampler = crate::color_sampler::shown_by(st.tool_settings(ToolId::ColorSampler), "sampler.model");
    let object_combine =
        opal_core::mask::Combine::named(&st.tool_settings(ToolId::Object).choice("object.combine")).unwrap_or_default();
    let paint_opts = crate::paint_tool::Options::of(st, st.tool());
    let wand_combine =
        opal_core::mask::Combine::named(&st.tool_settings(ToolId::Wand).choice("wand.combine")).unwrap_or_default();
    let mut asked = None;
    let mut wand_asked = None;
    let ms = st.tool_settings(ToolId::Move).clone();
    let select = crate::select_tool::Options::of(st.tool_settings(ToolId::Select));
    let outlining = crate::outline_tool::Options::of(st.tool_settings(ToolId::Outline));
    let threshold = opal_core::mask::level((st.prefs.f64("selection.threshold") / 100.0) as f32);
    let overlay_opacity = (st.prefs.f64("selection.overlay_opacity") / 100.0) as f32;
    let overlay = st.prefs.bool("selection.overlay").then_some(overlay_opacity);
    // (At a zoom of 1: divided by the view's, once it is known, below.)
    let snapping = crate::snap::Snapping::of(&st.prefs, ppp, 1.0);
    let palette = st.palette;
    let unit = st.unit();
    let space = ctx.input(|i| i.key_down(Key::Space)) && !ctx.egui_wants_keyboard_input();
    // R held (not with Ctrl or Alt: Ctrl+R shows the rulers) turns the view with any tool but
    // the outline tool, whose R+drag redraws the outline: a drag begun while it is held, which
    // goes on as one whether or not it still is; not a drag already under way.
    let r_held = ctx.input(|i| i.key_down(ToolId::RotateView.info().key) && !i.modifiers.command && !i.modifiers.alt)
        && !ctx.egui_wants_keyboard_input();
    let chosen = st.tool();
    let mut notice = None;
    let Some(d) = st.doc_mut(id) else { return };
    // (A button down before this frame, or let go in it, is a drag under way: R pressed in it
    // starts no turn.)
    // (A press and its release in the same frame, a tap, is no drag under way.)
    let held_before = ctx.input(|i| (i.pointer.any_down() || i.pointer.any_released()) && !i.pointer.any_pressed());
    let turning = matches!(d.drag, Some(Drag::TurnView(_))) || (r_held && chosen != ToolId::Outline && !held_before);
    let tool = if space {
        ToolId::Hand
    } else if turning {
        ToolId::RotateView
    } else {
        chosen
    };
    d.drawn = ctx.cumulative_pass_nr();
    // While the transform box is open, it takes the pointer (Space and the middle button
    // still scroll the view, and the box stays, waiting).
    let boxed = d.transform.is_some();
    // R held over a box turns the view, as Space scrolls it; the Rotate View tool chosen
    // leaves a box (a paste's) the pointer.
    let held_turn = tool == ToolId::RotateView && chosen != ToolId::RotateView;
    let box_active = boxed && !space && !held_turn;
    // While an edit is under way on the image, it may only be looked at: every tool is the
    // hand, but the zoom (see `edits`).
    let frozen = d.busy.is_some();
    let tool = if frozen && !matches!(tool, ToolId::Zoom | ToolId::RotateView) { ToolId::Hand } else { tool };
    let canvas = crate::doc::canvas_rect(&d.doc().canvas);
    // A view resized (a pane's border dragged, the panes tiled) keeps the point in its middle
    // there. The offset moves by whole pixels, half of each size, so as not to drift.
    if d.view.placed && d.view.viewport != vp {
        d.view.offset += (vp * 0.5).floor() - (d.view.viewport * 0.5).floor();
    }
    d.view.viewport = vp;
    d.view.screen_rect = rect;
    if !d.view.placed {
        d.view.fit(canvas, vp, prefs.fit_max);
    }

    // ---- Navigation -----------------------------------------------------------------
    let to_px = |p: Pos2| (p - rect.min) * ppp;
    let pointer_px = response.hover_pos().map(to_px);
    if response.hovered() {
        let anchor = pointer_px.unwrap_or(vp * 0.5);
        for e in ctx.input(|i| i.events.clone()) {
            match e {
                Event::MouseWheel { unit, delta, source, modifiers, .. } => {
                    let lines = match unit {
                        MouseWheelUnit::Line => delta,
                        MouseWheelUnit::Point => delta / 40.0,
                        MouseWheelUnit::Page => delta * 10.0,
                    };
                    let from_wheel = matches!(source, egui::MouseWheelSource::Wheel)
                        || (matches!(source, egui::MouseWheelSource::Unknown) && unit == MouseWheelUnit::Line);
                    let zoom = modifiers.command || (from_wheel && prefs.wheel_zooms && !modifiers.shift);
                    if zoom {
                        let z = d.view.zoom * (1.0 + prefs.wheel_step).powf(lines.y);
                        d.view.zoom_about(z, anchor);
                    } else {
                        let px = match unit {
                            MouseWheelUnit::Point => delta * ppp,
                            _ => lines * LINE_PX * ppp,
                        };
                        // Shift turns vertical wheel motion into horizontal scrolling.
                        let px = if modifiers.shift && px.x == 0.0 { Vec2::new(px.y, 0.0) } else { px };
                        d.view.scroll(px);
                    }
                }
                Event::Zoom(factor) => {
                    let z = d.view.zoom * factor;
                    d.view.zoom_about(z, anchor);
                }
                _ => {}
            }
        }
    }

    // With the transform box open, the primary button belongs to it (Space still pans).
    let panning = response.dragged_by(PointerButton::Middle)
        || (tool == ToolId::Hand && !box_active && response.dragged_by(PointerButton::Primary));
    if panning {
        d.view.scroll(response.drag_delta() * ppp);
    }
    let modifiers = ctx.input(|i| i.modifiers);
    let to_doc = |p: Pos2, v: &crate::doc::View| {
        let c = v.to_canvas(to_px(p));
        [f64::from(c.x), f64::from(c.y)]
    };
    let pick_opacity = (ms.f64("move.pick_opacity") / 100.0) as f32;
    // Ctrl+click with any other tool selects the layer under the pointer, as the Move tool's
    // click does.
    if !boxed
        && tool != ToolId::Move
        && modifiers.command
        && response.clicked()
        && let Some(p) = response.interact_pointer_pos()
        && let Some(l) = crate::move_tool::pick(d, to_doc(p, &d.view), pick_opacity, modifiers.alt)
    {
        d.select_only(l);
    }
    let snapping = crate::snap::Snapping { distance: snapping.distance / f64::from(d.view.zoom), ..snapping };
    if tool == ToolId::Move && !boxed {
        let pick = ms.bool("move.pick");
        if response.clicked()
            && pick
            && let Some(p) = response.interact_pointer_pos()
            && let Some(l) = crate::move_tool::pick(d, to_doc(p, &d.view), pick_opacity, modifiers.alt)
        {
            if modifiers.shift { d.toggle_selected(l) } else { d.select_only(l) }
        }
        if response.drag_started_by(PointerButton::Primary)
            && let Some(origin) = ctx.input(|i| i.pointer.press_origin())
        {
            let from = to_doc(origin, &d.view);
            if pick
                && !modifiers.shift
                && let Some(l) = crate::move_tool::pick(d, from, pick_opacity, modifiers.alt)
                && !d.is_selected(l)
            {
                d.select_only(l);
            }
            match crate::move_tool::locked_in_selected_layers(d) {
                Some(name) => notice = Some(format!("\"{name}\" is locked, so it cannot be moved. Unlock it first.")),
                None => {
                    let m = crate::move_tool::MoveDrag::new(from, d.selected_layers_bounds());
                    d.drag = Some(Drag::Move(m));
                }
            }
        }
        if let Some(mut drag) = crate::move_tool::moving(d).cloned()
            && response.dragged_by(PointerButton::Primary)
            && let Some(p) = response.interact_pointer_pos()
        {
            let to = to_doc(p, &d.view);
            let (delta, guides) = d.move_delta(&mut drag, to, modifiers.shift, snapping.tol(modifiers.alt));
            // Only a change of place redraws (holding still costs nothing).
            if drag.shown != Some(delta) {
                d.move_selected_layers_to(delta);
            }
            if let Some(Drag::Move(m)) = &mut d.drag {
                m.sticky = drag.sticky;
                m.guides = guides;
                m.shown = Some(delta);
            }
        }
    }
    // A Move drag ends with the button, whatever the pointer is doing by then: Space may
    // have made it the hand, or a key another tool.
    if matches!(d.drag, Some(Drag::Move(_))) && !ctx.input(|i| i.pointer.primary_down()) {
        d.drag = None;
        if d.pending_label() == Some(crate::move_tool::MOVE) {
            d.commit_pending();
        }
    }
    if tool == ToolId::Select && !boxed {
        let v = d.view;
        let to_screen = |p: [f64; 2]| rect.min + v.to_screen(Vec2::new(p[0] as f32, p[1] as f32)) / ppp;
        crate::select_tool::canvas(&ctx, d, &response, &|p| to_doc(p, &v), &to_screen, select, snapping);
    } else {
        // The tool changed (or Space made it the hand) mid-drag: the drag is given up.
        if matches!(d.drag, Some(Drag::Select(_) | Drag::Shape(_))) {
            d.give_up_drag();
        }
    }
    if tool == ToolId::Outline && !boxed {
        let v = d.view;
        let to_screen = |p: [f64; 2]| rect.min + v.to_screen(Vec2::new(p[0] as f32, p[1] as f32)) / ppp;
        crate::outline_tool::canvas(&ctx, d, &response, &|p| to_doc(p, &v), &to_screen, outlining);
    } else if chosen != ToolId::Outline || boxed || frozen {
        // The tool changed, a box opened, or an edit began on the image while one was drawn
        // or dragged: given up. While Space makes the tool the hand, to scroll, it waits.
        crate::outline_tool::give_up(d);
    }
    if tool == ToolId::Zoom && !boxed {
        let alt = ctx.input(|i| i.modifiers.alt);
        if response.clicked()
            && let Some(p) = pointer_px
        {
            let z = if zs.choice("zoom.steps") == "presets" {
                tools::next_preset(d.view.zoom, !alt)
            } else {
                let f = zs.f64("zoom.factor") as f32;
                if alt { d.view.zoom / f } else { d.view.zoom * f }
            };
            d.view.zoom_about(z, p);
        }
        let drag_id = response.id.with("zoom-drag");
        if zs.bool("zoom.drag") && response.dragged_by(PointerButton::Primary) {
            if response.drag_started()
                && let Some(p) = response.interact_pointer_pos()
            {
                let start = ZoomDrag { anchor: to_px(p - response.drag_delta()), zoom: d.view.zoom };
                ctx.data_mut(|m| m.insert_temp(drag_id, start));
            }
            if let Some(start) = ctx.data(|m| m.get_temp::<ZoomDrag>(drag_id)) {
                let total = response.total_drag_delta().unwrap_or_default().x;
                let speed = (zs.f64("zoom.drag_speed") / 100.0) as f32;
                let z = start.zoom * 2f32.powf(total / 100.0 * speed);
                d.view.zoom_about(z, start.anchor);
            }
        }
        if response.drag_stopped() {
            ctx.data_mut(|m| m.remove::<ZoomDrag>(drag_id));
        }
    }
    // The Rotate View tool: the view turned about its middle by the angle the pointer sweeps
    // round it (to whole steps with Shift), a drag of its own, which Esc gives up.
    let bearing = |p: Vec2| {
        let from = p - vp * 0.5;
        from.y.atan2(from.x).to_degrees()
    };
    // Begun as the button is pressed (whether R was held is known then, not once the pointer
    // has moved far enough for a drag).
    if tool == ToolId::RotateView
        && !box_active
        && ctx.input(|i| i.pointer.primary_pressed())
        && response.contains_pointer()
        && let Some(p) = ctx.input(|i| i.pointer.press_origin())
    {
        let start = bearing(to_px(p));
        d.drag = Some(Drag::TurnView(crate::doc::TurnDrag { bearing: start, angle: d.view.angle(), given_up: false }));
    }
    // (Esc gives it up: see `OpalApp::editing_keys`.)
    if let Some(Drag::TurnView(t)) = d.drag {
        if !t.given_up
            && ctx.input(|i| i.pointer.primary_down())
            && let Some(p) = ctx.input(|i| i.pointer.latest_pos())
        {
            let a = (t.angle + bearing(to_px(p)) - t.bearing + 180.0).rem_euclid(360.0) - 180.0;
            d.view.turn_to(if modifiers.shift { stepped(a, turn_step) } else { a });
        }
        if !ctx.input(|i| i.pointer.primary_down()) {
            d.drag = None;
        }
    }
    // The Measure tool: a line measured, an end of it or all of it moved, a protractor's arm.
    if tool == ToolId::Measure && !boxed {
        let v = d.view;
        let to_screen = |p: [f64; 2]| rect.min + v.to_screen(Vec2::new(p[0] as f32, p[1] as f32)) / ppp;
        crate::measure_tool::canvas(&ctx, d, &response, &|p| to_doc(p, &v), &to_screen);
    } else if matches!(d.drag, Some(Drag::Measure(_))) {
        // The tool changed (or Space made it the hand) mid-drag: the drag is given up.
        d.give_up_drag();
    }
    // The Color Sampler tool: samplers placed, moved and removed.
    if tool == ToolId::ColorSampler && !boxed {
        let v = d.view;
        let to_screen = |p: [f64; 2]| rect.min + v.to_screen(Vec2::new(p[0] as f32, p[1] as f32)) / ppp;
        crate::color_sampler::canvas(&ctx, d, &response, &|p| to_doc(p, &v), &to_screen, new_sampler, &mut notice);
    } else if matches!(d.drag, Some(Drag::Sampler(_))) {
        d.give_up_drag();
    }
    // The painting tools: a stroke painted, a color picked, a fill.
    let painting = matches!(tool, ToolId::Brush | ToolId::Eraser | ToolId::Fill);
    if painting && !boxed {
        let v = d.view;
        asked = crate::paint_tool::canvas(&ctx, d, &response, &|p| to_doc(p, &v), tool, paint_opts, &mut notice);
    } else if matches!(d.drag, Some(Drag::Paint(_))) {
        // The tool changed (Space made it the hand, a box opened) mid-stroke: the stroke is given up.
        d.give_up_drag();
    }
    // The magic wand: a click selects what is like the pixel clicked.
    if tool == ToolId::Wand && !boxed {
        let v = d.view;
        wand_asked = crate::wand_tool::canvas(&ctx, &response, &|p| to_doc(p, &v));
    }
    // A click by a tool the box keeps from working says why, rather than doing nothing (a drag
    // is the box's: it moves, sizes or turns it; the view's tools work with it open).
    if boxed
        && !matches!(tool, ToolId::Hand | ToolId::Zoom | ToolId::RotateView)
        && response.clicked_by(egui::PointerButton::Primary)
    {
        notice = Some(format!(
            "A box is open: Enter applies it, Esc cancels it; then the {} works again.",
            tool.info().name
        ));
    }
    // The AI Object tool: an object pointed at, by clicks and a box.
    let object_frame = if tool == ToolId::Object && !boxed {
        let v = d.view;
        crate::object_tool::canvas(&ctx, d, &response, &|p| to_doc(p, &v), object_combine);
        crate::object_tool::dragged(&ctx, &response, &|p| to_doc(p, &v))
    } else {
        // The tool changed (Space made it the hand, a box opened) mid-drag: the box is given up.
        crate::object_tool::give_up(&ctx, &response);
        None
    };
    let cursor = match tool {
        _ if response.dragged_by(PointerButton::Middle) => CursorIcon::Grabbing,
        ToolId::Hand | ToolId::RotateView if response.dragged() => CursorIcon::Grabbing,
        ToolId::Hand | ToolId::RotateView => CursorIcon::Grab,
        ToolId::Zoom if ctx.input(|i| i.modifiers.alt) => CursorIcon::ZoomOut,
        ToolId::Zoom => CursorIcon::ZoomIn,
        ToolId::Move => CursorIcon::Move,
        ToolId::Select
        | ToolId::Outline
        | ToolId::Object
        | ToolId::Crop
        | ToolId::Measure
        | ToolId::ColorSampler
        | ToolId::Brush
        | ToolId::Eraser
        | ToolId::Fill
        | ToolId::Wand => CursorIcon::Crosshair,
    };
    // The boxes set their own cursors, by the handle under the pointer.
    // The crop box belongs to the chosen tool, so it stays while Space scrolls the view.
    let cropping = chosen == ToolId::Crop && !boxed;
    let crop_box_cursor = cropping && !space && !frozen;
    if (response.hovered() || response.dragged()) && !box_active && !crop_box_cursor {
        ctx.set_cursor_icon(cursor);
    }
    if !cropping {
        // The crop box goes when the tool does (or a transform box takes its place); it was
        // only a proposal.
        if matches!(d.drag, Some(Drag::Crop(_))) {
            d.drag = None;
        }
        d.let_go_crop();
    }
    let cursor_canvas = pointer_px.map(|p| {
        let c = d.view.to_canvas(p);
        (id, c.x.floor() as i64, c.y.floor() as i64)
    });

    // ---- Drawing --------------------------------------------------------------------
    let view = d.view;
    let level = level_for(view.zoom, prefs.sharper);
    let seen = view.shown();
    let visible = IRect::new(
        seen.min.x.floor() as i64,
        seen.min.y.floor() as i64,
        seen.max.x.ceil() as i64 + 1,
        seen.max.y.ceil() as i64 + 1,
    );
    // One tile more on every side, so the borders of the visible tiles are up to date.
    let span = i64::from(TILE_SIZE) << level;
    let wider = IRect::new(visible.x0 - span, visible.y0 - span, visible.x1 + span, visible.y1 + span);
    let layers = d.doc().layers.clone();
    // While something is dragged, what it changes is drawn at the level shown, so the drag
    // keeps up however large the image. The frame the button is let go is drawn as a view
    // at rest is, whether or not the code that ends the drag has run yet.
    let held = ctx.input(|i| i.pointer.primary_down());
    let dragging =
        held && (matches!(d.drag, Some(Drag::Move(_))) || d.transform.as_ref().is_some_and(|s| s.drag.is_some()));
    let quality = if dragging { opal_core::composite::Quality::Preview } else { opal_core::composite::Quality::Exact };
    d.projector.ask(&layers, level, &wider, quality, Some(cache_budget), &ctx);
    // What was asked for, or, if it is not done in time, the last view done (at the level it
    // was done at); nothing at all until the first is.
    let wait = d.projector.wait;
    let shown = d.projector.shown(wait);
    d.drawn_current = d.projector.is_current(shown.as_deref());
    let shown_level = shown.as_ref().map_or(level, |s| s.level);
    let draws = tile_draws(shown.as_deref(), shown_level, &visible, &view);
    let doc_key = d.id.0;

    let nearest = view.zoom >= prefs.sharp_from;
    let uniforms_of = |canvas: Rect| ViewUniforms {
        vp_size: [vp.x, vp.y],
        canvas_origin: view.to_unturned(canvas.min.to_vec2()).into(),
        canvas_size: (canvas.size() * view.zoom).into(),
        checker_px: (prefs.checker_size * ppp).max(1.0),
        off_canvas: prefs.off_canvas,
        checker_a: theme::linear(prefs.checker_a),
        checker_b: theme::linear(prefs.checker_b),
        backdrop: theme::linear(palette.backdrop),
        encode_srgb: 0,
        smooth: u32::from(!nearest),
        turn: view.turning().into(),
    };
    let frame = ctx.cumulative_frame_nr();
    let callback = CanvasCallback {
        view_key: doc_key,
        level: shown_level,
        uniforms: uniforms_of(canvas),
        tiles: draws,
        nearest,
        texture_budget,
        frame,
    };
    // Before and After: the state compared, drawn by a projector of its own left of the
    // line, the image as it is right of it. A state dropped from the history ends it.
    if d.compare.as_ref().is_some_and(|c| !d.history.contains(c.node)) {
        d.compare = None;
    }
    let before = d.compare.as_mut().map(|c| {
        let then = d.history.node(c.node).doc();
        let layers = then.layers.clone();
        c.projector.ask(&layers, level, &wider, quality, Some(cache_budget), &ctx);
        let shown = c.projector.shown(c.projector.wait);
        let shown_level = shown.as_ref().map_or(level, |s| s.level);
        let callback = CanvasCallback {
            // Its own textures, beside the image's.
            view_key: doc_key | COMPARED,
            level: shown_level,
            uniforms: uniforms_of(crate::doc::canvas_rect(&then.canvas)),
            tiles: tile_draws(shown.as_deref(), shown_level, &visible, &view),
            nearest,
            texture_budget,
            frame,
        };
        (rect.min.x + rect.width() * c.split, callback)
    });
    match before {
        Some((x, then)) => {
            let left = Rect::from_min_max(rect.min, egui::pos2(x, rect.max.y));
            let right = Rect::from_min_max(egui::pos2(x, rect.min.y), rect.max);
            ui.painter().with_clip_rect(right).add(egui_wgpu::Callback::new_paint_callback(rect, callback));
            ui.painter().with_clip_rect(left).add(egui_wgpu::Callback::new_paint_callback(rect, then));
            if let Some(c) = d.compare.as_mut() {
                split_line(ui, rect, x, &mut c.split, &palette);
            }
        }
        None => {
            ui.painter().add(egui_wgpu::Callback::new_paint_callback(rect, callback));
        }
    }
    // A view taking a while (a huge image) says so, rather than look finished.
    const BEHIND: std::time::Duration = std::time::Duration::from_millis(150);
    // (Before and After's state too, drawn by a projector of its own.)
    let behind = [d.projector.behind_for(), d.compare.as_ref().and_then(|c| c.projector.behind_for())];
    if let Some(t) = behind.into_iter().flatten().max() {
        if t >= BEHIND {
            let at = Rect::from_min_size(rect.right_top() + Vec2::new(-112.0, 8.0), Vec2::new(104.0, 22.0));
            // Painted, and one widget that only senses hovering (read out as a label), so it
            // never takes a press from the canvas under it.
            const SAID: &str = "Drawing…";
            let sign = ui.interact(at, ui.scope_id().with("drawing"), egui::Sense::hover());
            sign.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, SAID));
            let painter = ui.painter();
            painter.rect_filled(at.expand(2.0), 4.0, palette.backdrop.gamma_multiply(0.85));
            let spinner = Rect::from_center_size(at.left_center() + Vec2::new(11.0, 0.0), Vec2::splat(14.0));
            egui::Spinner::new().size(14.0).paint_at(ui, spinner);
            let font = egui::TextStyle::Body.resolve(ui.style());
            painter.text(
                at.left_center() + Vec2::new(24.0, 0.0),
                egui::Align2::LEFT_CENTER,
                SAID,
                font,
                ui.visuals().text_color(),
            );
        } else {
            ctx.request_repaint_after(BEHIND - t);
        }
    }
    if prefs.border {
        // Just outside the canvas, as the view turns it.
        let outside = canvas.expand(0.5 * ppp / view.zoom);
        let corners = [outside.left_top(), outside.right_top(), outside.right_bottom(), outside.left_bottom()];
        let corners = corners.map(|c| rect.min + view.to_screen(c.to_vec2()) / ppp).to_vec();
        ui.painter().with_clip_rect(rect).add(egui::Shape::closed_line(corners, Stroke::new(1.0, palette.separator)));
    }
    if rulers {
        let corner = Rect::from_min_max(avail.min, rect.min);
        let top = Rect::from_min_max(Pos2::new(rect.left(), avail.top()), rect.right_top());
        let left = Rect::from_min_max(Pos2::new(avail.left(), rect.top()), rect.left_bottom());
        let ruling = crate::rulers::Ruling {
            top: crate::rulers::scale(&view, Vec2::ZERO, Vec2::X * ppp, canvas.min.to_vec2()),
            left: crate::rulers::scale(&view, Vec2::ZERO, Vec2::Y * ppp, canvas.min.to_vec2()),
            unit,
            ppi: d.doc().resolution,
            pointer: response.hover_pos(),
        };
        crate::rulers::draw(ui, corner, top, left, &ruling, &palette);
    }
    let to_screen = |p: [f64; 2]| rect.min + view.to_screen(Vec2::new(p[0] as f32, p[1] as f32)) / ppp;
    if !boxed && !cropping {
        draw_outlines(ui, d, rect, &to_screen, palette.accent);
    }
    // While a Transform Selection box is open, the selection as the box would carry it: its
    // outline carried (the overlay, of the selection as it was, not shown).
    let carried = d.transform.as_ref().filter(|s| s.kind == crate::transform::Kind::Selection).map(|s| s.delta());
    // What is not selected, under red, if asked for.
    let overlay = overlay_shown(overlay, overlay_opacity, chosen, d);
    match overlay.filter(|_| carried.is_none()).zip(d.pixel_selection().cloned()) {
        Some((opacity, s)) => {
            let (view, canvas) = (d.view, d.doc().canvas.rect());
            crate::mask_view::draw(ui, s.mask(), &canvas, rect, view, ppp, opacity, &mut d.overlay);
        }
        // Its textures go with it.
        None => d.overlay = Default::default(),
    }
    // What is selected: its outline, the marching ants. They march while they are seen and
    // the window has the focus: each step is a frame of the whole window.
    if let Some(lines) = d.selection_outline(threshold) {
        let at = |p: [f64; 2]| to_screen(carried.map_or(p, |m| m.apply(p)));
        march(&ctx, draw_ants(ui, &lines, rect, &at, ctx.input(|i| i.time)));
    }
    if let Some(Drag::Select(drag)) = &d.drag {
        crate::select_tool::draw(ui, drag, select, &d.doc().canvas.rect(), rect, &to_screen);
    }
    if let Some(o) = &d.outlining {
        crate::outline_tool::draw(ui, o, palette.accent, rect, &to_screen);
    } else if tool == ToolId::Outline
        && let Some((o, _)) = crate::outline_tool::edited(d)
    {
        crate::outline_tool::draw_edited(ui, o, &crate::outline_tool::picked(d), palette.accent, rect, &to_screen);
    }
    if let Some(Drag::Reshape(r)) = &d.drag {
        crate::outline_tool::draw_reshaping(ui, r, palette.accent, rect, &to_screen);
    }
    if tool == ToolId::Outline
        && let Some((s, _)) = crate::outline_tool::shown_symmetry(d, outlining)
    {
        crate::outline_tool::draw_symmetry(ui, &s, palette.accent, rect, &to_screen);
    }
    match &d.drag {
        Some(Drag::Move(m)) => draw_guides(ui, &m.guides, rect, &to_screen),
        Some(Drag::Select(s)) => draw_guides(ui, &s.guides, rect, &to_screen),
        Some(Drag::Shape(s)) => draw_guides(ui, &s.guides, rect, &to_screen),
        _ => {}
    }
    if tool == ToolId::Object && !boxed {
        crate::object_tool::draw(ui, d, object_frame, palette.accent, rect, &to_screen);
    }
    // The brush's outline round the pointer.
    if let (Some(o), true, Some(p)) =
        (paint_opts.filter(|_| tool != ToolId::Fill), painting && !boxed, response.hover_pos())
    {
        crate::paint_tool::draw_tip(ui, p, to_doc(p, &view), o.brush.size, rect, &to_screen);
    }
    // The color samplers, whatever the tool.
    if !d.samplers.is_empty() {
        crate::color_sampler::draw(ui, d, palette.accent, rect, &to_screen);
    }
    if tool == ToolId::Measure
        && !boxed
        && let Some(m) = d.measured()
    {
        let labels = crate::measure_tool::labels(&m, unit, d.doc().resolution);
        crate::measure_tool::draw(ui, &m, &labels, palette.accent, rect, &to_screen);
    }
    // Where the context menu was opened, for listing the layers there.
    let menu_at_id = response.id.with("menu-at");
    if response.secondary_clicked()
        && let Some(p) = response.interact_pointer_pos()
    {
        let at = to_doc(p, &view);
        ctx.data_mut(|m| m.insert_temp(menu_at_id, at));
    }
    let menu_at: Option<[f64; 2]> = ctx.data(|m| m.get_temp(menu_at_id));
    let here: Vec<(LayerId, String)> = match menu_at {
        Some([x, y]) => opal_core::composite::layers_at(&d.doc().layers, x.floor() as i64, y.floor() as i64)
            .into_iter()
            .filter_map(|(l, _)| Some((l, d.doc().layer(l)?.name.clone())))
            .collect(),
        None => Vec::new(),
    };
    // The app clears this at the start of each frame; the canvas under the pointer sets it.
    if cursor_canvas.is_some() {
        st.cursor_canvas = cursor_canvas;
    }
    if boxed {
        crate::transform_ui::canvas_box(ui, st, id, &response, rect, !space && !held_turn);
    } else if cropping && !frozen {
        // (Not while the view is turned by R held, as by Space scrolled.)
        crate::crop::canvas_crop(ui, st, id, &response, rect, !space && !held_turn);
    } else if tool == ToolId::Select {
        crate::select_tool::draw_box(ui, st, id, &response, rect, &to_screen);
    }
    match asked {
        Some(crate::paint_tool::Asked::Pick(at)) => st.pick_color(id, at),
        Some(crate::paint_tool::Asked::Fill(at)) => {
            if let Err(why) = st.bucket_fill(id, at, None) {
                st.notify(why);
            }
        }
        None => {}
    }
    if let Some((at, held)) = wand_asked {
        let combine = crate::select_tool::combine_held(held, wand_combine);
        if let Err(why) = st.magic_wand(id, at, combine, None) {
            st.notify(why);
        }
    }
    if let Some(n) = notice {
        st.notify(n);
    }
    response.context_menu(|ui| {
        if !here.is_empty() {
            ui.label(RichText::new("Layers here").small().color(palette.weak_text));
            for (l, name) in &here {
                if ui.button(format!("{}  {name}", crate::icons::LAYER)).on_hover_text("Select this layer").clicked() {
                    if let Some(d) = st.doc_mut(id) {
                        d.select_only(*l);
                    }
                    ui.close();
                }
            }
            ui.separator();
        }
        for &cmd in CANVAS_MENU {
            match cmd {
                None => {
                    ui.separator();
                }
                Some(cmd) => menu_command(ui, st, cmd),
            }
        }
    });
}

/// How often the marching ants move on, in milliseconds.
pub(crate) const ANTS_STEP_MS: u64 = 100;

/// The bit that tells the textures of the state Before and After compares with from the
/// image's own (see [`CanvasCallback::view_key`]).
const COMPARED: u64 = 1 << 63;

/// The tiles of `shown` (made at `level`) within `visible`, as `view` draws them (where they
/// would be were it not turned: the shader turns them): each with the tiles round it, which
/// its edges are sampled from.
fn tile_draws(
    shown: Option<&crate::projector::Shown>,
    level: u32,
    visible: &IRect,
    view: &crate::doc::View,
) -> Vec<TileDraw> {
    let mut draws = Vec::new();
    let Some(shown) = shown else { return draws };
    for &coord in shown.tiles.keys() {
        let r = coord.rect(level);
        if r.intersect(visible).is_empty() {
            continue;
        }
        let mut sources: [Option<Arc<Tile>>; 9] = Default::default();
        for dy in -1..=1 {
            for dx in -1..=1 {
                let n = TileCoord::new(coord.x + dx, coord.y + dy);
                sources[((dy + 1) * 3 + dx + 1) as usize] = shown.tiles.get(&n).cloned();
            }
        }
        let p0 = view.to_unturned(Vec2::new(r.x0 as f32, r.y0 as f32));
        let p1 = view.to_unturned(Vec2::new(r.x1 as f32, r.y1 as f32));
        draws.push(TileDraw { coord, rect: [p0.x, p0.y, p1.x, p1.y], sources });
    }
    draws
}

/// Before and After's line across the view `rect`, at `x`, with a handle to drag it by
/// (setting `split`, the fraction of the width left of it) and a label each side.
fn split_line(ui: &mut egui::Ui, rect: Rect, x: f32, split: &mut f32, palette: &crate::theme::Palette) {
    let grab = Rect::from_center_size(egui::pos2(x, rect.center().y), Vec2::new(14.0, rect.height()));
    let r = ui.interact(grab, ui.scope_id().with("before-after"), Sense::drag());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, true, "Before and after"));
    if r.hovered() || r.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
    }
    if r.dragged()
        && let Some(p) = r.interact_pointer_pos()
    {
        *split = ((p.x - rect.min.x) / rect.width()).clamp(0.02, 0.98);
    }
    let painter = ui.painter_at(rect);
    let line = egui::Stroke::new(2.0, palette.accent);
    painter.line_segment(
        [egui::pos2(x, rect.min.y), egui::pos2(x, rect.max.y)],
        egui::Stroke::new(4.0, egui::Color32::from_black_alpha(90)),
    );
    painter.line_segment([egui::pos2(x, rect.min.y), egui::pos2(x, rect.max.y)], line);
    painter.circle(egui::pos2(x, rect.center().y), 9.0, palette.accent, egui::Stroke::new(1.5, egui::Color32::WHITE));
    let label = |text: &str, at: egui::Pos2, align: egui::Align2| {
        let galley = painter.layout_no_wrap(text.to_owned(), egui::FontId::proportional(12.0), egui::Color32::WHITE);
        let r = align.anchor_size(at, galley.size()).expand2(Vec2::new(6.0, 3.0));
        painter.rect_filled(r, 4.0, egui::Color32::from_black_alpha(150));
        painter.galley(r.min + Vec2::new(6.0, 3.0), galley, egui::Color32::WHITE);
    };
    label("Before", egui::pos2(x - 10.0, rect.min.y + 10.0), egui::Align2::RIGHT_TOP);
    label("After", egui::pos2(x + 10.0, rect.min.y + 10.0), egui::Align2::LEFT_TOP);
}

/// Asks for the frame in which marching ants drawn this frame take their next step, if
/// they were `seen` and the window has the focus: each step is a frame of the whole window.
pub(crate) fn march(ctx: &egui::Context, seen: bool) {
    if seen && ctx.input(|i| i.focused) {
        ctx.request_repaint_after(std::time::Duration::from_millis(ANTS_STEP_MS));
    }
}

/// The selection's outline (`lines`, closed, in document coordinates), as marching ants:
/// black dashes on white, moving along it as `time` (seconds) goes on. Each line is drawn
/// through the middles of the screen's pixels, so that it stays one sharp pixel wide; those
/// wholly outside `rect` are not drawn. Whether any of it is within `rect`.
pub(crate) fn draw_ants(
    ui: &egui::Ui,
    lines: &[Vec<[f64; 2]>],
    rect: Rect,
    to_screen: &dyn Fn([f64; 2]) -> Pos2,
    time: f64,
) -> bool {
    const DASH: f32 = 4.0;
    let painter = ui.painter().with_clip_rect(rect);
    let ppp = ui.ctx().pixels_per_point();
    let sharp = |p: Pos2| Pos2::new(((p.x * ppp).floor() + 0.5) / ppp, ((p.y * ppp).floor() + 0.5) / ppp);
    // A dash and a gap a step.
    let steps = (time * 1000.0 / ANTS_STEP_MS as f64) as u64;
    let offset = (steps % (2 * DASH as u64)) as f32;
    let mut seen = false;
    for line in lines {
        let mut pts: Vec<Pos2> = line.iter().map(|&p| sharp(to_screen(p))).collect();
        if pts.len() < 2 {
            continue;
        }
        pts.push(pts[0]);
        // Its pieces run along the pixels' edges, across or down: each one's rectangle is it.
        if !pts.windows(2).any(|w| Rect::from_two_pos(w[0], w[1]).intersects(rect)) {
            continue;
        }
        seen = true;
        painter.add(Shape::line(pts.clone(), Stroke::new(1.0, Color32::WHITE)));
        painter.extend(Shape::dashed_line_with_offset(
            &pts,
            Stroke::new(1.0, Color32::BLACK),
            &[DASH],
            &[DASH],
            offset,
        ));
    }
    seen
}

/// A faint outline around what each selected layer holds (stronger for the active layer).
fn draw_outlines(
    ui: &egui::Ui,
    d: &crate::doc::DocState,
    rect: Rect,
    to_screen: &dyn Fn([f64; 2]) -> Pos2,
    accent: Color32,
) {
    let painter = ui.painter().with_clip_rect(rect);
    let doc = d.doc();
    for l in d.selected_layers() {
        let Some(layer) = doc.layer(l) else { continue };
        if !layer.visible {
            continue;
        }
        let strength = if Some(l) == d.active_layer() { 0.7 } else { 0.4 };
        let stroke = Stroke::new(1.0, accent.gamma_multiply(strength));
        for o in layer.all_objects() {
            if let Some(corners) = o.outline() {
                let pts: Vec<Pos2> = corners.iter().map(|&p| to_screen(p)).collect();
                painter.add(Shape::dashed_line(&[pts[0], pts[1], pts[2], pts[3], pts[0]], stroke, 4.0, 3.0));
            }
        }
    }
}

/// `a` (degrees, -180 to 180) to the nearest multiple of `step` no further than half a turn
/// either way: one past it, `View::turn_to` would take round to an angle that is not one.
fn stepped(a: f32, step: f32) -> f32 {
    let k = (a / step).round();
    let k = if (k * step).abs() > 180.0 { k - k.signum() } else { k };
    k * step
}

/// The snap lines what a drag moves is stuck to, across the whole view.
pub fn draw_guides(ui: &egui::Ui, guides: &crate::snap::Guides, rect: Rect, to_screen: &dyn Fn([f64; 2]) -> Pos2) {
    let painter = ui.painter().with_clip_rect(rect);
    let stroke = Stroke::new(1.0, Color32::from_rgb(230, 60, 200));
    for line in guide_lines(guides, rect, to_screen) {
        painter.line_segment(line, stroke);
    }
}

/// Where `guides` are drawn: each across the whole view `rect`, however the view turns it.
fn guide_lines(guides: &crate::snap::Guides, rect: Rect, to_screen: &dyn Fn([f64; 2]) -> Pos2) -> Vec<[Pos2; 2]> {
    // Each through two of its points far apart, whose direction keeps its precision far out.
    const FAR: f64 = 1e4;
    let xs = guides.xs.iter().map(|&x| across(rect, to_screen([x, -FAR]), to_screen([x, FAR])));
    let ys = guides.ys.iter().map(|&y| across(rect, to_screen([-FAR, y]), to_screen([FAR, y])));
    xs.chain(ys).collect()
}

/// The ends of the line through screen points `p` and `q` reaching across all of `rect` (and
/// past it, to be clipped to it).
fn across(rect: Rect, p: Pos2, q: Pos2) -> [Pos2; 2] {
    let dir = (q - p).normalized();
    let middle = p + dir * (rect.center() - p).dot(dir);
    let reach = rect.size().length();
    [middle - dir * reach, middle + dir * reach]
}

/// The canvas's context menu; `None` is a separator.
const CANVAS_MENU: &[Option<Cmd>] = &[
    Some(Cmd::Undo),
    Some(Cmd::Redo),
    None,
    Some(Cmd::ZoomIn),
    Some(Cmd::ZoomOut),
    Some(Cmd::ZoomFit),
    Some(Cmd::Zoom100),
    None,
    Some(Cmd::NewLayer),
    Some(Cmd::ToggleOffCanvas),
];

/// How much of the selection overlay is shown on image `d`, `tool` chosen: as the preference
/// says (`preferred`, its opacity), or, while the AI Object tool points at something, at
/// `opacity` whatever it says, as the ants alone show what it selects badly where its edge is
/// ragged.
pub(crate) fn overlay_shown(
    preferred: Option<f32>,
    opacity: f32,
    tool: ToolId,
    d: &crate::doc::DocState,
) -> Option<f32> {
    let pointing = tool == ToolId::Object && d.pointing.as_ref().is_some_and(|p| p.live(d));
    preferred.or(pointing.then_some(opacity))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_s_steps_of_the_view_stay_within_half_a_turn() {
        // Steps of 50: 179 is nearer 200, but that is past half a turn (and round, -160).
        assert_eq!((stepped(179.0, 50.0), stepped(-179.0, 50.0), stepped(170.0, 25.0)), (150.0, -150.0, 175.0));
        assert_eq!((stepped(180.0, 15.0), stepped(-7.0, 15.0)), (180.0, -0.0));
    }

    #[test]
    fn a_guide_reaches_across_the_view_however_it_is_turned() {
        let view = Rect::from_min_size(Pos2::new(10.0, 20.0), Vec2::new(400.0, 300.0));
        // Upright, across it top to bottom; on its side, left to right; askew, corner to corner.
        let [a, b] = across(view, Pos2::new(50.0, 100.0), Pos2::new(50.0, 101.0));
        assert!(a.x == 50.0 && b.x == 50.0 && a.y.min(b.y) <= view.top() && a.y.max(b.y) >= view.bottom());
        let [a, b] = across(view, Pos2::new(300.0, 60.0), Pos2::new(299.0, 60.0));
        assert!(a.y == 60.0 && b.y == 60.0 && a.x.min(b.x) <= view.left() && a.x.max(b.x) >= view.right());
        let [a, b] = across(view, view.center(), view.center() + Vec2::new(4.0, 3.0));
        assert!(!view.contains(a) && !view.contains(b));
        // A guide at x = 100 on a view turned a quarter, which shows canvas x down the screen:
        // it runs across the view left to right.
        let mut v = crate::doc::View::default();
        v.viewport = Vec2::new(400.0, 300.0);
        v.turn_to(90.0);
        let to_screen = |p: [f64; 2]| view.min + v.to_screen(Vec2::new(p[0] as f32, p[1] as f32));
        let guides = crate::snap::Guides { xs: vec![100.0], ..Default::default() };
        let [[a, b]] = guide_lines(&guides, view, &to_screen)[..] else { panic!("one line") };
        assert!((a.y - b.y).abs() < 1e-3 && a.x.min(b.x) <= view.left() && a.x.max(b.x) >= view.right(), "{a:?} {b:?}");
    }

    #[test]
    fn levels_follow_the_zoom() {
        assert_eq!(level_for(2.0, true), 0);
        assert_eq!(level_for(1.0, true), 0);
        assert_eq!(level_for(0.75, true), 0);
        assert_eq!(level_for(0.75, false), 1);
        assert_eq!(level_for(0.5, true), 1);
        assert_eq!(level_for(0.5, false), 1, "exactly half needs no further reduction");
        assert_eq!(level_for(0.3, true), 1);
        assert_eq!(level_for(0.3, false), 2);
        assert_eq!(level_for(1e-9, true), MAX_LEVEL);
    }
}
