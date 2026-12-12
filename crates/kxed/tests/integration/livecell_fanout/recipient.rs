//! 按收件人的会话通知：`N=1` 仅写本机会话且不发 relay，`N>1` 经 relay tell 广播至其余节点写入各自持有的收件人会话；通知动作按 session token 单跳 ask owner。

use super::plugin;
use super::support::{
    app_node, boot_peer, config_with, http, metric_value, peer_tag, start_app, wait_convergence,
    ScriptedPeer,
};
use kxed::app::AppCtxAccess as _;
use kxed::plugins::livecell::{
    ClientKind, ClientMessage, ConnectOutcome, ConnectedPage, Effect, LivecellPlugin,
    LivecellRuntime, RuntimeError, Viewer, PROTOCOL_VERSION,
};
use serde_json::{json, Value};
use std::time::Duration;

pub(crate) fn alice() -> Viewer {
    Viewer::authenticated("alice").with_guard("user")
}

pub(super) async fn signed_in_page(runtime: &LivecellRuntime) -> ConnectedPage {
    signed_in_at(runtime, "/fanout").await
}

/// 登录用户的页面不经 HTTP 鉴权链：直接在 runtime 上以该 viewer mount 并连上，拿到推送通道。
pub(crate) async fn signed_in_at(runtime: &LivecellRuntime, path: &str) -> ConnectedPage {
    let viewer = alice();
    let mounted = runtime.mount(path, None, viewer.clone()).await.unwrap();
    let connect = ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: mounted.guard.clone(),
        csrf: mounted.csrf.clone(),
        revision: mounted.revision,
        event_id: "connect-1".to_string(),
        kind: ClientKind::Connect,
        target: "connect".to_string(),
        payload: json!({}),
        updates: Vec::new(),
        calls: Vec::new(),
        last_applied_seq: None,
    };
    match runtime.connect(connect, &viewer).await.unwrap() {
        ConnectOutcome::Attached(page) => page,
        _ => panic!("the signed-in page attaches"),
    }
}

pub(crate) async fn notification_html(page: &mut ConnectedPage) -> String {
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    loop {
        let push = tokio::time::timeout_at(deadline, page.receiver.recv())
            .await
            .expect("a notification push before the deadline")
            .expect("push channel open");
        if let (true, Some(Effect::Morph { target, html })) =
            (push.applies_to(&page.page), push.effect())
        {
            if target == "livecell-notifications" {
                return html;
            }
        }
    }
}

fn clustered(seed: String) -> kxed::config::ConfigLoader {
    config_with(&[
        ("fabric.seeds", json!([seed])),
        ("fabric.placement.quorum", json!(2)),
        ("livecell.recovery.max_store_bytes", json!(4096)),
    ])
}

