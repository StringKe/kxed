//! relay 的丢帧可检测性与 page 作废广播：seq 缺口在投递前补一条
//! livecell:realtime-lagged，Retire 收回 Gone 误判留下的分叉页面副本。

#![cfg(feature = "livecell")]

use super::plugin;
use super::support::{
    app_node, boot_peer, config_with, connect_ws, http, metric_value, mount_page, next_push,
    start_app, wait_convergence, Mounted, ScriptedPeer,
};
use kxed::app::AppCtxAccess as _;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::time::Duration;

fn morph_relay(seq: u64, html: &str) -> Value {
    json!({
        "inline": {
            "seq": seq,
            "target": {"topic": "public:fanout"},
            "delivery": {
                "effect": {"kind": "morph", "target": "#clock", "html": html},
                "assets": [],
            },
        }
    })
}

fn tell_relay(peer: &kxed_fabric::FabricHandle, target: kxed_fabric::NodeId, body: &Value) {
    tell_relay_from(peer, target, 0, body);
}

fn tell_relay_from(
    peer: &kxed_fabric::FabricHandle,
    target: kxed_fabric::NodeId,
    epoch: u8,
    body: &Value,
) {
    let header = format!(
        r#"{{"version":6,"epoch":[{epoch},0,0,0,0,0,0,0],"op":"Relay","channel":0,"subject":null,"tenant":null,"auth_session":null}}"#
    );
    peer.tell_segmented(
        kxed_fabric::Dest::Node(target),
        kxed_fabric::KIND_PLUGIN_SESSION,
        bytes::Bytes::from(header),
        bytes::Bytes::from(serde_json::to_vec(body).unwrap()),
    )
    .expect("relay tell accepted");
}

