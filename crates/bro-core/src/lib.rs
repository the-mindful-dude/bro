//! Bro's stable public facade.
//!
//! Implementations live in focused workspace crates. This crate preserves the
//! ergonomic public bro API while keeping ownership and dependency boundaries
//! explicit. It contains no CLI, filesystem, configuration, compiler-toolchain,
//! or runtime-lifecycle implementation.

pub use bro_diagnostics as diagnostics;
pub use bro_execution as execution;
pub use bro_language as language;
pub use bro_provider as provider;
pub use bro_resource as resource;
