//! Painting (design.md, *Painting and retouching tools*): the brush engine every painting
//! tool is a preset of. A stroke lays dabs of the brush's tip along its path, each adding to
//! how much of every pixel the stroke covers (its flow, gathered as paint builds up); what the
//! stroke paints is that coverage at the stroke's opacity, as much as the selection lets it,
//! over the bitmap as it was when the stroke began. Painting is in linear light, premultiplied,
//! as the image's pixels are.

use crate::geom::IRect;
use crate::mask::Mask;
use crate::raster::RasterImage;
use crate::tile::{PixelF32, TILE_PIXELS, TILE_SIZE, Tile, TileCoord};
use rayon::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;

/// A brush: its tip, and how it lays paint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brush {
    /// The tip's diameter, in pixels.
    pub size: f64,
    /// How much of the tip, from its middle, is wholly paint (0 to 1): the rest falls off
    /// smoothly to its edge.
    pub hardness: f32,
    /// The most a stroke covers a pixel with paint (0 to 1), however often it passes.
    pub opacity: f32,
    /// How much each dab adds to what a pixel is covered (0 to 1).
    pub flow: f32,
    /// How far apart dabs are laid, as a fraction of the tip's diameter.
    pub spacing: f64,
    /// Whether the tip's edge is smooth; without, each pixel is painted or not, by its middle
    /// (the Pencil).
    pub antialias: bool,
}

impl Brush {
    /// How much a dab covers a pixel whose middle is `d` pixels from the dab's middle.
    /// (Without antialiasing, the dab's middle is that of the pixel it is in: see
    /// [`Stroke::to`].)
    fn tip(&self, d: f64) -> f32 {
        let r = self.size / 2.0;
        if !self.antialias {
            // The pixel the dab is in at least: a pencil a pixel wide paints a pixel.
            return if d <= r.max(0.5) { 1.0 } else { 0.0 };
        }
        // The edge smoothed over a pixel; a tip smaller than a pixel covers what it is wide.
        let edge = (r - d + 0.5).clamp(0.0, 1.0) as f32;
        if edge == 0.0 {
            return 0.0;
        }
        let small = (r * 2.0).min(1.0) as f32;
        let t = (d / r.max(1e-9)) as f32;
        let h = self.hardness.clamp(0.0, 1.0);
        // (A tip no wider than a pixel or two has no falloff to speak of: its edge is it.)
        let soft = if t <= h || h >= 1.0 || r <= 1.0 {
            1.0
        } else {
            // Smoothly from 1 at `h` to 0 at the edge.
            let u = ((t - h) / (1.0 - h)).clamp(0.0, 1.0);
            1.0 - u * u * (3.0 - 2.0 * u)
        };
        edge * soft * small
    }
}

/// What a stroke paints with.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Paint {
    /// A color, linear and not premultiplied.
    Color(PixelF32),
    /// Taking away: what it covers made transparent.
    Erase,
}

impl Paint {
    /// The pixel `p` (premultiplied) with this paint laid over it, covering it `e` (0 to 1).
    fn over(self, p: PixelF32, e: f32) -> PixelF32 {
        match self {
            Paint::Color([r, g, b, a]) => {
                let c = [r * a, g * a, b * a, a];
                std::array::from_fn(|i| c[i] * e + p[i] * (1.0 - a * e))
            }
            Paint::Erase => p.map(|v| v * (1.0 - e)),
        }
    }
}

/// A stroke being painted on a bitmap (a pixel object's, its pixel `(0, 0)` at `offset` in the
/// document): what the bitmap was as it began, how much of each pixel the stroke covers so
/// far, and the bitmap as it leaves it.
#[derive(Clone)]
pub struct Stroke {
    pub brush: Brush,
    pub paint: Paint,
    before: Arc<RasterImage>,
    offset: [i64; 2],
    /// What may be painted: the selection's mask, if anything is selected.
    within: Option<Arc<Mask>>,
    /// How much of each pixel the stroke covers, for the tiles it has touched.
    cover: HashMap<TileCoord, Box<[f32]>>,
    /// The bitmap as the stroke leaves it.
    out: RasterImage,
    /// Where the last dab was laid, and how far along the path since.
    last: Option<[f64; 2]>,
    gone: f64,
}

impl Stroke {
    /// A stroke of `brush` with `paint` on `before` (at `offset`), painting only within
    /// `within` (a mask in document coordinates) if given.
    pub fn new(
        brush: Brush,
        paint: Paint,
        before: Arc<RasterImage>,
        offset: [i64; 2],
        within: Option<Arc<Mask>>,
    ) -> Stroke {
        let out = (*before).clone();
        Stroke { brush, paint, before, offset, within, cover: HashMap::new(), out, last: None, gone: 0.0 }
    }

