//! Explicit transport trust policy for remote BCEP providers.
//!
//! Remote endpoints require HTTPS with certificate verification. Plain HTTP is
//! restricted to loopback and can be disabled by the embedding host. Custom CA
//! roots and optional mutual-TLS client identity are supported without a
//! certificate-verification bypass.

use std::{collections::{BTreeMap, BTreeSet}, net::IpAddr};
use sha2::{Digest, Sha256};
use tonic::transport::{Certificate, ClientTlsConfig, Endpoint, Identity};
use crate::{CompilerEngineDescriptor, CompilerHostError};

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

/// Identity and immutable descriptor pins for approved compiler providers.
#[derive(Debug, Clone, Default)]
pub struct ProviderTrustPolicy {
    /// Provider IDs explicitly authorized for non-loopback endpoints.
    pub allowed_provider_ids: BTreeSet<String>,
    /// Optional exact provider-version pins, keyed by provider ID.
    pub pinned_provider_versions: BTreeMap<String, String>,
    /// Optional SHA-256 pins of the canonical serialized negotiated descriptor.
    pub pinned_descriptor_sha256: BTreeMap<String, String>,
}

/// Transport policy applied before a remote provider can be negotiated.
#[derive(Clone)]
pub struct RemoteTransportSecurity {
    /// Provider identity and descriptor authorization rules.
    pub provider_trust: ProviderTrustPolicy,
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
            .field("provider_trust", &self.provider_trust)
            .finish()
    }
}

impl Default for RemoteTransportSecurity {
    fn default() -> Self {
        Self { allow_insecure_loopback: true, tls: RemoteTlsConfig::default(), provider_trust: ProviderTrustPolicy::default() }
    }
}

impl RemoteTransportSecurity {
    /// Rejects provider identities that are not authorized for the selected endpoint.
    pub(crate) fn validate_provider(
        &self,
        uri: &str,
        descriptor: &CompilerEngineDescriptor,
    ) -> Result<(), CompilerHostError> {
        let parsed = uri.parse::<http::Uri>().map_err(|error| {
            CompilerHostError::new("BCEP_REMOTE_ENDPOINT_INVALID", error.to_string())
        })?;
        let host = parsed.host().ok_or_else(|| {
            CompilerHostError::new("BCEP_REMOTE_ENDPOINT_INVALID", "provider URI must contain a host")
        })?;
        let ip_host = host.strip_prefix('[').and_then(|value| value.strip_suffix(']')).unwrap_or(host);
        let loopback = host.eq_ignore_ascii_case("localhost")
            || ip_host.parse::<IpAddr>().is_ok_and(|address| address.is_loopback());

        if !loopback && !self.provider_trust.allowed_provider_ids.contains(&descriptor.provider_id) {
            return Err(CompilerHostError::new(
                "BCEP_PROVIDER_UNTRUSTED",
                format!("provider '{}' is not present in the remote provider trust allowlist", descriptor.provider_id),
            ));
        }
        if let Some(expected) = self.provider_trust.pinned_provider_versions.get(&descriptor.provider_id) {
            if expected != &descriptor.provider_version {
                return Err(CompilerHostError::new(
                    "BCEP_PROVIDER_VERSION_UNTRUSTED",
                    format!("provider '{}' reports version '{}', but trusted policy pins '{}'", descriptor.provider_id, descriptor.provider_version, expected),
                ));
            }
        }
        if let Some(expected) = self.provider_trust.pinned_descriptor_sha256.get(&descriptor.provider_id) {
            if expected.len() != 64 || !expected.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err(CompilerHostError::new(
                    "BCEP_PROVIDER_PIN_INVALID",
                    format!("descriptor digest pin for provider '{}' must be 64 hexadecimal characters", descriptor.provider_id),
                ));
            }
            let bytes = serde_json::to_vec(descriptor).map_err(|error| {
                CompilerHostError::new("BCEP_PROVIDER_DESCRIPTOR_DIGEST_FAILED", error.to_string())
            })?;
            let actual = format!("{:x}", Sha256::digest(bytes));
            if !actual.eq_ignore_ascii_case(expected) {
                return Err(CompilerHostError::new(
                    "BCEP_PROVIDER_DESCRIPTOR_UNTRUSTED",
                    format!("provider '{}' descriptor does not match its trusted SHA-256 pin", descriptor.provider_id),
                ));
            }
        }
        Ok(())
    }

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

    const TEST_CA_CERTIFICATE: &str = r#"-----BEGIN CERTIFICATE-----
