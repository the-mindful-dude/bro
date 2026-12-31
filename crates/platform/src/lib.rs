//! Bro's stable public facade.
//!
//! Implementations live in focused workspace crates. This crate preserves the
//! ergonomic public platform API while keeping ownership and dependency boundaries
//! explicit. It contains no CLI, filesystem, configuration, compiler-toolchain,
//! or runtime-lifecycle implementation.

pub use diagnostics as diagnostics;
pub use execution as execution;
pub use language as language;
pub use ir as ir;
pub use provider as provider;
pub use resource as resource;

pub use compiler_default as compiler_default;
pub use compiler_engine as compiler_engine;
