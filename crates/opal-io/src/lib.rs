//! Opal Studio's file formats.
//!
//! - [`image_files`]: importing PNG and JPEG into the working pixel format, and exporting
//!   the flattened canvas to them.
//! - [`native`]: the `.opal` format, which keeps everything editable.
//!
//! Every write goes to a temporary file beside the target and replaces the target only
//! once complete, so a failed, cancelled or interrupted save never damages the file
//! already there (or, asked not to replace one, takes the target's name only if nothing has
//! it: [`Replace`]). A long write tells how far it has got, and can be stopped, through a
//! [`Progress`].

mod density;
pub mod image_files;
pub mod memory;
pub mod metadata;
pub mod native;
pub mod pixels;

use std::io::{Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};

/// Why reading or writing a file failed.
#[derive(Debug, thiserror::Error)]
pub enum IoError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    #[error("{path}: the image could not be decoded: {message}")]
    Decode { path: PathBuf, message: String },
    #[error("{path}: the image could not be encoded: {message}")]
    Encode { path: PathBuf, message: String },
    #[error("{path}: not a valid Opal Studio file: {message}")]
    Format { path: PathBuf, message: String },
    #[error("{path}: {message}")]
    Unsupported { path: PathBuf, message: String },
    /// The write was cancelled (through its [`Progress`]); the file was left as it was.
    #[error("{path}: cancelled")]
    Cancelled { path: PathBuf },
    /// Reading the file would need more memory than may be taken.
    #[error("{path}: opening it {short}")]
    TooLarge { path: PathBuf, short: memory::Short },
    /// A write that was not to replace a file found one there; it was left as it was.
    #[error("{path}: a file is there already; it was left as it was")]
    Exists { path: PathBuf },
}

/// Whether a write may replace a file already at its path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Replace {
    Yes,
    /// No: the write fails with [`IoError::Exists`] if a file is there, before anything is
    /// written or once it is complete (nothing is at the path until then): its last step cannot
    /// replace a file (on Windows `MoveFileExW` without `MOVEFILE_REPLACE_EXISTING`), but on a
    /// file system that has no such step and no hard links (FAT, on macOS), where the path is
    /// first taken by an empty file the complete one replaces; there a file another program puts
    /// in place of that one meanwhile is replaced.
    No,
}

impl IoError {
    pub(crate) fn io(path: &Path, source: std::io::Error) -> IoError {
        IoError::Io { path: path.to_owned(), source }
    }
}

/// A byte count as people read it ("1.5 GB").
pub fn bytes(n: u64) -> String {
    let n = n as f64;
    if n >= 1e9 {
        format!("{:.1} GB", n / 1e9)
    } else if n >= 1e6 {
        format!("{:.0} MB", n / 1e6)
    } else {
        format!("{:.0} KB", n / 1e3)
    }
}

/// How far a write has got, and a way to stop it, shared between the thread writing and
/// the one showing how it goes. The write counts in units of its own choosing (pixels,
/// tiles), `total` of which make the whole.
#[derive(Debug, Default)]
pub struct Progress {
    done: AtomicU64,
    total: AtomicU64,
    cancelled: AtomicBool,
}

impl Progress {
    /// How much of the write is done, from 0 to 1; `None` until it knows how much there is.
    pub fn fraction(&self) -> Option<f32> {
        let total = self.total.load(Relaxed);
        (total > 0).then(|| (self.done.load(Relaxed) as f64 / total as f64).min(1.0) as f32)
    }

    /// Asks the write to stop. It fails with [`IoError::Cancelled`] and leaves the file as it
    /// was, unless it was already in place.
    pub fn cancel(&self) {
        self.cancelled.store(true, Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Relaxed)
    }

    /// The write has `total` units of work to do, none of them done.
    pub fn begin(&self, total: u64) {
        self.done.store(0, Relaxed);
        self.total.store(total, Relaxed);
    }

    /// `n` more units are done.
    pub fn advance(&self, n: u64) {
        self.done.fetch_add(n, Relaxed);
    }

    /// [`IoError::Cancelled`] for `path` once cancelled.
    pub(crate) fn check(&self, path: &Path) -> Result<(), IoError> {
        if self.is_cancelled() { Err(IoError::Cancelled { path: path.to_owned() }) } else { Ok(()) }
    }
}

/// The temporary file [`write_atomically`] writes to, failing every write and seek once the
/// write's [`Progress`] is cancelled, so that whatever is writing (an encoder, an archive)
/// stops at its next one.
pub struct Stoppable<'p> {
    file: std::fs::File,
    progress: Option<&'p Progress>,
}

