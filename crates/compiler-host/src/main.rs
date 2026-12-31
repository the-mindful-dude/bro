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

    let server = Server::builder()
        .add_service(CompilerEngineServer::new(service))
        .serve_with_shutdown(address, async {
            if let Err(error) = tokio::signal::ctrl_c().await {
                eprintln!("failed to listen for shutdown signal: {error}");
            }
        });

    match tokio::time::timeout(Duration::from_secs(30), server).await {
        Ok(result) => result?,
        Err(_) => return Err("BCEP server exceeded its 30-second shutdown deadline".into()),
    }
    Ok(())
}
