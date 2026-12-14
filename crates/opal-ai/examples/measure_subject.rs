//! Measures a Select Subject model as the editor runs it (`runtime::load`'s sessions): how
//! long it takes to load and to run, twice, on a 2048 × 1536 picture, and the most memory the
//! process had in use and committed meanwhile, which the catalog's `Memory` figures come from.
//!
//! `cargo run --release -p opal-ai --example measure_subject -- <model.onnx> <cpu|gpu>`
//!
//! (What it gives is not read: logits or likelihoods, the run takes the same.)

#[path = "common/peaks.rs"]
mod peaks;
use peaks::peaks;

fn main() {
    let mut args = std::env::args().skip(1);
    let (path, device) = (args.next().expect("a model's path"), args.next().expect("cpu or gpu"));
    let picture = image::RgbImage::from_fn(2048, 1536, |x, y| image::Rgb([(x % 256) as u8, (y % 256) as u8, 128]));
    let (base_used, base_committed) = peaks();
    let t = std::time::Instant::now();
    let mut loaded = opal_ai::runtime::load(std::path::Path::new(&path), device == "gpu").expect("it loads");
    println!(
        "loaded on {:?} in {:?}{}",
        loaded.device,
        t.elapsed(),
        loaded.no_gpu.map_or(String::new(), |w| format!(" ({w})"))
    );
    for _ in 0..2 {
        let t = std::time::Instant::now();
        opal_ai::subject::find(&mut loaded.session, opal_ai::catalog::Output::Logits, &picture, &|| false)
            .expect("it runs");
        println!("ran in {:?}", t.elapsed());
    }
    let (used, committed) = peaks();
    let mb = |b: u64| b / 1_000_000;
    println!(
        "at most {} MB in use and {} MB committed beyond the {} MB and {} MB before",
        mb(used - base_used),
        mb(committed - base_committed),
        mb(base_used),
        mb(base_committed)
    );
}
