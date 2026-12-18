use crate::support::{
    app_config, mesh_config, mesh_url, start_node, start_peer, wait_for_peers, POLL_STEP,
    PSK_PRIMARY,
};
use kxed::plugins::mesh::{
    AppCtxMesh, MeshPeerConfig, MeshPlugin, DEFAULT_MESH_PATH, MESH_SUBPROTOCOL,
};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use std::time::Instant;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

async fn local_round_trip(app: App, path: &str, cidr: &str) {
    let mut config = mesh_config(PSK_PRIMARY, &[], &[], "local-srv", vec![]);
    config.path = path.to_owned();
    config.allow_ips = vec![cidr.to_owned()];
    let plugin = MeshPlugin::new().with_config(config).with_call_handler(
        "local.echo",
        |_peer, value: String| async move { Ok(value) },
    );
    let server = app
        .without_logging()
        .config(app_config("local_srv", None))
        .plugin(plugin)
        .start()
        .await
        .unwrap();
    let url = format!("ws://{}{path}", server.http_addr());
    let mut request = url.as_str().into_client_request().unwrap();
    request
        .headers_mut()
        .insert("Sec-WebSocket-Protocol", MESH_SUBPROTOCOL.parse().unwrap());
    let (mut socket, response) = tokio_tungstenite::connect_async(request)
        .await
        .unwrap_or_else(|err| panic!("{path} {cidr}: {err}"));
    assert_eq!(
        response.headers()["Sec-WebSocket-Protocol"],
        MESH_SUBPROTOCOL
    );
    socket.close(None).await.unwrap();

    let peer = mesh_config(
        PSK_PRIMARY,
        &[],
        &[],
        "local-cli",
        vec![("local_srv", vec![url])],
    );
    let client = start_peer("local_cli", MeshPlugin::new().with_config(peer)).await;
    wait_for_peers(client.app(), "local_srv", 1).await;
    let value = format!("{path} {cidr}");
    let reply: String = client
        .app()
        .mesh()
        .peer("local_srv")
        .call("local.echo", &value)
        .await
        .unwrap();
    assert_eq!(reply, value);
    client.shutdown().await;
    server.shutdown().await.unwrap();
}

#[cfg(feature = "security")]
#[kxed::tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_mesh_round_trips_on_each_configured_websocket_path() {
    for version in 1..=4 {
        let app = App::new().plugin(kxed::plugins::security::SecurityPlugin::new());
        local_round_trip(app, &format!("/_mesh/v{version}"), "127.0.0.1/32").await;
    }
}

#[kxed::tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_mesh_round_trips_with_equivalent_loopback_networks() {
    for bits in [8, 24, 31, 32] {
        let v4 = format!("127.0.0.1/{bits}");
        let mapped = format!("::ffff:127.0.0.1/{}", bits + 96);
        for cidr in [v4, mapped] {
            local_round_trip(App::new(), DEFAULT_MESH_PATH, &cidr).await;
        }
    }
}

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
