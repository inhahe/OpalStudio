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
    let on_cpu = || -> ort::Result<Session> {
        Session::builder()?.with_memory_pattern(false)?.with_execution_providers([processor()])?.commit_from_file(path)
    };
    let session = on_cpu().map_err(|e| e.to_string())?;
    Ok(Loaded { session, device: Device::Cpu, no_gpu })
}

/// The processor, with no arena: what a run takes is given back once it ends. With its arena
/// (and the memory pattern ONNX Runtime plans from the first run), BiRefNet held 17 GB once
/// run, 12 GB of it in memory; without, it takes 6.4 GB at most while it runs and keeps
/// 0.7 GB, running a fifth slower (measured December 2026).
fn processor() -> ort::ep::ExecutionProviderDispatch {
    ort::ep::CPU::default().with_arena_allocator(false).build()
}

/// Why a run of a model gave nothing.
#[derive(Debug)]
pub enum RunError {
    /// It was asked to stop.
    Stopped,
    /// It failed, as it says.
    Failed(String),
}

impl From<ort::Error> for RunError {
    fn from(e: ort::Error) -> RunError {
        RunError::Failed(e.to_string())
    }
}

/// Runs `run` (a run of a model, with the options it is given, and what is read from its
/// outputs), stopped as it goes once `stop` says so: ONNX Runtime is told to end the run, by a
/// watch of its own (as the run holds this thread till it ends), which looks once before the
/// run begins and then every 20 ms, woken as soon as the run ends.
pub fn stoppable<R>(
    stop: &(dyn Fn() -> bool + Sync),
    run: impl FnOnce(&ort::session::RunOptions) -> ort::Result<R>,
) -> Result<R, RunError> {
    use std::sync::atomic::{AtomicBool, Ordering};
    /// Says the run has ended when dropped, a panic in it too, waking the watch (`.1`), so that
    /// it ends at once and the panic is not held up waiting for it.
    struct Ended<'a>(&'a AtomicBool, std::thread::Thread);
    impl Drop for Ended<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
            self.1.unpark();
        }
    }
    let options = ort::session::RunOptions::new()?;
    let (ended, looked) = (AtomicBool::new(false), std::sync::Barrier::new(2));
    let result = std::thread::scope(|s| {
        let watch = s.spawn(|| {
            let stopped = stop();
            if stopped {
                let _ = options.terminate();
            }
            looked.wait();
            if stopped {
                return;
            }
            while !ended.load(Ordering::Relaxed) {
                if stop() {
                    let _ = options.terminate();
                    return;
                }
                std::thread::park_timeout(std::time::Duration::from_millis(20));
            }
        });
        let _ended = Ended(&ended, watch.thread().clone());
        looked.wait();
        run(&options)
    });
    match result {
        Err(_) if stop() => Err(RunError::Stopped),
        other => Ok(other?),
    }
}

/// The model at `path` loaded on the graphics card DirectML prefers for speed (the one a
/// computer with two, an integrated one and a card, would rather run games on).
#[cfg(windows)]
fn on_gpu(path: &Path) -> Result<Session, String> {
    use ort::ep::{self, directml::PerformancePreference};
    let open = || -> ort::Result<Session> {
        let dml = ep::DirectML::default().with_performance_preference(PerformancePreference::HighPerformance);
        // (DirectML plans no memory pattern; the processor runs what it cannot, as above.)
        Session::builder()?
            .with_memory_pattern(false)?
            .with_execution_providers([dml.build().error_on_failure(), processor()])?
            .commit_from_file(path)
    };
    open().map_err(|e| e.to_string())
}

#[cfg(not(windows))]
fn on_gpu(_path: &Path) -> Result<Session, String> {
    Err("models run on a graphics card only on Windows, as yet".into())
}
