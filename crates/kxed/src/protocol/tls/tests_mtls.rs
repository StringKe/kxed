use super::handshake::provider;
use super::TlsAcceptors;
use crate::runtime::{RuntimeConfig, TlsKeyExchangePolicy};
use kxed_core::ConfigLoader;
use rcgen::{
    BasicConstraints, CertificateParams, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose,
};
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::{PrivateKeyDer, ServerName};
use rustls::{ClientConfig, RootCertStore};
use std::sync::Arc;
use std::time::Duration;
use tokio_rustls::TlsConnector;

#[tokio::test]
async fn mtls_client_ca_rejects_anonymous_clients_and_accepts_ca_signed_clients() {
    let dir = tempfile::tempdir().expect("tempdir");

    let ca_key = KeyPair::generate().expect("ca key");
    let mut ca_params = CertificateParams::new(Vec::new()).expect("ca params");
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let ca_cert = ca_params.self_signed(&ca_key).expect("ca cert");
    let ca_issuer = Issuer::from_params(&ca_params, &ca_key);

    let server_cert =
        rcgen::generate_simple_self_signed(vec!["localhost".into()]).expect("server cert");

    let client_key = KeyPair::generate().expect("client key");
    let mut client_params = CertificateParams::new(vec!["cdn-origin.example".into()]).unwrap();
    client_params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    client_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
    let client_cert = client_params
        .signed_by(&client_key, &ca_issuer)
        .expect("client cert");

    let server_crt_path = dir.path().join("server.crt");
    let server_key_path = dir.path().join("server.key");
    let ca_crt_path = dir.path().join("ca.crt");
    std::fs::write(&server_crt_path, server_cert.cert.pem()).unwrap();
    std::fs::write(&server_key_path, server_cert.signing_key.serialize_pem()).unwrap();
    std::fs::write(&ca_crt_path, ca_cert.pem()).unwrap();

    std::fs::create_dir_all(dir.path().join("config")).unwrap();
    std::fs::write(
        dir.path().join("config/server.toml"),
        format!(
            "[tls]\nenabled = true\ncert_path = {:?}\nkey_path = {:?}\nclient_ca_path = {:?}\n",
            server_crt_path.display().to_string(),
            server_key_path.display().to_string(),
            ca_crt_path.display().to_string(),
        ),
    )
    .unwrap();
    let repo = ConfigLoader::testing()
        .root(dir.path())
        .read_files(true)
        .load()
        .expect("load repo");
    let cfg = RuntimeConfig::from_repository(repo)
        .expect("valid mtls config")
        .into_parts();
    let acceptors = TlsAcceptors::load(cfg.server.serve.tls.as_ref(), false).expect("load");
    let handshake = acceptors.http.expect("http handshake");

    let mut server_roots = RootCertStore::empty();
    server_roots.add(server_cert.cert.der().clone()).unwrap();
    let crypto = Arc::new(provider(TlsKeyExchangePolicy::Classic).expect("provider"));

    let anon_cfg = ClientConfig::builder_with_provider(crypto.clone())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(server_roots.clone())
        .with_no_client_auth();
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let server_name = ServerName::try_from("localhost").unwrap();
    let (server_res, client_res) = tokio::join!(
        handshake.accept(server_io, Duration::from_secs(5)),
        TlsConnector::from(Arc::new(anon_cfg)).connect(server_name.clone(), client_io),
    );
    assert!(server_res.is_none(), "client without cert must be rejected");
    assert!(client_res.is_err() || server_res.is_none());

    let client_key_der = PrivateKeyDer::from_pem_slice(client_key.serialize_pem().as_bytes())
        .expect("client key der");
    let authed_cfg = ClientConfig::builder_with_provider(crypto)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(server_roots)
        .with_client_auth_cert(vec![client_cert.der().clone()], client_key_der)
        .expect("client auth cfg");
    let (client_io, server_io) = tokio::io::duplex(64 * 1024);
    let (server_res, client_res) = tokio::join!(
        handshake.accept(server_io, Duration::from_secs(5)),
        TlsConnector::from(Arc::new(authed_cfg)).connect(server_name, client_io),
    );
    assert!(server_res.is_some(), "CA-signed client must succeed");
    assert!(
        client_res.is_ok(),
        "client handshake must succeed: {:?}",
        client_res.err()
    );
}