    /// Carries the stroke on to `to` (document coordinates): dabs laid along the way, as far
    /// apart as the brush's spacing (the first where the stroke begins). The tiles it touched
    /// are made anew. Whether anything changed.
    pub fn to(&mut self, to: [f64; 2]) -> bool {
        let step = (self.brush.size * self.brush.spacing).max(0.5);
        let mut dabs = Vec::new();
        match self.last {
            None => {
                dabs.push(to);
                self.last = Some(to);
            }
            Some(from) => {
                let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
                let len = dx.hypot(dy);
                if len == 0.0 {
                    return false;
                }
                // Dabs every `step` along the way, carrying on from the last one laid.
                let mut at = step - self.gone;
                while at <= len {
                    dabs.push([from[0] + dx * at / len, from[1] + dy * at / len]);
                    at += step;
                }
                // How far the path has gone past the last dab (carried to the next move).
                self.gone = len - (at - step);
                self.last = Some(to);
            }
        }
        self.dab_all(&dabs)
    }

    /// Lays `dabs` (document coordinates), and makes the tiles they touched anew.
    fn dab_all(&mut self, dabs: &[[f64; 2]]) -> bool {
        if dabs.is_empty() {
            return false;
        }
        let r = self.brush.size / 2.0 + 1.0;
        // Each tile the dabs reach, with the dabs that reach it (in the bitmap's own pixels;
        // without antialiasing, at the middle of the pixel each is in).
        let mut reach: HashMap<TileCoord, Vec<[f64; 2]>> = HashMap::new();
        let tile = f64::from(TILE_SIZE);
        for &[x, y] in dabs {
            let (mut x, mut y) = (x - self.offset[0] as f64, y - self.offset[1] as f64);
            if !self.brush.antialias {
                (x, y) = (x.floor() + 0.5, y.floor() + 0.5);
            }
            let (x0, y0) = (((x - r) / tile).floor() as i32, ((y - r) / tile).floor() as i32);
            let (x1, y1) = (((x + r) / tile).floor() as i32, ((y + r) / tile).floor() as i32);
            for ty in y0..=y1 {
                for tx in x0..=x1 {
                    reach.entry(TileCoord { x: tx, y: ty }).or_default().push([x, y]);
                }
            }
        }
        // Each tile's coverage carried on by the dabs that reach it.
        let brush = self.brush;
        // (Each tile, its coverage, and the dabs that reach it.)
        let mut tiles: Vec<_> = reach
            .into_iter()
            .map(|(c, ds)| (c, self.cover.remove(&c).unwrap_or_else(|| vec![0.0; TILE_PIXELS].into_boxed_slice()), ds))
            .collect();
        tiles.par_iter_mut().for_each(|(c, cover, ds)| {
            let origin = [i64::from(c.x) * i64::from(TILE_SIZE), i64::from(c.y) * i64::from(TILE_SIZE)];
            for &[cx, cy] in ds.iter() {
                let s = i64::from(TILE_SIZE);
                let lo = |v: f64, o: i64| (((v - r).floor() as i64) - o).clamp(0, s);
                let hi = |v: f64, o: i64| (((v + r).ceil() as i64) - o + 1).clamp(0, s);
                for py in lo(cy, origin[1])..hi(cy, origin[1]) {
                    for px in lo(cx, origin[0])..hi(cx, origin[0]) {
                        let (mx, my) = ((origin[0] + px) as f64 + 0.5, (origin[1] + py) as f64 + 0.5);
                        let a = brush.tip((mx - cx).hypot(my - cy)) * brush.flow;
                        if a > 0.0 {
                            let i = (py * s + px) as usize;
                            cover[i] += a * (1.0 - cover[i]);
                        }
                    }
                }
            }
        });
        let made: Vec<(TileCoord, Option<Arc<Tile>>)> =
            tiles.par_iter().map(|(c, cover, _)| (*c, self.tile_out(*c, cover))).collect();
        let mut changed = false;
        for (c, tile) in made {
            if self.out.tile(c).map(Arc::as_ptr) != tile.as_ref().map(Arc::as_ptr) {
                changed = true;
            }
            self.out.set_tile(c, tile);
        }
        self.cover.extend(tiles.into_iter().map(|(c, cover, _)| (c, cover)));
        changed
    }

