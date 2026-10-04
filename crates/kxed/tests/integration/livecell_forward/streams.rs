//! 大响应在 mesh 上的往返：命令回复与 render 同路走 stream，畸形的分块计数
//! 在分配之前 fail-closed。

#![cfg(feature = "livecell")]

use super::plugin;
use super::support::{
    ask_until_ready, attribute, config_with, event_body, get_metrics, metric_value, peer_fabric,
    peer_fabric_with, peer_tag, post_message, request, start_app, wait_convergence, ScriptedOwner,
};
use kxed::plugins::livecell::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, LivecellPlugin,
    MountContext, RenderContext,
};

/// 单条响应远超 LC_INLINE_BYTES（60 KiB）：inline 装不下，回复必须走 stream。
const BIG_HTML_BYTES: usize = 200 * 1024;

struct BigPage;

impl LiveComponent for BigPage {
    fn mount<'a>(&'a mut self, _context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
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
        Html::text(&"b".repeat(BIG_HTML_BYTES))
    }
}
/// owner 侧的命令回复一律 Inline 时，>64KiB 的响应在 mesh 上编码失败：handler
/// 已经跑过而浏览器永远拿不到新 revision。回复必须与 render 同路走 stream。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn owner_side_command_replies_larger_than_one_frame_come_back_as_a_stream() {
    let peer = peer_fabric(0xBEEF + 7).await;
    let seed = peer.gossip_advertise().unwrap().to_string();
    let running = start_app(
        config_with(&[
            ("fabric.seeds", serde_json::json!([seed])),
            ("fabric.placement.quorum", serde_json::json!(2)),
        ]),
        LivecellPlugin::new().page("/big", || BigPage).unwrap(),
    )
    .await;
    wait_convergence(&peer, &running).await;
    let app_node = *peer
        .live_nodes()
        .iter()
        .find(|node| **node != peer.local_id())
        .expect("app node is visible from the peer");

    // 先在 owner 上真正建一个 page，再用它的凭据从 mesh 发一条命令。
    let page = request(
        running.http,
        "GET /big HTTP/1.1\r\nConnection: close\r\n\r\n",
    )
    .await;
    assert_eq!(page.status, 200, "{}", page.body);
    let token = attribute(&page.body, "data-livecell-page").to_string();
    let connection = attribute(&page.body, "data-livecell-connection").to_string();
    let csrf = attribute(&page.body, "data-livecell-csrf").to_string();
    let command = event_body(&token, &connection, &csrf, 0);
    let envelope = serde_json::json!({ "session": null, "body": serde_json::from_str::<serde_json::Value>(&command).unwrap() });

    let header = r#"{"version":6,"epoch":[0,0,0,0,0,0,0,0],"op":"Message","channel":0,"subject":null,"tenant":null,"auth_session":null}"#;
    let reply = ask_until_ready(
        &peer,
        app_node,
        kxed_fabric::KIND_PLUGIN_SESSION,
        bytes::Bytes::from(header),
        bytes::Bytes::from(serde_json::to_vec(&envelope).unwrap()),
    )
    .await;
    let (metadata, body) = reply.into_parts();
    let metadata: serde_json::Value =
        serde_json::from_slice(&metadata).expect("owner reply metadata is JSON");
    let stream = metadata
        .get("Stream")
        .unwrap_or_else(|| panic!("large command reply must stream, got {metadata}"));
    assert_eq!(stream["http_status"], 200, "{metadata}");
    assert!(body.is_empty(), "staged replies carry no inline body");

    // 按 chunks 逐块拉回，拼出的 JSON 必须是完整的 ServerMessage。
    let stream_id = stream["stream"].as_u64().unwrap();
    let chunks = stream["chunks"].as_u64().unwrap();
    assert!(chunks > 1, "{metadata}");
    let mut assembled = Vec::new();
    for index in 0..chunks {
        let fetch = format!(
            r#"{{"version":6,"epoch":[0,0,0,0,0,0,0,0],"op":{{"Fetch":{{"stream":{stream_id},"index":{index}}}}},"channel":0,"subject":null,"tenant":null,"auth_session":null}}"#
        );
        let chunk = ask_until_ready(
            &peer,
            app_node,
            kxed_fabric::KIND_PLUGIN_SESSION,
            bytes::Bytes::from(fetch),
            bytes::Bytes::new(),
        )
        .await;
        assembled.extend_from_slice(&chunk.into_parts().1);
    }
    let response: serde_json::Value =
        serde_json::from_slice(&assembled).expect("reassembled reply is a ServerMessage");
    assert_eq!(response["page"], token, "{response}");
    assert!(
        response["effects"][0]["html"]
            .as_str()
            .is_some_and(|html| html.len() >= BIG_HTML_BYTES),
        "the whole render must survive the stream round trip"
    );
    running.shutdown().await.unwrap();
}

/// 畸形的 chunks 计数必须在分配之前被拒绝，而不是让接入节点按它预分配一份
/// 4G 条目的向量。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_absurd_stream_chunk_count_is_rejected_before_it_is_allocated() {
    let handler = ScriptedOwner::new().with_reply(
        "Message",
        r#"{"Stream":{"http_status":200,"session":null,"stream":1,"chunks":4294967295,"bytes":0}}"#,
        "",
    );
    let peer = peer_fabric_with(0xBEEF + 8, handler).await;
    let seed = peer.gossip_advertise().unwrap().to_string();
    let running = start_app(
        config_with(&[
            ("fabric.seeds", serde_json::json!([seed])),
            ("fabric.placement.quorum", serde_json::json!(2)),
        ]),
        plugin(),
    )
    .await;
    let foreign = format!("{}0123456789abcdef0123456789abcdef", peer_tag(&peer));
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        let response = post_message(running.http, &event_body(&foreign, "c", "s", 1)).await;
        let metrics = get_metrics(running.http).await;
        if metric_value(
            &metrics,
            "kxed_livecell_forward_total{op=\"message\",outcome=\"too_large\"}",
        ) >= Some(1)
        {
            assert_eq!(response.status, 413, "{}", response.body);
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the absurd chunk count never reached the forward path: {}",
            response.status
        );
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    running.shutdown().await.unwrap();
}
