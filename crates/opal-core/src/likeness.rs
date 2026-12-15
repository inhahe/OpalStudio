//! How alike each pixel of a picture is to the colour sampled where it is clicked: the magic
//! wand's matching, and the Fill tool's (design.md, *Color match*). Colours are compared in
//! OKLab with Ottosson's corrected lightness ([`opal_color::linear_srgb_to_oklrab`]: near
//! black as the eye sees it), straight (not premultiplied), weighted by how opaque the less
//! opaque of the two is, their opacities compared too; so black is 1 from white, and 1 from
//! transparency. A pixel matches wholly within the tolerance, then less and less across the
//! softness beyond it, so that a selection or a fill's edge is soft where the colours blend.

use crate::tile::{Pixel, PixelF32, pixel_to_f32};
use rayon::prelude::*;

/// How alike a colour must be to the sample to match, each distance a share of the way from
/// black to white.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Likeness {
    /// How far from the sample a colour still matches wholly.
    pub tolerance: f32,
    /// How far beyond the tolerance it still matches in part, less the farther it is: 0
    /// makes the edge hard.
    pub softness: f32,
}

impl Likeness {
    /// How much a colour `d` from the sample matches, from 0 to 1: wholly within the
    /// tolerance, falling off smoothly (a smoothstep) across the softness, not at all past it.
    pub fn of(&self, d: f32) -> f32 {
        if d <= self.tolerance {
            return 1.0;
        }
        if self.softness <= 0.0 {
            return 0.0;
        }
        let t = ((d - self.tolerance) / self.softness).min(1.0);
        1.0 - t * t * (3.0 - 2.0 * t)
    }
}

/// A colour as it is compared: Lr, a and b (straight), and its opacity.
pub type Compared = [f32; 4];

/// `p` (linear, premultiplied) as it is compared. A transparent pixel has no colour to speak
/// of: its colour counts for nothing (see [`distance`]).
pub fn compared(p: PixelF32) -> Compared {
    let a = p[3].clamp(0.0, 1.0);
    if a <= 0.0 {
        return [0.0; 4];
    }
    let rgb = [0, 1, 2].map(|i| f64::from((p[i] / a).max(0.0)));
    let [l, ga, b] = opal_color::linear_srgb_to_oklrab(rgb);
    [l as f32, ga as f32, b as f32, a]
}

/// How far apart two colours are, as compared: 0 the same; 1 black from white, or an opaque
/// colour from transparency. Their colours count as much as the less opaque of them shows.
pub fn distance(x: Compared, y: Compared) -> f32 {
    let w = x[3].min(y[3]);
    let colour = (x[0] - y[0]).powi(2) + (x[1] - y[1]).powi(2) + (x[2] - y[2]).powi(2);
    (w * w * colour + (x[3] - y[3]).powi(2)).sqrt()
}

/// How much each pixel of `pixels` (`width` × `height`, row after row) matches `like` the
/// colour sampled at `seed`: the mean of the pixels `sample` or fewer away from it across and
/// down (0, the seed alone; 1, the 3 × 3 round it; cut to the picture). From 0 to 1, row after
/// row; `None` if `stop` said to stop.
///
/// With `contiguous`, only what is joined to the pixels of the sample that match wholly (the
/// seed itself, if it does): first through the pixels that match wholly; then, from what that
/// reached, through those that match in part, the soft edge round it, each as much as it
/// matches, but never on into a region the first did not reach. (Else the softness would carry
/// a fill or a selection across an edge it only softens.) Without, every pixel, wherever it is.
#[allow(clippy::too_many_arguments)]
pub fn reach(
    pixels: &[Pixel],
    width: usize,
    height: usize,
    seed: (usize, usize),
    sample: usize,
    like: Likeness,
    contiguous: bool,
    stop: &(dyn Fn() -> bool + Sync),
) -> Option<Vec<f32>> {
    assert_eq!(pixels.len(), width * height, "not a picture that size");
    assert!(seed.0 < width && seed.1 < height, "the seed is off the picture");
    let (x0, x1) = (seed.0.saturating_sub(sample), (seed.0 + sample).min(width - 1));
    let (y0, y1) = (seed.1.saturating_sub(sample), (seed.1 + sample).min(height - 1));
    let window = || (y0..=y1).flat_map(move |y| (x0..=x1).map(move |x| y * width + x));
    let mut sum = [0.0f32; 4];
    for i in window() {
        for (s, v) in sum.iter_mut().zip(pixel_to_f32(pixels[i])) {
            *s += v;
        }
    }
    let n = ((x1 - x0 + 1) * (y1 - y0 + 1)) as f32;
    let target = compared(sum.map(|s| s / n));
    // (A piece at a time, so that `stop` is heard.)
    let pieces: Option<Vec<Vec<f32>>> = pixels
        .par_chunks(1 << 16)
        .map(|piece| {
            (!stop()).then(|| piece.iter().map(|&p| like.of(distance(compared(pixel_to_f32(p)), target))).collect())
        })
        .collect();
    let mut levels: Vec<f32> = pieces?.concat();
    if contiguous {
        let whole = |i: usize| levels[i] >= 1.0;
        let seeds: Vec<usize> = window().filter(|&i| whole(i)).collect();
        let mut reached = joined(width, height, &seeds, whole);
        spread(width, height, &mut reached, |i| levels[i] > 0.0 && levels[i] < 1.0);
        for (l, r) in levels.iter_mut().zip(reached) {
            if !r {
                *l = 0.0;
            }
        }
    }
    Some(levels)
}

