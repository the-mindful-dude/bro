//! Explicit transport trust policy for remote BCEP providers.
//!
//! Remote endpoints require HTTPS with certificate verification. Plain HTTP is
//! restricted to loopback and can be disabled by the embedding host. Custom CA
//! roots and optional mutual-TLS client identity are supported without a
//! certificate-verification bypass.

use std::net::IpAddr;
use tonic::transport::{Certificate, ClientTlsConfig, Endpoint, Identity};
use crate::CompilerHostError;

/// TLS material for a remote BCEP endpoint. Private key bytes are never exposed
/// through Debug output; callers should load them from a secret store or file.
#[derive(Clone, Default)]
pub struct RemoteTlsConfig {
    /// Additional PEM-encoded trust anchor(s) for the provider certificate.
    pub ca_certificate_pem: Option<Vec<u8>>,
    /// Optional DNS name used for certificate hostname verification.
    pub server_name: Option<String>,
    /// Optional PEM certificate-chain and private-key pair for mutual TLS.
    pub client_identity: Option<(Vec<u8>, Vec<u8>)>,
}

impl std::fmt::Debug for RemoteTlsConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("RemoteTlsConfig")
            .field("ca_certificate_configured", &self.ca_certificate_pem.is_some())
            .field("server_name", &self.server_name)
            .field("client_identity_configured", &self.client_identity.is_some())
            .finish()
    }
}

/// Transport policy applied before a remote provider can be negotiated.
#[derive(Clone)]
pub struct RemoteTransportSecurity {
    /// Permit plaintext HTTP only when the URI host is loopback.
    pub allow_insecure_loopback: bool,
    /// TLS trust roots, hostname override, and optional client identity.
    pub tls: RemoteTlsConfig,
}

impl std::fmt::Debug for RemoteTransportSecurity {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("RemoteTransportSecurity")
            .field("allow_insecure_loopback", &self.allow_insecure_loopback)
            .field("tls", &self.tls)
            .finish()
    }
}

impl Default for RemoteTransportSecurity {
    fn default() -> Self {
        Self { allow_insecure_loopback: true, tls: RemoteTlsConfig::default() }
    }
}

