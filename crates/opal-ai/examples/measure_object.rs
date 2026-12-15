//! Measures an AI Object model (SAM 2.1's encoder and decoder) as the editor runs them
//! (`runtime::load`'s sessions): how long they take to load, to encode a picture (twice) and to
//! answer a point (ten times), and the most memory the process had in use and committed
//! meanwhile, which the catalog's `Memory` figures come from. Given a picture and where to
//! point, it also writes the mask found, over the picture, beside it (`<picture>.mask.png`).
//!
//! `cargo run --release -p opal-ai --example measure_object -- <encoder.onnx> <decoder.onnx>
//! <cpu|gpu> [<picture> <u,v> ... [box=<u0,v0,u1,v1>] [clean=<cells>]]` (points from 0 to 1
//! across and down; `-u,v` one outside; `box=` a box round the object, its corners as points
//! are; `clean=` takes away specks and holes of fewer cells, as `Found::cleaned` does).
//! Beside the picture it also writes the mask alone, white in, black out (`<picture>.levels.png`).

use opal_ai::object::{Point, Prompt};

#[path = "common/peaks.rs"]
mod peaks;
use peaks::peaks;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (encoder, decoder, gpu) = (&args[0], &args[1], args[2] == "gpu");
    let picture = match args.get(3) {
        Some(path) => image::open(path).expect("the picture").to_rgb8(),
        None => image::RgbImage::from_fn(2048, 1536, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 128])),
    };
    let clean: usize = args.iter().find_map(|a| a.strip_prefix("clean=")).map_or(0, |c| c.parse().expect("cells"));
    let points: Vec<Point> = args
        .iter()
        .skip(4)
        .filter(|a| !a.starts_with("clean=") && !a.starts_with("box="))
        .map(|p| {
            let (inside, p) = p.strip_prefix('-').map_or((true, p.as_str()), |p| (false, p));
            let (u, v) = p.split_once(',').expect("u,v");
            Point { at: [u.parse().unwrap(), v.parse().unwrap()], inside }
        })
        .collect();
    let frame = args.iter().find_map(|a| a.strip_prefix("box=")).map(|b| {
        let c: Vec<f32> = b.split(',').map(|v| v.parse().expect("a number")).collect();
        [c[0], c[1], c[2], c[3]]
    });
    let prompt = Prompt {
        points: if points.is_empty() && frame.is_none() {
            vec![Point { at: [0.5, 0.5], inside: true }]
        } else {
            points
        },
        frame,
    };
    let (base_used, base_committed) = peaks();
    let t = std::time::Instant::now();
    let mut enc = opal_ai::runtime::load(std::path::Path::new(encoder), gpu).expect("the encoder loads");
    let mut dec = opal_ai::runtime::load(std::path::Path::new(decoder), gpu).expect("the decoder loads");
    println!("loaded on {:?} and {:?} in {:?}", enc.device, dec.device, t.elapsed());
    let mut embedding = None;
    for _ in 0..2 {
        let t = std::time::Instant::now();
        embedding = Some(opal_ai::object::encode(&mut enc.session, &picture, &|| false).expect("it encodes"));
        println!("encoded in {:?}", t.elapsed());
    }
    let embedding = embedding.expect("encoded");
    let mut found = None;
    let t = std::time::Instant::now();
    for _ in 0..10 {
        found = Some(opal_ai::object::decode(&mut dec.session, &embedding, &prompt).expect("it decodes"));
    }
    let found = found.expect("decoded").cleaned(clean, &prompt);
    println!("decoded in {:?} each, score {}", t.elapsed() / 10, found.score);
    let (used, committed) = peaks();
    let mb = |b: u64| b / 1_000_000;
    println!(
        "at most {} MB in use and {} MB committed beyond the {} MB and {} MB before",
        mb(used - base_used),
        mb(committed - base_committed),
        mb(base_used),
        mb(base_committed)
    );
    if let Some(path) = args.get(3) {
        let (w, h) = picture.dimensions();
        let shown = image::RgbImage::from_fn(w, h, |x, y| {
            let (u, v) = ((f64::from(x) + 0.5) / f64::from(w), (f64::from(y) + 0.5) / f64::from(h));
            let c = found.coverage(u, v, 1.0 / f64::from(w), 1.0 / f64::from(h));
            let p = picture.get_pixel(x, y).0;
            // The object as it is, the rest dimmed and tinted.
            let mix = |a: u8, tint: f32| (f32::from(a) * c + (f32::from(a) * 0.3 + tint) * (1.0 - c)) as u8;
            image::Rgb([mix(p[0], 0.0), mix(p[1], 60.0), mix(p[2], 120.0)])
        });
        let out = format!("{path}.mask.png");
        shown.save(&out).expect("written");
        println!("wrote {out}");
        let levels = image::GrayImage::from_fn(w, h, |x, y| {
            let (u, v) = ((f64::from(x) + 0.5) / f64::from(w), (f64::from(y) + 0.5) / f64::from(h));
            image::Luma([(found.coverage(u, v, 1.0 / f64::from(w), 1.0 / f64::from(h)) * 255.0) as u8])
        });
        levels.save(format!("{path}.levels.png")).expect("written");
    }
}
