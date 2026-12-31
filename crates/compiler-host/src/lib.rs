//! Host-side lifecycle management for out-of-process BCEP compiler providers.

pub mod supervisor;

pub use supervisor::{
    CompilerProcessSupervisor, ManagedCompilerEngine, ProcessResourceLimits, ProviderProcessSpec, RestartPolicy,
};
