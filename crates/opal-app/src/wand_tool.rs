//! The magic wand (design.md, *Color match*): a click selects the pixels alike in colour to the
//! one clicked, joined to it or anywhere, each as much as it matches (`opal_core::likeness`),
//! as a step of the selection's recipe (`MaskOf::Wand`); and what the Fill tool shares with it:
//! the pixels looked at (the active layer as it shows alone, or the image).

use crate::doc::DocId;
use crate::state::AppState;
use crate::tools::ToolId;
use eframe::egui::{self, Pos2, Response};
use opal_core::document::{Document, LayerId};
use opal_core::geom::IRect;
use opal_core::likeness::Likeness;
use opal_core::mask::{Combine, Mask};
use opal_core::selection::{MaskOf, Step};
use opal_core::tile::Pixel;
use std::sync::Arc;

/// The wand's settings: how alike a pixel must be, whether only what is joined to the one
/// clicked, whether the image (else the active layer) is looked at, how far round the pixel
/// clicked its colour is sampled, and how what is selected combines with what was.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub like: Likeness,
    pub contiguous: bool,
    pub sample_image: bool,
    pub sample: usize,
    pub combine: Combine,
}

impl Options {
    /// As the wand's settings `s` say.
    pub fn of(s: &crate::settings::Settings) -> Options {
        Options {
            like: likeness(s, "wand"),
            contiguous: s.bool("wand.contiguous"),
            sample_image: s.choice("wand.sample") == "image",
            sample: sample_size(&s.choice("wand.sample_size")),
            combine: Combine::named(&s.choice("wand.combine")).unwrap_or_default(),
        }
    }
}

/// The tolerance and softness tool `tool`'s settings `s` give (`<tool>.tolerance`,
/// `<tool>.softness`, in percent).
pub(crate) fn likeness(s: &crate::settings::Settings, tool: &str) -> Likeness {
    let share = |key: &str| (s.f64(&format!("{tool}.{key}")) / 100.0).clamp(0.0, 1.0) as f32;
    Likeness { tolerance: share("tolerance"), softness: share("softness") }
}

/// How far round the pixel clicked a sample size (`wand.sample_size`'s choice) reaches.
pub(crate) fn sample_size(choice: &str) -> usize {
    match choice {
        "3" => 1,
        "5" => 2,
        "11" => 5,
        _ => 0,
    }
}

/// The pixels on `canvas` that decide what is like the one clicked: the image as it shows
/// (`image`), or else layer `layer` of `doc` as it would show alone, whatever its objects
/// (a pasted image kept whole too), its visibility or its opacity. Row after row.
pub(crate) fn looked_at(doc: &Document, layer: Option<LayerId>, image: bool, canvas: &IRect) -> Result<Vec<Pixel>, String> {
    if image {
        return Ok(opal_core::composite::flatten(&doc.layers, canvas));
    }
    let l = layer.and_then(|l| doc.layer(l)).ok_or("Choose a layer to look at (or look at the image).")?;
    let mut alone = l.clone();
    alone.visible = true;
    alone.opacity = 1.0;
    Ok(opal_core::composite::flatten(&[Arc::new(alone)], canvas))
}

/// The wand on a canvas: where a click with it falls, in document pixels (by `to_doc`), and the
/// keys held then.
pub fn canvas(ctx: &egui::Context, response: &Response, to_doc: &dyn Fn(Pos2) -> [f64; 2]) -> Option<([f64; 2], egui::Modifiers)> {
    let (pressed, held) = ctx.input(|i| (i.pointer.primary_pressed(), i.modifiers));
    if !pressed || !response.contains_pointer() || held.command {
        return None;
    }
    let at = ctx.input(|i| i.pointer.press_origin().or(i.pointer.interact_pos()))?;
    Some((to_doc(at), held))
}

