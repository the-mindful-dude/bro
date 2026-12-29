//! Provider-neutral operation planning and execution contracts.
//!
//! Providers own resource locators and operation semantics. This crate
//! validates capability and provider compatibility before side effects.

extern crate resource as resource;
mod provider;
pub use provider::*;

/// Restart-boundary conformance tests for persistent provider implementations.
#[path = "provider/restart_testing.rs"]
pub mod restart_testing;
