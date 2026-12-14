//! The folder the models are kept in: which are there, where, how much room they take, and
//! taking one away. A model is there once its file is: a download puts it in place only once
//! whole and checked (see [`crate::fetch`]).

use crate::catalog::{MODELS, Model};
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

    /// Where `model`'s file is, or goes.
    pub fn path(&self, model: &Model) -> PathBuf {
        self.dir.join(model.file)
    }

    /// Whether `model` is there, ready to run.
    pub fn has(&self, model: &Model) -> bool {
        self.path(model).is_file()
    }

    /// How much of `model` a download stopped or cut off left, to go on from: bytes.
    pub fn begun(&self, model: &Model) -> u64 {
        std::fs::metadata(crate::fetch::part_of(&self.path(model))).map_or(0, |m| m.len())
    }

    /// Takes `model` away, and what a download of it left: the bytes that frees.
    pub fn delete(&self, model: &Model) -> std::io::Result<u64> {
        let mut freed = 0;
        for path in [self.path(model), crate::fetch::part_of(&self.path(model))] {
            match std::fs::metadata(&path) {
                Ok(m) => {
                    std::fs::remove_file(&path)?;
                    freed += m.len();
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        Ok(freed)
    }

    /// The models there, each with the room it takes.
    pub fn kept(&self) -> Vec<(&'static Model, u64)> {
        MODELS
            .iter()
            .filter_map(|m| std::fs::metadata(self.path(m)).ok().filter(|f| f.is_file()).map(|f| (m, f.len())))
            .collect()
    }

    /// Makes the folder, if it is not there, for a download into it.
    pub fn make(&self) -> std::io::Result<()> {
        std::fs::create_dir_all(&self.dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_is_kept_once_its_file_is_there_and_taken_away_with_what_a_download_left() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("models"));
        let (a, b) = (&MODELS[0], &MODELS[1]);
        assert!(!store.has(a) && store.kept().is_empty());
        store.make().unwrap();
        std::fs::write(store.path(a), [1u8; 10]).unwrap();
        std::fs::write(crate::fetch::part_of(&store.path(b)), [1u8; 4]).unwrap();
        assert!(store.has(a) && !store.has(b));
        assert_eq!(store.kept().iter().map(|(m, n)| (m.id, *n)).collect::<Vec<_>>(), vec![(a.id, 10)]);
        assert_eq!(store.begun(b), 4);
        assert_eq!(store.delete(a).unwrap(), 10);
        assert_eq!(store.delete(b).unwrap(), 4);
        assert!(!store.has(a) && store.begun(b) == 0);
        assert_eq!(store.delete(a).unwrap(), 0);
    }
}