impl Stoppable<'_> {
    fn stopped(&self) -> std::io::Result<()> {
        match self.progress {
            Some(p) if p.is_cancelled() => Err(std::io::Error::other("the write was cancelled")),
            _ => Ok(()),
        }
    }
}

impl Write for Stoppable<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.stopped()?;
        self.file.write(buf)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.stopped()?;
        self.file.flush()
    }
}

impl Seek for Stoppable<'_> {
    fn seek(&mut self, pos: std::io::SeekFrom) -> std::io::Result<u64> {
        self.stopped()?;
        self.file.seek(pos)
    }
}

/// What [`write_atomically`] gives its writer to write to.
pub type Out<'p> = std::io::BufWriter<Stoppable<'p>>;

/// Writes a file by calling `write` on a temporary file in the same directory, then
/// renaming it over `path`. On any error, or a panic in `write`, the temporary file is
/// removed and `path` is left as it was. Once `progress` is cancelled, the temporary file
/// takes no more writes, and the write fails with [`IoError::Cancelled`] (unless it was
/// already renamed).
pub fn write_atomically(
    path: &Path,
    progress: Option<&Progress>,
    write: impl FnOnce(&mut Out) -> Result<(), IoError>,
) -> Result<(), IoError> {
    write_atomically_unless(path, Replace::Yes, progress, write)
}

/// [`write_atomically`], replacing a file at `path` only as `replace` says.
pub fn write_atomically_unless(
    path: &Path,
    replace: Replace,
    progress: Option<&Progress>,
    write: impl FnOnce(&mut Out) -> Result<(), IoError>,
) -> Result<(), IoError> {
    atomically(path, replace, progress, |out| write(out).map(|()| true)).map(|_| ())
}

/// [`write_atomically`], unless `write` says that what it wrote is not to be kept
/// (`Ok(false)`, which this answers too): then, as on an error, the temporary file is
/// removed and `path` left as it was.
pub fn written_atomically(
    path: &Path,
    progress: Option<&Progress>,
    write: impl FnOnce(&mut Out) -> Result<bool, IoError>,
) -> Result<bool, IoError> {
    atomically(path, Replace::Yes, progress, write)
}

/// [`written_atomically`], replacing a file at `path` only as `replace` says.
fn atomically(
    path: &Path,
    replace: Replace,
    progress: Option<&Progress>,
    write: impl FnOnce(&mut Out) -> Result<bool, IoError>,
) -> Result<bool, IoError> {
    let file_name = path
        .file_name()
        .ok_or_else(|| IoError::Unsupported { path: path.to_owned(), message: "not a file path".into() })?;
    let tmp = path.with_file_name(temporary_name(file_name));
    // Removes the temporary file however this ends (once renamed, there is none to remove).
    struct Remove<'a>(&'a Path);
    impl Drop for Remove<'_> {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(self.0);
        }
    }
    let _remove = Remove(&tmp);

    // (Errors name the file written, not the temporary one, which the user never sees.)
    let result = (|| {
        // Taken already: said before anything is written. (Something may still take the name
        // while this is written, which the rename finds.)
        if replace == Replace::No && path.symlink_metadata().is_ok() {
            return Err(IoError::Exists { path: path.to_owned() });
        }
        let file = std::fs::File::create(&tmp).map_err(|e| IoError::io(path, e))?;
        let mut out = std::io::BufWriter::new(Stoppable { file, progress });
        if !write(&mut out)? {
            return Ok(false);
        }
        let file = out.into_inner().map_err(|e| IoError::io(path, e.into_error()))?.file;
        file.sync_all().map_err(|e| IoError::io(path, e))?;
        drop(file);
        if let Some(p) = progress {
            p.check(path)?;
        }
        let renamed = match replace {
            Replace::Yes => std::fs::rename(&tmp, path),
            Replace::No => rename_new(&tmp, path),
        };
        renamed.map(|()| true).map_err(|e| match e.kind() {
            std::io::ErrorKind::AlreadyExists if replace == Replace::No => IoError::Exists { path: path.to_owned() },
            _ => IoError::io(path, e),
        })
    })();
    // Whatever failed once the write was cancelled failed because it was.
    match result {
        Err(_) if progress.is_some_and(Progress::is_cancelled) => Err(IoError::Cancelled { path: path.to_owned() }),
        r => r,
    }
}

