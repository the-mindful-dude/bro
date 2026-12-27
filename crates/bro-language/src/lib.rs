//! Source-language services and language-neutral composition IR.
//!
//! This crate owns parsing, source-aware diagnostics, editor-facing language
//! services, and the initial composition IR/compiler-backend contracts. It
//! does not own the CLI, resource providers, execution engines, toolchains,
//! artifact loading, or runtime lifecycle.

extern crate bro_resource as resource;
#[path = "language_service.rs"]
mod service;
pub use service::*;
