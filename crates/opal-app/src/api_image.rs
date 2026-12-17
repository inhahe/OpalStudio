//! What the `image` query shows besides the image itself (see design.md, *Scripting*): what
//! is selected, drawn over the picture as its outline or as the window's red overlay, or
//! shown alone as a grey mask, at the size the picture is shown at.

use opal_core::geom::IRect;
use opal_core::mask::{Combine, HALF, Mask, Shape, fraction};
use rayon::prelude::*;

/// How what is selected shows in the picture the `image` query makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    /// Not at all.
    Unshown,
    /// Its outline drawn over the picture.
    Outline,
    /// The picture tinted red where it is not selected.
    Overlay,
    /// It alone, as a grey picture.
    Mask,
}

impl Selection {
    /// Its name, as the query's `selection` takes it.
    pub const NAMES: [&str; 4] = ["none", "outline", "overlay", "mask"];

    pub fn named(name: &str) -> Selection {
        match name {
            "outline" => Selection::Outline,
            "overlay" => Selection::Overlay,
            "mask" => Selection::Mask,
            _ => Selection::Unshown,
        }
    }
}

/// A picture of part of the document: `region` (document pixels), scaled to `width ×
/// height` (never enlarged).
#[derive(Clone, Copy, Debug)]
pub struct Picture {
    pub region: IRect,
    pub width: u32,
    pub height: u32,
}

impl Picture {
    /// How many of its pixels a document pixel is, across and down.
    pub fn scale(&self) -> [f64; 2] {
        [f64::from(self.width) / self.region.width() as f64, f64::from(self.height) / self.region.height() as f64]
    }

    /// The document pixels, along an axis, that pixel `i` of the `n` of the picture along it
    /// covers, of the `len` from `from` it shows: one at least.
    fn span(i: u32, n: u32, from: i64, len: i64) -> (i64, i64) {
        let at = |i: u32| from + (i64::from(i) * len) / i64::from(n);
        let a = at(i);
        (a, at(i + 1).max(a + 1))
    }

    /// How selected each of its pixels is by `mask`, row by row: the mean of the levels of
    /// the document pixels it covers.
    pub fn levels(&self, mask: &Mask) -> Vec<u16> {
        let r = self.region;
        let w = r.width() as usize;
        let columns: Vec<(usize, usize)> = (0..self.width)
            .map(|i| {
                let (a, b) = Picture::span(i, self.width, r.x0, r.width());
                ((a - r.x0) as usize, (b - r.x0) as usize)
            })
            .collect();
        (0..self.height)
            .into_par_iter()
            .flat_map_iter(|j| {
                let (y0, y1) = Picture::span(j, self.height, r.y0, r.height());
                let band = IRect::new(r.x0, y0, r.x1, y1);
                // A band of one level, as most are, is told from its tiles.
                if let Some(level) = mask.uniform_in(&band) {
                    return vec![level; columns.len()];
                }
                let levels = mask.levels_in(&band);
                let rows = (y1 - y0) as usize;
                columns
                    .iter()
                    .map(|&(a, b)| {
                        let sum: u64 = (0..rows)
                            .map(|y| levels[y * w + a..y * w + b].iter().map(|&l| u64::from(l)).sum::<u64>())
                            .sum();
                        (sum / ((b - a) * rows) as u64) as u16
                    })
                    .collect()
            })
            .collect()
    }
}

/// `doc`'s canvas, at `size` if given, as 8-bit straight RGBA, row by row: made as an
/// export makes it.
pub fn rgba8(doc: &opal_core::document::Document, size: Option<&opal_io::image_files::ExportSize>) -> Vec<u8> {
    let progress = opal_io::Progress::default();
    let mut rows = opal_io::image_files::Exported::new(doc, size, &progress).expect("not cancelled: no one can");
    let mut out = Vec::with_capacity(rows.width as usize * rows.height as usize * 4);
    while let Some(band) = rows.band() {
        out.extend(opal_io::pixels::pixels_to_rgba8(&band));
    }
    out
}

/// `mask` over `picture` as an 8-bit grey picture, row by row: white where wholly selected,
/// black where not at all.
pub fn grey(mask: &Mask, picture: &Picture) -> Vec<u8> {
    picture.levels(mask).par_iter().map(|&l| (fraction(l) * 255.0).round() as u8).collect()
}

/// Tints `rgba` (`picture`, 8-bit straight RGBA, row by row) red where `mask` does not select
/// it, by `opacity` where nothing is selected and less where partly, as View › Selection
/// Overlay does.
pub fn tint(rgba: &mut [u8], mask: &Mask, picture: &Picture, opacity: f32) {
    let levels = picture.levels(mask);
    rgba.par_chunks_exact_mut(4).zip(levels.par_iter()).for_each(|(p, &level)| {
        let a = (1.0 - fraction(level)) * opacity;
        let under = f32::from(p[3]) / 255.0;
        let out = a + under * (1.0 - a);
        if out > 0.0 {
            for (c, red) in [255.0, 0.0, 0.0].into_iter().enumerate() {
                p[c] = ((red * a + f32::from(p[c]) * under * (1.0 - a)) / out).round() as u8;
            }
            p[3] = (out * 255.0).round() as u8;
        }
    });
}

/// How long each dash of the outline [`outline`] draws is, in the picture's pixels.
const DASH: f64 = 4.0;

