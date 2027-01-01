//! Host-side lifecycle management for out-of-process BCEP compiler providers.

pub mod sandbox;
pub mod cgroup;
pub mod identity;
pub mod network;
pub mod seccomp;
pub mod capabilities;
pub mod supervisor;

pub use sandbox::ProviderIsolationPolicy;
pub use cgroup::CgroupV2Limits;
pub use identity::ProviderExecutionIdentity;
pub use network::ProviderNetworkPolicy;
pub use seccomp::ProviderSeccompPolicy;
pub use capabilities::ProviderCapabilityPolicy;
pub use supervisor::{
    CompilerProcessSupervisor, ManagedCompilerEngine, ProcessResourceLimits, ProviderProcessSpec, RestartPolicy,
};
