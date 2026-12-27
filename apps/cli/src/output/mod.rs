/// Re-export the library's canonical resource contract so the CLI and
/// embedded consumers share one Rust type identity.
pub mod contract {
    pub use platform::resource::{CommandOutput, ResourceDescriptor};
}

pub mod report;
pub mod response;
pub mod filesystem;
