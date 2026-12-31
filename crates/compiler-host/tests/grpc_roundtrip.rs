use compiler_engine::transport::proto::{
    compiler_engine_client::CompilerEngineClient,
    compiler_engine_server::CompilerEngineServer,
    compile_event, CancelRequest, CancelStatus, CompileRequest, DescribeRequest, HealthRequest,
    CompilerTarget,
};
use ir::{
    Block, BlockId, BlockTerminator, Function, IrType, ProgramModule, TerminatorKind,
    Visibility, PROGRAM_IR_SCHEMA_VERSION,
};
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::{Endpoint, Server};

fn module() -> ProgramModule {
    ProgramModule {
        schema_version: PROGRAM_IR_SCHEMA_VERSION,
        id: "transport.integration".into(),
        source: None,
        functions: vec![Function {
            id: "fn.main".into(),
            name: "main".into(),
            visibility: Visibility::Public,
            parameters: vec![],
            result_type: IrType::Unit,
            effects: Default::default(),
            entry: BlockId("entry".into()),
            blocks: vec![Block {
                id: BlockId("entry".into()),
                parameters: vec![],
                instructions: vec![],
                terminator: Some(BlockTerminator {
                    operation: TerminatorKind::Return { value: None },
                    source: None,
                }),
                source: None,
            }],
            source: None,
        }],
    }
}