/// Draws over `rgba` (`picture`, 8-bit RGBA, row by row) where `mask` crosses half selected,
/// as the window's marching ants run (`Mask::outline`), standing still: a line two pixels
/// wide, straddling the edge, in dashes of black and white, which show on any picture.
pub fn outline(rgba: &mut [u8], mask: &Mask, picture: &Picture) {
    let [sx, sy] = picture.scale();
    let (x0, y0) = (picture.region.x0 as f64, picture.region.y0 as f64);
    let (w, h) = (i64::from(picture.width), i64::from(picture.height));
    let mut plot = |x: f64, y: f64, black: bool| {
        let (px, py) = ((x - 0.5).floor() as i64, (y - 0.5).floor() as i64);
        for (px, py) in [(px, py), (px + 1, py), (px, py + 1), (px + 1, py + 1)] {
            if (0..w).contains(&px) && (0..h).contains(&py) {
                let i = (py * w + px) as usize * 4;
                rgba[i..i + 4].copy_from_slice(if black { &[0, 0, 0, 255] } else { &[255, 255, 255, 255] });
            }
        }
    };
    // Only its contours near the picture are traced: the mask within a margin round what it
    // shows, whose edge there (no edge of the selection's) falls past the picture's, where
    // nothing is plotted.
    let margin = (3.0 / sx.min(sy)).ceil() as i64 + 2;
    let near = Mask::of(&Shape::rectangle(&picture.region.expand(margin).to_f(), false));
    for line in mask.combined(&near, Combine::Intersect).outline(HALF) {
        let points: Vec<[f64; 2]> = line.iter().map(|p| [(p[0] - x0) * sx, (p[1] - y0) * sy]).collect();
        // How far along the line its dashes have come.
        let mut along = 0.0;
        for (k, &a) in points.iter().enumerate() {
            let b = points[(k + 1) % points.len()];
            let len = (b[0] - a[0]).hypot(b[1] - a[1]);
            // Each half pixel, so that no pixel along it is missed.
            let steps = (len * 2.0).ceil().max(1.0) as usize;
            for s in 0..steps {
                let t = s as f64 / steps as f64;
                let black = ((along + len * t) / DASH) as i64 % 2 == 0;
                plot(a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, black);
            }
            along += len;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opal_core::mask::FULL;

    #[test]
    fn a_picture_s_pixels_are_as_selected_as_what_they_cover_on_average() {
        // The left half of a 4 × 2 rectangle selected, shown at 2 × 1: one pixel all, one none.
        let left = Mask::of(&Shape::rectangle(&IRect::new(0, 0, 2, 2).to_f(), false));
        let p = Picture { region: IRect::new(0, 0, 4, 2), width: 2, height: 1 };
        assert_eq!(p.levels(&left), [FULL, 0]);
        // A column selected of four shown as one: a quarter.
        let one = Mask::of(&Shape::rectangle(&IRect::new(1, 0, 2, 2).to_f(), false));
        let p = Picture { region: IRect::new(0, 0, 4, 2), width: 1, height: 1 };
        assert_eq!(p.levels(&one), [FULL / 4]);
        assert_eq!(grey(&one, &p), [64]);
    }

    #[test]
    fn the_outline_runs_along_the_edge_of_what_is_selected_in_black_and_white() {
        let mask = Mask::of(&Shape::rectangle(&IRect::new(4, 4, 12, 12).to_f(), false));
        let p = Picture { region: IRect::new(0, 0, 16, 16), width: 16, height: 16 };
        let mut rgba = vec![100u8; 16 * 16 * 4];
        outline(&mut rgba, &mask, &p);
        let at = |x: usize, y: usize| &rgba[(y * 16 + x) * 4..(y * 16 + x) * 4 + 4];
        let marked = |x, y| at(x, y) == [0, 0, 0, 255] || at(x, y) == [255, 255, 255, 255];
        // Either side of each edge, and nowhere far from one.
        assert!(marked(3, 8) && marked(4, 8) && marked(11, 8) && marked(12, 8) && marked(8, 3) && marked(8, 12));
        assert!(!marked(8, 8) && !marked(0, 0) && !marked(1, 8));
        let colors: std::collections::HashSet<&[u8]> = (4..12).map(|y| at(4, y)).collect();
        assert_eq!(colors.len(), 2, "not dashed in black and white");
    }

    #[test]
    fn a_picture_of_part_of_the_selection_outlines_only_its_edges_there() {
        let mask = Mask::of(&Shape::rectangle(&IRect::new(0, 0, 100, 100).to_f(), false));
        let unmarked = |region: IRect| {
            let p = Picture { region, width: 16, height: 16 };
            let mut rgba = vec![100u8; 16 * 16 * 4];
            outline(&mut rgba, &mask, &p);
            rgba.chunks_exact(4).filter(|px| px[0] != 100).count()
        };
        // Wholly inside what is selected: no line along the picture's edge, nor anywhere.
        assert_eq!(unmarked(IRect::new(40, 40, 56, 56)), 0);
        // Across the selection's right edge: there.
        assert!(unmarked(IRect::new(90, 40, 106, 56)) > 0);
    }

    #[test]
    fn the_overlay_tints_what_is_not_selected_red() {
        let mask = Mask::of(&Shape::rectangle(&IRect::new(0, 0, 1, 1).to_f(), false));
        let p = Picture { region: IRect::new(0, 0, 2, 1), width: 2, height: 1 };
        let mut rgba = vec![0, 0, 255, 255, 0, 0, 255, 255];
        tint(&mut rgba, &mask, &p, 0.5);
        assert_eq!(rgba, [0, 0, 255, 255, 128, 0, 128, 255]);
    }
}
