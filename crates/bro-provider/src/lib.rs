//! Provider-neutral operation planning and execution contracts.
//!
//! Providers own resource locators and operation semantics. This crate
//! validates capability and provider compatibility before side effects.

extern crate bro_resource as resource;
mod provider;
pub use provider::*;
