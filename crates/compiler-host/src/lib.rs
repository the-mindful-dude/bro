//! Host-side lifecycle management for out-of-process BCEP compiler providers.

pub mod sandbox;
pub mod supervisor;

pub use sandbox::ProviderIsolationPolicy;
pub use supervisor::{
    CompilerProcessSupervisor, ManagedCompilerEngine, ProcessResourceLimits, ProviderProcessSpec, RestartPolicy,
};