#[tokio::test]
async fn default_provider_is_reachable_through_real_bcep_grpc_transport() {
    let registry = Arc::new(compiler_default::registry_with_default().unwrap());
    let service = compiler_engine::BcepGrpcService::new(
        Arc::clone(&registry),
        compiler_default::DEFAULT_PROVIDER_ID,
    )
    .unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        Server::builder()
            .add_service(CompilerEngineServer::new(service))
            .serve_with_incoming_shutdown(TcpListenerStream::new(listener), async {
                let _ = shutdown_rx.await;
            })
            .await
            .unwrap();
    });

    let channel = Endpoint::from_shared(format!("http://{address}"))
        .unwrap()
        .connect()
        .await
        .unwrap();
    let mut client = CompilerEngineClient::new(channel);

    let descriptor = client.describe(DescribeRequest {}).await.unwrap().into_inner();
    assert_eq!(descriptor.provider_id, compiler_default::DEFAULT_PROVIDER_ID);
    assert_eq!(descriptor.protocol.unwrap().major, 1);

    let health = client.health(HealthRequest {}).await.unwrap().into_inner();
    assert!(health.ready);

    let response = client.compile(CompileRequest {
        request_id: "integration-1".into(),
        verified_program_ir_json: serde_json::to_vec(&module()).unwrap(),
        ir_schema: PROGRAM_IR_SCHEMA_VERSION,
        target: Some(CompilerTarget {
            triple: compiler_default::PORTABLE_TARGET.into(),
            abi: compiler_default::PORTABLE_ABI.into(),
            artifact_format: compiler_default::PORTABLE_FORMAT.into(),
        }),
        required_capabilities: vec!["portable-bytecode".into()],
        canonical_options_json: b"{}".to_vec(),
        source_provenance_json: "{}".into(),
        dialect_contracts_json: vec![],
    }).await.unwrap();

    let mut stream = response.into_inner();
    let mut artifact_seen = false;
    let mut finished_seen = false;
    while let Some(event) = stream.message().await.unwrap() {
        assert!(!finished_seen, "Finished must be the final stream event");
        match event.event.expect("provider must not emit an empty event") {
            compile_event::Event::Artifact(artifact) => {
                artifact_seen = true;
                assert!(!artifact.content.is_empty());
                assert_eq!(artifact.content_sha256.len(), 64);
                assert_eq!(artifact.target.unwrap().abi, compiler_default::PORTABLE_ABI);
            }
            compile_event::Event::Finished(finished) => {
                assert!(finished.success, "successful compile must report success");
                assert_eq!(finished.request_id, "integration-1");
                assert_eq!(finished.provider_id, compiler_default::DEFAULT_PROVIDER_ID);
                finished_seen = true;
            }
            compile_event::Event::Diagnostic(diagnostic) => {
                assert_ne!(
                    diagnostic.severity,
                    compiler_engine::transport::proto::DiagnosticSeverity::DiagnosticError as i32,
                    "successful compile must not emit error diagnostics",
                );
            }
            compile_event::Event::Progress(progress) => {
                assert!(progress.percent <= 100);
            }
        }
    }
    assert!(artifact_seen, "the default provider must stream its artifact");
    assert!(finished_seen, "the stream must end with a successful terminal event");

    let cancelled = client.cancel(CancelRequest { request_id: "unknown".into() })
        .await.unwrap().into_inner();
    assert_eq!(cancelled.status, CancelStatus::UnknownRequest as i32);
    let completed = client.cancel(CancelRequest {
        request_id: "integration-1".into(),
    }).await.unwrap().into_inner();
    assert_eq!(completed.status, CancelStatus::AlreadyCompleted as i32);
    let duplicate = client.compile(CompileRequest {
        request_id: "integration-1".into(),
        verified_program_ir_json: serde_json::to_vec(&module()).unwrap(),
        ir_schema: PROGRAM_IR_SCHEMA_VERSION,
        target: Some(CompilerTarget {
            triple: compiler_default::PORTABLE_TARGET.into(),
            abi: compiler_default::PORTABLE_ABI.into(),
            artifact_format: compiler_default::PORTABLE_FORMAT.into(),
        }),
        required_capabilities: vec!["portable-bytecode".into()],
        canonical_options_json: b"{}".to_vec(),
        source_provenance_json: "{}".into(),
        dialect_contracts_json: vec![],
    }).await;
    assert!(duplicate.is_err(), "completed request IDs must not be reusable");

    // Exercise the production synchronous adapter against the same real TCP
    // service, not only the generated protobuf client.
    let remote = compiler_engine::RemoteCompilerEngine::connect(
        format!("http://{address}"),
        compiler_engine::RemoteCompilerLimits::default(),
    ).await.unwrap();
    assert_eq!(remote.negotiated_descriptor().provider_id, compiler_default::DEFAULT_PROVIDER_ID);
    remote.health().await.unwrap();

    // Register the remote implementation through the exact same host registry
    // used for native providers, then compile through its public selection API.
    let mut remote_registry = compiler_engine::CompilerRegistry::new();
    remote_registry.register(Box::new(remote.clone())).unwrap();
    let compile_request = compiler_engine::CompileRequest {
        request_id: "remote-adapter-1".into(),
        module: module(),
        ir_schema: PROGRAM_IR_SCHEMA_VERSION,
        target: compiler_engine::CompilerTarget {
            triple: compiler_default::PORTABLE_TARGET.into(),
            abi: compiler_default::PORTABLE_ABI.into(),
            artifact_format: compiler_default::PORTABLE_FORMAT.into(),
        },
        dialects: vec![],
        required_capabilities: ["portable-bytecode".into()].into_iter().collect(),
        options: Default::default(),
    };
    let response = tokio::task::spawn_blocking(move || {
        remote_registry.compile(compiler_default::DEFAULT_PROVIDER_ID, &compile_request)
    }).await.unwrap().unwrap();
    assert_eq!(response.request_id, "remote-adapter-1");
    assert_eq!(response.provider_id, compiler_default::DEFAULT_PROVIDER_ID);
    assert_eq!(response.artifacts.len(), 1);
    assert!(response.artifacts[0].validate_digest());

    // Provider-side preflight failures remain structured diagnostics across
    // the remote adapter rather than becoming opaque transport errors.
    let remote_for_rejection = remote.clone();
    let rejected_request = compiler_engine::CompileRequest {
        request_id: "remote-rejected-1".into(),
        module: module(),
        ir_schema: PROGRAM_IR_SCHEMA_VERSION,
        target: compiler_engine::CompilerTarget {
            triple: "unsupported-target".into(),
            abi: "unknown".into(),
            artifact_format: "unknown".into(),
        },
        dialects: vec![],
        required_capabilities: Default::default(),
        options: Default::default(),
    };
    let rejected = tokio::task::spawn_blocking(move || {
        compiler_engine::CompilerEngine::compile(&remote_for_rejection, &rejected_request)
    }).await.unwrap().unwrap();
    assert!(rejected.artifacts.is_empty());
    assert!(rejected.diagnostics.iter().any(|diagnostic|
        diagnostic.severity == compiler_engine::DiagnosticSeverity::Error
            && diagnostic.code == "BCEP_TARGET_UNSUPPORTED"));

    let _ = shutdown_tx.send(());
    server.await.unwrap();
}