/// The name of the temporary file a write to a file named `file_name` writes first, beside it:
/// `.photo.opal.4242.tmp` (the process's number), hidden on Unix-like systems. A name too long
/// for that to fit within the 255 units file systems allow a name (UTF-16 units on Windows, bytes
/// elsewhere) is cut short in it, so that every name a file can have can be written.
fn temporary_name(file_name: &std::ffi::OsStr) -> std::ffi::OsString {
    const LONGEST: usize = 255;
    let end = format!(".{}.tmp", std::process::id());
    let room = LONGEST - 1 - end.len();
    let mut name = std::ffi::OsString::from(".");
    // (Its encoded bytes are as many as its UTF-16 units on Windows, or more; elsewhere they are
    // its bytes.)
    if file_name.as_encoded_bytes().len() <= room {
        name.push(file_name);
    } else {
        let lossy = file_name.to_string_lossy();
        let cut = lossy.char_indices().map(|(i, c)| i + c.len_utf8()).take_while(|&i| i <= room).last();
        name.push(&lossy[..cut.unwrap_or(0)]);
    }
    name.push(end);
    name
}

/// Renames file `from` to `to`, which must not be there: an error of kind `AlreadyExists` if
/// it is (one step, so that nothing made meanwhile can be replaced).
#[cfg(windows)]
fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use windows::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    let (from, to) = (wide_path(from)?, wide_path(to)?);
    // SAFETY: two NUL-terminated wide strings that outlive the call. Without
    // MOVEFILE_REPLACE_EXISTING, it fails if `to` is there (ERROR_ALREADY_EXISTS).
    unsafe {
        MoveFileExW(windows::core::PCWSTR(from.as_ptr()), windows::core::PCWSTR(to.as_ptr()), MOVEFILE_WRITE_THROUGH)
    }
    .map_err(|e| {
        // The system's error code, which the HRESULT wraps (`0x8007_00B7`: ERROR_ALREADY_EXISTS),
        // for `std` to tell its kind.
        let hr = e.code().0 as u32;
        let code = if hr & 0xFFFF_0000 == 0x8007_0000 { hr & 0xFFFF } else { hr };
        std::io::Error::from_raw_os_error(code as i32)
    })
}

/// `path` as a NUL-terminated wide string for the system's calls, given as `std` gives them
/// paths (`File::create`, `fs::rename`): made absolute and, once that is long (from 248 units,
/// where some calls stop short of `MAX_PATH`), given the `\\?\` prefix (`\\?\UNC\` for a
/// share's), without which the system takes no path past `MAX_PATH` from a program that does
/// not declare itself aware of long ones, as Opal Studio does not.
#[cfg(windows)]
fn wide_path(path: &Path) -> std::io::Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    const LONG: usize = 248;
    const SEP: u16 = b'\\' as u16;
    const ASK: u16 = b'?' as u16;
    const DOT: u16 = b'.' as u16;
    const COLON: u16 = b':' as u16;
    const VERBATIM: &[u16] = &[SEP, SEP, ASK, SEP];
    const UNC: &[u16] = &[SEP, SEP, ASK, SEP, b'U' as u16, b'N' as u16, b'C' as u16, SEP];
    let absolute: Vec<u16> = std::path::absolute(path)?.as_os_str().encode_wide().collect();
    let (prefix, rest): (&[u16], &[u16]) = match absolute.as_slice() {
        short if short.len() + 1 < LONG => (&[], short),
        // `\\?\` or `\??\` already.
        verbatim @ ([SEP, SEP, ASK, SEP, ..] | [SEP, ASK, ASK, SEP, ..]) => (&[], verbatim),
        // A device's, `\\.\`: `\\?\` instead.
        [SEP, SEP, DOT, SEP, rest @ ..] => (VERBATIM, rest),
        // A share's, `\\server\share`.
        [SEP, SEP, rest @ ..] => (UNC, rest),
        // A drive's, `C:\`.
        drive @ [_, COLON, SEP, ..] => (VERBATIM, drive),
        other => (&[], other),
    };
    Ok(prefix.iter().chain(rest).copied().chain([0]).collect())
}

