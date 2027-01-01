use compiler_host::{CompilerProcessSupervisor, ProviderIsolationPolicy, ProviderProcessSpec};
use compiler_engine::{CompilerEngine, CompilerRegistry};
use std::{collections::BTreeMap, net::TcpListener, path::PathBuf, time::Duration};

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
    #[cfg(target_os = "linux")]
    {
        let workspace = std::env::temp_dir().join(format!(
            "bro-supervised-provider-workspace-{}",
            std::process::id(),
        ));
        spec.isolation = ProviderIsolationPolicy::landlock(workspace);
    }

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


/// Child-process fixture: generation one deliberately stops serving Health
/// while remaining alive; generation two remains healthy until the supervisor
/// terminates it. The parent test uses this to exercise recovery from a live,
/// unresponsive provider process rather than only recovery after process exit.
#[test]
fn health_recovery_child_process() {
    let Ok(address) = std::env::var("BRO_TEST_HEALTH_CHILD_ADDRESS") else {
        return;
    };
    let counter = PathBuf::from(
        std::env::var_os("BRO_TEST_HEALTH_CHILD_COUNTER").expect("child counter path"),
    );
    let generation = std::fs::read_to_string(&counter)
        .ok()
        .and_then(|value| value.parse::<u32>().ok())
        .unwrap_or(0)
        + 1;
    std::fs::write(&counter, generation.to_string()).unwrap();
    #[cfg(target_os = "linux")]
    assert!(std::env::var_os("HOME").is_none(), "provider must not inherit host environment by default");
    #[cfg(target_os = "linux")]
    if std::env::var_os("BRO_TEST_RESOURCE_LIMITS").is_some() {
        for (resource, expected) in [
            (libc::RLIMIT_CPU, 60),
            (libc::RLIMIT_AS, 2 * 1024 * 1024 * 1024),
            (libc::RLIMIT_FSIZE, 1024 * 1024),
            (libc::RLIMIT_NOFILE, 128),
            (libc::RLIMIT_NPROC, 128),
        ] {
            let mut actual = std::mem::MaybeUninit::<libc::rlimit>::uninit();
            // SAFETY: getrlimit initializes the supplied rlimit structure on success.
            assert_eq!(unsafe { libc::getrlimit(resource, actual.as_mut_ptr()) }, 0);
            let actual = unsafe { actual.assume_init() };
            assert_eq!(actual.rlim_cur, expected, "resource {resource} soft limit");
            assert_eq!(actual.rlim_max, expected, "resource {resource} hard limit");
        }
    }

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async move {
        use compiler_engine::{
            transport::proto::compiler_engine_server::CompilerEngineServer,
            BcepGrpcService,
        };
        use tonic::transport::Server;

        let registry = std::sync::Arc::new(compiler_default::registry_with_default().unwrap());
        let service = BcepGrpcService::new(
            registry,
            compiler_default::DEFAULT_PROVIDER_ID,
        )
        .unwrap();
        let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
        let server = tokio::spawn(async move {
            Server::builder()
                .add_service(CompilerEngineServer::new(service))
                .serve_with_shutdown(address.parse().unwrap(), async {
                    let _ = shutdown_rx.await;
                })
                .await
                .unwrap();
        });

        if generation == 1 {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let _ = shutdown_tx.send(());
            server.await.unwrap();
            // Keep the child process alive after its gRPC listener disappears.
            std::future::pending::<()>().await;
        } else {
            server.await.unwrap();
        }
    });
}

#[tokio::test]
async fn restarts_live_process_when_provider_health_rpc_becomes_unavailable() {
    let address = free_loopback_address();
    let counter = std::env::temp_dir().join(format!(
        "bro-supervisor-health-{}-{}.count",
        std::process::id(),
        address.rsplit(':').next().unwrap_or("port"),
    ));
    let _ = std::fs::remove_file(&counter);

    let mut spec = ProviderProcessSpec::new(
        std::env::current_exe().unwrap(),
        format!("http://{address}"),
    );
    spec.args = vec![
        "--exact".into(),
        "health_recovery_child_process".into(),
        "--nocapture".into(),
    ];
    spec.env = BTreeMap::from([
        ("BRO_TEST_HEALTH_CHILD_ADDRESS".into(), address.clone().into()),
        ("BRO_TEST_HEALTH_CHILD_COUNTER".into(), counter.as_os_str().to_owned()),
    ]);
    spec.startup_timeout = Duration::from_secs(8);
    spec.shutdown_timeout = Duration::from_secs(3);
    spec.health_interval = Duration::from_millis(100);
    spec.restart_policy.max_restarts = 1;
    #[cfg(target_os = "linux")]
    {
        spec.resource_limits.cpu_time_seconds = Some(60);
        spec.resource_limits.address_space_bytes = Some(2 * 1024 * 1024 * 1024);
        spec.resource_limits.file_size_bytes = Some(1024 * 1024);
        spec.resource_limits.open_files = Some(128);
        spec.resource_limits.process_count = Some(128);
    }
    spec.env.insert("BRO_TEST_RESOURCE_LIMITS".into(), "1".into());

    let mut supervisor = CompilerProcessSupervisor::start(spec).await.unwrap();
    // Generation one remains alive but deliberately removes its gRPC listener.
    tokio::time::sleep(Duration::from_millis(1_200)).await;
    supervisor.ensure_ready().await.unwrap();

    assert_eq!(supervisor.restart_count(), 1);
    supervisor.provider().health().await.unwrap();
    assert_eq!(std::fs::read_to_string(&counter).unwrap(), "2");

    supervisor.shutdown().await.unwrap();
    std::fs::remove_file(counter).unwrap();
}
