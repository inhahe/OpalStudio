//! The models the editor may download, each pinned to one file: its address at a fixed
//! commit, its size and its SHA-256, so that what is downloaded is always what was checked
//! (licenses checked in December 2026).

/// What a model is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Task {
    /// Finding the main subject of a picture, with nothing pointed at (Select Subject).
    Subject,
}

impl Task {
    /// What the task is called where the user chooses its model.
    pub fn name(self) -> &'static str {
        match self {
            Task::Subject => "Select Subject",
        }
    }
}

/// What a model's license allows, as the editor says it before the model is downloaded.
#[derive(Clone, Copy, Debug)]
pub struct License {
    /// Its name ("MIT").
    pub name: &'static str,
    /// What it lets the user do, in a few words.
    pub allows: &'static str,
    /// Where its text is.
    pub url: &'static str,
}

/// The most memory a run of a model takes, loading it included, measured: on the processor,
/// and the system's (not the card's) on the graphics card, in bytes.
#[derive(Clone, Copy, Debug)]
pub struct Memory {
    pub processor: u64,
    pub card: u64,
}

/// A model the editor may download and run.
#[derive(Clone, Copy, Debug)]
pub struct Model {
    /// How the editor names it (in its preferences and to scripts): never changed once
    /// released.
    pub id: &'static str,
    /// What the user sees it called.
    pub name: &'static str,
    pub task: Task,
    /// What it is good at, in a line.
    pub about: &'static str,
    /// Where it is downloaded from: an address at a fixed commit, so that the file there is
    /// always the one described here.
    pub url: &'static str,
    /// What it is called in the models folder.
    pub file: &'static str,
    /// Its size in bytes.
    pub bytes: u64,
    /// Its SHA-256, in lower-case hex.
    pub sha256: &'static str,
    pub license: License,
    /// Where it comes from, for the curious.
    pub source: &'static str,
    /// What a run of it takes, a tenth added to what the example `measure_subject` measured
    /// (December 2026).
    pub memory: Memory,
}

/// BiRefNet's with its large backbone (general and portrait): 6.73 GB and 1.02 GB measured.
const BIREFNET_MEMORY: Memory = Memory { processor: 7_400_000_000, card: 1_150_000_000 };

const BIREFNET_MIT: License = License {
    name: "MIT",
    allows: "any use, commercial too, its copyright notice kept with copies of the model",
    url: "https://github.com/ZhengPeng7/BiRefNet/blob/main/LICENSE",
};

/// Every model the editor knows, each task's default first among the task's.
pub static MODELS: &[Model] = &[
    Model {
        id: "birefnet-general",
        name: "BiRefNet",
        task: Task::Subject,
        about: "Finds the main subject of most pictures, with fine edges.",
        url: "https://huggingface.co/onnx-community/BiRefNet-ONNX/resolve/534d3c82d3bb8b2f0867db6dfbc3a525b8e42f67/onnx/model_fp16.onnx",
        file: "birefnet-general-fp16.onnx",
        bytes: 489_666_272,
        sha256: "3654c741eb80bd926ada8fed1713b506ccf8d30eb1f6487e87eb9f234f33df09",
        license: BIREFNET_MIT,
        source: "https://github.com/ZhengPeng7/BiRefNet",
        memory: BIREFNET_MEMORY,
    },
    Model {
        id: "birefnet-lite",
        name: "BiRefNet lite",
        task: Task::Subject,
        about: "Twice as fast and a quarter the size; its edges a little coarser.",
        url: "https://huggingface.co/onnx-community/BiRefNet_lite-ONNX/resolve/de15b22ba131738a16dff04aab8bdf8dc32e3ac1/onnx/model_fp16.onnx",
        file: "birefnet-lite-fp16.onnx",
        bytes: 114_538_221,
        sha256: "d39b897ceb16ae654c1731f3dba0cf9b368d9cae74b5a57459b455cc8bfec402",
        license: BIREFNET_MIT,
        source: "https://github.com/ZhengPeng7/BiRefNet",
        // (6.24 GB and 0.62 GB measured.)
        memory: Memory { processor: 6_900_000_000, card: 700_000_000 },
    },
    Model {
        id: "birefnet-portrait",
        name: "BiRefNet portrait",
        task: Task::Subject,
        about: "Trained on portraits: people, their hair especially.",
        url: "https://huggingface.co/onnx-community/BiRefNet-portrait-ONNX/resolve/dd7167f6a8b54ff7efc29a4c988938d79866464f/onnx/model_fp16.onnx",
        file: "birefnet-portrait-fp16.onnx",
        bytes: 489_666_272,
        sha256: "4c05930c0b6f1418d02eb1de81c46fe37638ba54f5a93adeb5c674521db10110",
        license: BIREFNET_MIT,
        source: "https://github.com/ZhengPeng7/BiRefNet",
        memory: BIREFNET_MEMORY,
    },
];

/// The model called `id`, if the editor knows one.
pub fn model(id: &str) -> Option<&'static Model> {
    MODELS.iter().find(|m| m.id == id)
}

/// The models for `task`, its default first.
pub fn for_task(task: Task) -> impl Iterator<Item = &'static Model> {
    MODELS.iter().filter(move |m| m.task == task)
}

/// The model `task` runs unless the user chooses another.
pub fn default_for(task: Task) -> &'static Model {
    for_task(task).next().expect("every task has a model")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_model_is_one_file_pinned_and_checked() {
        let mut ids = std::collections::HashSet::new();
        let mut files = std::collections::HashSet::new();
        for m in MODELS {
            assert!(ids.insert(m.id), "{} twice", m.id);
            assert!(files.insert(m.file), "{} twice", m.file);
            assert!(m.sha256.len() == 64 && m.sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)));
            // At a commit (forty hex digits), not a branch that may move.
            let at = m.url.split("/resolve/").nth(1).and_then(|r| r.split('/').next()).unwrap_or("");
            assert!(m.url.starts_with("https://") && at.len() == 40, "{} is not pinned: {}", m.id, m.url);
            assert!(m.bytes > 0 && m.file.ends_with(".onnx"));
            assert_eq!(model(m.id).map(|f| f.id), Some(m.id));
        }
        assert_eq!(default_for(Task::Subject).id, "birefnet-general");
    }
}
