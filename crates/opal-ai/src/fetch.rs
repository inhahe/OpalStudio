//! Downloading a model: to a part file beside where it goes, hashed as it comes, kept if the
//! download is stopped or cut off (the next one goes on from it), and put in place only once
//! whole and its hash is the one expected. A gated model's files are asked for with the user's
//! token, which goes to the server asked alone.

use crate::catalog::Hash;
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
    /// The server would not give it (nothing came): its `status` (401, the user not known: no
    /// token, or one not accepted; 403, not let in), what it `said` of why (Hugging Face's
    /// `X-Error-Message`), and whether the host asked is the one that refused
    /// (`by_host_asked`), rather than one a redirection led to (a content server, or a proxy),
    /// which was sent no token.
    NotAllowed { status: u16, said: Option<String>, by_host_asked: bool },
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
            FetchError::NotAllowed { status, said: Some(said), .. } => {
                write!(f, "The server would not give it (it answered {status}: {said}).")
            }
            FetchError::NotAllowed { status, .. } => write!(f, "The server would not give it (it answered {status})."),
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

/// Downloads `url` into `to`: a file `bytes` long, checked by `expected`. Asks for it with
/// `token`, if one is given, as a bearer token: sent to `url`'s host alone, never to another
/// that a redirection leads to. Goes on from the part file a download before left (from its
/// start again if the server cannot give the rest alone). `progress(done, of)` is told as it
/// goes; `stop`, looked at between pieces, ends it, keeping what came.
pub fn fetch(
    url: &str,
    token: Option<&str>,
    to: &Path,
    bytes: u64,
    expected: Hash,
    progress: &mut dyn FnMut(u64, u64),
    stop: &AtomicBool,
) -> Result<(), FetchError> {
    fetch_within(url, token, to, bytes, expected, progress, stop, STALL)
}

/// How long a download waits for the server, to connect, to answer, or between pieces of the
/// file, before it gives up (keeping what came): a connection gone quiet (a computer woken
/// from sleep on another network) never ends of itself, nor would `stop` be looked at again.
pub const STALL: std::time::Duration = std::time::Duration::from_secs(60);

