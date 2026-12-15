//! What the tools that pick pixels by their colour share (design.md, *Color match*; the Magic
//! Wand and the Fill tool): how alike a colour must be, as their settings and the scripts give
//! it in percent, the sample's size, and the pixels looked at.

use opal_core::document::{Document, LayerId};
use opal_core::geom::IRect;
use opal_core::likeness::Likeness;
use opal_core::tile::Pixel;
use std::sync::Arc;

/// A tolerance and a softness given in percent of the way from black to white, as matched.
pub(crate) fn in_percent(tolerance: f64, softness: f64) -> Likeness {
    let share = |p: f64| (p / 100.0).clamp(0.0, 1.0) as f32;
    Likeness { tolerance: share(tolerance), softness: share(softness) }
}

/// The tolerance and softness settings `s` give under the keys `tolerance` and `softness`
/// (each in percent).
pub(crate) fn likeness(s: &crate::settings::Settings, tolerance: &str, softness: &str) -> Likeness {
    in_percent(s.f64(tolerance), s.f64(softness))
}

/// How far round the pixel clicked a sample `side` pixels across reaches (1, the pixel; 3, 5
/// or 11, the square round it), if it is one of those.
pub(crate) fn sample_reach(side: u32) -> Option<usize> {
    match side {
        1 => Some(0),
        3 => Some(1),
        5 => Some(2),
        11 => Some(5),
        _ => None,
    }
}

/// The pixels on `canvas` that decide what is like the one clicked: the image as it shows
/// (`image`), or else layer `layer` of `doc` as it would show alone, whatever its objects (a
/// pasted image kept whole too), its visibility or its opacity. Row after row; composited as
/// `progress` shows, and stopped if it is cancelled.
pub(crate) fn looked_at(
    doc: &Document,
    layer: Option<LayerId>,
    image: bool,
    canvas: &IRect,
    progress: &opal_io::Progress,
) -> Result<Vec<Pixel>, String> {
    let shown = if image {
        crate::edits::composited(&doc.layers, Some(canvas), progress)?
    } else {
        let l = layer.and_then(|l| doc.layer(l)).ok_or("Choose a layer to look at (or look at the image).")?;
        let mut alone = l.clone();
        alone.visible = true;
        alone.opacity = 1.0;
        crate::edits::composited(&[Arc::new(alone)], Some(canvas), progress)?
    };
    Ok(shown.read_rect(canvas))
}
