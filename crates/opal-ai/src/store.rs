//! The folder the models are kept in: which are there, where, how much room they take, and
//! taking one away. A model is there once its files are: a download puts each in place only
//! once whole and checked (see [`crate::fetch`]).

use crate::catalog::{File, Model};
use std::path::{Path, PathBuf};

/// The models folder.
#[derive(Clone, Debug)]
pub struct Store {
    dir: PathBuf,
}

impl Store {
    /// The models kept in `dir` (made when a model is first downloaded into it).
    pub fn new(dir: PathBuf) -> Store {
        Store { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Where `file` (a model's) is, or goes.
    pub fn path(&self, file: &File) -> PathBuf {
        self.dir.join(file.name)
    }

    /// Whether `model` is there, ready to run: all its files.
    pub fn has(&self, model: &Model) -> bool {
        model.files.iter().all(|f| self.path(f).is_file())
    }

    /// How much of `model` a download stopped or cut off left, to go on from: its files there,
    /// and what came of the next. Bytes; none once it is all there.
    pub fn begun(&self, model: &Model) -> u64 {
        if self.has(model) {
            return 0;
        }
        let size = |p: &Path| std::fs::metadata(p).map_or(0, |m| m.len());
        model.files.iter().map(|f| size(&self.path(f)).max(size(&crate::fetch::part_of(&self.path(f))))).sum()
    }

    /// Takes `model` away, and what a download of it left (its folder too, if it has one and
    /// nothing else is in it): the bytes that frees.
    pub fn delete(&self, model: &Model) -> std::io::Result<u64> {
        let mut freed = 0;
        for f in model.files {
            for path in [self.path(f), crate::fetch::part_of(&self.path(f))] {
                match std::fs::metadata(&path) {
                    Ok(m) => {
                        std::fs::remove_file(&path)?;
                        freed += m.len();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e),
                }
            }
        }
        for folder in self.folders(model) {
            // (Not empty, or gone: left as it is.)
            let _ = std::fs::remove_dir(folder);
        }
        Ok(freed)
    }

    /// Makes the folders `model`'s files go in, if they are not there, for a download.
    pub fn make(&self, model: &Model) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        self.folders(model).try_for_each(std::fs::create_dir_all)
    }

    /// The folders below the models folder that `model`'s files go in.
    fn folders<'a>(&'a self, model: &'a Model) -> impl Iterator<Item = PathBuf> + 'a {
        model.files.iter().filter_map(|f| self.path(f).parent().map(Path::to_path_buf)).filter(|p| *p != self.dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{Hash, MODELS};

    #[test]
    fn a_model_is_kept_once_its_file_is_there_and_taken_away_with_what_a_download_left() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("models"));
        let (a, b) = (&MODELS[0], &MODELS[1]);
        assert!(!store.has(a));
        store.make(a).unwrap();
        std::fs::write(store.path(&a.files[0]), [1u8; 10]).unwrap();
        std::fs::write(crate::fetch::part_of(&store.path(&b.files[0])), [1u8; 4]).unwrap();
        assert!(store.has(a) && !store.has(b));
        assert_eq!(store.begun(b), 4);
        assert_eq!(store.delete(a).unwrap(), 10);
        assert_eq!(store.delete(b).unwrap(), 4);
        assert!(!store.has(a) && store.begun(b) == 0);
        assert_eq!(store.delete(a).unwrap(), 0);
    }

    #[test]
    fn a_model_of_several_files_is_there_once_all_are_and_its_folder_goes_with_it() {
        const FILES: &[File] = &[
            File { name: "two/graph.onnx", url: "", bytes: 3, hash: Hash::Sha256("") },
            File { name: "two/graph.onnx_data", url: "", bytes: 5, hash: Hash::Sha256("") },
        ];
        let model = Model { files: FILES, ..MODELS[0] };
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("models"));
        store.make(&model).unwrap();
        std::fs::write(store.path(&FILES[0]), [1u8; 3]).unwrap();
        std::fs::write(crate::fetch::part_of(&store.path(&FILES[1])), [1u8; 2]).unwrap();
        assert!(!store.has(&model));
        assert_eq!(store.begun(&model), 3 + 2);
        std::fs::write(store.path(&FILES[1]), [1u8; 5]).unwrap();
        assert!(store.has(&model));
        assert_eq!(store.begun(&model), 0, "a model there counted as begun");
        assert_eq!(store.delete(&model).unwrap(), 3 + 5 + 2);
        assert!(!dir.path().join("models/two").exists(), "its folder was left");
        assert!(dir.path().join("models").exists(), "the models folder went with it");
    }
}