/// [`rename_new`] off Windows, in the first way the file system takes, going on to the next only
/// when one is not done there (any other error is the rename's). A rename that will not replace
/// a file: `renameat2` with `RENAME_NOREPLACE` on Linux, `renamex_np` with `RENAME_EXCL` on
/// macOS. Else a hard link, which fails if `to` is there, the temporary name then removed (an
/// error in that ignored: the file is complete at `to`, and the caller removes `from` again).
/// Else, on a file system with neither (FAT, on macOS), `to` is first made, empty, as a new file
/// (failing if it is there), and the rename then replaces it: the one way in two steps, so that
/// a file another program puts in place of that empty one between the two is replaced. (The
/// rename failing, the empty file is removed only if it is still there.)
#[cfg(not(windows))]
fn rename_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::io::ErrorKind::{PermissionDenied, Unsupported};
    use std::os::unix::fs::MetadataExt;
    #[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
    {
        use rustix::fs::{CWD, RenameFlags, renameat_with};
        use rustix::io::Errno;
        match renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
            Ok(()) => return Ok(()),
            // Not done here: an older kernel (ENOSYS, or EINVAL for the flag), a file system
            // that does not (EINVAL, ENOTSUP, EOPNOTSUPP).
            Err(e) if [Errno::NOSYS, Errno::INVAL, Errno::NOTSUP, Errno::OPNOTSUPP].contains(&e) => {}
            Err(e) => return Err(e.into()),
        }
    }
    match std::fs::hard_link(from, to) {
        Ok(()) => {
            let _ = std::fs::remove_file(from);
            return Ok(());
        }
        // Not done here: no links on this file system (EPERM on Linux, ENOTSUP or EOPNOTSUPP
        // elsewhere). Refused for want of permission, making the empty file fails alike.
        Err(e) if matches!(e.kind(), PermissionDenied | Unsupported) => {}
        Err(e) => return Err(e),
    }
    // (Its own identity, from the file it opened, whatever has been put at the path since.)
    let made = std::fs::OpenOptions::new().write(true).create_new(true).open(to)?.metadata()?;
    std::fs::rename(from, to).inspect_err(|_| {
        let ours = |there: std::fs::Metadata| (there.dev(), there.ino()) == (made.dev(), made.ino());
        if to.symlink_metadata().is_ok_and(ours) {
            let _ = std::fs::remove_file(to);
        }
    })
}

