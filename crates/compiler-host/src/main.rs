use compiler_engine::{
    transport::proto::compiler_engine_server::CompilerEngineServer,
    BcepGrpcService,
};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tonic::transport::Server;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let listen = std::env::var("BRO_COMPILER_LISTEN")
        .unwrap_or_else(|_| "127.0.0.1:50051".to_owned());
    let address: SocketAddr = listen.parse()?;
    if !address.ip().is_loopback() {
        return Err("BCEP host currently permits loopback listeners only; configure an authenticated TLS transport before exposing it remotely".into());
    }

    let registry = Arc::new(compiler_default::registry_with_default()?);
    let service = BcepGrpcService::new(registry, compiler_default::DEFAULT_PROVIDER_ID)?;
    let provider = service.descriptor().provider_id.clone();
    eprintln!("BCEP provider {provider} listening on {address}");

    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let mut server = tokio::spawn(async move {
        Server::builder()
            .add_service(CompilerEngineServer::new(service))
            .serve_with_shutdown(address, async {
                let _ = shutdown_rx.await;
            })
            .await
    });

    tokio::select! {
        result = &mut server => {
            // A bind/serve failure must terminate the process immediately;
            // waiting for an OS signal would hide the actual startup error.
            result??;
            return Ok(());
        }
        _ = wait_for_shutdown() => {}
    }
    let _ = shutdown_tx.send(());
    match tokio::time::timeout(Duration::from_secs(30), server).await {
        Ok(joined) => joined??,
        Err(_) => return Err("BCEP server exceeded its 30-second shutdown deadline".into()),
    }
    Ok(())
}

async fn wait_for_shutdown() {
    #[cfg(unix)]
    {
        let mut terminate = tokio::signal::unix::signal(
            tokio::signal::unix::SignalKind::terminate(),
        )
        .expect("SIGTERM handler can be installed");
        tokio::select! {
            result = tokio::signal::ctrl_c() => {
                if let Err(error) = result {
                    eprintln!("failed to listen for Ctrl-C: {error}");
                }
            }
            _ = terminate.recv() => {}
        }
    }

    #[cfg(not(unix))]
    if let Err(error) = tokio::signal::ctrl_c().await {
        eprintln!("failed to listen for shutdown signal: {error}");
    }
}