pub(super) async fn cluster(
    node: u128,
    plugin: LivecellPlugin,
) -> (
    std::sync::Arc<ScriptedPeer>,
    kxed_runtime::fabric::FabricHandle,
    kxed::app::Running,
) {
    let handler = ScriptedPeer::new();
    let peer = boot_peer(node, handler.clone()).await;
    let running = start_app(
        clustered(peer.gossip_advertise().unwrap().to_string()),
        plugin,
    )
    .await;
    let app_fabric = running
        .state::<kxed_runtime::fabric::FabricHandle>()
        .expect("app fabric")
        .as_ref()
        .clone();
    wait_convergence(&peer, &app_fabric).await;
    (handler, peer, running)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn n1_notify_writes_local_sessions_without_relay() {
    let plugin = plugin();
    let runtime = plugin.runtime();
    let running = start_app(config_with(&[]), plugin).await;
    let mut page = signed_in_page(&runtime).await;

    assert_eq!(
        runtime
            .notify_viewer(&alice(), ("success", "local hello"))
            .await
            .unwrap(),
        1
    );
    assert!(notification_html(&mut page).await.contains("local hello"));

    let metrics = http(running.http, "GET", "/metrics", None).await.body;
    assert_eq!(
        metric_value(
            &metrics,
            "kxed_livecell_relay_total{target=\"notify\",outcome=\"sent\"}"
        ),
        Some(0),
        "N=1 never sends relay tells"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn cluster_notify_tells_the_recipient_to_live_peers() {
    let plugin = plugin();
    let runtime = plugin.runtime();
    let (handler, peer, running) = cluster(0xBEEF + 2, plugin).await;

    let written = runtime.notify_viewer(&alice(), ("success", "any")).await;
    assert_eq!(written.unwrap(), 0);

    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    loop {
        let told = handler.tells.lock().unwrap().iter().any(|entry| {
            entry.starts_with("Relay:")
                && entry.contains("\"notify\"")
                && entry.contains("\"alice\"")
        });
        if told {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the notify relay never reached the peer: {:?}",
            handler.tells.lock().unwrap()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let metrics = http(running.http, "GET", "/metrics", None).await.body;
    assert!(
        metric_value(
            &metrics,
            "kxed_livecell_relay_total{target=\"notify\",outcome=\"sent\"}"
        ) >= Some(1)
    );
    assert!(
        handler.asks.lock().unwrap().is_empty(),
        "notify never asks an owner"
    );
    running.shutdown().await.unwrap();
    drop(peer);
}

/// 控制字符经 JSON 转义成 6 字节：原文在 engine 的 32 KiB 以内，编码后超过 relay 单帧上限 60 KiB。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_notification_too_large_for_one_relay_frame_stays_local_and_counts_rejected() {
    let plugin = plugin();
    let runtime = plugin.runtime();
    let (handler, peer, running) = cluster(0xBEEF + 12, plugin).await;
    let mut page = signed_in_page(&runtime).await;

    let oversized = "\u{1}".repeat(60 * 1024 / 6 + 1);
    let written = runtime.notify_viewer(&alice(), ("info", oversized)).await;
    assert_eq!(written.unwrap(), 1, "the local session is still written");
    notification_html(&mut page).await;
    let metrics = http(running.http, "GET", "/metrics", None).await.body;
    assert!(
        metric_value(
            &metrics,
            "kxed_livecell_relay_total{target=\"notify\",outcome=\"rejected\"}"
        ) >= Some(1)
    );

    // 之后的小通知送到 peer 时，前一条若被发出也已先到；peer 只记载荷前 80 个字符，标记要短。
    let written = runtime.notify_viewer(&alice(), ("info", "small-ok")).await;
    assert_eq!(written.unwrap(), 1);
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while !handler
        .tells
        .lock()
        .unwrap()
        .iter()
        .any(|entry| entry.contains("small-ok"))
    {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the small notification never reached the peer"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let tells = handler.tells.lock().unwrap().clone();
    assert!(
        !tells.iter().any(|entry| entry.contains("\\u0001")),
        "the oversized notification was told to the peer: {tells:?}"
    );
    running.shutdown().await.unwrap();
    drop(peer);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_relayed_notification_lands_on_the_recipients_local_pages() {
    let plugin = plugin();
    let runtime = plugin.runtime();
    let (handler, peer, running) = cluster(0xBEEF + 3, plugin).await;
    let mut page = signed_in_page(&runtime).await;

    let header = r#"{"version":6,"epoch":[0,0,0,0,0,0,0,0],"op":"Relay","channel":0,"subject":null,"tenant":null,"auth_session":null}"#;
    let relay = json!({"notify": {"guard": "user", "subject": "alice", "level": "success", "message": "peer-hello"}});
    peer.tell_segmented(
        kxed_runtime::fabric::Dest::Node(app_node(&peer)),
        kxed_runtime::fabric::KIND_PLUGIN_SESSION,
        bytes::Bytes::from(header),
        bytes::Bytes::from(relay.to_string()),
    )
    .expect("relay tell accepted");

    assert!(notification_html(&mut page).await.contains("peer-hello"));
    // 推送在 notify_relayed 内发出，delivered 在它返回后才记：见到推送后轮询计数，不在同一刻读。
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    loop {
        let metrics = http(running.http, "GET", "/metrics", None).await.body;
        let delivered = "kxed_livecell_relay_total{target=\"notify\",outcome=\"delivered\"}";
        if metric_value(&metrics, delivered) >= Some(1) {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "{metrics}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        !handler.tell_ops().iter().any(|op| op == "Relay"),
        "a relayed notification is not fanned out again: {:?}",
        handler.tells.lock().unwrap()
    );
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn foreign_notification_actions_go_to_the_owner_and_ghost_sessions_stay_not_found() {
    let (handler, peer, running) = cluster(0xBEEF + 4, plugin()).await;
    let livecell = running
        .state::<LivecellRuntime>()
        .expect("livecell runtime");

    let foreign = format!("{}0123456789abcdef0123456789abcdef", peer_tag(&peer));
    let effect = livecell
        .notification_action(&foreign, "page", "canned", true)
        .await
        .expect("the owner serves the foreign action");
    assert!(
        matches!(effect, Effect::Morph { ref html, .. } if html.contains("from-owner")),
        "{effect:?}"
    );
    assert_eq!(
        *handler.asks.lock().unwrap(),
        vec!["notification_action".to_string()]
    );

    let ghost = format!("{}0123456789abcdef0123456789abcdef", "a1a2a3a4a5a6a7a8");
    let error = livecell
        .notification_action(&ghost, "page", "canned", true)
        .await
        .expect_err("a ghost session is not found");
    assert!(matches!(error, RuntimeError::SessionNotFound), "{error:?}");
    assert_eq!(
        handler.asks.lock().unwrap().len(),
        1,
        "unknown tags never ask"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_inbound_notification_action_runs_on_the_owner() {
    let plugin = plugin();
    let runtime = plugin.runtime();
    let (_, peer, running) = cluster(0xBEEF + 5, plugin).await;
    let page = signed_in_page(&runtime).await;

    let header = r#"{"version":6,"epoch":[0,0,0,0,0,0,0,0],"op":"NotificationAction","channel":0,"subject":null,"tenant":null,"auth_session":null}"#;
    let action =
        json!({"session": page.session, "page": page.page, "id": "unknown", "close": true});
    let reply = peer
        .ask_segmented(
            kxed_runtime::fabric::Dest::Node(app_node(&peer)),
            kxed_runtime::fabric::KIND_PLUGIN_SESSION,
            bytes::Bytes::from(header),
            bytes::Bytes::from(action.to_string()),
            Duration::from_secs(5),
        )
        .await
        .expect("the owner answers the notification action ask");
    let (metadata, body) = reply.into_parts();
    assert!(String::from_utf8_lossy(&metadata).contains("Missing"));
    let body: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["error"], "notification_not_found", "{body}");
    running.shutdown().await.unwrap();
}
