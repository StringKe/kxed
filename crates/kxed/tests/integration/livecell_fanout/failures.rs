//! 跨节点会话通知的失败：通知动作的 owner 回报种类，调用方还原成与 N=1 相同的 RuntimeError；
//! 接收节点写不进的扇出通知计为 rejected，不回传给发送节点。

use super::recipient::{alice, cluster, signed_in_page};
use super::support::{app_node, http, metric_value, peer_tag};
use super::FanoutPage;
use kxed::app::AppCtxAccess as _;
use kxed::plugins::livecell::{LivecellLimits, LivecellPlugin, LivecellRuntime, RuntimeError};
use serde_json::json;
use std::time::Duration;

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_foreign_notification_action_keeps_the_owner_error_kind() {
    let plugin = LivecellPlugin::new()
        .page("/fanout", || FanoutPage)
        .unwrap();
    let (_, peer, running) = cluster(0xBEEF + 10, plugin).await;
    let livecell = running
        .state::<LivecellRuntime>()
        .expect("livecell runtime");

    let foreign = format!("{}0123456789abcdef0123456789abcdef", peer_tag(&peer));
    let error = livecell
        .notification_action(&foreign, "page", "overflow", false)
        .await
        .expect_err("the owner rejects the oversized region");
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
async fn a_relayed_notification_the_receiver_cannot_render_is_counted_as_rejected() {
    let limits = LivecellLimits {
        max_html_bytes: 16 * 1024,
        ..LivecellLimits::default()
    };
    let plugin = LivecellPlugin::with_limits(limits)
        .unwrap()
        .page("/fanout", || FanoutPage)
        .unwrap();
    let runtime = plugin.runtime();
    let (_, peer, running) = cluster(0xBEEF + 11, plugin).await;
    let _page = signed_in_page(&runtime).await;

    let header = r#"{"version":6,"epoch":[0,0,0,0,0,0,0,0],"op":"Relay","channel":0,"subject":null,"tenant":null,"auth_session":null}"#;
    let relay = json!({"notify": {
        "guard": alice().guard(),
        "subject": "alice",
        "level": "success",
        "message": "x".repeat(20 * 1024),
    }});
    peer.tell_segmented(
        kxed_runtime::fabric::Dest::Node(app_node(&peer)),
        kxed_runtime::fabric::KIND_PLUGIN_SESSION,
        bytes::Bytes::from(header),
        bytes::Bytes::from(relay.to_string()),
    )
    .expect("relay tell accepted");

    let series = "kxed_livecell_relay_total{target=\"notify\",outcome=\"rejected\"}";
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    loop {
        let metrics = http(running.http, "GET", "/metrics", None).await.body;
        if metric_value(&metrics, series) >= Some(1) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the oversized relayed notification was never rejected"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    running.shutdown().await.unwrap();
}
