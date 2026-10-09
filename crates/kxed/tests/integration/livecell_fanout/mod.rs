//! S7 服务端主动路径跨节点扇出的进程级合同：真实 mesh 上的 Relay 出站/入站、
//! session 扇出（notify / notification_action）单跳转发与 N=1 零变化。

mod failures;
mod lagged;
mod relay;
mod support;

use kxed::app::AppCtxAccess as _;
use kxed::plugins::livecell::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LivecellFanout,
    LivecellPlugin, MountContext, RenderContext, RuntimeError,
};
use serde_json::{json, Value};
use std::time::Duration;
use support::{
    app_node, boot_peer, config_with, connect_ws, http, metric_value, mount_page, next_push,
    peer_tag, start_app, wait_convergence, ScriptedPeer,
};

fn plugin() -> LivecellPlugin {
    LivecellPlugin::new()
        .page("/fanout", || FanoutPage)
        .unwrap()
}

struct FanoutPage;

impl LiveComponent for FanoutPage {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        context.subscribe("public:fanout");
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text("fanout-marker")
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn n1_push_and_notify_stay_local_without_relay() {
    let plugin = plugin();
    let running = start_app(config_with(&[]), plugin).await;
    let (_, session) = mount_page(running.http).await;
    assert_eq!(session.len(), 32, "N=1 session token stays 32 hex");

    let fanout = running.state::<LivecellFanout>().expect("fanout handle");
    let notification = fanout
        .notify(&session, "success", "local hello")
        .await
        .expect("local notify");
    assert_eq!(notification.id.len(), 32);

    let metrics = http(running.http, "GET", "/metrics", None).await.body;
    assert_eq!(
        metric_value(
            &metrics,
            "kxed_livecell_relay_total{target=\"topic\",outcome=\"sent\"}"
        ),
        Some(0),
        "N=1 never sends relay tells"
    );
    running.shutdown().await.unwrap();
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
        .state::<kxed_fabric::FabricHandle>()
        .expect("app fabric")
        .as_ref()
        .clone();
    wait_convergence(&peer, &app_fabric).await;

    let pushed = runtime
        .push(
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
        .state::<kxed_fabric::FabricHandle>()
        .expect("app fabric")
        .as_ref()
        .clone();
    wait_convergence(&peer, &app_fabric).await;
    let target = app_node(&peer);
    let (mounted, _) = mount_page(running.http).await;
    let mut socket = connect_ws(running.http, &mounted).await;

    // peer 以 tell 推入 Relay：morph 应落到本机订阅 page，且绝不再次扇出。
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
        kxed_fabric::Dest::Node(target),
        kxed_fabric::KIND_PLUGIN_SESSION,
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
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        !handler.tell_ops().iter().any(|op| op == "Relay"),
        "inbound relay must not echo: {:?}",
        handler.tells.lock().unwrap()
    );
    let metrics = http(running.http, "GET", "/metrics", None).await.body;
    assert!(
        metric_value(
            &metrics,
            "kxed_livecell_relay_total{target=\"topic\",outcome=\"delivered\"}"
        ) >= Some(1)
    );
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn foreign_notify_served_by_owner_and_missing_sessions_stay_not_found() {
    let plugin = plugin();
    let handler = ScriptedPeer::new();
    let peer = boot_peer(0xBEEF + 2, handler.clone()).await;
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
        .state::<kxed_fabric::FabricHandle>()
        .expect("app fabric")
        .as_ref()
        .clone();
    wait_convergence(&peer, &app_fabric).await;
    let fanout = running.state::<LivecellFanout>().expect("fanout handle");

    let foreign_session = format!("{}0123456789abcdef0123456789abcdef", peer_tag(&peer));
    let notification = fanout
        .notify(&foreign_session, "success", "any")
        .await
        .expect("owner serves the foreign notify");
    assert_eq!(notification.id, "canned-notification");
    assert_eq!(notification.message, "from-owner");
    assert_eq!(*handler.asks.lock().unwrap(), vec!["notify".to_string()]);

    let metrics = http(running.http, "GET", "/metrics", None).await.body;
    assert!(
        metric_value(
            &metrics,
            "kxed_livecell_forward_total{op=\"notify\",outcome=\"ok\"}"
        ) >= Some(1)
    );

    // 未知 tag（Unsettled 或 Gone）不产生 ask，直接保持既有 SessionNotFound。
    let ghost = format!("{}0123456789abcdef0123456789abcdef", "a1a2a3a4a5a6a7a8");
    let error = fanout
        .notify(&ghost, "success", "any")
        .await
        .expect_err("ghost session is not found");
    assert!(matches!(error, RuntimeError::SessionNotFound));
    assert!(handler.asks.lock().unwrap().len() == 1);
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn inbound_notify_and_action_execute_on_the_owner() {
    let plugin = plugin();
    let handler = ScriptedPeer::new();
    let peer = boot_peer(0xBEEF + 3, handler.clone()).await;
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
        .state::<kxed_fabric::FabricHandle>()
        .expect("app fabric")
        .as_ref()
        .clone();
    wait_convergence(&peer, &app_fabric).await;
    let target = app_node(&peer);
    let (mounted, session) = mount_page(running.http).await;
    let mut socket = connect_ws(running.http, &mounted).await;

    let ask = |op: &'static str, payload: String| {
        let header = format!(
            r#"{{"version":6,"epoch":[0,0,0,0,0,0,0,0],"op":"{op}","channel":0,"subject":null,"tenant":null,"auth_session":null}}"#
        );
        let peer = peer.clone();
        async move {
            peer.ask_segmented(
                kxed_fabric::Dest::Node(target),
                kxed_fabric::KIND_PLUGIN_SESSION,
                bytes::Bytes::from(header),
                bytes::Bytes::from(payload),
                Duration::from_secs(5),
            )
            .await
            .expect("owner answers the session fanout ask")
        }
    };

    let reply = ask(
        "Notify",
        json!({"session": session, "level": "success", "message": "peer-hello"}).to_string(),
    )
    .await;
    let (metadata, body) = reply.into_parts();
    assert!(String::from_utf8_lossy(&metadata).contains("\"http_status\":200"));
    let notification: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(notification["message"], "peer-hello");
    assert_eq!(notification["level"], "success");
    let id = notification["id"].as_str().unwrap().to_string();

    let pushed = next_push(&mut socket).await;
    assert_eq!(pushed["effects"][0]["target"], "livecell-notifications");
    assert!(pushed["effects"][0]["html"]
        .as_str()
        .unwrap()
        .contains("peer-hello"));

    let action = json!({
        "session": session,
        "page": mounted.page,
        "id": id,
        "close": true,
    });
    let reply = ask("NotificationAction", action.to_string()).await;
    let (_, body) = reply.into_parts();
    let effect: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(effect["kind"], "morph", "{effect}");
    running.shutdown().await.unwrap();
}
