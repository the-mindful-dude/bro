//! Filesystem operation primitives used by Bro's filesystem adapter.
//!
//! This crate owns path-based file and directory operations and their safety
//! behavior. It does not own CLI state, resource descriptors, provider
//! registration, generic resource semantics, or global configuration.

pub mod copy;
pub mod create;
pub mod delete;
pub mod filesystem;
