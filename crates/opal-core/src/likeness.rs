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
/// row. With `contiguous`, only what is joined to the seed by a side, through pixels that match
/// at least in part (each as much as it matches); else every pixel, wherever it is.
pub fn reach(
    pixels: &[Pixel],
    width: usize,
    height: usize,
    seed: (usize, usize),
    sample: usize,
    like: Likeness,
    contiguous: bool,
) -> Vec<f32> {
    assert_eq!(pixels.len(), width * height, "not a picture that size");
    assert!(seed.0 < width && seed.1 < height, "the seed is off the picture");
    let (x0, x1) = (seed.0.saturating_sub(sample), (seed.0 + sample).min(width - 1));
    let (y0, y1) = (seed.1.saturating_sub(sample), (seed.1 + sample).min(height - 1));
    let mut sum = [0.0f32; 4];
    for y in y0..=y1 {
        for x in x0..=x1 {
            let p = pixel_to_f32(pixels[y * width + x]);
            for (s, v) in sum.iter_mut().zip(p) {
                *s += v;
            }
        }
    }
    let n = ((x1 - x0 + 1) * (y1 - y0 + 1)) as f32;
    let target = compared(sum.map(|s| s / n));
    let mut levels: Vec<f32> =
        pixels.par_iter().map(|&p| like.of(distance(compared(pixel_to_f32(p)), target))).collect();
    if contiguous {
        let joined = joined(width, height, seed, |i| levels[i] > 0.0);
        for (l, j) in levels.iter_mut().zip(joined) {
            if !j {
                *l = 0.0;
            }
        }
    }
    levels
}

/// Which pixels of a picture `width` × `height` are joined to `seed` by a side, through pixels
/// `inside` says are (by their place, row after row): `true` for each, row after row; none if
/// the seed is not.
pub fn joined(width: usize, height: usize, seed: (usize, usize), inside: impl Fn(usize) -> bool) -> Vec<bool> {
    let mut reached = vec![false; width * height];
    let like = |x: usize, y: usize| inside(y * width + x);
    let mut stack = vec![seed];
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
        // From the middle: the black alone, joined; anywhere, the near-black dot too.
        let joined = reach(&pixels, w, h, (4, 4), 0, hard, true);
        assert_eq!(count(&joined), 9);
        let anywhere = reach(&pixels, w, h, (4, 4), 0, hard, false);
        assert_eq!(count(&anywhere), 10);
        assert_eq!(anywhere[8 * w + 8], 1.0);
        // From the white: round the ring, not through it.
        let white = reach(&pixels, w, h, (0, 0), 0, hard, true);
        assert_eq!(count(&white), w * h - 25 - 1);
        // Softness: the grey matches the black in part, so the black reaches into it.
        let soft = reach(&pixels, w, h, (4, 4), 0, Likeness { tolerance: 0.05, softness: 0.6 }, true);
        let grey = soft[2 * w + 4];
        assert!(grey > 0.0 && grey < 1.0, "{grey}");
        // A sample of 3 × 3 at the ring's corner: the mean of black and grey, matching neither
        // wholly within a small tolerance.
        let mean = reach(&pixels, w, h, (3, 3), 1, hard, false);
        assert_eq!(mean[4 * w + 4], 0.0);
        // A seed that is not matched (a sample unlike it) reaches nothing, joined.
        assert_eq!(count(&reach(&pixels, w, h, (3, 3), 1, hard, true)), 0);
    }
}