impl AppState {
    /// Selects in image `doc` the pixels alike in colour to the one at `at` (document
    /// coordinates), as the wand's settings say (or `given`, a script's), combined with what is
    /// selected as `combine` says: an edit off the interface thread, one history state (*Magic
    /// wand*); why not, if it cannot be (off the canvas, no layer to look at, not memory
    /// enough).
    pub(crate) fn magic_wand(
        &mut self,
        doc: DocId,
        at: [f64; 2],
        combine: Combine,
        given: Option<Options>,
    ) -> Result<(), String> {
        let o = given.unwrap_or_else(|| Options::of(self.tool_settings(ToolId::Wand)));
        let d = self.doc(doc).ok_or("The image is not open.")?;
        let canvas = d.doc().canvas.rect();
        let (x, y) = (at[0].floor() as i64, at[1].floor() as i64);
        if !canvas.contains(x, y) {
            return Err("Click on the canvas to select what is like the pixel there.".into());
        }
        let layer = d.active_layer();
        if !o.sample_image && layer.is_none() {
            return Err("Choose a layer to look at (or look at the image).".into());
        }
        // What it holds at once over the canvas: the pixels looked at (composited), how much
        // each matches, which are joined, and the mask made of it.
        let pixels = (canvas.width() * canvas.height()) as u64;
        crate::memory::Measure::here().check(pixels * (8 + 8 + 4 + 1 + 2))?;
        let measure = crate::memory::Measure::here();
        let work = move |doc: &mut Document, _: &mut opal_core::document::IdGen, progress: &opal_io::Progress| {
            let stop = || progress.is_cancelled();
            let seen = looked_at(doc, layer, o.sample_image, &canvas)?;
            if stop() {
                return Err(crate::edits::CANCELLED.to_owned());
            }
            let (w, h) = (canvas.width() as usize, canvas.height() as usize);
            let seed = ((x - canvas.x0) as usize, (y - canvas.y0) as usize);
            let levels = opal_core::likeness::reach(&seen, w, h, seed, o.sample, o.like, o.contiguous);
            drop(seen);
            let level_at = |px: i64, py: i64| levels[(py - canvas.y0) as usize * w + (px - canvas.x0) as usize];
            let mask = crate::memory::Admission::within(measure.now(), &stop, |b| {
                Mask::of_levels_within(&canvas, &level_at, b)
            })?;
            if mask.is_none() {
                return Err("Nothing there is like the pixel clicked, as near as the tolerance asks.".to_owned());
            }
            let made = opal_core::selection::with_maker(
                doc.selection.as_deref(),
                Step::Mask { mask: Arc::new(mask), combine, of: MaskOf::Wand },
            );
            // What is selected stays, rather than taken away with no word.
            if made.is_empty() {
                return Err("Nothing would be left selected.".to_owned());
            }
            doc.selection = Some(Arc::new(made));
            Ok(())
        };
        self.edit_later(doc, "Magic wand", crate::memory::Allowance::now(), work, |_, _, ()| {});
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{Background, NewImage};
    use opal_core::mask::FULL;

    /// An editor with a 400 × 300 image open: black, a white square from (100, 100) to (200,
    /// 200), and a near-black (2/255) patch from (300, 50) to (350, 100), as a removed thing's
    /// ghost is.
    fn editor() -> AppState {
        let mut st = AppState::new();
        st.create_image(&NewImage { width: 400, height: 300, background: Background::White, resolution: 72.0 });
        let near = opal_color::srgb_decode(2.0 / 255.0) as f32;
        let px: Vec<_> = (0..400 * 300)
            .map(|i| {
                let (x, y) = (i % 400, i / 400);
                let c = if (100..200).contains(&x) && (100..200).contains(&y) {
                    1.0
                } else if (300..350).contains(&x) && (50..100).contains(&y) {
                    near
                } else {
                    0.0
                };
                opal_core::tile::pixel_from_f32([c, c, c, 1.0])
            })
            .collect();
        let raster = opal_core::raster::RasterImage::from_pixels(400, 300, &px);
        let d = st.active_mut().unwrap();
        let layer = d.active_layer().unwrap();
        let _ = d.apply("Picture", |doc, ids| {
            *doc.layer_mut(layer).unwrap() = opal_core::document::Layer::new_raster(layer, ids.object(), "Background", raster);
            Ok::<(), ()>(())
        });
        st
    }

    fn level(st: &AppState, x: i64, y: i64) -> u16 {
        st.active().unwrap().pixel_selection().map_or(0, |s| s.mask().level_at(x, y))
    }

    fn wand(st: &mut AppState, at: [f64; 2], combine: Combine, tolerance: f32, contiguous: bool) {
        let doc = st.active().unwrap().id;
        let o = Options {
            like: Likeness { tolerance, softness: 0.0 },
            contiguous,
            sample_image: false,
            sample: 0,
            combine,
        };
        st.magic_wand(doc, at, combine, Some(o)).unwrap();
        st.finish_edits();
    }

    #[test]
    fn the_wand_selects_what_is_like_the_pixel_clicked_its_ghosts_too_within_the_tolerance() {
        let mut st = editor();
        // The black, the near-black patch with it (within 3%), not the white.
        wand(&mut st, [10.5, 10.5], Combine::Replace, 0.03, true);
        assert_eq!([level(&st, 10, 10), level(&st, 320, 70), level(&st, 150, 150)], [FULL, FULL, 0]);
        let d = st.active().unwrap();
        assert_eq!(d.history.undo_label(), Some("Magic wand"));
        let s = d.pixel_selection().unwrap();
        assert!(matches!(s.steps(), [Step::Mask { of: MaskOf::Wand, combine: Combine::Replace, .. }]));
        // No tolerance: the black alone, the near-black left out.
        wand(&mut st, [10.5, 10.5], Combine::Replace, 0.0, true);
        assert_eq!([level(&st, 10, 10), level(&st, 320, 70)], [FULL, 0]);
        // The white, joined: the square alone; Shift (Add) adds the near-black.
        wand(&mut st, [150.5, 150.5], Combine::Replace, 0.0, true);
        assert_eq!([level(&st, 150, 150), level(&st, 10, 10)], [FULL, 0]);
        wand(&mut st, [320.5, 70.5], Combine::Add, 0.0, true);
        assert_eq!([level(&st, 150, 150), level(&st, 320, 70), level(&st, 10, 10)], [FULL, FULL, 0]);
        // Off the canvas: refused, saying why.
        let doc = st.active().unwrap().id;
        let why = st.magic_wand(doc, [-5.0, 10.0], Combine::Replace, None).unwrap_err();
        assert!(why.contains("canvas"), "{why}");
    }

    #[test]
    fn a_script_selects_what_is_like_a_pixel_and_is_refused_off_the_canvas() {
        let mut st = editor();
        let ctx = egui::Context::default();
        let call = |st: &mut AppState, given: serde_json::Value| {
            st.call("magic_wand", &serde_json::from_value(given).unwrap(), &ctx)
        };
        // (Answered at once, or once its edit is done.)
        let answer = match call(&mut st, serde_json::json!({ "x": 10, "y": 10, "tolerance": 3, "softness": 0 })) {
            crate::api::Reply::Now(r) => r,
            crate::api::Reply::Later(n) => {
                st.finish_edits();
                let i = st.answered.iter().position(|(m, _)| *m == n).expect("not answered");
                st.answered.remove(i).1
            }
        };
        let answer = answer.expect("refused");
        assert_eq!(answer["steps"][0]["of"], "wand", "{answer}");
        assert_eq!([level(&st, 10, 10), level(&st, 320, 70), level(&st, 150, 150)], [FULL, FULL, 0]);
        let crate::api::Reply::Now(Err(why)) = call(&mut st, serde_json::json!({ "x": 500, "y": 10 })) else {
            panic!("not refused")
        };
        assert!(why.starts_with("magic_wand:") && why.contains("canvas"), "{why}");
    }

    #[test]
    fn the_wand_looks_at_a_pasted_image_kept_whole_as_it_shows() {
        use opal_core::document::{ImageObject, Layer, Object, ObjectKind, Position};
        let mut st = editor();
        // A red square, pasted at twice its size, kept whole, on a layer of its own.
        let red = opal_core::raster::RasterImage::from_pixels(20, 20, &[opal_core::tile::pixel_from_f32([1.0, 0.0, 0.0, 1.0]); 400]);
        let d = st.active_mut().unwrap();
        let _ = d.apply("Paste", |doc, ids| {
            let image = ImageObject {
                image: Arc::new(red),
                frame: IRect::from_size(20, 20),
                transform: opal_core::geom::Affine { a: 2.0, b: 0.0, c: 0.0, d: 2.0, e: 20.0, f: 200.0 },
                sampling: Default::default(),
            };
            let layer = Layer::with_objects(ids.layer(), "Pasted", vec![Object { id: ids.object(), kind: ObjectKind::Image(image) }]);
            doc.insert(Position { parent: None, index: 1 }, layer).map_err(|_| ())
        });
        // On the pasted layer, looking at it alone: the square as it shows, 40 × 40.
        wand(&mut st, [40.5, 220.5], Combine::Replace, 0.05, true);
        assert_eq!([level(&st, 25, 205), level(&st, 55, 235), level(&st, 65, 220), level(&st, 10, 10)], [FULL, FULL, 0, 0]);
    }
}
