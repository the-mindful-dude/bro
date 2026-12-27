//! Source-language services, frontend contracts, and composition representation.
//!
//! This crate owns source analysis, versioned frontend registration, isolated
//! language profiles, and the initial composition IR/compiler-backend contracts.
//! It does not own the CLI, resource providers, execution engines, toolchains,
//! artifact loading, or runtime lifecycle.

extern crate resource as resource;
#[path = "language_service.rs"]
mod service;
pub use service::*;

mod ast;
pub use ast::*;

mod commands;
pub use commands::*;

mod frontend;
pub use frontend::*;
