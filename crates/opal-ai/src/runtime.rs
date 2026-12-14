//! A model loaded to run: on the fastest graphics card DirectML finds (Windows), else on the
//! processor.

use ort::session::Session;
use std::path::Path;

/// Where a model runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Device {
    /// The graphics card DirectML prefers for speed.
    Gpu,
    /// The processor.
    Cpu,
}

impl Device {
    /// Where it runs, in words.
    pub fn name(self) -> &'static str {
        match self {
            Device::Gpu => "the graphics card",
            Device::Cpu => "the processor",
        }
    }
}

/// A model loaded, ready to run.
pub struct Loaded {
    pub session: Session,
    /// Where it runs.
    pub device: Device,
    /// Why the graphics card was not used, if it was asked for and could not be.
    pub no_gpu: Option<String>,
}

/// Loads the model at `path`: on the graphics card if `gpu` and one can take it (DirectML, on
/// Windows), else on the processor; or why it could not be loaded at all.
pub fn load(path: &Path, gpu: bool) -> Result<Loaded, String> {
    let mut no_gpu = None;
    if gpu {
        match on_gpu(path) {
            Ok(session) => return Ok(Loaded { session, device: Device::Gpu, no_gpu: None }),
            Err(why) => no_gpu = Some(why),
        }
    }
    let on_cpu = || -> ort::Result<Session> { Session::builder()?.commit_from_file(path) };
    let session = on_cpu().map_err(|e| e.to_string())?;
    Ok(Loaded { session, device: Device::Cpu, no_gpu })
}

/// The model at `path` loaded on the graphics card DirectML prefers for speed (the one a
/// computer with two, an integrated one and a card, would rather run games on).
#[cfg(windows)]
fn on_gpu(path: &Path) -> Result<Session, String> {
    use ort::ep::{self, directml::PerformancePreference};
    let open = || -> ort::Result<Session> {
        let dml = ep::DirectML::default().with_performance_preference(PerformancePreference::HighPerformance);
        Session::builder()?.with_execution_providers([dml.build().error_on_failure()])?.commit_from_file(path)
    };
    open().map_err(|e| e.to_string())
}

#[cfg(not(windows))]
fn on_gpu(_path: &Path) -> Result<Session, String> {
    Err("models run on a graphics card only on Windows, as yet".into())
}
