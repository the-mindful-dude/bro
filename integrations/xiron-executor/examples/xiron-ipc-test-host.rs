//! Separate-process integration fixture using Bro's real provider engine.
//! MemoryProvider is test-only; production hosts register their own providers.
use provider::memory::MemoryProvider;
use std::{env, sync::Arc, time::Duration};
use xiron_executor::{host::XironHostBuilder, XironHostCapabilities};

fn main() -> anyhow::Result<()> {
    let socket_path = env::args().nth(1)
        .ok_or_else(|| anyhow::anyhow!("socket path argument is required"))?;
    XironHostBuilder::new(socket_path)
        .with_provider(Arc::new(MemoryProvider::new()))
        .with_capabilities(XironHostCapabilities {
            cancellation: true,
            suspend: true,
            max_concurrent_executions: 8,
        })
        .with_startup_timeout(Duration::from_secs(10))
        .start()?
        .wait()
}