MIIDFzCCAf+gAwIBAgIUWGt6f8qjfRqAKdMKpDA/0PK0BKUwDQYJKoZIhvcNAQEL
BQAwGzEZMBcGA1UEAwwQY29tcGlsZXIuZXhhbXBsZTAeFw0yNjEyMzExNzIzNTVa
Fw0yNzAxMDIxNzIzNTVaMBsxGTAXBgNVBAMMEGNvbXBpbGVyLmV4YW1wbGUwggEi
MA0GCSqGSIb3DQEBAQUAA4IBDwAwggEKAoIBAQDNvLOo79ENk3hRKnTMQNd6+ap0
nkdNL9/CSpAn/jjOdlL0Ib1grmUMXpccK2b3qvJjxABvmjj3//uMmDXvPLdLvTxe
pj6ON9r68vvIL1N7D2Xmed2mD+PWqQi18LHAtss0Dz7ukoyF0U1saRoufvosnnf7
x0xjcvF6fkp/PT1mT1KqpS/4sDPETXvwtwImetxOiUIkZVVXSgOJlwsQsKRbpLqu
xkFUSVeFKkBmRN0KwAjz/EKpYHKRgaHieqwKSA3aO3431ig3W4ISHcAQJS5mEujP
EazEr8Zgcb8DRrF9Nu6CntSmASU6VgeyJIZE4MqE1hT53/6VSlID/mqvyaqFAgMB
AAGjUzBRMB0GA1UdDgQWBBQ2hg/GSpozNM8r4AE6/Ix7n3pSdTAfBgNVHSMEGDAW
gBQ2hg/GSpozNM8r4AE6/Ix7n3pSdTAPBgNVHRMBAf8EBTADAQH/MA0GCSqGSIb3
DQEBCwUAA4IBAQABfuGwFnhAWffoc7kvroBK6rofCEk3h1IfsWK3tQSaq92xli2U
DcFEDZ75WZN/Kv15frVjB231937mkjWY04O7crzr8aSlXLjItu9D1eKB4od4wZCt
S0CECueVxOHLmEbuBWscOPu9KOWHYOzPzgMg1pva6Y9brDM8SVdQtajf0F7JgbQs
oG7Af8NAoXYzjAZjzjRPVuQqin9HjXG2M9DOAE2EPZ/72LuVGo4wy96zQRKZPcOA
fyStAGP9f7+VbdX44SFcYn+TMjSUeDfy07i30XoXsNpG/+moSWF337sT9AeIh9gV
oJwcwYHnOfNDY8t3RU6a816FS2rLoXgy+fwm
-----END CERTIFICATE-----"#;

    #[test]
    fn https_requires_tls_configuration_and_accepts_custom_trust_material() {
        let policy = RemoteTransportSecurity::default();
        assert!(policy.configure_endpoint("https://compiler.example:50051", endpoint("https://compiler.example:50051")).is_ok());
        let policy = RemoteTransportSecurity {
            tls: RemoteTlsConfig {
                ca_certificate_pem: Some(TEST_CA_CERTIFICATE.as_bytes().to_vec()),
                server_name: Some("compiler.example".into()),
                client_identity: None,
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

    fn sample_descriptor() -> CompilerEngineDescriptor {
        use crate::{CompilerTarget, ProtocolVersion};
        CompilerEngineDescriptor {
            provider_id: "trusted.compiler".into(),
            provider_version: "1.2.3".into(),
            protocol: ProtocolVersion::default(),
            supported_ir_schemas: [1].into_iter().collect(),
            targets: vec![CompilerTarget {
                triple: "bro-portable".into(),
                abi: "bro-vm-v1".into(),
                artifact_format: "bro-bytecode-v1".into(),
            }],
            supported_dialects: BTreeMap::new(),
            capabilities: BTreeSet::new(),
        }
    }

    #[test]
    fn remote_provider_requires_an_explicit_identity_allowlist() {
        let policy = RemoteTransportSecurity::default();
        let descriptor = sample_descriptor();
        assert_eq!(
            policy.validate_provider("https://compiler.example:50051", &descriptor).unwrap_err().code,
            "BCEP_PROVIDER_UNTRUSTED"
        );
        let mut policy = policy;
        policy.provider_trust.allowed_provider_ids.insert("trusted.compiler".into());
        assert!(policy.validate_provider("https://compiler.example:50051", &descriptor).is_ok());
        assert!(policy.validate_provider("http://127.0.0.1:50051", &descriptor).is_ok());
    }

    #[test]
    fn provider_version_and_descriptor_digest_pins_are_enforced() {
        let mut policy = RemoteTransportSecurity::default();
        policy.provider_trust.allowed_provider_ids.insert("trusted.compiler".into());
        policy.provider_trust.pinned_provider_versions.insert("trusted.compiler".into(), "1.2.4".into());
        let descriptor = sample_descriptor();
        assert_eq!(
            policy.validate_provider("https://compiler.example:50051", &descriptor).unwrap_err().code,
            "BCEP_PROVIDER_VERSION_UNTRUSTED"
        );

        policy.provider_trust.pinned_provider_versions.insert("trusted.compiler".into(), "1.2.3".into());
        policy.provider_trust.pinned_descriptor_sha256.insert("trusted.compiler".into(), "0".repeat(64));
        assert_eq!(
            policy.validate_provider("https://compiler.example:50051", &descriptor).unwrap_err().code,
            "BCEP_PROVIDER_DESCRIPTOR_UNTRUSTED"
        );
        let digest = format!("{:x}", Sha256::digest(serde_json::to_vec(&descriptor).unwrap()));
        policy.provider_trust.pinned_descriptor_sha256.insert("trusted.compiler".into(), digest);
        assert!(policy.validate_provider("https://compiler.example:50051", &descriptor).is_ok());

        policy.provider_trust.pinned_descriptor_sha256.insert("trusted.compiler".into(), "not-a-digest".into());
        assert_eq!(
            policy.validate_provider("https://compiler.example:50051", &descriptor).unwrap_err().code,
            "BCEP_PROVIDER_PIN_INVALID"
        );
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