/// [`fetch`], waiting no longer than `stall` for the server each time.
#[allow(clippy::too_many_arguments)]
fn fetch_within(
    url: &str,
    token: Option<&str>,
    to: &Path,
    bytes: u64,
    expected: Hash,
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
            // (A token kept for a redirection within the host, which Hugging Face may make;
            // dropped for one elsewhere: its content servers' addresses are signed.)
            .redirect_auth_headers(ureq::config::RedirectAuthHeaders::SameHost)
            // (A refusal read, for who refused and why.)
            .http_status_as_error(false)
            .build()
            .into();
        let mut request = agent.get(url);
        if have > 0 {
            request = request.header("Range", &format!("bytes={have}-"));
        }
        if let Some(token) = token {
            request = request.header("Authorization", &format!("Bearer {token}"));
        }
        let response = request.call().map_err(|e| FetchError::Network(e.to_string()))?;
        // What it gives is the rest asked for, or the whole (from the start again), as it says,
        // or not used: a page a proxy answers with in its place must not take the place of
        // what came before.
        let header = |name: &str| response.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
        let length = header("content-length").and_then(|v| v.trim().parse::<u64>().ok());
        let from = match response.status().as_u16() {
            206 if have > 0 => match header("content-range").as_deref().and_then(content_range) {
                Some((start, total)) if start == have && total.is_none_or(|t| t == bytes) => have,
                _ => return Err(FetchError::Network("the server gave another part of the file than asked".into())),
            },
            200 => 0,
            status @ (401 | 403) => {
                use ureq::ResponseExt;
                let asked = url.parse::<ureq::http::Uri>().ok();
                let by_host_asked = asked.as_ref().and_then(|u| u.host()) == response.get_uri().host();
                // (Shown to the user: a line, not a page.)
                let said = header("x-error-message").map(|s| s.trim().chars().take(300).collect::<String>());
                let said = said.filter(|s| !s.is_empty());
                return Err(FetchError::NotAllowed { status, said, by_host_asked });
            }
            status => return Err(FetchError::Network(format!("the server answered {status}"))),
        };
        if length.is_some_and(|l| l != bytes - from) || (from == 0 && have > 0 && length.is_none()) {
            let said = length.map_or("no length".to_owned(), |l| format!("{l} bytes"));
            return Err(FetchError::Network(format!(
                "the server answered with {said}, not the {} of the file",
                bytes - from
            )));
        }
        // Given the whole: begun again.
        if from == 0 && have > 0 {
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
    let got = hex(&hash.finalize());
    let wrong = match expected {
        Hash::Sha256(want) => (got != want).then(|| format!("its SHA-256 is {got}, not {want}")),
        Hash::LfsPointer(want) => {
            let its = lfs_pointer_id(&got, bytes);
            (its != want).then(|| format!("its Git LFS pointer would be {its}, not {want}"))
        }
    };
    if let Some(why) = wrong {
        std::fs::remove_file(&part)?;
        return Err(FetchError::NotTheFile(why));
    }
    std::fs::rename(&part, to)?;
    Ok(())
}

/// `bytes` in lower-case hex.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The git object id of the Git LFS pointer that stands for a file `bytes` long whose SHA-256
/// is `sha256` (lower-case hex) in a repository: the SHA-1 of the pointer's three lines, as git
/// names a blob.
pub fn lfs_pointer_id(sha256: &str, bytes: u64) -> String {
    let pointer = format!("version https://git-lfs.github.com/spec/v1\noid sha256:{sha256}\nsize {bytes}\n");
    let mut id = sha1::Sha1::new();
    id.update(format!("blob {}\0", pointer.len()).as_bytes());
    id.update(pointer.as_bytes());
    hex(&id.finalize())
}

/// What a `Content-Range` header (`bytes 100-199/1000`) says: the first byte given, and the
/// whole's length if it is said (`*` if not).
fn content_range(v: &str) -> Option<(u64, Option<u64>)> {
    let (range, total) = v.trim().strip_prefix("bytes ")?.split_once('/')?;
    let start = range.split_once('-')?.0.trim().parse().ok()?;
    let total = match total.trim() {
        "*" => None,
        t => Some(t.parse().ok()?),
    };
    Some((start, total))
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
        /// The whole, its length not said (the connection closed after it).
        Unsized,
        /// A page of its own (a proxy's error page, say), whatever is asked.
        Page,
        /// The file from its start, as long as the rest asked for, said to be that part of it.
        FromStart,
        /// The whole, to whoever asks with the token `let-in`; refused to anyone else (401
        /// without a token, 403 with another).
        Gated,
        /// The client sent to the address given, the same path on another host.
        Elsewhere(&'static str),
    }

    /// What a request asked for: its Range header's first byte, and its Authorization header.
    #[derive(Clone, Debug, Default, PartialEq)]
    struct Asked {
        range: Option<String>,
        authorization: Option<String>,
    }

    /// Serves `body` on a local port, answering each request as the next of `answers` says
    /// (the last again once they run out). The address, and what each request asked.
    fn server(body: Vec<u8>, answers: Vec<Answer>) -> (String, Arc<Mutex<Vec<Asked>>>) {
        server_at("127.0.0.1", body, answers)
    }

    /// [`server`], its address naming its host as `host` (which is this computer).
    fn server_at(host: &str, body: Vec<u8>, answers: Vec<Answer>) -> (String, Arc<Mutex<Vec<Asked>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{host}:{}/model.onnx", listener.local_addr().unwrap().port());
        let all = Arc::new(Mutex::new(Vec::new()));
        let asked = all.clone();
        std::thread::spawn(move || {
            for (i, stream) in listener.incoming().enumerate() {
                let Ok(mut stream) = stream else { return };
                let mut reader = std::io::BufReader::new(stream.try_clone().unwrap());
                let mut this = Asked::default();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                        this.range = Some(v.trim().trim_end_matches('-').to_owned());
                    }
                    if line.to_ascii_lowercase().starts_with("authorization:") {
                        this.authorization = Some(line["authorization:".len()..].trim().to_owned());
                    }
                }
                asked.lock().unwrap().push(this.clone());
                let from = this.range.as_deref().and_then(|r| r.parse::<usize>().ok());
                let answer = answers.get(i).or(answers.last()).copied().unwrap_or(Answer::Whole);
                let n = body.len();
                let refused = match (answer, this.authorization.as_deref()) {
                    (Answer::Gated, None) => Some("401 Unauthorized"),
                    (Answer::Gated, Some(a)) if a != "Bearer let-in" => Some("403 Forbidden"),
                    _ => None,
                };
                if let Some(status) = refused {
                    let said = "X-Error-Message: Access to model is restricted.\r\n";
                    let head = format!("HTTP/1.1 {status}\r\n{said}Content-Length: 0\r\nConnection: close\r\n\r\n");
                    let _ = stream.write_all(head.as_bytes());
                    continue;
                }
                if let Answer::Elsewhere(to) = answer {
                    let head = format!(
                        "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    let _ = stream.write_all(head.as_bytes());
                    continue;
                }
                let (status, part, range): (&str, &[u8], _) = match (answer, from) {
                    (Answer::Ranges, Some(f)) => ("206 Partial Content", &body[f..], Some(f)),
                    (Answer::FromStart, f) => ("206 Partial Content", &body[..n - f.unwrap_or(0)], Some(0)),
                    (Answer::CutAfter(c), _) => ("200 OK", &body[..c], None),
                    (Answer::Page, _) => ("200 OK", &b"<html>Not now</html>"[..], None),
                    _ => ("200 OK", &body[..], None),
                };
                let length = match answer {
                    Answer::CutAfter(_) => format!("Content-Length: {n}\r\n"),
                    Answer::Unsized => String::new(),
                    _ => format!("Content-Length: {}\r\n", part.len()),
                };
                let range =
                    range.map_or(String::new(), |f| format!("Content-Range: bytes {f}-{}/{n}\r\n", f + part.len() - 1));
                let head = format!("HTTP/1.1 {status}\r\n{length}{range}Connection: close\r\n\r\n");
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(part);
            }
        });
        (url, all)
    }

    /// `bytes`' SHA-256, as the catalog gives it (kept for the test's run).
    fn sha(bytes: &[u8]) -> Hash {
        Hash::Sha256(Box::leak(hex(&Sha256::digest(bytes)).into_boxed_str()))
    }

    /// The Range headers of what was `asked`.
    fn ranges(asked: &Mutex<Vec<Asked>>) -> Vec<Option<String>> {
        asked.lock().unwrap().iter().map(|a| a.range.clone()).collect()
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
        fetch(&url, None, &to, body.len() as u64, sha(&body), &mut |d, of| last = (d, of), &AtomicBool::new(false))
            .unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), body);
        assert_eq!(last, (body.len() as u64, body.len() as u64));
        assert!(!part_of(&to).exists());
    }

    #[test]
    fn a_download_stopped_goes_on_from_where_it_was_and_from_the_start_if_it_must() {
        let dir = tempfile::tempdir().unwrap();
        let (to, body) = (dir.path().join("m.onnx"), body());
        let (bytes, hash) = (body.len() as u64, sha(&body));
        let (url, asked) = server(body.clone(), vec![Answer::Whole, Answer::Ranges]);
        // Stopped part way: what came kept.
        let stop = AtomicBool::new(false);
        let stopped =
            fetch(&url, None, &to, bytes, hash, &mut |d, _| stop.store(d > 1_000_000, Ordering::Relaxed), &stop);
        assert!(matches!(stopped, Err(FetchError::Stopped)), "{stopped:?}");
        let kept = std::fs::metadata(part_of(&to)).unwrap().len();
        assert!(kept > 1_000_000 && kept < bytes, "{kept}");
        // Then the rest, asked for alone.
        fetch(&url, None, &to, bytes, hash, &mut |_, _| {}, &AtomicBool::new(false)).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), body);
        assert_eq!(ranges(&asked), vec![None, Some(kept.to_string())]);
        // A server that gives the whole whatever is asked: begun again, and still right.
        std::fs::remove_file(&to).unwrap();
        std::fs::write(part_of(&to), &body[..500_000]).unwrap();
        let (url, _) = server(body.clone(), vec![Answer::Whole]);
        fetch(&url, None, &to, bytes, hash, &mut |_, _| {}, &AtomicBool::new(false)).unwrap();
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
        let wrong = fetch(&url, None, &to, bytes, sha(b"other"), &mut |_, _| {}, &go);
        assert!(matches!(wrong, Err(FetchError::NotTheFile(ref why)) if why.contains("SHA-256")), "{wrong:?}");
        assert!(!to.exists() && !part_of(&to).exists());
        // Longer than it should be (the server not saying how long): thrown away.
        let (url, _) = server(body.clone(), vec![Answer::Unsized]);
        let long = fetch(&url, None, &to, bytes - 10, sha(&body), &mut |_, _| {}, &go);
        assert!(matches!(long, Err(FetchError::NotTheFile(ref why)) if why.contains("longer")), "{long:?}");
        assert!(!part_of(&to).exists());
        // Gone quiet: given up, what came kept.
        let quiet = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model.onnx", quiet.local_addr().unwrap());
        let start = std::time::Instant::now();
        let gave_up = fetch_within(
            &url,
            None,
            &to,
            bytes,
            sha(&body),
            &mut |_, _| {},
            &go,
            std::time::Duration::from_millis(300),
        );
        assert!(matches!(gave_up, Err(FetchError::Network(_))), "{gave_up:?}");
        assert!(start.elapsed() < std::time::Duration::from_secs(10), "waited {:?}", start.elapsed());
        drop(quiet);
        // Cut off: what came kept, to go on from.
        let (url, _) = server(body.clone(), vec![Answer::CutAfter(700_000)]);
        let cut = fetch(&url, None, &to, bytes, sha(&body), &mut |_, _| {}, &go);
        assert!(matches!(cut, Err(FetchError::Network(_))), "{cut:?}");
        assert_eq!(std::fs::metadata(part_of(&to)).unwrap().len(), 700_000);
        assert!(!to.exists());
        // Answered with a page, or another part than the rest: what came before kept as it was.
        for answer in [Answer::Page, Answer::FromStart] {
            let (url, _) = server(body.clone(), vec![answer]);
            let refused = fetch(&url, None, &to, bytes, sha(&body), &mut |_, _| {}, &go);
            assert!(matches!(refused, Err(FetchError::Network(_))), "{refused:?}");
            assert_eq!(std::fs::read(part_of(&to)).unwrap(), &body[..700_000]);
        }
        // And gone on from.
        let (url, _) = server(body.clone(), vec![Answer::Ranges]);
        fetch(&url, None, &to, bytes, sha(&body), &mut |_, _| {}, &go).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), body);
    }

    #[test]
    fn a_gated_file_is_asked_for_with_the_token_and_checked_by_its_lfs_pointer() {
        let dir = tempfile::tempdir().unwrap();
        let (to, body) = (dir.path().join("m.onnx"), body());
        let bytes = body.len() as u64;
        let go = AtomicBool::new(false);
        let Hash::Sha256(sha256) = sha(&body) else { unreachable!() };
        let pointer = Hash::LfsPointer(Box::leak(lfs_pointer_id(sha256, bytes).into_boxed_str()));
        let (url, asked) = server(body.clone(), vec![Answer::Gated]);
        // No token, or one not let in: refused, saying why, nothing kept.
        let refused = fetch(&url, None, &to, bytes, pointer, &mut |_, _| {}, &go);
        assert!(matches!(refused, Err(FetchError::NotAllowed { status: 401, by_host_asked: true, .. })), "{refused:?}");
        let refused = fetch(&url, Some("not-let-in"), &to, bytes, pointer, &mut |_, _| {}, &go);
        let Err(FetchError::NotAllowed { status: 403, said: Some(said), by_host_asked: true }) = refused else {
            panic!("{refused:?}")
        };
        assert_eq!(said, "Access to model is restricted.");
        assert!(!part_of(&to).exists() && !to.exists());
        // Let in: the file, checked by the pointer that names it.
        fetch(&url, Some("let-in"), &to, bytes, pointer, &mut |_, _| {}, &go).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), body);
        let sent: Vec<Option<String>> = asked.lock().unwrap().iter().map(|a| a.authorization.clone()).collect();
        assert_eq!(sent, [None, Some("Bearer not-let-in".into()), Some("Bearer let-in".into())]);
        // Another pointer: not the file.
        std::fs::remove_file(&to).unwrap();
        let other = Hash::LfsPointer(Box::leak(lfs_pointer_id(sha256, bytes + 1).into_boxed_str()));
        let wrong = fetch(&url, Some("let-in"), &to, bytes, other, &mut |_, _| {}, &go);
        assert!(matches!(wrong, Err(FetchError::NotTheFile(ref why)) if why.contains("LFS")), "{wrong:?}");
        // Sent to another host: the token not sent there.
        let (there, asked_there) = server_at("localhost", body.clone(), vec![Answer::Whole]);
        let (here, _) = server(body.clone(), vec![Answer::Elsewhere(Box::leak(there.into_boxed_str()))]);
        fetch(&here, Some("let-in"), &to, bytes, pointer, &mut |_, _| {}, &go).unwrap();
        assert_eq!(asked_there.lock().unwrap()[0].authorization, None, "the token went to another host");
        // Sent elsewhere on the same host (as Hugging Face may send it): the token goes along.
        std::fs::remove_file(&to).unwrap();
        let (there, asked_there) = server(body.clone(), vec![Answer::Gated]);
        let (here, _) = server(body.clone(), vec![Answer::Elsewhere(Box::leak(there.into_boxed_str()))]);
        fetch(&here, Some("let-in"), &to, bytes, pointer, &mut |_, _| {}, &go).unwrap();
        assert_eq!(asked_there.lock().unwrap()[0].authorization.as_deref(), Some("Bearer let-in"));
        // Refused by the host sent to, not the one asked (a content server, a proxy): said so.
        std::fs::remove_file(&to).unwrap();
        let (there, _) = server_at("localhost", body.clone(), vec![Answer::Gated]);
        let (here, _) = server(body.clone(), vec![Answer::Elsewhere(Box::leak(there.into_boxed_str()))]);
        let refused = fetch(&here, Some("let-in"), &to, bytes, pointer, &mut |_, _| {}, &go);
        assert!(
            matches!(refused, Err(FetchError::NotAllowed { status: 401, by_host_asked: false, .. })),
            "{refused:?}"
        );
    }

    #[test]
    fn an_lfs_pointer_is_named_as_git_names_it() {
        // BiRefNet's file, whose pointer's id Hugging Face shows (onnx-community/BiRefNet-ONNX).
        let id = lfs_pointer_id("3654c741eb80bd926ada8fed1713b506ccf8d30eb1f6487e87eb9f234f33df09", 489_666_272);
        assert_eq!(id, "0bd1330bbc16814d76ca978d02dab34d4ad2e4d0");
    }

    #[test]
    fn a_content_range_is_read() {
        assert_eq!(content_range("bytes 100-199/1000"), Some((100, Some(1000))));
        assert_eq!(content_range(" bytes 0-9/*"), Some((0, None)));
        assert_eq!(content_range("bytes */1000"), None);
        assert_eq!(content_range("items 0-9/10"), None);
    }
}
