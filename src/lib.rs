//! Bro's reusable Rust core.
//!
//! The library exposes provider-neutral resource and command-output contracts.
//! The terminal application remains a separate binary entry point; embedded
//! consumers should depend on these APIs rather than parsing CLI process output.
//!
//! # Example
//!
//! ```rust
//! use bro::resource::{CommandOutput, ResourceDescriptor};
//!
//! let resource = ResourceDescriptor::new(
//!     "users/42", "database_row", Some("postgres://app/users/42"),
//! )?
//! .with_provider("postgres")
//! .with_attribute("status", "active");
//! let output = CommandOutput::new([resource]);
//! output.validate()?;
//! # Ok::<(), anyhow::Error>(())
//! ```
//!
//! A resource's `location` is an opaque provider-owned locator. Generic
//! consumers must not assume that it is a filesystem path.

#[path = "output/contract.rs"]
mod output_contract;

#[path = "utils/diagnostics.rs"]
mod diagnostic_impl;

#[path = "language_service.rs"]
pub mod language;

/// Provider-neutral resource and typed command-output contracts.
pub mod resource {
    pub use crate::output_contract::{
        COMMAND_OUTPUT_SCHEMA_VERSION, CommandOutput, ResourceDescriptor, ResourceKind,
    };
}

/// Provider capability, planning, and resource-operation contracts.
pub mod provider;

/// Replaceable execution-engine interface and built-in provider-backed engine.
pub mod execution;

/// Actionable diagnostic formatting shared by CLI and embedded consumers.
pub mod diagnostics {
    pub use crate::diagnostic_impl::{format_error, format_message};
}
