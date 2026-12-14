//! What the models are given and what they give back: a picture as a model's input, and a
//! square of values read between its points.

use ort::value::Tensor;

/// ImageNet's channel means and deviations, which the models' inputs are normalized by.
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STD: [f32; 3] = [0.229, 0.224, 0.225];

/// `picture` (sRGB) stretched to a `side` × `side` square (a triangle filter), as a model is
/// given it: its channels one after another, each normalized by ImageNet's means and
/// deviations, in a tensor of [1, 3, side, side].
pub(crate) fn input(picture: &image::RgbImage, side: u32) -> ort::Result<Tensor<f32>> {
    let square = image::imageops::resize(picture, side, side, image::imageops::FilterType::Triangle);
    let n = (side * side) as usize;
    let mut planes = vec![0f32; 3 * n];
    for (i, p) in square.pixels().enumerate() {
        for c in 0..3 {
            planes[c * n + i] = (f32::from(p[c]) / 255.0 - MEAN[c]) / STD[c];
        }
    }
    Tensor::from_array(([1usize, 3, side as usize, side as usize], planes))
}

/// The value at the point `(u, v)` of a square of `side` × `side` `values`, row after row,
/// laid over a picture: `u` across it, `v` down, each from 0 at one edge to 1 at the other;
/// read between the values (each at its square's middle), and held past the outer ones.
pub(crate) fn between(values: &[f32], side: usize, u: f64, v: f64) -> f32 {
    debug_assert_eq!(values.len(), side * side);
    let s = side as f64;
    let read = |w: f64| {
        let p = (w * s - 0.5).clamp(0.0, s - 1.0);
        let i = (p.floor() as usize).min(side - 2);
        (i, (p - i as f64) as f32)
    };
    let ((x, fx), (y, fy)) = (read(u), read(v));
    let at = |x: usize, y: usize| values[y * side + x];
    let top = at(x, y) + (at(x + 1, y) - at(x, y)) * fx;
    let bottom = at(x, y + 1) + (at(x + 1, y + 1) - at(x, y + 1)) * fx;
    top + (bottom - top) * fy
}