impl RemoteTransportSecurity {
    pub(crate) fn configure_endpoint(
        &self,
        uri: &str,
        endpoint: Endpoint,
    ) -> Result<Endpoint, CompilerHostError> {
        let parsed = uri.parse::<http::Uri>().map_err(|error| {
            CompilerHostError::new("BCEP_REMOTE_ENDPOINT_INVALID", error.to_string())
        })?;
        let host = parsed.host().ok_or_else(|| {
            CompilerHostError::new("BCEP_REMOTE_ENDPOINT_INVALID", "provider URI must contain a host")
        })?;
        match parsed.scheme_str() {
            Some("https") => {
                if self.tls.ca_certificate_pem.as_ref().is_some_and(Vec::is_empty) {
                    return Err(CompilerHostError::new("BCEP_REMOTE_TLS_CONFIG_INVALID", "custom CA certificate cannot be empty"));
                }
                if self.tls.server_name.as_ref().is_some_and(|name| name.trim().is_empty()) {
                    return Err(CompilerHostError::new("BCEP_REMOTE_TLS_CONFIG_INVALID", "TLS server name cannot be empty"));
                }
                if self.tls.client_identity.as_ref().is_some_and(|(cert, key)| cert.is_empty() || key.is_empty()) {
                    return Err(CompilerHostError::new("BCEP_REMOTE_TLS_CONFIG_INVALID", "mutual-TLS certificate and private key must both be non-empty"));
                }
                let mut tls = ClientTlsConfig::new().with_native_roots();
                if let Some(ca) = &self.tls.ca_certificate_pem {
                    tls = tls.ca_certificate(Certificate::from_pem(ca.clone()));
                }
                if let Some(name) = &self.tls.server_name {
                    tls = tls.domain_name(name.clone());
                }
                if let Some((certificate, private_key)) = &self.tls.client_identity {
                    tls = tls.identity(Identity::from_pem(certificate.clone(), private_key.clone()));
                }
                endpoint.tls_config(tls).map_err(|error| {
                    CompilerHostError::new("BCEP_REMOTE_TLS_CONFIG_INVALID", error.to_string())
                })
            }
            Some("http") => {
                let ip_host = host.strip_prefix('[').and_then(|value| value.strip_suffix(']')).unwrap_or(host);
                let is_loopback = host.eq_ignore_ascii_case("localhost")
                    || ip_host.parse::<IpAddr>().is_ok_and(|address| address.is_loopback());
                if !is_loopback || !self.allow_insecure_loopback {
                    return Err(CompilerHostError::new(
                        "BCEP_REMOTE_TRANSPORT_INSECURE",
                        "plaintext BCEP transport is permitted only for explicitly allowed loopback endpoints; use HTTPS for remote providers",
                    ));
                }
                Ok(endpoint)
            }
            _ => Err(CompilerHostError::new(
                "BCEP_REMOTE_TRANSPORT_SCHEME",
                "BCEP provider endpoints must use https; http is allowed only for loopback development",
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endpoint(uri: &str) -> Endpoint {
        Endpoint::from_shared(uri.to_owned()).unwrap()
    }

    fn error_code(result: Result<Endpoint, CompilerHostError>) -> String {
        match result {
            Err(error) => error.code,
            Ok(_) => panic!("expected endpoint trust policy to reject the URI"),
        }
    }

    #[test]
    fn plaintext_transport_is_limited_to_loopback() {
        let policy = RemoteTransportSecurity::default();
        assert!(policy.configure_endpoint("http://127.0.0.1:50051", endpoint("http://127.0.0.1:50051")).is_ok());
        assert!(policy.configure_endpoint("http://[::1]:50051", endpoint("http://[::1]:50051")).is_ok());
        assert_eq!(error_code(policy.configure_endpoint("http://203.0.113.8:50051", endpoint("http://203.0.113.8:50051"))), "BCEP_REMOTE_TRANSPORT_INSECURE");
    }

    #[test]
    fn loopback_plaintext_can_be_disabled() {
        let policy = RemoteTransportSecurity { allow_insecure_loopback: false, ..RemoteTransportSecurity::default() };
        assert_eq!(error_code(policy.configure_endpoint("http://localhost:50051", endpoint("http://localhost:50051"))), "BCEP_REMOTE_TRANSPORT_INSECURE");
    }

    #[test]
    fn https_requires_tls_configuration_and_accepts_custom_trust_material() {
        let policy = RemoteTransportSecurity::default();
        assert!(policy.configure_endpoint("https://compiler.example:50051", endpoint("https://compiler.example:50051")).is_ok());
        let policy = RemoteTransportSecurity {
            tls: RemoteTlsConfig {
                ca_certificate_pem: Some(b"not-empty-test-fixture".to_vec()),
                server_name: Some("compiler.example".into()),
                client_identity: Some((b"client-cert".to_vec(), b"client-key".to_vec())),
            },
            ..RemoteTransportSecurity::default()
        };
        assert!(policy.configure_endpoint("https://compiler.example:50051", endpoint("https://compiler.example:50051")).is_ok());
    }

    #[test]
    fn debug_output_never_exposes_client_private_key_material() {
        let policy = RemoteTransportSecurity {
            tls: RemoteTlsConfig {
                client_identity: Some((b"client-certificate".to_vec(), b"private-key-secret".to_vec())),
                ..RemoteTlsConfig::default()
            },
            ..RemoteTransportSecurity::default()
        };
        let rendered = format!("{policy:?}");
        assert!(!rendered.contains("private-key-secret"));
        assert!(rendered.contains("client_identity_configured: true"));
    }

    #[test]
    fn invalid_tls_material_is_rejected_before_connection() {
        let policy = RemoteTransportSecurity {
            tls: RemoteTlsConfig { ca_certificate_pem: Some(Vec::new()), ..RemoteTlsConfig::default() },
            ..RemoteTransportSecurity::default()
        };
        assert_eq!(error_code(policy.configure_endpoint("https://compiler.example:50051", endpoint("https://compiler.example:50051"))), "BCEP_REMOTE_TLS_CONFIG_INVALID");
        assert_eq!(error_code(policy.configure_endpoint("ftp://compiler.example:50051", endpoint("http://compiler.example:50051"))), "BCEP_REMOTE_TRANSPORT_SCHEME");
    }
}
