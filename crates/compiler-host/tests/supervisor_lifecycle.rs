use compiler_host::{CompilerProcessSupervisor, ProviderProcessSpec};
use compiler_engine::{CompilerEngine, CompilerRegistry};
use std::{collections::BTreeMap, net::TcpListener, time::Duration};

fn free_loopback_address() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().to_string()
}

#[tokio::test]
async fn supervises_provider_start_health_restart_and_shutdown() {
    let address = free_loopback_address();
    let mut spec = ProviderProcessSpec::new(
        env!("CARGO_BIN_EXE_compiler-host"),
        format!("http://{address}"),
    );
    spec.env = BTreeMap::from([(
        "BRO_COMPILER_LISTEN".into(),
        address.into(),
    )]);
    spec.startup_timeout = Duration::from_secs(10);
    spec.shutdown_timeout = Duration::from_secs(3);
    spec.health_interval = Duration::from_millis(50);
    spec.restart_policy.max_restarts = 1;

    let mut supervisor = CompilerProcessSupervisor::start(spec).await.unwrap();
    let provider = supervisor.provider();
    let descriptor = provider.descriptor();
    assert_eq!(descriptor.provider_id, compiler_default::DEFAULT_PROVIDER_ID);
    provider.health().await.unwrap();

    // A managed handle is registered once; restarting swaps its remote channel
    // without invalidating the registry's provider object or descriptor.
    let mut registry = CompilerRegistry::new();
    registry.register(Box::new(provider.clone())).unwrap();
    supervisor.restart().await.unwrap();
    assert_eq!(supervisor.restart_count(), 1);
    assert_eq!(registry.descriptors()[0], descriptor);
    provider.health().await.unwrap();

    // The background monitor recovers a stopped process using the same
    // restart policy while preserving the already-registered managed handle.
    supervisor.shutdown().await.unwrap();
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let monitor = tokio::spawn(async move {
        let result = supervisor.monitor(shutdown_rx).await;
        (result, supervisor.restart_count())
    });
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if provider.health().await.is_ok() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("monitor must restart the stopped provider within the startup budget");
    shutdown_tx.send(true).unwrap();
    let (result, restart_count) = monitor.await.unwrap();
    result.unwrap();
    assert_eq!(restart_count, 2);
    assert!(provider.health().await.is_err());
}


#[tokio::test]
async fn standalone_host_reports_bind_failure_without_waiting_for_signal() {
    let occupied = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = occupied.local_addr().unwrap();
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_compiler-host"))
        .env("BRO_COMPILER_LISTEN", address.to_string())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();

    let status = tokio::time::timeout(Duration::from_secs(3), child.wait())
        .await
        .expect("host must surface bind failure promptly")
        .unwrap();
    assert!(!status.success(), "host must fail when its listener cannot bind");
    drop(occupied);
}
