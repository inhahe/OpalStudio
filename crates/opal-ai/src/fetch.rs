//! Downloading a model: to a part file beside where it goes, hashed as it comes, kept if the
//! download is stopped or cut off (the next one goes on from it), and put in place only once
//! whole and its SHA-256 is the one expected.

use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Why a download did not end with the file in place.
#[derive(Debug)]
pub enum FetchError {
    /// It was asked to stop. What came is kept, to go on from.
    Stopped,
    /// The connection or the server failed, as it says. What came is kept.
    Network(String),
    /// What came is not the file expected (another size, or another hash), as it says: thrown
    /// away.
    NotTheFile(String),
    /// Reading or writing the files failed.
    Io(std::io::Error),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchError::Stopped => write!(f, "The download was stopped."),
            FetchError::Network(why) => write!(f, "The download failed: {why}."),
            FetchError::NotTheFile(why) => {
                write!(f, "What was downloaded is not the file expected ({why}), and was thrown away.")
            }
            FetchError::Io(why) => write!(f, "The file could not be written: {why}."),
        }
    }
}

impl From<std::io::Error> for FetchError {
    fn from(e: std::io::Error) -> FetchError {
        FetchError::Io(e)
    }
}

/// The part file a download into `to` writes as it goes.
pub fn part_of(to: &Path) -> PathBuf {
    let mut name = to.file_name().expect("a file's path").to_owned();
    name.push(".part");
    to.with_file_name(name)
}

/// Downloads `url` into `to`: a file `bytes` long whose SHA-256 is `sha256` (lower-case hex).
/// Goes on from the part file a download before left (from its start again if the server
/// cannot give the rest alone). `progress(done, of)` is told as it goes; `stop`, looked at
/// between pieces, ends it, keeping what came.
pub fn fetch(
    url: &str,
    to: &Path,
    bytes: u64,
    sha256: &str,
    progress: &mut dyn FnMut(u64, u64),
    stop: &AtomicBool,
) -> Result<(), FetchError> {
    fetch_within(url, to, bytes, sha256, progress, stop, STALL)
}

/// How long a download waits for the server, to connect, to answer, or between pieces of the
/// file, before it gives up (keeping what came): a connection gone quiet (a computer woken
/// from sleep on another network) never ends of itself, nor would `stop` be looked at again.
pub const STALL: std::time::Duration = std::time::Duration::from_secs(60);