fn clustered(seed: &str) -> Vec<(&'static str, Value)> {
    vec![
        ("fabric.seeds", json!([seed])),
        ("fabric.placement.quorum", json!(2)),
    ]
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_relay_sequence_gap_prepends_a_realtime_lagged_event() {
    let handler = ScriptedPeer::new();
    let peer = boot_peer(0xBEEF + 4, handler).await;
    let seed = peer.gossip_advertise().unwrap().to_string();
    let running = start_app(config_with(&clustered(&seed)), plugin()).await;
    let app_fabric = running
        .state::<kxed_fabric::FabricHandle>()
        .expect("app fabric")
        .as_ref()
        .clone();
    wait_convergence(&peer, &app_fabric).await;
    let target = app_node(&peer);
    let (mounted, _) = mount_page(running.http).await;
    let mut socket = connect_ws(running.http, &mounted).await;

    tell_relay(&peer, target, &morph_relay(1, "<span>FIRST-MORPH</span>"));
    let first = next_push(&mut socket).await;
    assert!(
        first["effects"][0]["html"]
            .as_str()
            .unwrap()
            .contains("FIRST-MORPH"),
        "{first}"
    );

    // seq 从 1 跳到 3：中间那一帧被拥塞丢弃，浏览器必须先拿到 lagged 再拿 morph。
    tell_relay(&peer, target, &morph_relay(3, "<span>THIRD-MORPH</span>"));
    let lagged = next_push(&mut socket).await;
    assert_eq!(lagged["effects"][0]["kind"], "event", "{lagged}");
    assert_eq!(
        lagged["effects"][0]["name"], "livecell:realtime-lagged",
        "{lagged}"
    );
    let third = next_push(&mut socket).await;
    assert!(
        third["effects"][0]["html"]
            .as_str()
            .unwrap()
            .contains("THIRD-MORPH"),
        "{third}"
    );
    running.shutdown().await.unwrap();
}

/// 同一 NodeId 以新 epoch 重启后序号从 1 重来：新进程的帧虽落后旧记录不足一个
/// 并发窗口，也必须逐帧投递，不能在追上旧序号前被当作超车旧帧丢弃。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_restarted_sender_is_delivered_from_its_first_sequence() {
    let handler = ScriptedPeer::new();
    let peer = boot_peer(0xBEEF + 7, handler).await;
    let seed = peer.gossip_advertise().unwrap().to_string();
    let running = start_app(config_with(&clustered(&seed)), plugin()).await;
    let app_fabric = running
        .state::<kxed_fabric::FabricHandle>()
        .expect("app fabric")
        .as_ref()
        .clone();
    wait_convergence(&peer, &app_fabric).await;
    let target = app_node(&peer);
    let (mounted, _) = mount_page(running.http).await;
    let mut socket = connect_ws(running.http, &mounted).await;

    tell_relay_from(&peer, target, 1, &morph_relay(37, "<span>OLD-BOOT</span>"));
    let old = next_push(&mut socket).await;
    assert!(
        old["effects"][0]["html"]
            .as_str()
            .unwrap()
            .contains("OLD-BOOT"),
        "{old}"
    );

    tell_relay_from(&peer, target, 2, &morph_relay(1, "<span>NEW-BOOT-1</span>"));
    let lagged = next_push(&mut socket).await;
    assert_eq!(
        lagged["effects"][0]["name"], "livecell:realtime-lagged",
        "{lagged}"
    );
    let first = next_push(&mut socket).await;
    assert!(
        first["effects"][0]["html"]
            .as_str()
            .unwrap()
            .contains("NEW-BOOT-1"),
        "{first}"
    );

    tell_relay_from(&peer, target, 2, &morph_relay(2, "<span>NEW-BOOT-2</span>"));
    let second = next_push(&mut socket).await;
    assert!(
        second["effects"][0]["html"]
            .as_str()
            .unwrap()
            .contains("NEW-BOOT-2"),
        "{second}"
    );
    running.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_retire_tell_removes_the_page_this_node_still_holds() {
    let handler = ScriptedPeer::new();
    let peer = boot_peer(0xBEEF + 5, handler).await;
    let seed = peer.gossip_advertise().unwrap().to_string();
    let running = start_app(config_with(&clustered(&seed)), plugin()).await;
    let app_fabric = running
        .state::<kxed_fabric::FabricHandle>()
        .expect("app fabric")
        .as_ref()
        .clone();
    wait_convergence(&peer, &app_fabric).await;
    let target = app_node(&peer);
    let (mounted, session) = mount_page(running.http).await;

    let (status, body) = post_event(running.http, &mounted, "e1").await;
    assert_eq!(status, 200, "{body}");
    assert!(
        !body.contains("\"kind\":\"remount\""),
        "作废前 page 必须仍然接受命令: {body}"
    );

    tell_relay(
        &peer,
        target,
        &json!({"retire": {"page": mounted.page, "session": session}}),
    );

    // 每轮换一个 event_id：重放缓存按 (page, event_id) 命中，复用同一个 id 只会
    // 拿回作废前那次的成功响应，证明不了 page 是否还在。
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    for attempt in 0.. {
        let (status, body) = post_event(running.http, &mounted, &format!("retry-{attempt}")).await;
        if status == 404 || body.contains("\"kind\":\"remount\"") {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "retire tell never removed the page: {status} {body}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    running.shutdown().await.unwrap();
}

/// 发送侧渲染过的 File 资产在接收节点注册表里不存在，重建只能丢弃它。
/// morph 仍要投递，丢弃则必须在 /metrics 上留下定量信号。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_relayed_file_asset_missing_from_the_local_registry_is_counted_not_silent() {
    let handler = ScriptedPeer::new();
    let peer = boot_peer(0xBEEF + 6, handler).await;
    let seed = peer.gossip_advertise().unwrap().to_string();
    let running = start_app(config_with(&clustered(&seed)), plugin()).await;
    let app_fabric = running
        .state::<kxed_fabric::FabricHandle>()
        .expect("app fabric")
        .as_ref()
        .clone();
    wait_convergence(&peer, &app_fabric).await;
    let target = app_node(&peer);
    let (mounted, _) = mount_page(running.http).await;
    let mut socket = connect_ws(running.http, &mounted).await;

    let mut relay = morph_relay(1, "<span>ASSET-MORPH</span>");
    relay["inline"]["delivery"]["assets"] = json!([{
        "kind": "style",
        "key": "style:file:never-rendered.css:0123456789abcdef",
        "source": {"kind": "file", "url": "assets/0123456789abcdef/never-rendered.css"},
    }]);
    tell_relay(&peer, target, &relay);

    let pushed = next_push(&mut socket).await;
    assert!(
        pushed["effects"][0]["html"]
            .as_str()
            .unwrap()
            .contains("ASSET-MORPH"),
        "{pushed}"
    );
    assert_eq!(pushed["assets"], json!([]), "{pushed}");
    let metrics = http(running.http, "GET", "/metrics", None).await.body;
    assert_eq!(
        metric_value(&metrics, "kxed_livecell_relay_asset_dropped_total "),
        Some(1),
        "{metrics}"
    );
    running.shutdown().await.unwrap();
}

async fn post_event(addr: SocketAddr, mounted: &Mounted, event_id: &str) -> (u16, String) {
    let body = format!(
        r#"{{"version":1,"connection":"{}","page":"{}","csrf":"{}","revision":0,"event_id":"{event_id}","kind":"event","target":"noop","payload":{{}},"updates":[],"calls":[{{"method":"noop","params":[],"metadata":{{}}}}]}}"#,
        mounted.connection, mounted.page, mounted.csrf
    );
    let response = http(addr, "POST", "/_livecell", Some(&body)).await;
    (response.status, response.body)
}
