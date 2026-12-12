//! 服务端主动路径跨节点扇出的进程级契约：真实 mesh 上的 Relay 出入站、按收件人的会话通知扇出、通知动作单跳转发与单节点行为。

mod failures;
mod lagged;
mod peer_support;
pub(crate) mod recipient;
mod relay;
mod support;

use kxed::app::AppCtxAccess as _;
use kxed::plugins::livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveResult, LivecellPlugin, MountCtx, RenderCtx,
    RenderSink,
};
use serde_json::json;
use std::time::Duration;
use support::{
    app_node, boot_peer, config_with, connect_ws, http, metric_value, mount_page, next_push,
    start_app, wait_convergence, ScriptedPeer,
};

fn plugin() -> LivecellPlugin {
    LivecellPlugin::new()
        .page("/fanout", || FanoutPage)
        .unwrap()
}

struct FanoutPage;

impl LiveComponent for FanoutPage {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        ctx.subscribe("public:fanout");
        Ok(())
    }

    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.buf.push_text("fanout-marker");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cluster_push_relays_to_live_peers() {
    let plugin = plugin();
    let runtime = plugin.runtime();
    let handler = ScriptedPeer::new();
    let peer = boot_peer(0xBEEF, handler.clone()).await;
    let seed = peer.gossip_advertise().unwrap().to_string();
    let running = start_app(
        config_with(&[
            ("fabric.seeds", json!([seed])),
            ("fabric.placement.quorum", json!(2)),
        ]),
        plugin,
    )
    .await;
    let app_fabric = running
        .state::<kxed_runtime::fabric::FabricHandle>()
        .expect("app fabric")
        .as_ref()
        .clone();
    wait_convergence(&peer, &app_fabric).await;

    let pushed = runtime
        .broadcast(
            "public:fanout",
            kxed::plugins::livecell::Effect::Event {
                name: "fanout:hello".to_string(),
                payload: json!({}),
            },
        )
        .await
        .unwrap();
    assert_eq!(pushed, 0, "no local subscribers on the app node");

    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    loop {
        if handler
            .tells
            .lock()
            .unwrap()
            .iter()
            .any(|entry| entry.starts_with("Relay:") && entry.contains("public:fanout"))
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "relay tell never reached the peer: {:?}",
            handler.tells.lock().unwrap()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let metrics = http(running.http, "GET", "/metrics", None).await.body;
    assert!(
        metric_value(
            &metrics,
            "kxed_livecell_relay_total{target=\"topic\",outcome=\"sent\"}"
        ) >= Some(1)
    );
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn inbound_relay_lands_on_local_pages_without_echo() {
    let plugin = plugin();
    let handler = ScriptedPeer::new();
    let peer = boot_peer(0xBEEF + 1, handler.clone()).await;
    let seed = peer.gossip_advertise().unwrap().to_string();
    let running = start_app(
        config_with(&[
            ("fabric.seeds", json!([seed])),
            ("fabric.placement.quorum", json!(2)),
        ]),
        plugin,
    )
    .await;
    let app_fabric = running
        .state::<kxed_runtime::fabric::FabricHandle>()
        .expect("app fabric")
        .as_ref()
        .clone();
    wait_convergence(&peer, &app_fabric).await;
    let target = app_node(&peer);
    let (mounted, _) = mount_page(running.http).await;
    let mut socket = connect_ws(running.http, &mounted).await;

    // peer 以 tell 推入 Relay：morph 落到本机订阅 page，且不回传扇出。
    let relay = json!({
        "inline": {
            "target": {"topic": "public:fanout"},
            "delivery": {
                "effect": {"kind": "morph", "target": "#clock", "html": "<span>RELAYED-MORPH</span>"},
                "assets": [],
            },
        }
    });
    let header = r#"{"version":6,"epoch":[0,0,0,0,0,0,0,0],"op":"Relay","channel":0,"subject":null,"tenant":null,"auth_session":null}"#;
    peer.tell_segmented(
        kxed_runtime::fabric::Dest::Node(target),
        kxed_runtime::fabric::KIND_PLUGIN_SESSION,
        bytes::Bytes::from(header),
        bytes::Bytes::from(serde_json::to_vec(&relay).unwrap()),
    )
    .expect("relay tell accepted");

    let pushed = next_push(&mut socket).await;
    assert_eq!(pushed["effects"][0]["kind"], "morph", "{pushed}");
    assert!(
        pushed["effects"][0]["html"]
            .as_str()
            .unwrap()
            .contains("RELAYED-MORPH"),
        "{pushed}"
    );
    // 出站扇出在本地投递返回前同步记 sent 或 rejected，delivered 在其后才记，见到 delivered 即可判定有没有回声。
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    let metrics = loop {
        let metrics = http(running.http, "GET", "/metrics", None).await.body;
        let delivered = "kxed_livecell_relay_total{target=\"topic\",outcome=\"delivered\"}";
        if metric_value(&metrics, delivered) >= Some(1) {
            break metrics;
        }
        assert!(tokio::time::Instant::now() < deadline, "{metrics}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    for outcome in ["sent", "rejected"] {
        let series = format!("kxed_livecell_relay_total{{target=\"topic\",outcome=\"{outcome}\"}}");
        assert_eq!(
            metric_value(&metrics, &series).unwrap_or(0),
            0,
            "inbound relay must not echo: {metrics}"
        );
    }
    assert!(
        !handler.tell_ops().iter().any(|op| op == "Relay"),
        "inbound relay must not echo: {:?}",
        handler.tells.lock().unwrap()
    );
    running.shutdown().await.unwrap();
}