struct CancellationProvider;

impl compiler_engine::CompilerEngine for CancellationProvider {
    fn descriptor(&self) -> compiler_engine::CompilerEngineDescriptor {
        use std::collections::{BTreeMap, BTreeSet};
        compiler_engine::CompilerEngineDescriptor {
            provider_id: "test.cancellable".into(),
            provider_version: "1.0.0".into(),
            protocol: compiler_engine::ProtocolVersion::default(),
            supported_ir_schemas: [PROGRAM_IR_SCHEMA_VERSION].into_iter().collect(),
            targets: vec![compiler_engine::CompilerTarget {
                triple: "bro-portable".into(),
                abi: "bro-vm-v1".into(),
                artifact_format: "bro-bytecode-v1".into(),
            }],
            supported_dialects: BTreeMap::new(),
            capabilities: BTreeSet::new(),
        }
    }

    fn compile(
        &self,
        _request: &compiler_engine::CompileRequest,
    ) -> Result<compiler_engine::CompileResponse, compiler_engine::CompilerHostError> {
        Err(compiler_engine::CompilerHostError::new(
            "TEST_CONTEXT_REQUIRED",
            "the cancellation test provider requires a compile context",
        ))
    }

    fn compile_with_context(
        &self,
        _request: &compiler_engine::CompileRequest,
        context: &compiler_engine::CompileContext,
    ) -> Result<compiler_engine::CompileResponse, compiler_engine::CompilerHostError> {
        while !context.is_cancelled() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        context.check_cancelled()?;
        unreachable!("a cancelled context must return an error")
    }
}

#[tokio::test]
async fn cancel_rpc_signals_the_matching_active_compile_request() {
    let mut registry = compiler_engine::CompilerRegistry::new();
    registry.register(Box::new(CancellationProvider)).unwrap();
    let service = compiler_engine::BcepGrpcService::new(
        Arc::new(registry),
        "test.cancellable",
    ).unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        Server::builder()
            .add_service(CompilerEngineServer::new(service))
            .serve_with_incoming_shutdown(TcpListenerStream::new(listener), async {
                let _ = shutdown_rx.await;
            })
            .await
            .unwrap();
    });

    let channel = Endpoint::from_shared(format!("http://{address}"))
        .unwrap().connect().await.unwrap();
    let mut compile_client = CompilerEngineClient::new(channel.clone());
    let mut cancel_client = CompilerEngineClient::new(channel);

    let compile_task = tokio::spawn(async move {
        compile_client.compile(CompileRequest {
            request_id: "cancel-me".into(),
            verified_program_ir_json: serde_json::to_vec(&module()).unwrap(),
            ir_schema: PROGRAM_IR_SCHEMA_VERSION,
            target: Some(CompilerTarget {
                triple: "bro-portable".into(),
                abi: "bro-vm-v1".into(),
                artifact_format: "bro-bytecode-v1".into(),
            }),
            required_capabilities: vec![],
            canonical_options_json: b"{}".to_vec(),
            source_provenance_json: "{}".into(),
            dialect_contracts_json: vec![],
        }).await.unwrap().into_inner()
    });

    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    let cancelled = cancel_client.cancel(CancelRequest {
        request_id: "cancel-me".into(),
    }).await.unwrap().into_inner();
    assert_eq!(cancelled.status, CancelStatus::CancelAccepted as i32);

    let mut stream = compile_task.await.unwrap();
    let mut cancellation_diagnostic = false;
    let mut terminal_failure = false;
    while let Some(event) = stream.message().await.unwrap() {
        match event.event.expect("compile events must not be empty") {
            compile_event::Event::Diagnostic(diagnostic) => {
                cancellation_diagnostic |= diagnostic.code == "BCEP_COMPILE_CANCELLED";
            }
            compile_event::Event::Finished(finished) => {
                assert!(!finished.success);
                terminal_failure = true;
            }
            _ => {}
        }
    }
    assert!(cancellation_diagnostic, "cancelled compilation must retain its structured cancellation diagnostic");
    assert!(terminal_failure, "cancelled compilation must produce a terminal failure event");

    let unknown = cancel_client.cancel(CancelRequest {
        request_id: "not-active".into(),
    }).await.unwrap().into_inner();
    assert_eq!(unknown.status, CancelStatus::UnknownRequest as i32);

    // Exercise caller-side cancellation through the production remote adapter:
    // the local context must trigger a BCEP Cancel RPC on the remote endpoint.
    let remote = compiler_engine::RemoteCompilerEngine::connect(
        format!("http://{address}"),
        compiler_engine::RemoteCompilerLimits::default(),
    ).await.unwrap();
    let mut remote_registry = compiler_engine::CompilerRegistry::new();
    remote_registry.register(Box::new(remote)).unwrap();
    let context = compiler_engine::CompileContext::new();
    let worker_context = context.clone();
    let remote_request = compiler_engine::CompileRequest {
        request_id: "remote-cancel-me".into(),
        module: module(),
        ir_schema: PROGRAM_IR_SCHEMA_VERSION,
        target: compiler_engine::CompilerTarget {
            triple: "bro-portable".into(),
            abi: "bro-vm-v1".into(),
            artifact_format: "bro-bytecode-v1".into(),
        },
        dialects: vec![],
        required_capabilities: Default::default(),
        options: Default::default(),
    };
    let remote_task = tokio::task::spawn_blocking(move || {
        remote_registry.compile_with_context("test.cancellable", &remote_request, &worker_context)
    });
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    assert!(context.cancel());
    let remote_error = remote_task.await.unwrap().unwrap_err();
    assert_eq!(remote_error.code, "BCEP_REMOTE_COMPILE_CANCELLED");

    let _ = shutdown_tx.send(());
    server.await.unwrap();
}


