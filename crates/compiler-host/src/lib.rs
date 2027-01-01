//! Host-side lifecycle management for out-of-process BCEP compiler providers.

pub mod sandbox;
pub mod cgroup;
pub mod supervisor;

pub use sandbox::ProviderIsolationPolicy;
pub use cgroup::CgroupV2Limits;
pub use supervisor::{
    CompilerProcessSupervisor, ManagedCompilerEngine, ProcessResourceLimits, ProviderProcessSpec, RestartPolicy,
};
