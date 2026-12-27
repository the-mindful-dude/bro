//! Host-replaceable execution interface for resource-operation plans.
//!
//! This is not a general compiled-program runtime. It executes serializable
//! plans defined by bro-provider. Program IR interpretation, artifact loading,
//! scheduling, worker lifecycle, and durability are separate host concerns.

extern crate bro_provider as provider;
extern crate bro_resource as resource;
mod execution;
pub use execution::*;
