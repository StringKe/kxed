//! 跨节点 notify 失败的错误种类：owner 回报种类，调用方还原成与 N=1 相同的 RuntimeError。

use super::support::{
    app_node, boot_peer, config_with, connect_ws, mount_page, peer_tag, start_app,
    wait_convergence, ScriptedPeer,
};
use super::FanoutPage;
use kxed::app::AppCtxAccess as _;
use kxed::plugins::livecell::{LivecellLimits, LivecellPlugin, LivecellRuntime, RuntimeError};
use serde_json::{json, Value};
use std::time::Duration;

fn clustered(seed: String) -> kxed::config::ConfigLoader {
    config_with(&[
        ("fabric.seeds", json!([seed])),
        ("fabric.placement.quorum", json!(2)),
        ("livecell.recovery.max_store_bytes", json!(4096)),
    ])
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn foreign_notify_keeps_the_owner_error_kind() {
    let plugin = LivecellPlugin::new()
        .page("/fanout", || FanoutPage)
        .unwrap();
    let handler = ScriptedPeer::new();
    let peer = boot_peer(0xBEEF + 10, handler.clone()).await;
    let running = start_app(
        clustered(peer.gossip_advertise().unwrap().to_string()),
        plugin,
    )
    .await;
    let app_fabric = running
        .state::<kxed_fabric::FabricHandle>()
        .expect("app fabric")
        .as_ref()
        .clone();
    wait_convergence(&peer, &app_fabric).await;
    let livecell = running
        .state::<LivecellRuntime>()
        .expect("livecell runtime");

    let foreign_session = format!("{}0123456789abcdef0123456789abcdef", peer_tag(&peer));
    let error = livecell
        .notify(&foreign_session, "success", "overflow")
        .await
        .expect_err("owner rejects the oversized notification");
    assert!(
        matches!(
            error,
            RuntimeError::ResourceLimit {
                resource: "html bytes",
                limit: 8192
            }
        ),
        "{error:?}"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn owner_reports_the_kind_of_a_failed_notify() {
    let limits = LivecellLimits {
        max_html_bytes: 16 * 1024,
        ..LivecellLimits::default()
    };
    let plugin = LivecellPlugin::with_limits(limits)
        .unwrap()
        .page("/fanout", || FanoutPage)
        .unwrap();
    let handler = ScriptedPeer::new();
    let peer = boot_peer(0xBEEF + 11, handler.clone()).await;
    let running = start_app(
        clustered(peer.gossip_advertise().unwrap().to_string()),
        plugin,
    )
    .await;
    let app_fabric = running
        .state::<kxed_fabric::FabricHandle>()
        .expect("app fabric")
        .as_ref()
        .clone();
    wait_convergence(&peer, &app_fabric).await;
    let (mounted, session) = mount_page(running.http).await;
    let _socket = connect_ws(running.http, &mounted).await;

    let header = r#"{"version":6,"epoch":[0,0,0,0,0,0,0,0],"op":"Notify","channel":0,"subject":null,"tenant":null,"auth_session":null}"#;
    let request = json!({"session": session, "level": "success", "message": "x".repeat(20 * 1024)});
    let reply = peer
        .ask_segmented(
            kxed_fabric::Dest::Node(app_node(&peer)),
            kxed_fabric::KIND_PLUGIN_SESSION,
            bytes::Bytes::from(header),
            bytes::Bytes::from(request.to_string()),
            Duration::from_secs(5),
        )
        .await
        .expect("owner answers the notify ask");
    let (metadata, body) = reply.into_parts();
    assert!(String::from_utf8_lossy(&metadata).contains("\"http_status\":413"));
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        body["failure"],
        json!({"kind": "resource_limit", "resource": "html bytes", "limit": 16 * 1024}),
        "{body}"
    );
    running.shutdown().await.unwrap();
}
