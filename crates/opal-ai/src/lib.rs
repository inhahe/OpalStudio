//! Opal Studio's models (design.md, *Models*): the catalog of those the editor may download
//! ([`catalog`]), fetching them ([`fetch`]) into a folder of their own ([`store`]), and
//! running them through ONNX Runtime ([`runtime`]): Select Subject's ([`subject`]) and the AI
//! Object tool's ([`object`]), which are given pictures as [`picture`] makes them.
//!
//! None ships with the editor: each is downloaded on first use, after the user is told what
//! it is, how large, and what its license allows, and is kept until deleted.

pub mod catalog;
pub mod fetch;
pub mod object;
mod picture;
pub mod runtime;
pub mod store;
pub mod subject;
