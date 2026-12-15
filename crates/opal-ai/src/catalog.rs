//! The models the editor may download, each file of each pinned: its address at a fixed
//! commit, its size and its hash, so that what is downloaded is always what was checked
//! (licenses checked in December 2026).

/// What a model is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Task {
    /// Finding the main subject of a picture, with nothing pointed at (Select Subject).
    Subject,
    /// Finding the object pointed at (the AI Object tool): its image encoder first, its
    /// prompt decoder second, each graph followed by its weights' file.
    Object,
}

impl Task {
    /// What the task is called where the user chooses its model.
    pub fn name(self) -> &'static str {
        match self {
            Task::Subject => "Select Subject",
            Task::Object => "AI Object",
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
    /// Whether it may be used for work that earns money: the editor marks a model whose license
    /// does not allow that wherever it offers it.
    pub commercial: bool,
}

/// What a model gives for each pixel (Select Subject's: the AI Object tool's give logits, as
/// SAM's do, which `object` reads as such).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Output {
    /// Logits: how likely, through the logistic function.
    Logits,
    /// How likely, from 0 to 1.
    Likelihood,
}

/// What a file is checked by once downloaded, in lower-case hex.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hash {
    /// Its SHA-256.
    Sha256(&'static str),
    /// The git object id (a SHA-1) of the Git LFS pointer that stands for it in its repository,
    /// at the commit its address names: for a gated model's file, whose SHA-256 Hugging Face
    /// shows only to those let in while this id it shows to anyone. The pointer names the
    /// file's SHA-256 and size, so that the file is checked by it as surely (see
    /// [`fetch::lfs_pointer_id`](crate::fetch::lfs_pointer_id)).
    LfsPointer(&'static str),
}

/// The most memory a run of a model takes, loading it included, measured: on the processor,
/// and the system's (not the card's) on the graphics card, in bytes.
#[derive(Clone, Copy, Debug)]
pub struct Memory {
    pub processor: u64,
    pub card: u64,
}

/// A file of a model.
#[derive(Clone, Copy, Debug)]
pub struct File {
    /// Where it is kept, below the models folder (`/` between folders): a model of several
    /// files has a folder of its own, as one that refers to another (a graph to its weights)
    /// names it as it is named here.
    pub name: &'static str,
    /// Where it is downloaded from: an address at a fixed commit, so that the file there is
    /// always the one described here.
    pub url: &'static str,
    /// Its size in bytes.
    pub bytes: u64,
    pub hash: Hash,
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
    /// Its files, as the task that runs it expects them.
    pub files: &'static [File],
    pub license: License,
    /// Where it comes from, for the curious.
    pub source: &'static str,
    /// What a run of it takes, a tenth added to what its task's example measured
    /// (`measure_subject`, `measure_object`; December 2026).
    pub memory: Memory,
    pub output: Output,
    /// Where the user is let in to download it, if its repository is gated: Hugging Face gives
    /// its files only to an account that has accepted its terms there, asked for with a token
    /// of that account (which goes to Hugging Face alone).
    pub gated: Option<&'static str>,
}

const SAM_APACHE: License = License {
    name: "Apache-2.0",
    allows: "any use, commercial too, its license kept with copies of the model",
    url: "https://github.com/facebookresearch/sam2/blob/main/LICENSE",
    commercial: true,
};

/// BiRefNet's with its large backbone (general and portrait): 6.73 GB and 1.02 GB measured.
const BIREFNET_MEMORY: Memory = Memory { processor: 7_400_000_000, card: 1_150_000_000 };

const BIREFNET_MIT: License = License {
    name: "MIT",
    allows: "any use, commercial too, its copyright notice kept with copies of the model",
    url: "https://github.com/ZhengPeng7/BiRefNet/blob/main/LICENSE",
    commercial: true,
};

/// Every model the editor knows, each task's default first among the task's.
pub static MODELS: &[Model] = &[
    Model {
        id: "birefnet-general",
        name: "BiRefNet",
        task: Task::Subject,
        about: "Finds the main subject of most pictures, with fine edges.",
        files: &[File {
            name: "birefnet-general-fp16.onnx",
            url: "https://huggingface.co/onnx-community/BiRefNet-ONNX/resolve/534d3c82d3bb8b2f0867db6dfbc3a525b8e42f67/onnx/model_fp16.onnx",
            bytes: 489_666_272,
            hash: Hash::Sha256("3654c741eb80bd926ada8fed1713b506ccf8d30eb1f6487e87eb9f234f33df09"),
        }],
        license: BIREFNET_MIT,
        source: "https://github.com/ZhengPeng7/BiRefNet",
        memory: BIREFNET_MEMORY,
        output: Output::Logits,
        gated: None,
    },
    Model {
        id: "birefnet-lite",
        name: "BiRefNet lite",
        task: Task::Subject,
        about: "Twice as fast and a quarter the size; its edges a little coarser.",
        files: &[File {
            name: "birefnet-lite-fp16.onnx",
            url: "https://huggingface.co/onnx-community/BiRefNet_lite-ONNX/resolve/de15b22ba131738a16dff04aab8bdf8dc32e3ac1/onnx/model_fp16.onnx",
            bytes: 114_538_221,
            hash: Hash::Sha256("d39b897ceb16ae654c1731f3dba0cf9b368d9cae74b5a57459b455cc8bfec402"),
        }],
        license: BIREFNET_MIT,
        source: "https://github.com/ZhengPeng7/BiRefNet",
        // (6.24 GB and 0.62 GB measured.)
        memory: Memory { processor: 6_900_000_000, card: 700_000_000 },
        output: Output::Logits,
        gated: None,
    },
    Model {
        id: "birefnet-portrait",
        name: "BiRefNet portrait",
        task: Task::Subject,
        about: "Trained on portraits: people, their hair especially.",
        files: &[File {
            name: "birefnet-portrait-fp16.onnx",
            url: "https://huggingface.co/onnx-community/BiRefNet-portrait-ONNX/resolve/dd7167f6a8b54ff7efc29a4c988938d79866464f/onnx/model_fp16.onnx",
            bytes: 489_666_272,
            hash: Hash::Sha256("4c05930c0b6f1418d02eb1de81c46fe37638ba54f5a93adeb5c674521db10110"),
        }],
        license: BIREFNET_MIT,
        source: "https://github.com/ZhengPeng7/BiRefNet",
        memory: BIREFNET_MEMORY,
        output: Output::Logits,
        gated: None,
    },
    Model {
        id: "rmbg-2.0",
        name: "RMBG-2.0",
        task: Task::Subject,
        about: "BRIA AI's BiRefNet, trained on pictures licensed for it: for non-commercial use only, \
                and downloaded with a Hugging Face account of yours.",
        // (Its full-precision export: the half-precision one is reported not to load.)
        files: &[File {
            name: "rmbg-2.0.onnx",
            url: "https://huggingface.co/briaai/RMBG-2.0/resolve/6a88d6a65119856a743be87ec1e6bee6f08e1f93/onnx/model.onnx",
            bytes: 1_024_331_469,
            hash: Hash::LfsPointer("eca06599bde7e5fa20d572cd0a672e05b2bcad3b"),
        }],
        license: License {
            name: "CC BY-NC 4.0",
            allows: "non-commercial use only: commercial use needs an agreement with BRIA AI",
            url: "https://creativecommons.org/licenses/by-nc/4.0/",
            commercial: false,
        },
        source: "https://huggingface.co/briaai/RMBG-2.0",
        // (Not measured, its download needing an account: BiRefNet's, the same network, with
        // its weights in full precision, twice as large, added.)
        memory: Memory { processor: 8_000_000_000, card: 1_750_000_000 },
        output: Output::Likelihood,
        gated: Some("https://huggingface.co/briaai/RMBG-2.0"),
    },
    Model {
        id: "sam2.1-base-plus",
        name: "SAM 2.1 base+",
        task: Task::Object,
        about: "Finds what you point at, as well as the large one does here, at a third of its size.",
        files: &[
            File {
                name: "sam2.1-base-plus/vision_encoder_fp16.onnx",
                url: "https://huggingface.co/onnx-community/sam2.1-hiera-base-plus-ONNX/resolve/d5b7de42af8e81934c516f391925cc7aad95f507/onnx/vision_encoder_fp16.onnx",
                bytes: 643_078,
                hash: Hash::Sha256("cb9324a431bfb78c70e4ead1ffb80766e236b50decd55c236c8eada4f0afde96"),
            },
            File {
                name: "sam2.1-base-plus/vision_encoder_fp16.onnx_data",
                url: "https://huggingface.co/onnx-community/sam2.1-hiera-base-plus-ONNX/resolve/d5b7de42af8e81934c516f391925cc7aad95f507/onnx/vision_encoder_fp16.onnx_data",
                bytes: 152_780_640,
                hash: Hash::Sha256("78be422d399181ce3af00130409ebe32eb5b95825e7fe290440fbfaac70b99b4"),
            },
            File {
                name: "sam2.1-base-plus/prompt_encoder_mask_decoder_fp16.onnx",
                url: "https://huggingface.co/onnx-community/sam2.1-hiera-base-plus-ONNX/resolve/d5b7de42af8e81934c516f391925cc7aad95f507/onnx/prompt_encoder_mask_decoder_fp16.onnx",
                bytes: 229_799,
                hash: Hash::Sha256("3c303a6ee7359bfd56dd767f69ce46948d0ce47465ad0396281d533dca3bc422"),
            },
            File {
                name: "sam2.1-base-plus/prompt_encoder_mask_decoder_fp16.onnx_data",
                url: "https://huggingface.co/onnx-community/sam2.1-hiera-base-plus-ONNX/resolve/d5b7de42af8e81934c516f391925cc7aad95f507/onnx/prompt_encoder_mask_decoder_fp16.onnx_data",
                bytes: 10_454_016,
                hash: Hash::Sha256("5f49783081ae45a100b62931ae02f362fd15702abf6a51e993353bc3a92618c0"),
            },
        ],
        license: SAM_APACHE,
        source: "https://github.com/facebookresearch/sam2",
        // (1.54 GB and 0.45 GB measured.)
        memory: Memory { processor: 1_700_000_000, card: 500_000_000 },
        output: Output::Logits,
        gated: None,
    },
    Model {
        id: "sam2.1-large",
        name: "SAM 2.1 large",
        task: Task::Object,
        about: "The finest of SAM 2.1; on the processor, twice as slow as base+.",
        files: &[
            File {
                name: "sam2.1-large/vision_encoder_fp16.onnx",
                url: "https://huggingface.co/onnx-community/sam2.1-hiera-large-ONNX/resolve/f77aa0cb60f91ab60413af243026a393424ab069/onnx/vision_encoder_fp16.onnx",
                bytes: 1_106_759,
                hash: Hash::Sha256("fd03090acb1ffff8e2dd8925602a67cb6523904417fceddb9811c67b487d2c37"),
            },
            File {
                name: "sam2.1-large/vision_encoder_fp16.onnx_data",
                url: "https://huggingface.co/onnx-community/sam2.1-hiera-large-ONNX/resolve/f77aa0cb60f91ab60413af243026a393424ab069/onnx/vision_encoder_fp16.onnx_data",
                bytes: 444_268_128,
                hash: Hash::Sha256("582e72fd400e4012cedeb9109b0e7cbe61100bd7b1fe2dcf35a42ff6381fd472"),
            },
            File {
                name: "sam2.1-large/prompt_encoder_mask_decoder_fp16.onnx",
                url: "https://huggingface.co/onnx-community/sam2.1-hiera-large-ONNX/resolve/f77aa0cb60f91ab60413af243026a393424ab069/onnx/prompt_encoder_mask_decoder_fp16.onnx",
                bytes: 229_799,
                hash: Hash::Sha256("36c4864d9c5cd595ed747d653013103bbd1758979e4d4d21e3d21ad5350321c4"),
            },
            File {
                name: "sam2.1-large/prompt_encoder_mask_decoder_fp16.onnx_data",
                url: "https://huggingface.co/onnx-community/sam2.1-hiera-large-ONNX/resolve/f77aa0cb60f91ab60413af243026a393424ab069/onnx/prompt_encoder_mask_decoder_fp16.onnx_data",
                bytes: 10_454_016,
                hash: Hash::Sha256("28f156dbd9c5165a97f889a3bc834b6b8004b90ff9139bb81e0c2b109966cbeb"),
            },
        ],
        license: SAM_APACHE,
        source: "https://github.com/facebookresearch/sam2",
        // (2.16 GB and 0.51 GB measured.)
        memory: Memory { processor: 2_400_000_000, card: 570_000_000 },
        output: Output::Logits,
        gated: None,
    },
    Model {
        id: "sam2.1-small",
        name: "SAM 2.1 small",
        task: Task::Object,
        about: "Half the size of base+, and twice as fast on the processor; its edges a little coarser.",
        files: &[
            File {
                name: "sam2.1-small/vision_encoder_fp16.onnx",
                url: "https://huggingface.co/onnx-community/sam2.1-hiera-small-ONNX/resolve/e0218acf80c8609ba2c7e53ef9666927653193fa/onnx/vision_encoder_fp16.onnx",
                bytes: 422_501,
                hash: Hash::Sha256("f236074c31a7ba9d1e00362e8c29cb95bf9dcdd61e208048493902878d9dc4db"),
            },
            File {
                name: "sam2.1-small/vision_encoder_fp16.onnx_data",
                url: "https://huggingface.co/onnx-community/sam2.1-hiera-small-ONNX/resolve/e0218acf80c8609ba2c7e53ef9666927653193fa/onnx/vision_encoder_fp16.onnx_data",
                bytes: 81_182_784,
                hash: Hash::Sha256("557e013522bace72a6b8441f66747f1c4b2a237d1e3c86f84dba86b6d814ec1f"),
            },
            File {
                name: "sam2.1-small/prompt_encoder_mask_decoder_fp16.onnx",
                url: "https://huggingface.co/onnx-community/sam2.1-hiera-small-ONNX/resolve/e0218acf80c8609ba2c7e53ef9666927653193fa/onnx/prompt_encoder_mask_decoder_fp16.onnx",
                bytes: 229_799,
                hash: Hash::Sha256("b36b0f515864220402b18054e37f236e7ef33486a7716fb45d0df17c64332392"),
            },
            File {
                name: "sam2.1-small/prompt_encoder_mask_decoder_fp16.onnx_data",
                url: "https://huggingface.co/onnx-community/sam2.1-hiera-small-ONNX/resolve/e0218acf80c8609ba2c7e53ef9666927653193fa/onnx/prompt_encoder_mask_decoder_fp16.onnx_data",
                bytes: 10_454_016,
                hash: Hash::Sha256("33fc89eb7fb87fd638c7232a5bb6f8a1743bd4eee1a4aadca88a141f5b35945f"),
            },
        ],
        license: SAM_APACHE,
        source: "https://github.com/facebookresearch/sam2",
        // (0.85 GB and 0.45 GB measured.)
        memory: Memory { processor: 940_000_000, card: 500_000_000 },
        output: Output::Logits,
        gated: None,
    },
    Model {
        id: "sam2.1-tiny",
        name: "SAM 2.1 tiny",
        task: Task::Object,
        about: "The smallest and fastest, for a slow computer; the least sure of fine shapes.",
        files: &[
            File {
                name: "sam2.1-tiny/vision_encoder_fp16.onnx",
                url: "https://huggingface.co/onnx-community/sam2.1-hiera-tiny-ONNX/resolve/b9034919d2d898944252ac8984061e0efa48ed21/onnx/vision_encoder_fp16.onnx",
                bytes: 314_925,
                hash: Hash::Sha256("7773e79d589dada8e1e630cc7eb18b17b2c5b4faeb1eaab5ebf9df618ecbd50a"),
            },
            File {
                name: "sam2.1-tiny/vision_encoder_fp16.onnx_data",
                url: "https://huggingface.co/onnx-community/sam2.1-hiera-tiny-ONNX/resolve/b9034919d2d898944252ac8984061e0efa48ed21/onnx/vision_encoder_fp16.onnx_data",
                bytes: 67_005_504,
                hash: Hash::Sha256("a4dd3759e9b6a476d991fb3493787992e78777e51462695e1bede71ae258103e"),
            },
            File {
                name: "sam2.1-tiny/prompt_encoder_mask_decoder_fp16.onnx",
                url: "https://huggingface.co/onnx-community/sam2.1-hiera-tiny-ONNX/resolve/b9034919d2d898944252ac8984061e0efa48ed21/onnx/prompt_encoder_mask_decoder_fp16.onnx",
                bytes: 229_799,
                hash: Hash::Sha256("00ac7200451f246e8307aa1a1648113f47dc45625738406403a0e6b86c69fc55"),
            },
            File {
                name: "sam2.1-tiny/prompt_encoder_mask_decoder_fp16.onnx_data",
                url: "https://huggingface.co/onnx-community/sam2.1-hiera-tiny-ONNX/resolve/b9034919d2d898944252ac8984061e0efa48ed21/onnx/prompt_encoder_mask_decoder_fp16.onnx_data",
                bytes: 10_454_016,
                hash: Hash::Sha256("027b457a53f5bd76bb401c59555448451d04b4eab6d2f6a6758406b40133ee2c"),
            },
        ],
        license: SAM_APACHE,
        source: "https://github.com/facebookresearch/sam2",
        // (0.82 GB and 0.44 GB measured.)
        memory: Memory { processor: 900_000_000, card: 490_000_000 },
        output: Output::Logits,
        gated: None,
    },
];

impl Model {
    /// Its size: all its files', in bytes.
    pub fn bytes(&self) -> u64 {
        self.files.iter().map(|f| f.bytes).sum()
    }
}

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
            assert!(!m.files.is_empty() && m.files[0].name.ends_with(".onnx"), "{}", m.id);
            for f in m.files {
                assert!(files.insert(f.name), "{} twice", f.name);
                let hex = |h: &str, n: usize| {
                    h.len() == n && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                };
                match f.hash {
                    Hash::Sha256(h) => assert!(hex(h, 64), "{}", f.name),
                    Hash::LfsPointer(id) => assert!(hex(id, 40), "{}", f.name),
                }
                // A token goes to Hugging Face alone.
                if m.gated.is_some() {
                    assert!(f.url.starts_with("https://huggingface.co/"), "{}", f.url);
                }
                // At a commit (forty hex digits), not a branch that may move.
                let at = f.url.split("/resolve/").nth(1).and_then(|r| r.split('/').next()).unwrap_or("");
                assert!(f.url.starts_with("https://") && at.len() == 40, "{} is not pinned: {}", m.id, f.url);
                assert!(f.bytes > 0 && (f.name.ends_with(".onnx") || f.name.ends_with(".onnx_data")));
                // Below the models folder, and named as the file it is downloaded from (a graph
                // names its weights so).
                assert!(!f.name.starts_with('/') && !f.name.contains("..") && !f.name.contains('\\'), "{}", f.name);
                if m.files.len() > 1 {
                    let (folder, name) = f.name.split_once('/').expect("a folder of its own");
                    assert!(folder == m.id && f.url.ends_with(&format!("/{name}")), "{}", f.name);
                }
            }
            assert_eq!(model(m.id).map(|f| f.id), Some(m.id));
            assert!(m.gated.is_none_or(|page| page.starts_with("https://huggingface.co/")));
            // (What a run of it takes holds it loaded, at least.)
            assert!(m.memory.processor > m.bytes() && m.memory.card > m.bytes() / 2, "{}", m.id);
            // A model the user may not use for paid work is never one they are given unasked.
            assert!(m.license.commercial || !std::ptr::eq(default_for(m.task), m), "{}", m.id);
            // (The AI Object tool reads logits, whatever a model says: see `object`.)
            assert!(m.task == Task::Subject || m.output == Output::Logits, "{}", m.id);
        }
        assert_eq!(default_for(Task::Subject).id, "birefnet-general");
        assert_eq!(default_for(Task::Object).id, "sam2.1-base-plus");
        // The AI Object tool's: an encoder and a decoder, each with its weights.
        for m in for_task(Task::Object) {
            let names: Vec<&str> = m.files.iter().map(|f| f.name.rsplit('/').next().unwrap()).collect();
            assert!(names[0].starts_with("vision_encoder") && names[2].starts_with("prompt_encoder_mask_decoder"));
            assert!(names[1] == format!("{}_data", names[0]) && names[3] == format!("{}_data", names[2]), "{names:?}");
        }
    }
}