    /// Tile `c` of the bitmap as the stroke leaves it, `cover` how much the stroke covers its
    /// pixels.
    fn tile_out(&self, c: TileCoord, cover: &[f32]) -> Option<Arc<Tile>> {
        let area = c.rect(0).translate(self.offset[0], self.offset[1]);
        lay_tile(self.before.tile(c), &area, cover, self.paint, self.brush.opacity, self.within.as_deref())
    }

    /// The bitmap as the stroke leaves it.
    pub fn result(&self) -> &RasterImage {
        &self.out
    }
}

/// A tile (`before`; none, transparent) lying over `area` of the document, with `paint` laid
/// over it as much as `cover` says (each pixel's, 0 to 1), at `opacity`, as much as `within`
/// (the selection's mask) lets it.
fn lay_tile(
    before: Option<&Arc<Tile>>,
    area: &IRect,
    cover: &[f32],
    paint: Paint,
    opacity: f32,
    within: Option<&Mask>,
) -> Option<Arc<Tile>> {
    let selected: Option<Vec<u16>> = match within {
        None => None,
        Some(m) => match m.uniform_in(area) {
            Some(0) => return before.cloned(),
            Some(u16::MAX) => None,
            _ => Some(m.levels_in(area)),
        },
    };
    if cover.iter().all(|&c| c == 0.0) {
        return before.cloned();
    }
    let mut px = vec![[0.0f32; 4]; TILE_PIXELS];
    if let Some(t) = before {
        t.to_f32(&mut px);
    }
    let opacity = opacity.clamp(0.0, 1.0);
    let mut changed = false;
    for (i, p) in px.iter_mut().enumerate() {
        let s = selected.as_ref().map_or(1.0, |l| f32::from(l[i]) / f32::from(u16::MAX));
        let e = cover[i] * opacity * s;
        if e > 0.0 {
            let new = paint.over(*p, e);
            changed |= new != *p;
            *p = new;
        }
    }
    // (Kept as it was, 8-bit tiles too, and shared with the state before.)
    if !changed {
        return before.cloned();
    }
    let t = Tile::from_f32(&px);
    (!t.is_transparent()).then(|| Arc::new(t))
}

/// `before` (a pixel object's bitmap, its pixel `(0, 0)` at `offset` in the document) with
/// `paint` laid over `area` (document coordinates) as much as `cover` says of each pixel there
/// (0 to 1), at `opacity`, as much as `within` (the selection's mask) lets it: what a fill
/// paints. Tiles beyond `area` are left as they are, shared.
pub fn lay(
    before: &RasterImage,
    offset: [i64; 2],
    area: &IRect,
    cover: &(dyn Fn(i64, i64) -> f32 + Sync),
    paint: Paint,
    opacity: f32,
    within: Option<&Mask>,
) -> RasterImage {
    let own = area.translate(-offset[0], -offset[1]);
    let coords: Vec<TileCoord> = TileCoord::covering(&own, 0).collect();
    let made: Vec<(TileCoord, Option<Arc<Tile>>)> = coords
        .into_par_iter()
        .map(|c| {
            let t = c.rect(0);
            let doc = t.translate(offset[0], offset[1]);
            let covered: Vec<f32> = (doc.y0..doc.y1)
                .flat_map(|y| (doc.x0..doc.x1).map(move |x| (x, y)))
                .map(|(x, y)| if area.contains(x, y) { cover(x, y) } else { 0.0 })
                .collect();
            (c, lay_tile(before.tile(c), &doc, &covered, paint, opacity, within))
        })
        .collect();
    let mut out = before.clone();
    for (c, tile) in made {
        out.set_tile(c, tile);
    }
    out
}