/// `std::io::Write` errors reported against `path`.
pub fn write_all(out: &mut impl Write, bytes: &[u8], path: &Path) -> Result<(), IoError> {
    out.write_all(bytes).map_err(|e| IoError::io(path, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_while_writing_leaves_no_temporary_file() {
        let dir = std::env::temp_dir().join(format!("opal-atomic-panic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("y.txt");
        let r = std::panic::catch_unwind(|| {
            let _ = write_atomically(&path, None, |out| {
                write_all(out, b"partial", &path)?;
                panic!("an encoder went wrong");
            });
        });
        assert!(r.is_err());
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(left.is_empty(), "left behind: {left:?}");
    }

    #[test]
    fn a_cancelled_write_stops_and_leaves_the_existing_file() {
        let dir = std::env::temp_dir().join(format!("opal-atomic-cancel-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("z.txt");
        std::fs::write(&path, b"original").unwrap();
        // Cancelled midway (the writes larger than the buffer, so they reach the file).
        let p = Progress::default();
        let mut went_on = false;
        let midway = write_atomically(&path, Some(&p), |out| {
            write_all(out, &[1; 100_000], &path)?;
            p.cancel();
            write_all(out, &[2; 100_000], &path)?;
            went_on = true;
            Ok(())
        });
        assert!(!went_on, "a write went through once cancelled");
        // Cancelled once everything was written, before the rename.
        let p = Progress::default();
        let at_the_end = write_atomically(&path, Some(&p), |out| {
            write_all(out, b"all of it", &path)?;
            out.flush().map_err(|e| IoError::io(&path, e))?;
            p.cancel();
            Ok(())
        });
        let back = std::fs::read(&path).unwrap();
        let entries = std::fs::read_dir(&dir).unwrap().count();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(matches!(midway, Err(IoError::Cancelled { .. })), "{midway:?}");
        assert!(matches!(at_the_end, Err(IoError::Cancelled { .. })), "{at_the_end:?}");
        assert_eq!(back, b"original");
        assert_eq!(entries, 1, "the temporary files were removed");
    }

    #[test]
    fn a_failed_write_leaves_the_existing_file() {
        let dir = std::env::temp_dir().join(format!("opal-atomic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("x.txt");
        std::fs::write(&path, b"original").unwrap();
        let r = write_atomically(&path, None, |out| {
            write_all(out, b"partial", &path)?;
            Err(IoError::Unsupported { path: path.clone(), message: "simulated failure".into() })
        });
        assert!(r.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        let leftovers: Vec<_> = std::fs::read_dir(&dir).unwrap().collect();
        assert_eq!(leftovers.len(), 1, "the temporary file was removed");

        write_atomically(&path, None, |out| write_all(out, b"new", &path)).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_write_not_to_replace_takes_a_free_name_and_leaves_a_file_there() {
        let dir = std::env::temp_dir().join(format!("opal-atomic-new-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("n.txt");
        // Free: written; nothing is at the path until it is complete.
        let new = write_atomically_unless(&path, Replace::No, None, |out| {
            assert!(!path.exists(), "something at the path before the write was complete");
            write_all(out, b"mine", &path)
        });
        // Taken meanwhile (made while this one was written): left as it is.
        let other = dir.join("m.txt");
        let taken = write_atomically_unless(&other, Replace::No, None, |out| {
            std::fs::write(&other, b"theirs").unwrap();
            write_all(out, b"mine again", &other)
        });
        let (mine, back) = (std::fs::read(&path).unwrap(), std::fs::read(&other).unwrap());
        let entries = std::fs::read_dir(&dir).unwrap().count();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(new.is_ok(), "{new:?}");
        assert_eq!(mine, b"mine");
        assert!(matches!(taken, Err(IoError::Exists { .. })), "{taken:?}");
        assert_eq!(back, b"theirs");
        assert_eq!(entries, 2, "the temporary file was left");
    }

    #[test]
    fn a_write_not_to_replace_finds_its_name_taken_before_writing() {
        let dir = std::env::temp_dir().join(format!("opal-atomic-taken-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.txt");
        std::fs::write(&path, b"theirs").unwrap();
        let mut wrote = false;
        let r = write_atomically_unless(&path, Replace::No, None, |out| {
            wrote = true;
            write_all(out, b"mine", &path)
        });
        let back = std::fs::read(&path).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(matches!(r, Err(IoError::Exists { .. })), "{r:?}");
        assert!(!wrote, "written before its name was found taken");
        assert_eq!(back, b"theirs");
    }

    #[test]
    fn a_write_that_fails_names_the_file_not_the_temporary_one() {
        // Into a folder that is not there.
        let path = std::env::temp_dir().join(format!("opal-atomic-gone-{}", std::process::id())).join("g.txt");
        for replace in [Replace::Yes, Replace::No] {
            let r = write_atomically_unless(&path, replace, None, |out| write_all(out, b"x", &path));
            assert!(matches!(&r, Err(IoError::Io { path: p, .. }) if *p == path), "{replace:?}: {r:?}");
        }
    }

    #[test]
    fn a_file_whose_name_is_as_long_as_names_may_be_is_written() {
        let dir = std::env::temp_dir().join(format!("opal-atomic-name-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 255 units, the most a name may have (in UTF-16 units on Windows, bytes elsewhere), and
        // one in characters of two bytes, which UTF-16 counts once each.
        let names = ["n".repeat(251) + ".txt", "é".repeat(125) + ".txt"];
        let mut results = Vec::new();
        for (name, replace) in names.iter().zip([Replace::Yes, Replace::No]) {
            let path = dir.join(name);
            let written = write_atomically_unless(&path, replace, None, |out| write_all(out, b"named", &path));
            results.push((name.len(), written.map(|()| std::fs::read(&path).unwrap())));
        }
        let entries = std::fs::read_dir(&dir).unwrap().count();
        std::fs::remove_dir_all(&dir).unwrap();
        for (bytes, result) in results {
            assert!(matches!(&result, Ok(back) if back == b"named"), "a name of {bytes} bytes: {result:?}");
        }
        assert_eq!(entries, 2, "a temporary file was left");
        // The temporary name is cut short, never past the limit.
        let long = std::ffi::OsString::from("x".repeat(300));
        let tmp = temporary_name(&long);
        assert!(tmp.len() <= 255 && tmp.to_string_lossy().ends_with(".tmp"), "{tmp:?}");
    }

    #[cfg(windows)]
    #[test]
    fn a_write_not_to_replace_takes_a_path_past_max_path() {
        let dir = std::env::temp_dir().join(format!("opal-atomic-long-{}", std::process::id()));
        let deep = dir.join("d".repeat(120)).join("e".repeat(120));
        std::fs::create_dir_all(&deep).unwrap();
        let path = deep.join("f".repeat(40) + ".txt");
        assert!(path.as_os_str().len() > 300);
        let r = write_atomically_unless(&path, Replace::No, None, |out| write_all(out, b"long", &path));
        let back = std::fs::read(&path);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(r.is_ok(), "{r:?}");
        assert_eq!(back.unwrap(), b"long");
    }
}
