use crate::mesh::config::MeshTlsConfig;
use crate::mesh::error::MeshError;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName};
use rustls::{ClientConfig, ServerConfig};
use std::net::IpAddr;
use std::sync::Arc;

/// 校验自定义根证书 PEM 文本至少包含一张合法 X.509 证书。
pub(crate) fn validate_tls_ca_pem(ca_pem: &str) -> Result<(), String> {
    kxed_runtime::tls_client::parse_ca_certs(ca_pem).map(|_| ())
}

/// 构造统一 TLS 客户端配置（合并系统根证书、`webpki-roots` 与可选自定义 CA PEM）。
pub(crate) fn build_tls_client_config(
    ca_pem: Option<&str>,
) -> Result<Arc<ClientConfig>, MeshError> {
    kxed_runtime::tls_client::build_client_config(ca_pem)
        .map(Arc::new)
        .map_err(|message| MeshError::Config { message })
}

/// 读取并校验 `mesh.tls` 证书链与私钥 PEM，构造独立私网 Mesh 监听器的服务端 `rustls::ServerConfig`。
pub(crate) fn build_tls_server_config(tls: &MeshTlsConfig) -> Result<Arc<ServerConfig>, MeshError> {
    let cert_path = tls
        .cert_path
        .as_deref()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| MeshError::Config {
            message: "mesh.tls.cert_path is required when mesh.tls.enabled is true".to_owned(),
        })?;
    let key_path = tls
        .key_path
        .as_deref()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| MeshError::Config {
            message: "mesh.tls.key_path is required when mesh.tls.enabled is true".to_owned(),
        })?;

    let cert_bytes = std::fs::read(cert_path).map_err(|err| MeshError::Config {
        message: format!(
            "mesh.tls.cert_path {} cannot be read: {}",
            cert_path.display(),
            err.kind()
        ),
    })?;
    let key_bytes = std::fs::read(key_path).map_err(|err| MeshError::Config {
        message: format!(
            "mesh.tls.key_path {} cannot be read: {}",
            key_path.display(),
            err.kind()
        ),
    })?;

    let certs = CertificateDer::pem_slice_iter(&cert_bytes)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| MeshError::Config {
            message: format!(
                "mesh.tls.cert_path {} is not a valid PEM certificate chain",
                cert_path.display()
            ),
        })?;
    if certs.is_empty() {
        return Err(MeshError::Config {
            message: format!(
                "mesh.tls.cert_path {} contains no X.509 certificates",
                cert_path.display()
            ),
        });
    }

    let private_key = PrivateKeyDer::from_pem_slice(&key_bytes).map_err(|_| MeshError::Config {
        message: format!(
            "mesh.tls.key_path {} is not a valid PEM private key",
            key_path.display()
        ),
    })?;

    let provider = kxed_runtime::tls_client::default_crypto_provider();
    let mut config = ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|err| MeshError::Config {
            message: format!("mesh.tls server setup failed: {err}"),
        })?
        .with_no_client_auth()
        .with_single_cert(certs, private_key)
        .map_err(|_| MeshError::Config {
            message: format!(
                "mesh.tls.key_path {} does not match mesh.tls.cert_path {}",
                key_path.display(),
                cert_path.display()
            ),
        })?;
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

pub(super) fn parse_server_name(host: &str) -> Result<ServerName<'static>, MeshError> {
    let stripped = kxed_utils::net::strip_ipv6_brackets(host);
    if let Ok(ip) = stripped.parse::<IpAddr>() {
        return Ok(ServerName::from(ip));
    }
    ServerName::try_from(stripped.to_owned()).map_err(|_| MeshError::Config {
        message: format!("invalid mesh TLS server name `{host}`"),
    })
}