/// Which pixels a fill from `seed` reaches in a picture `width` × `height` (sRGB, 8 bits a
/// channel, not premultiplied, row after row): those whose every channel, opacity too, is
/// within `tolerance` of the seed's, joined to it side by side (`contiguous`) or anywhere.
/// Row after row, `true` for each reached.
pub fn flood(
    pixels: &[[u8; 4]],
    width: usize,
    height: usize,
    seed: (usize, usize),
    tolerance: u8,
    contiguous: bool,
) -> Vec<bool> {
    assert_eq!(pixels.len(), width * height, "not a picture that size");
    let at = |x: usize, y: usize| pixels[y * width + x];
    let s = at(seed.0, seed.1);
    let like = |p: [u8; 4]| p.iter().zip(s).all(|(&a, b)| a.abs_diff(b) <= tolerance);
    if !contiguous {
        return pixels.iter().map(|&p| like(p)).collect();
    }
    let mut reached = vec![false; width * height];
    let mut stack = vec![seed];
    // A run of a row at a time, the rows above and below it looked along.
    while let Some((x, y)) = stack.pop() {
        if reached[y * width + x] || !like(at(x, y)) {
            continue;
        }
        let (mut l, mut r) = (x, x);
        while l > 0 && !reached[y * width + l - 1] && like(at(l - 1, y)) {
            l -= 1;
        }
        while r + 1 < width && !reached[y * width + r + 1] && like(at(r + 1, y)) {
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
                if !reached[ny * width + i] && like(at(i, ny)) {
                    stack.push((i, ny));
                    // (One a run: its neighbours are found from it.)
                    while i <= r && like(at(i, ny)) {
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
    use crate::tile::pixel_to_f32;

    #[test]
    fn a_fill_reaches_what_is_like_its_seed_joined_to_it_or_anywhere() {
        // A grey ring of white round a black middle, and white beyond it in a corner.
        let (w, h) = (9, 9);
        let px: Vec<[u8; 4]> = (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let ring = x == 2 || x == 6 || y == 2 || y == 6;
                let inside = (2..=6).contains(&x) && (2..=6).contains(&y);
                match (inside && ring, inside) {
                    (true, _) => [128, 128, 128, 255],
                    (_, true) => [0, 0, 0, 255],
                    _ => [250, 250, 250, 255],
                }
            })
            .collect();
        let joined = flood(&px, w, h, (0, 0), 10, true);
        assert!(joined[0] && joined[8 * w + 8] && !joined[4 * w + 4] && !joined[2 * w + 2]);
        assert_eq!(joined.iter().filter(|&&r| r).count(), w * h - 25);
        let inside = flood(&px, w, h, (4, 4), 0, true);
        assert_eq!(inside.iter().filter(|&&r| r).count(), 9);
        // Anywhere: the grey too, within a tolerance that takes it in.
        let anywhere = flood(&px, w, h, (4, 4), 128, false);
        assert_eq!(anywhere.iter().filter(|&&r| r).count(), 25);
    }

    #[test]
    fn a_fill_lays_paint_over_what_it_covers_within_the_selection() {
        use crate::mask::Shape;
        let area = IRect::new(0, 0, 300, 100);
        let top = Mask::of(&Shape::rectangle(&IRect::new(0, 0, 300, 50).to_f(), false));
        let half = |x: i64, _: i64| if x < 150 { 1.0 } else { 0.0 };
        let out = lay(&RasterImage::new(), [0, 0], &area, &half, RED, 0.5, Some(&top));
        assert!((pixel_to_f32(out.pixel(10, 10))[3] - 0.5).abs() < 1e-3);
        assert_eq!(pixel_to_f32(out.pixel(200, 10)), [0.0; 4], "painted what it does not cover");
        assert_eq!(pixel_to_f32(out.pixel(10, 70)), [0.0; 4], "painted outside the selection");
        assert_eq!(pixel_to_f32(out.pixel(10, 300)), [0.0; 4]);
        // Laid where it was already, or where nothing covers: the tiles as they were.
        let again = lay(&out, [0, 0], &area, &half, Paint::Color([1.0, 0.0, 0.0, 1.0]), 1.0, None);
        let after = lay(&again, [0, 0], &area, &half, Paint::Color([1.0, 0.0, 0.0, 1.0]), 1.0, None);
        let shared =
            |a: &RasterImage, b: &RasterImage| a.tiles().all(|(c, t)| b.tile(c).is_some_and(|u| Arc::ptr_eq(t, u)));
        assert!(shared(&again, &after) && after.tile_count() == again.tile_count(), "made anew though nothing changed");
        let none = lay(&out, [0, 0], &area, &|_, _| 0.0, RED, 1.0, None);
        assert!(shared(&out, &none), "made anew though nothing covered");
    }

    fn brush() -> Brush {
        Brush { size: 20.0, hardness: 1.0, opacity: 1.0, flow: 1.0, spacing: 0.1, antialias: true }
    }

    const RED: Paint = Paint::Color([1.0, 0.0, 0.0, 1.0]);

    fn at(img: &RasterImage, x: i64, y: i64) -> PixelF32 {
        pixel_to_f32(img.pixel(x, y))
    }

    #[test]
    fn a_dab_paints_a_round_tip_its_edge_smooth() {
        // (Its middle where a pixel's corner is: pixel 109's middle is 10 from it.)
        let mut s = Stroke::new(brush(), RED, Arc::new(RasterImage::new()), [0, 0], None);
        assert!(s.to([99.5, 100.5]));
        let img = s.result();
        assert!((at(img, 100, 100)[0] - 1.0).abs() < 1e-3 && (at(img, 100, 100)[3] - 1.0).abs() < 1e-3);
        // Outside the tip, nothing; on its edge (10 from the middle), half.
        assert_eq!(at(img, 115, 100), [0.0; 4]);
        let edge = at(img, 109, 100)[3];
        assert!(edge > 0.2 && edge < 0.8, "{edge}");
        // The Pencil: each pixel painted or not.
        let mut s = Stroke::new(Brush { antialias: false, ..brush() }, RED, Arc::new(RasterImage::new()), [0, 0], None);
        s.to([100.0, 100.0]);
        let alpha: std::collections::HashSet<u32> =
            (85..115).map(|x| (at(s.result(), x, 100)[3] * 1000.0) as u32).collect();
        assert!(alpha.iter().all(|&a| a == 0 || a == 1000), "{alpha:?}");
        // A pencil a pixel wide: one pixel, wherever in it the dab falls, and a line one row.
        let pencil = Brush { size: 1.0, antialias: false, ..brush() };
        for at_ in [[10.0, 10.0], [10.99, 10.99], [10.5, 10.5]] {
            let mut s = Stroke::new(pencil, RED, Arc::new(RasterImage::new()), [0, 0], None);
            s.to(at_);
            let painted: Vec<(i64, i64)> = (8..13)
                .flat_map(|y| (8..13).map(move |x| (x, y)))
                .filter(|&(x, y)| at(s.result(), x, y)[3] > 0.0)
                .collect();
            assert_eq!(painted, [(10, 10)], "at {at_:?}");
        }
        let mut s = Stroke::new(pencil, RED, Arc::new(RasterImage::new()), [0, 0], None);
        s.to([5.0, 10.0]);
        s.to([20.0, 10.0]);
        assert!((5..20).all(|x| at(s.result(), x, 10)[3] > 0.0) && at(s.result(), 12, 9)[3] == 0.0);
        // A soft tip a pixel wide paints, wherever it falls.
        let mut s =
            Stroke::new(Brush { size: 1.0, hardness: 0.0, ..brush() }, RED, Arc::new(RasterImage::new()), [0, 0], None);
        s.to([10.0, 10.0]);
        assert!((9..11).any(|y| (9..11).any(|x| at(s.result(), x, y)[3] > 0.0)), "nothing painted");
    }

    #[test]
    fn a_stroke_lays_dabs_along_its_path_and_never_covers_more_than_its_opacity() {
        let half = Brush { opacity: 0.5, flow: 0.3, hardness: 0.0, ..brush() };
        let mut s = Stroke::new(half, RED, Arc::new(RasterImage::new()), [0, 0], None);
        s.to([10.0, 50.0]);
        s.to([300.0, 50.0]);
        // Back over it, again and again: still no more than half.
        for _ in 0..5 {
            s.to([10.0, 50.0]);
            s.to([300.0, 50.0]);
        }
        let img = s.result();
        let a = at(img, 150, 50)[3];
        assert!(a > 0.45 && a <= 0.5 + 1e-3, "{a}");
        // Along the way, crossing a tile's edge (256), painted throughout.
        for x in (20..290).step_by(10) {
            assert!(at(img, x, 50)[3] > 0.3, "a gap at {x}");
        }
    }

    #[test]
    fn a_stroke_paints_only_within_the_selection_and_erases_too() {
        use crate::geom::IRect;
        use crate::mask::Shape;
        let left = Arc::new(Mask::of(&Shape::rectangle(&IRect::new(0, 0, 100, 200).to_f(), false)));
        let mut s = Stroke::new(brush(), RED, Arc::new(RasterImage::new()), [0, 0], Some(left));
        s.to([80.0, 50.0]);
        s.to([120.0, 50.0]);
        assert!(at(s.result(), 95, 50)[3] > 0.99);
        assert_eq!(at(s.result(), 105, 50), [0.0; 4], "painted outside the selection");
        // Erasing what was painted, on a bitmap offset in the document.
        let painted = Arc::new(s.result().clone());
        let mut e = Stroke::new(brush(), Paint::Erase, painted, [0, 0], None);
        e.to([90.0, 50.0]);
        assert_eq!(at(e.result(), 90, 50), [0.0; 4]);
        assert!(at(e.result(), 75, 50)[3] > 0.99, "erased beyond the tip");
        let mut o = Stroke::new(brush(), RED, Arc::new(RasterImage::new()), [1000, 2000], None);
        o.to([1010.0, 2010.0]);
        assert!(at(o.result(), 10, 10)[3] > 0.99, "not painted in the bitmap's own pixels");
    }
}
