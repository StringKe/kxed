use crate::support::{
    mesh_config, mesh_url, start_node, start_peer, wait_for_peers, PSK_PRIMARY,
    REJECT_OBSERVE_WINDOW,
};
use futures_util::StreamExt;
use kxed::plugins::mesh::{AppCtxMesh, MeshPlugin};
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::HeaderValue;

const HANDSHAKE_TIMEOUT_WINDOW: Duration = Duration::from_millis(150);
const MISMATCH_CALL_TIMEOUT: Duration = Duration::from_secs(2);

#[kxed::tokio::test(flavor = "multi_thread")]
async fn e2e_encrypted_compressed_rpc_notify_stream_and_plaintext_mismatch_rejection() {
    let notify_hits = Arc::new(AtomicUsize::new(0));
    let notify_counter = Arc::clone(&notify_hits);

    let mut srv_cfg = mesh_config(PSK_PRIMARY, &[], &[], "e2e-srv-1", vec![]);
    srv_cfg.e2e_encryption = true;
    srv_cfg.compression_threshold_bytes = 128;

    let srv_plugin = MeshPlugin::new()
        .with_config(srv_cfg)
        .with_call_handler("echo.big", |_caller, text: String| async move {
            Ok(format!("enc:{}:{}", text.len(), &text[..8]))
        })
        .with_notify_handler("events.ping", move |_caller, _msg: String| {
            let counter = Arc::clone(&notify_counter);
            async move {
                counter.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        })
        .with_stream_handler(
            "stream.upper",
            |_caller, _init: String, mut stream| async move {
                while let Some(item) = stream.recv::<String>().await.map_err(AppErr::from)? {
                    stream
                        .send(&item.to_uppercase())
                        .await
                        .map_err(AppErr::from)?;
                }
                stream.close().map_err(AppErr::from)?;
                Ok(())
            },
        );
    let server = start_node("e2e_srv", None, srv_plugin).await;
    let url = mesh_url(server.http_addr());

    let mut cli_cfg = mesh_config(
        PSK_PRIMARY,
        &[],
        &[],
        "e2e-cli-1",
        vec![("e2e_srv", vec![url.clone()])],
    );
    cli_cfg.e2e_encryption = true;
    cli_cfg.compression_threshold_bytes = 128;
    let client = start_peer("e2e_cli", MeshPlugin::new().with_config(cli_cfg)).await;
    wait_for_peers(client.app(), "e2e_srv", 1).await;

    let big_payload = "A".repeat(2048);
    let reply: String = client
        .app()
        .mesh()
        .peer("e2e_srv")
        .call("echo.big", &big_payload)
        .await
        .expect("e2e rpc");
    assert_eq!(reply, "enc:2048:AAAAAAAA");

    client
        .app()
        .mesh()
        .peer("e2e_srv")
        .notify_ack("events.ping", &"hello".to_owned())
        .await
        .expect("e2e notify_ack");
    assert_eq!(notify_hits.load(Ordering::SeqCst), 1);

    let mut stream = client
        .app()
        .mesh()
        .peer("e2e_srv")
        .open_stream("stream.upper", &"go".to_owned())
        .await
        .expect("e2e open_stream");
    stream.send(&"hello".to_owned()).await.expect("send");
    assert_eq!(
        stream.recv::<String>().await.expect("recv"),
        Some("HELLO".to_owned())
    );
    stream.close().expect("close");

    // 未开启 E2E 的客户端发出的明文帧必须被服务端 fail-closed 断连
    let mut plain_cfg = mesh_config(
        PSK_PRIMARY,
        &[],
        &[],
        "plain-cli-1",
        vec![("e2e_srv", vec![url])],
    );
    plain_cfg.e2e_encryption = false;
    let plain_client = start_peer("plain_cli", MeshPlugin::new().with_config(plain_cfg)).await;
    wait_for_peers(plain_client.app(), "e2e_srv", 1).await;
    let err = plain_client
        .app()
        .mesh()
        .peer("e2e_srv")
        .timeout(MISMATCH_CALL_TIMEOUT)
        .call::<String, String>("echo.big", &"plaintext".to_owned())
        .await
        .expect_err("plaintext call to e2e server must fail");
    assert!(
        matches!(
            err,
            kxed::plugins::mesh::MeshError::ConnectionLost { .. }
                | kxed::plugins::mesh::MeshError::Protocol { .. }
                | kxed::plugins::mesh::MeshError::Timeout { .. }
        ),
        "unexpected error: {err:?}"
    );

    let _ = plain_client.shutdown().await;
    let _ = client.shutdown().await;
    let _ = server.shutdown().await;
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn inbound_guards_enforce_allow_ips_require_tls_max_connections_and_peer_slug() {
    let mut ip_cfg = mesh_config(PSK_PRIMARY, &[], &[], "ip-srv-1", vec![]);
    ip_cfg.allow_ips = vec!["10.0.0.0/8".to_owned()];
    let ip_server = start_node("ip_srv", None, MeshPlugin::new().with_config(ip_cfg)).await;
    let ip_url = mesh_url(ip_server.http_addr());
    let mut req = ip_url.as_str().into_client_request().expect("req");
    req.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        HeaderValue::from_static("kxed-mesh-v1"),
    );
    let err = tokio_tungstenite::connect_async(req)
        .await
        .expect_err("disallowed IP must be rejected");
    assert!(err.to_string().contains("403"), "expected 403, got: {err}");
    let _ = ip_server.shutdown().await;

    let mut tls_req_cfg = mesh_config(PSK_PRIMARY, &[], &[], "tls-req-srv-1", vec![]);
    tls_req_cfg.require_tls = true;
    let tls_req_server = start_node(
        "tls_req_srv",
        None,
        MeshPlugin::new().with_config(tls_req_cfg),
    )
    .await;
    let tls_req_url = mesh_url(tls_req_server.http_addr());
    let mut req = tls_req_url.as_str().into_client_request().expect("req");
    req.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        HeaderValue::from_static("kxed-mesh-v1"),
    );
    let err = tokio_tungstenite::connect_async(req)
        .await
        .expect_err("plaintext ws:// must be rejected when require_tls=true");
    assert!(err.to_string().contains("426"), "expected 426, got: {err}");

    // 伪造 X-Forwarded-Proto: https 仍必须 fail-closed 拒绝返回 426
    let mut spoofed_req = tls_req_url.as_str().into_client_request().expect("req");
    spoofed_req.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        HeaderValue::from_static("kxed-mesh-v1"),
    );
    spoofed_req
        .headers_mut()
        .insert("X-Forwarded-Proto", HeaderValue::from_static("https"));
    let spoofed_err = tokio_tungstenite::connect_async(spoofed_req)
        .await
        .expect_err("spoofed X-Forwarded-Proto must be rejected when require_tls=true");
    assert!(
        spoofed_err.to_string().contains("426"),
        "expected 426 for spoofed header, got: {spoofed_err}"
    );
    let _ = tls_req_server.shutdown().await;

    let mut cap_cfg = mesh_config(PSK_PRIMARY, &[], &[], "cap-srv-1", vec![]);
    cap_cfg.max_connections = 1;
    cap_cfg.handshake_timeout = HANDSHAKE_TIMEOUT_WINDOW;
    let cap_server = start_node("cap_srv", None, MeshPlugin::new().with_config(cap_cfg)).await;
    let cap_url = mesh_url(cap_server.http_addr());

    let mut slow_req = cap_url.as_str().into_client_request().expect("req");
    slow_req.headers_mut().insert(
        "Sec-WebSocket-Protocol",
        HeaderValue::from_static("kxed-mesh-v1"),
    );
    let (mut slow_ws, _) = tokio_tungstenite::connect_async(slow_req)
        .await
        .expect("slow ws connect");
    let closed = tokio::time::timeout(EVENT_LIMIT, async {
        while let Some(Ok(msg)) = slow_ws.next().await {
            if msg.is_close() {
                return true;
            }
        }
        true
    })
    .await
    .expect("handshake_timeout must close idle socket");
    assert!(closed);
    drop(slow_ws);

    let wrong_slug_cli = start_peer(
        "wrong_cli",
        MeshPlugin::new().with_config(mesh_config(
            PSK_PRIMARY,
            &[],
            &[],
            "wrong-cli-1",
            vec![("wrong_slug", vec![cap_url.clone()])],
        )),
    )
    .await;
    tokio::time::sleep(REJECT_OBSERVE_WINDOW).await;
    assert!(wrong_slug_cli.app().mesh().peers().is_empty());
    let _ = wrong_slug_cli.shutdown().await;

    let cli1 = start_peer(
        "cap_cli_1",
        MeshPlugin::new().with_config(mesh_config(
            PSK_PRIMARY,
            &[],
            &[],
            "cap-cli-1",
            vec![("cap_srv", vec![cap_url.clone()])],
        )),
    )
    .await;
    wait_for_peers(cli1.app(), "cap_srv", 1).await;

    let cli2 = start_peer(
        "cap_cli_2",
        MeshPlugin::new().with_config(mesh_config(
            PSK_PRIMARY,
            &[],
            &[],
            "cap-cli-2",
            vec![("cap_srv", vec![cap_url])],
        )),
    )
    .await;
    tokio::time::sleep(REJECT_OBSERVE_WINDOW).await;
    assert!(cli2.app().mesh().peers().is_empty());
    assert_eq!(cap_server.app().mesh().peers().len(), 1);

    let _ = cli2.shutdown().await;
    let _ = cli1.shutdown().await;
    let _ = cap_server.shutdown().await;
}
