use compiler_engine::{
    transport::proto::compiler_engine_server::CompilerEngineServer,
    BcepGrpcService,
};
use std::{net::SocketAddr, sync::Arc, time::Duration};
use tonic::transport::{Certificate, Identity, Server, ServerTlsConfig};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let listen = std::env::var("BRO_COMPILER_LISTEN")
        .unwrap_or_else(|_| "127.0.0.1:50051".to_owned());
    let address: SocketAddr = listen.parse()?;
    let tls = load_server_tls_config(address)?;
    if !address.ip().is_loopback() && tls.is_none() {
        return Err("non-loopback BCEP listeners require mutual TLS; set BRO_COMPILER_TLS_CERT, BRO_COMPILER_TLS_KEY, and BRO_COMPILER_TLS_CLIENT_CA".into());
    }

    let registry = Arc::new(compiler_default::registry_with_default()?);
    let service = BcepGrpcService::new(registry, compiler_default::DEFAULT_PROVIDER_ID)?;
    let provider = service.descriptor().provider_id.clone();
    eprintln!("BCEP provider {provider} listening on {address}");

    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let mut server = tokio::spawn(async move {
        let mut builder = Server::builder();
        if let Some(tls) = tls {
            builder = builder.tls_config(tls)?;
        }
        builder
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


/// Loads server identity and mandatory client trust for non-loopback listeners.
/// Remote exposure is mutual-TLS only; loopback remains usable without secrets.
fn load_server_tls_config(address: SocketAddr) -> Result<Option<ServerTlsConfig>, Box<dyn std::error::Error>> {
    let certificate = std::env::var("BRO_COMPILER_TLS_CERT").ok();
    let private_key = std::env::var("BRO_COMPILER_TLS_KEY").ok();
    let client_ca = std::env::var("BRO_COMPILER_TLS_CLIENT_CA").ok();

    if certificate.is_none() && private_key.is_none() && client_ca.is_none() {
        return Ok(None);
    }
    let (Some(certificate), Some(private_key), Some(client_ca)) = (certificate, private_key, client_ca) else {
        return Err("BCEP TLS requires BRO_COMPILER_TLS_CERT, BRO_COMPILER_TLS_KEY, and BRO_COMPILER_TLS_CLIENT_CA together".into());
    };

    let certificate = std::fs::read(certificate)?;
    let private_key = std::fs::read(private_key)?;
    let client_ca = std::fs::read(client_ca)?;
    if certificate.is_empty() || private_key.is_empty() || client_ca.is_empty() {
        return Err("BCEP TLS certificate, private key, and client CA files must be non-empty".into());
    }
    let identity = Identity::from_pem(certificate, private_key);
    let trust = Certificate::from_pem(client_ca);
    let config = ServerTlsConfig::new().identity(identity).client_ca_root(trust);

    if !address.ip().is_loopback() {
        // A non-loopback listener is never started with server-auth-only TLS.
        return Ok(Some(config));
    }
    Ok(Some(config))
}
