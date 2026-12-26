//! 经 mesh 代理的 WebSocket 上，`append_html` 的片段不逐帧送达，按 target 合并进事件回执。
//! 回执走 ask 回程、推送走 tell，mesh 不保证两者先后，逐帧送出就保证不了「帧先于回执」。

#![cfg(feature = "livecell")]

use super::support::{
    ask_until_ready, attribute, config_with, peer_fabric, request, start_app, wait_convergence,
};
use kxed::plugins::livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveResult, LivecellPlugin, PreEscaped, RenderCtx,
    RenderSsr,
};
use kxed_runtime::fabric::{FabricHandle, KIND_PLUGIN_SESSION, NodeId};
use serde_json::{Value, json};

struct Streaming(usize);

impl LiveComponent for Streaming {
    async fn event(&mut self, _event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        self.0 += 1;
        for index in 0..3 {
            ctx.append_html("log", PreEscaped(format!("<li>{index}</li>")));
        }
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl RenderSsr {
        let list = "<ol data-livecell-id=\"log\" id=\"lc-log\"></ol>";
        PreEscaped(format!("{list}<p>{} runs</p>", self.0))
    }
}

/// 接入节点在通道 1 上代理的一帧，返回 owner 的回执 JSON。
async fn proxied(peer: &FabricHandle, owner: NodeId, op: &str, frame: &Value) -> Value {
    let header = json!({
        "version": 6, "epoch": [0, 0, 0, 0, 0, 0, 0, 1], "op": op, "channel": 1,
        "subject": null, "tenant": null, "auth_session": null,
    });
    let reply = ask_until_ready(
        peer,
        owner,
        KIND_PLUGIN_SESSION,
        bytes::Bytes::from(header.to_string()),
        bytes::Bytes::from(frame.to_string()),
    )
    .await;
    let (metadata, body) = reply.into_parts();
    let metadata: Value = serde_json::from_slice(&metadata).expect("reply metadata is JSON");
    assert_eq!(metadata["Inline"]["http_status"], 200, "{metadata}");
    serde_json::from_slice(&body).expect("the receipt is a ServerMessage")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn append_html_on_a_proxied_websocket_rides_on_the_receipt_as_one_effect() {
    let peer = peer_fabric(0xBEEF + 11).await;
    let seed = peer.gossip_advertise().unwrap().to_string();
    let running = start_app(
        config_with(&[
            ("fabric.seeds", json!([seed])),
            ("fabric.placement.quorum", json!(2)),
        ]),
        LivecellPlugin::new()
            .page("/stream", || Streaming(0))
            .unwrap(),
    )
    .await;
    wait_convergence(&peer, &running).await;
    let owner = *peer
        .live_nodes()
        .iter()
        .find(|node| **node != peer.local_id())
        .expect("app node is visible from the peer");

    let page = request(
        running.http,
        "GET /stream HTTP/1.1\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_eq!(page.status, 200, "{}", page.body);
    let mut frame = json!({
        "version": 1, "kind": "connect", "event_id": "connect", "target": "connect", "revision": 0,
        "page": attribute(&page.body, "data-livecell-page"),
        "connection": attribute(&page.body, "data-livecell-connection"),
        "csrf": attribute(&page.body, "data-livecell-csrf"),
    });
    let handshake = proxied(&peer, owner, "Connect", &frame).await;
    assert_eq!(handshake["event_id"], "connect", "{handshake}");

    frame["kind"] = json!("event");
    frame["event_id"] = json!("stream");
    frame["target"] = json!("stream");
    frame["payload"] = json!({});
    frame["updates"] = json!([]);
    frame["calls"] = json!([{"method": "stream", "params": [], "metadata": {}}]);
    let receipt = proxied(&peer, owner, "Message", &frame).await;
    assert_eq!(receipt["event_id"], "stream", "{receipt}");
    let kinds: Vec<_> = receipt["effects"]
        .as_array()
        .expect("effects")
        .iter()
        .map(|effect| effect["kind"].as_str().unwrap_or_default())
        .collect();
    assert_eq!(kinds, ["append", "morph"], "{receipt}");
    assert_eq!(receipt["effects"][0]["target"], "log");
    assert_eq!(
        receipt["effects"][0]["html"],
        "<li>0</li><li>1</li><li>2</li>"
    );
    running.shutdown().await.unwrap();
}