/// Adds to `reached` (of a picture `width` × `height`, row after row) the pixels `through` says
/// may be crossed that are joined to it by a side through such pixels.
fn spread(width: usize, height: usize, reached: &mut [bool], through: impl Fn(usize) -> bool) {
    let beside = |i: usize| {
        let (x, y) = (i % width, i / width);
        [
            (x > 0).then(|| i - 1),
            (x + 1 < width).then(|| i + 1),
            (y > 0).then(|| i - width),
            (y + 1 < height).then(|| i + width),
        ]
        .into_iter()
        .flatten()
    };
    let mut next: Vec<usize> =
        (0..width * height).filter(|&i| !reached[i] && through(i) && beside(i).any(|b| reached[b])).collect();
    for &i in &next {
        reached[i] = true;
    }
    while let Some(i) = next.pop() {
        for b in beside(i) {
            if !reached[b] && through(b) {
                reached[b] = true;
                next.push(b);
            }
        }
    }
}

/// Which pixels of a picture `width` × `height` are joined to one of `seeds` (their places, row
/// after row) by a side, through pixels `inside` says are: `true` for each, row after row; none
/// from a seed that is not.
pub fn joined(width: usize, height: usize, seeds: &[usize], inside: impl Fn(usize) -> bool) -> Vec<bool> {
    let mut reached = vec![false; width * height];
    let like = |x: usize, y: usize| inside(y * width + x);
    let mut stack: Vec<(usize, usize)> = seeds.iter().map(|&i| (i % width, i / width)).collect();
    // A run of a row at a time, the rows above and below it looked along.
    while let Some((x, y)) = stack.pop() {
        if reached[y * width + x] || !like(x, y) {
            continue;
        }
        let (mut l, mut r) = (x, x);
        while l > 0 && !reached[y * width + l - 1] && like(l - 1, y) {
            l -= 1;
        }
        while r + 1 < width && !reached[y * width + r + 1] && like(r + 1, y) {
            r += 1;
        }
        for i in l..=r {
            reached[y * width + i] = true;
        }
        for ny in [y.wrapping_sub(1), y + 1] {
            if ny >= height {
                continue;
            }
            let mut i = l;
            while i <= r {
                if !reached[ny * width + i] && like(i, ny) {
                    stack.push((i, ny));
                    // (One a run: its neighbours are found from it.)
                    while i <= r && like(i, ny) {
                        i += 1;
                    }
                } else {
                    i += 1;
                }
            }
        }
    }
    reached
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tile::pixel_from_f32;

    /// sRGB 8-bit `[r, g, b]` at opacity `a` as a pixel.
    fn px(rgb: [u8; 3], a: f32) -> Pixel {
        let lin = |v: u8| opal_color::srgb_decode(f64::from(v) / 255.0) as f32 * a;
        pixel_from_f32([lin(rgb[0]), lin(rgb[1]), lin(rgb[2]), a])
    }

    #[test]
    fn colours_are_as_far_apart_as_the_eye_sees_and_transparency_is_far_from_black() {
        let at = |rgb: [u8; 3], a: f32| compared(pixel_to_f32(px(rgb, a)));
        let black = at([0, 0, 0], 1.0);
        assert!((distance(black, at([255, 255, 255], 1.0)) - 1.0).abs() < 1e-3);
        assert!((distance(black, at([0, 0, 0], 0.0)) - 1.0).abs() < 1e-6, "transparency is black");
        // A near-black, close to black; transparent pixels alike whatever their colour.
        assert!(distance(black, at([2, 2, 2], 1.0)) < 0.03);
        assert_eq!(distance(at([255, 0, 0], 0.0), at([0, 0, 255], 0.0)), 0.0);
        // Half opaque: half the colour counts.
        let half = distance(at([255, 255, 255], 0.5), at([0, 0, 0], 0.5));
        assert!((half - 0.5).abs() < 1e-3, "{half}");
        // Matching: wholly within the tolerance, smoothly less across the softness.
        let like = Likeness { tolerance: 0.1, softness: 0.1 };
        assert_eq!((like.of(0.05), like.of(0.1), like.of(0.2), like.of(0.5)), (1.0, 1.0, 0.0, 0.0));
        assert!((like.of(0.15) - 0.5).abs() < 1e-6);
        assert_eq!(Likeness { tolerance: 0.1, softness: 0.0 }.of(0.1001), 0.0);
    }

    #[test]
    fn a_wand_reaches_what_is_like_its_seed_joined_to_it_or_anywhere() {
        // A grey ring round a black middle, white round it, and a near-black dot in the
        // corner, apart from the middle.
        let (w, h) = (9, 9);
        let pixels: Vec<Pixel> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let ring = x == 2 || x == 6 || y == 2 || y == 6;
                let inside = (2..=6).contains(&x) && (2..=6).contains(&y);
                match (inside && ring, inside, (x, y) == (8, 8)) {
                    (_, _, true) => px([2, 2, 2], 1.0),
                    (true, _, _) => px([128, 128, 128], 1.0),
                    (_, true, _) => px([0, 0, 0], 1.0),
                    _ => px([250, 250, 250], 1.0),
                }
            })
            .collect();
        let hard = Likeness { tolerance: 0.05, softness: 0.0 };
        let count = |l: &[f32]| l.iter().filter(|&&v| v > 0.0).count();
        let reach = |pixels: &[Pixel], seed, sample, like, contiguous| {
            reach(pixels, w, h, seed, sample, like, contiguous, &|| false).expect("not stopped")
        };
        // From the middle: the black alone, joined; anywhere, the near-black dot too.
        let joined = reach(&pixels, (4, 4), 0, hard, true);
        assert_eq!(count(&joined), 9);
        let anywhere = reach(&pixels, (4, 4), 0, hard, false);
        assert_eq!(count(&anywhere), 10);
        assert_eq!(anywhere[8 * w + 8], 1.0);
        // From the white: round the ring, not through it.
        let white = reach(&pixels, (0, 0), 0, hard, true);
        assert_eq!(count(&white), w * h - 25 - 1);
        // Softness: the grey matches the black in part, so the black reaches into it.
        let soft = reach(&pixels, (4, 4), 0, Likeness { tolerance: 0.05, softness: 0.6 }, true);
        let grey = soft[2 * w + 4];
        assert!(grey > 0.0 && grey < 1.0, "{grey}");
        // A sample of 3 × 3 at the ring's corner: the mean of black and grey, matching neither
        // wholly within a small tolerance.
        let mean = reach(&pixels, (3, 3), 1, hard, false);
        assert_eq!(mean[4 * w + 4], 0.0);
        // A sample nothing round the seed matches wholly reaches nothing, joined.
        assert_eq!(count(&reach(&pixels, (3, 3), 1, hard, true)), 0);
        // Asked to stop: nothing.
        assert!(super::reach(&pixels, w, h, (4, 4), 0, hard, true, &|| true).is_none());
    }

    #[test]
    fn a_grain_clicked_reaches_the_area_its_sample_matches_and_softness_does_not_cross_an_edge() {
        let (w, h) = (9, 9);
        let count = |l: &[f32]| l.iter().filter(|&&v| v > 0.0).count();
        let hard = Likeness { tolerance: 0.08, softness: 0.0 };
        // Black, with a grey grain clicked: unlike the 3 × 3's mean itself, but its black is.
        let grain: Vec<Pixel> =
            (0..w * h).map(|i| if i == 4 * w + 4 { px([40, 40, 40], 1.0) } else { px([0, 0, 0], 1.0) }).collect();
        let r = reach(&grain, w, h, (4, 4), 1, hard, true, &|| false).unwrap();
        assert_eq!(r[4 * w + 4], 0.0, "the grain matched");
        assert_eq!(count(&r), w * h - 1, "the black round it not reached");
        // White, a light grey column (20% from white), white beyond: the column matches in
        // part, the white beyond it not at all.
        let column: Vec<Pixel> =
            (0..w * h).map(|i| if i % w == 4 { px([190, 190, 190], 1.0) } else { px([255, 255, 255], 1.0) }).collect();
        let d = distance(compared(pixel_to_f32(column[4])), compared(pixel_to_f32(column[0])));
        assert!((0.15..0.25).contains(&d), "{d}");
        let r = reach(&column, w, h, (0, 0), 0, Likeness { tolerance: 0.1, softness: 0.15 }, true, &|| false).unwrap();
        assert!(r[4] > 0.0 && r[4] < 1.0, "the column {}", r[4]);
        assert_eq!(r[6], 0.0, "carried across the column");
        assert_eq!(count(&r), 4 * h + h);
    }
}
