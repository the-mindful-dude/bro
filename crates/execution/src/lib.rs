//! Host-replaceable execution interface for resource-operation plans.
//!
//! This is not a general compiled-program runtime. It executes serializable
//! plans defined by provider. Program IR interpretation, artifact loading,
//! scheduling, worker lifecycle, and durability are separate host concerns.

extern crate provider as provider;
extern crate resource as resource;
mod control;
mod execution;
mod failure;
mod movement;
mod maintenance;
mod transfer;
pub mod testing;
pub use control::*;
pub use execution::*;
pub use failure::*;
pub use movement::*;
pub use maintenance::*;
pub use transfer::*;
