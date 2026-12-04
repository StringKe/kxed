#[cfg(any(feature = "tls", feature = "tls-ring"))]
use crate::support::app_config;
use crate::support::{
    mesh_config, mesh_url, start_node, start_peer, wait_for_peers, POLL_STEP, PSK_PRIMARY,
};
use kxed::plugins::mesh::{AppCtxMesh, MeshPeerConfig, MeshPlugin};
#[cfg(any(feature = "tls", feature = "tls-ring"))]
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use std::time::Instant;

#[kxed::tokio::test(flavor = "multi_thread")]
async fn multi_connection_pool_and_heartbeat_rtt_round_trips() {
    let srv_cfg = mesh_config(PSK_PRIMARY, &[], &[], "pool-srv-1", vec![]);
    let srv_plugin = MeshPlugin::new()
        .with_config(srv_cfg)
        .with_call_handler("pool.echo", |_caller, msg: String| async move {
            Ok(format!("pool:{msg}"))
        });
    let server = start_node("pool_srv", None, srv_plugin).await;

    let mut cli_cfg = mesh_config(PSK_PRIMARY, &[], &[], "pool-cli-1", vec![]);
    cli_cfg.peers.insert(
        "pool_srv".to_owned(),
        MeshPeerConfig::new(vec![mesh_url(server.http_addr())]).with_connections(2),
    );
    let client = start_peer("pool_cli", MeshPlugin::new().with_config(cli_cfg)).await;
    wait_for_peers(client.app(), "pool_srv", 2).await;
    assert_eq!(client.app().mesh().peers().len(), 2);

    let deadline = Instant::now() + EVENT_LIMIT;
    loop {
        if client
            .app()
            .mesh()
            .peers()
            .iter()
            .any(|p| p.rtt_ms.is_some())
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "expected heartbeat Pong to populate rtt_ms"
        );
        tokio::time::sleep(POLL_STEP).await;
    }

    for i in 0..4 {
        let reply: String = client
            .app()
            .mesh()
            .peer("pool_srv")
            .call("pool.echo", &format!("req-{i}"))
            .await
            .expect("pooled rpc");
        assert_eq!(reply, format!("pool:req-{i}"));
    }

    let _ = client.shutdown().await;
    let _ = server.shutdown().await;
}

#[cfg(any(feature = "tls", feature = "tls-ring"))]
#[kxed::tokio::test(flavor = "multi_thread")]
async fn wss_private_ca_with_multi_connection_pool_round_trips() {
    let generated =
        rcgen::generate_simple_self_signed(vec!["localhost".to_owned(), "127.0.0.1".to_owned()])
            .expect("generate self-signed cert");
    let cert_pem = generated.cert.pem();
    let key_pem = generated.signing_key.serialize_pem();

    let dir = tempfile::tempdir().expect("tempdir");
    let cert_path = dir.path().join("mesh.crt");
    let key_path = dir.path().join("mesh.key");
    std::fs::write(&cert_path, &cert_pem).expect("write cert");
    std::fs::write(&key_path, &key_pem).expect("write key");

    let mut srv_cfg = mesh_config(PSK_PRIMARY, &[], &[], "wss-srv-1", vec![]);
    srv_cfg.require_tls = true;
    srv_cfg.e2e_encryption = true;
    srv_cfg.allow_ips = vec!["127.0.0.0/8".to_owned(), "::1".to_owned()];

    let loader = app_config("wss_srv", None)
        .with_override("server.tls.enabled", "true")
        .expect("tls enabled")
        .with_override("server.tls.cert_path", cert_path.to_str().unwrap())
        .expect("cert path")
        .with_override("server.tls.key_path", key_path.to_str().unwrap())
        .expect("key path");

    let srv_plugin = MeshPlugin::new()
        .with_config(srv_cfg)
        .with_call_handler("secure.echo", |_caller, msg: String| async move {
            Ok(format!("wss:{msg}"))
        });
    let server = App::new()
        .without_logging()
        .config(loader)
        .plugin(srv_plugin)
        .start()
        .await
        .expect("start wss mesh server");

    let wss_url = format!("wss://{}/_mesh/v1", server.http_addr());
    let mut cli_cfg = mesh_config(PSK_PRIMARY, &[], &[], "wss-cli-1", vec![]);
    cli_cfg.require_tls = true;
    cli_cfg.e2e_encryption = true;
    cli_cfg.tls_ca_pem = Some(cert_pem);
    cli_cfg.peers.insert(
        "wss_srv".to_owned(),
        MeshPeerConfig::new(vec![wss_url]).with_connections(2),
    );

    let client = start_peer("wss_cli", MeshPlugin::new().with_config(cli_cfg)).await;
    wait_for_peers(client.app(), "wss_srv", 2).await;
    assert_eq!(client.app().mesh().peers().len(), 2);

    for i in 0..4 {
        let reply: String = client
            .app()
            .mesh()
            .peer("wss_srv")
            .call("secure.echo", &format!("ping-{i}"))
            .await
            .expect("wss rpc");
        assert_eq!(reply, format!("wss:ping-{i}"));
    }

    let _ = client.shutdown().await;
    let _ = server.shutdown().await;
}