/// [`fetch`], waiting no longer than `stall` for the server each time.
fn fetch_within(
    url: &str,
    to: &Path,
    bytes: u64,
    sha256: &str,
    progress: &mut dyn FnMut(u64, u64),
    stop: &AtomicBool,
    stall: std::time::Duration,
) -> Result<(), FetchError> {
    let part = part_of(to);
    let mut hash = Sha256::new();
    // What a download before brought (unless more than the file is: not a part of it).
    let mut have = match std::fs::metadata(&part) {
        Ok(m) if m.len() <= bytes => m.len(),
        Ok(_) => {
            std::fs::remove_file(&part)?;
            0
        }
        Err(_) => 0,
    };
    let mut buf = vec![0u8; 1 << 20];
    if have > 0 {
        let mut f = std::fs::File::open(&part)?;
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
        }
    }
    if have < bytes {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).build())
            .user_agent(concat!("OpalStudio/", env!("CARGO_PKG_VERSION")))
            .timeout_connect(Some(stall))
            .timeout_recv_response(Some(stall))
            .timeout_per_read(Some(stall))
            .build()
            .into();
        let mut request = agent.get(url);
        if have > 0 {
            request = request.header("Range", &format!("bytes={have}-"));
        }
        let response = request.call().map_err(|e| FetchError::Network(e.to_string()))?;
        // Asked for the rest and given the whole: begun again.
        if have > 0 && response.status() != 206 {
            have = 0;
            hash = Sha256::new();
        }
        let mut out =
            std::fs::OpenOptions::new().create(true).write(true).append(have > 0).truncate(have == 0).open(&part)?;
        // (A byte more than is wanted, to know that it is too long.)
        let mut body = response.into_body().into_with_config().limit(bytes - have + 1).reader();
        progress(have, bytes);
        loop {
            if stop.load(Ordering::Relaxed) {
                return Err(FetchError::Stopped);
            }
            let n = match body.read(&mut buf) {
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(FetchError::Network(e.to_string())),
            };
            if n == 0 {
                break;
            }
            if have + n as u64 > bytes {
                drop(out);
                std::fs::remove_file(&part)?;
                return Err(FetchError::NotTheFile(format!("it is longer than the {bytes} bytes it should be")));
            }
            out.write_all(&buf[..n])?;
            hash.update(&buf[..n]);
            have += n as u64;
            progress(have, bytes);
        }
        out.flush()?;
    }
    if have != bytes {
        return Err(FetchError::Network(format!("the connection ended after {have} of {bytes} bytes")));
    }
    let got: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if got != sha256 {
        std::fs::remove_file(&part)?;
        return Err(FetchError::NotTheFile(format!("its SHA-256 is {got}, not {sha256}")));
    }
    std::fs::rename(&part, to)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufRead;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// How the test server answers a request.
    #[derive(Clone, Copy)]
    enum Answer {
        /// As a server that takes ranges: the rest from where it is asked.
        Ranges,
        /// The whole, whatever is asked.
        Whole,
        /// The whole's first `n` bytes, then the connection closed.
        CutAfter(usize),
    }

    /// Serves `body` on a local port, answering each request as the next of `answers` says
    /// (the last again once they run out). The address, and the Range headers asked with.
    fn server(body: Vec<u8>, answers: Vec<Answer>) -> (String, Arc<Mutex<Vec<Option<String>>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model.onnx", listener.local_addr().unwrap());
        let ranges = Arc::new(Mutex::new(Vec::new()));
        let asked = ranges.clone();
        std::thread::spawn(move || {
            for (i, stream) in listener.incoming().enumerate() {
                let Ok(mut stream) = stream else { return };
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut range = None;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                        range = Some(v.trim().trim_end_matches('-').to_owned());
                    }
                }
                asked.lock().unwrap().push(range.clone());
                let from = range.as_deref().and_then(|r| r.parse::<usize>().ok());
                let answer = answers.get(i).or(answers.last()).copied().unwrap_or(Answer::Whole);
                let (status, part): (&str, &[u8]) = match (answer, from) {
                    (Answer::Ranges, Some(f)) => ("206 Partial Content", &body[f..]),
                    (Answer::CutAfter(n), _) => ("200 OK", &body[..n]),
                    _ => ("200 OK", &body[..]),
                };
                let length = if matches!(answer, Answer::CutAfter(_)) { body.len() } else { part.len() };
                let head = format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(part);
            }
        });
        (url, ranges)
    }

    fn sha(bytes: &[u8]) -> String {
        Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
    }

    fn body() -> Vec<u8> {
        (0..3_000_000u32).map(|i| (i % 251) as u8).collect()
    }

    #[test]
    fn a_model_is_downloaded_whole_and_put_in_place_once_checked() {
        let dir = tempfile::tempdir().unwrap();
        let (to, body) = (dir.path().join("m.onnx"), body());
        let (url, _) = server(body.clone(), vec![Answer::Whole]);
        let mut last = (0, 0);
        fetch(&url, &to, body.len() as u64, &sha(&body), &mut |d, of| last = (d, of), &AtomicBool::new(false)).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), body);
        assert_eq!(last, (body.len() as u64, body.len() as u64));
        assert!(!part_of(&to).exists());
    }

    #[test]
    fn a_download_stopped_goes_on_from_where_it_was_and_from_the_start_if_it_must() {
        let dir = tempfile::tempdir().unwrap();
        let (to, body) = (dir.path().join("m.onnx"), body());
        let (bytes, hash) = (body.len() as u64, sha(&body));
        let (url, ranges) = server(body.clone(), vec![Answer::Whole, Answer::Ranges]);
        // Stopped part way: what came kept.
        let stop = AtomicBool::new(false);
        let stopped = fetch(&url, &to, bytes, &hash, &mut |d, _| stop.store(d > 1_000_000, Ordering::Relaxed), &stop);
        assert!(matches!(stopped, Err(FetchError::Stopped)), "{stopped:?}");
        let kept = std::fs::metadata(part_of(&to)).unwrap().len();
        assert!(kept > 1_000_000 && kept < bytes, "{kept}");
        // Then the rest, asked for alone.
        fetch(&url, &to, bytes, &hash, &mut |_, _| {}, &AtomicBool::new(false)).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), body);
        assert_eq!(ranges.lock().unwrap().clone(), vec![None, Some(kept.to_string())]);
        // A server that gives the whole whatever is asked: begun again, and still right.
        std::fs::remove_file(&to).unwrap();
        std::fs::write(part_of(&to), &body[..500_000]).unwrap();
        let (url, _) = server(body.clone(), vec![Answer::Whole]);
        fetch(&url, &to, bytes, &hash, &mut |_, _| {}, &AtomicBool::new(false)).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), body);
    }

    #[test]
    fn a_download_not_the_file_expected_is_thrown_away_and_one_cut_off_kept() {
        let dir = tempfile::tempdir().unwrap();
        let (to, body) = (dir.path().join("m.onnx"), body());
        let bytes = body.len() as u64;
        let go = AtomicBool::new(false);
        // Another hash: thrown away.
        let (url, _) = server(body.clone(), vec![Answer::Whole]);
        let wrong = fetch(&url, &to, bytes, &sha(b"other"), &mut |_, _| {}, &go);
        assert!(matches!(wrong, Err(FetchError::NotTheFile(ref why)) if why.contains("SHA-256")), "{wrong:?}");
        assert!(!to.exists() && !part_of(&to).exists());
        // Longer than it should be: thrown away.
        let long = fetch(&url, &to, bytes - 10, &sha(&body), &mut |_, _| {}, &go);
        assert!(matches!(long, Err(FetchError::NotTheFile(ref why)) if why.contains("longer")), "{long:?}");
        assert!(!part_of(&to).exists());
        // Gone quiet: given up, what came kept.
        let quiet = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model.onnx", quiet.local_addr().unwrap());
        let start = std::time::Instant::now();
        let gave_up =
            fetch_within(&url, &to, bytes, &sha(&body), &mut |_, _| {}, &go, std::time::Duration::from_millis(300));
        assert!(matches!(gave_up, Err(FetchError::Network(_))), "{gave_up:?}");
        assert!(start.elapsed() < std::time::Duration::from_secs(10), "waited {:?}", start.elapsed());
        drop(quiet);
        // Cut off: what came kept, to go on from.
        let (url, _) = server(body.clone(), vec![Answer::CutAfter(700_000)]);
        let cut = fetch(&url, &to, bytes, &sha(&body), &mut |_, _| {}, &go);
        assert!(matches!(cut, Err(FetchError::Network(_))), "{cut:?}");
        assert_eq!(std::fs::metadata(part_of(&to)).unwrap().len(), 700_000);
        assert!(!to.exists());
    }
}