#[tokio::test]
async fn remote_adapter_enforces_real_mutual_tls_and_server_identity() {
    use rcgen::{
        BasicConstraints, CertificateParams, DistinguishedName, DnType,
        ExtendedKeyUsagePurpose, IsCa, KeyPair,
    };
    use tonic::transport::{Certificate, Identity, ServerTlsConfig};

    // Generate an isolated test CA and distinct server/client identities for
    // every run. No private keys or time-sensitive certificates are committed.
    let ca_key = KeyPair::generate().unwrap();
    let mut ca_params = CertificateParams::default();
    ca_params.distinguished_name = DistinguishedName::new();
    ca_params.distinguished_name.push(DnType::CommonName, "Bro BCEP integration CA");
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca_cert = ca_params.self_signed(&ca_key).unwrap();

    let server_key = KeyPair::generate().unwrap();
    let mut server_params = CertificateParams::new(vec!["compiler.test".into()]).unwrap();
    server_params.distinguished_name.push(DnType::CommonName, "compiler.test");
    server_params.extended_key_usages.push(ExtendedKeyUsagePurpose::ServerAuth);
    let server_cert = server_params.signed_by(&server_key, &ca_cert, &ca_key).unwrap();

    let client_key = KeyPair::generate().unwrap();
    let mut client_params = CertificateParams::default();
    client_params.distinguished_name.push(DnType::CommonName, "bro integration client");
    client_params.extended_key_usages.push(ExtendedKeyUsagePurpose::ClientAuth);
    let client_cert = client_params.signed_by(&client_key, &ca_cert, &ca_key).unwrap();

    let server_tls = ServerTlsConfig::new()
        .identity(Identity::from_pem(server_cert.pem(), server_key.serialize_pem()))
        .client_ca_root(Certificate::from_pem(ca_cert.pem()));

    let registry = Arc::new(compiler_default::registry_with_default().unwrap());
    let service = compiler_engine::BcepGrpcService::new(
        Arc::clone(&registry),
        compiler_default::DEFAULT_PROVIDER_ID,
    ).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        Server::builder()
            .tls_config(server_tls)
            .unwrap()
            .add_service(CompilerEngineServer::new(service))
            .serve_with_incoming_shutdown(TcpListenerStream::new(listener), async {
                let _ = shutdown_rx.await;
            })
            .await
            .unwrap();
    });

    let uri = format!("https://127.0.0.1:{}", address.port());
    let limits = compiler_engine::RemoteCompilerLimits::default();
    let security = compiler_engine::RemoteTransportSecurity {
        allow_insecure_loopback: false,
        provider_trust: compiler_engine::ProviderTrustPolicy {
            allowed_provider_ids: [compiler_default::DEFAULT_PROVIDER_ID.to_owned()]
                .into_iter().collect(),
            ..Default::default()
        },
        tls: compiler_engine::RemoteTlsConfig {
            ca_certificate_pem: Some(ca_cert.pem().into_bytes()),
            server_name: Some("compiler.test".into()),
            client_identity: Some((
                client_cert.pem().into_bytes(),
                client_key.serialize_pem().into_bytes(),
            )),
        },
    };

    // The production adapter must negotiate, health-check, and compile over
    // the mutually authenticated TLS channel.
    let remote = compiler_engine::RemoteCompilerEngine::connect_with_security(
        uri.clone(), limits.clone(), security.clone(),
    ).await.unwrap();
    remote.health().await.unwrap();
    assert_eq!(
        remote.negotiated_descriptor().provider_id,
        compiler_default::DEFAULT_PROVIDER_ID,
    );

    let compile_request = compiler_engine::CompileRequest {
        request_id: "mutual-tls-compile".into(),
        module: module(),
        ir_schema: PROGRAM_IR_SCHEMA_VERSION,
        target: compiler_engine::CompilerTarget {
            triple: compiler_default::PORTABLE_TARGET.into(),
            abi: compiler_default::PORTABLE_ABI.into(),
            artifact_format: compiler_default::PORTABLE_FORMAT.into(),
        },
        dialects: vec![],
        required_capabilities: ["portable-bytecode".into()].into_iter().collect(),
        options: Default::default(),
    };
    let compiled = tokio::task::spawn_blocking(move || {
        compiler_engine::CompilerEngine::compile(&remote, &compile_request)
    }).await.unwrap().unwrap();
    assert_eq!(compiled.artifacts.len(), 1);
    assert!(compiled.artifacts[0].validate_digest());

    // A trusted server certificate is insufficient when the server requires a
    // client identity. This proves that the mTLS client-auth challenge is active.
    let missing_client_identity = compiler_engine::RemoteTransportSecurity {
        tls: compiler_engine::RemoteTlsConfig {
            ca_certificate_pem: Some(ca_cert.pem().into_bytes()),
            server_name: Some("compiler.test".into()),
            client_identity: None,
        },
        ..security.clone()
    };
    assert!(
        compiler_engine::RemoteCompilerEngine::connect_with_security(
            uri.clone(), limits.clone(), missing_client_identity,
        ).await.is_err(),
        "server must reject a client without a trusted certificate",
    );

    // A client certificate cannot compensate for a mismatched server name.
    let wrong_server_name = compiler_engine::RemoteTransportSecurity {
        tls: compiler_engine::RemoteTlsConfig {
            ca_certificate_pem: Some(ca_cert.pem().into_bytes()),
            server_name: Some("attacker.test".into()),
            client_identity: Some((
                client_cert.pem().into_bytes(),
                client_key.serialize_pem().into_bytes(),
            )),
        },
        ..security.clone()
    };
    assert!(
        compiler_engine::RemoteCompilerEngine::connect_with_security(
            uri.clone(), limits.clone(), wrong_server_name,
        ).await.is_err(),
        "client must reject a certificate whose SAN does not match the configured server name",
    );

    // A different trust anchor must not authenticate the provider certificate.
    let wrong_ca_key = KeyPair::generate().unwrap();
    let mut wrong_ca_params = CertificateParams::default();
    wrong_ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let wrong_ca = wrong_ca_params.self_signed(&wrong_ca_key).unwrap();
    let wrong_trust_root = compiler_engine::RemoteTransportSecurity {
        tls: compiler_engine::RemoteTlsConfig {
            ca_certificate_pem: Some(wrong_ca.pem().into_bytes()),
            server_name: Some("compiler.test".into()),
            client_identity: Some((
                client_cert.pem().into_bytes(),
                client_key.serialize_pem().into_bytes(),
            )),
        },
        ..security
    };
    assert!(
        compiler_engine::RemoteCompilerEngine::connect_with_security(
            uri, limits, wrong_trust_root,
        ).await.is_err(),
        "client must reject a server certificate outside its configured trust roots",
    );

    let _ = shutdown_tx.send(());
    server.await.unwrap();
}
