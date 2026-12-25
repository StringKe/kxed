//! `delivery = reliable` 的订阅：序号随帧、断线按 `resume_from` 补发、没有插件时启动失败。
//! 单独一个测试二进制：订阅经 inventory 全局注册，和别的集成测试同进程会让它们的启动也要求 ReliablePush。
#![cfg(feature = "reliable-push")]

#[cfg(feature = "procedure-client")]
mod remote;
#[cfg(feature = "reliable-push-sql")]
mod sql;
mod support;

use futures_util::{SinkExt, StreamExt};
use kxed::plugins::reliable_push::ReliablePushPlugin;
use kxed::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use support::{Client, config, next_sse, next_sse_with_id, open_sse, say_room};
use tokio_tungstenite::tungstenite::Message;

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Said {
    pub text: String,
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct RoomInput {
    #[garde(length(chars, min = 1, max = 16))]
    pub id: String,
    #[serde(default)]
    #[garde(skip)]
    pub ready: bool,
}

#[mutation(name = "rp_it.say", public)]
async fn say(ctx: &AppCtx) -> Result<(), AppErr> {
    ctx.publish::<Said>(
        "1",
        Said {
            text: "hi".to_owned(),
        },
    )
    .await?;
    Ok(())
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct SayIn {
    #[garde(length(chars, min = 1, max = 16))]
    pub id: String,
    #[garde(length(chars, min = 1, max = 32))]
    pub text: String,
}

#[mutation(name = "rp_it.say_in", public)]
async fn say_in(ctx: &AppCtx, input: SayIn) -> Result<(), AppErr> {
    ctx.publish::<Said>(&input.id, Said { text: input.text })
        .await?;
    Ok(())
}

#[subscription(
    name = "rp_it.room", topic = "rp.{id}", emits = Said,
    delivery = "reliable", public, get = "/api/rp/rooms/{id}/events"
)]
async fn room(_ctx: &AppCtx, input: RoomInput) -> Result<Streamed<Said>, AppErr> {
    let first = input.ready.then(|| {
        Ok(Said {
            text: "ready".into(),
        })
    });
    Ok(Streamed::new(
        futures_util::stream::iter(first).chain(futures_util::stream::pending()),
    ))
}

#[kxed::tokio::test(flavor = "multi_thread")]
#[ignore = "需要带原生 WebSocket 的 Node.js"]
async fn bundled_client_resumes_reliable_streams() {
    let running = App::new()
        .config(config())
        .plugin(ReliablePushPlugin::new())
        .start()
        .await
        .unwrap();
    let result = std::process::Command::new("node")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .arg("tests/reliable_push/client.mjs")
        .arg(format!("http://{}", running.http_addr()))
        .status();
    running.shutdown().await.unwrap();
    assert!(result.unwrap().success());
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_reliable_subscription_replays_the_missed_sequence() {
    let running = App::new()
        .config(config())
        .plugin(ReliablePushPlugin::new())
        .socket("/ws-raw", kxed::net::Socket::new())
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();

    let (mut raw_ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws-raw"))
        .await
        .expect("raw socket");
    raw_ws
        .send(Message::Text(
            json!({ "type": "subscribe", "topic": "\0procedure:rp.1", "ref": "r0" })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let Some(Ok(Message::Text(rejected_internal))) = raw_ws.next().await else {
        panic!("expected reply");
    };
    let rejected_json: Value = serde_json::from_str(&rejected_internal).unwrap();
    assert_eq!(rejected_json["ok"], false, "{rejected_json}");

    raw_ws
        .send(Message::Text(
            json!({ "type": "subscribe", "topic": "rp.1", "ref": "r1" })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let Some(Ok(Message::Text(joined))) = raw_ws.next().await else {
        panic!("expected joined reply");
    };
    assert_eq!(serde_json::from_str::<Value>(&joined).unwrap()["ok"], true);

    let mut publisher = Client::connect(addr).await;
    publisher.call("rp_it.say", Value::Null).await;
    publisher.call("rp_it.say", Value::Null).await;
    for _ in 0..2 {
        loop {
            let frame = publisher.next().await;
            if frame["kind"] == "done" {
                break;
            }
        }
    }

    let mut subscriber = Client::connect(addr).await;
    let corr = subscriber.corr;
    subscriber.corr += 1;
    subscriber
        .send(json!({
            "corr": corr,
            "kind": "call",
            "name": "rp_it.room",
            "input": { "id": "1" },
            "resume_from": 0,
        }))
        .await;

    let first = subscriber.next().await;
    assert_eq!(first["corr"], corr);
    assert_eq!(first["kind"], "item", "first frame: {first}");
    assert_eq!(first["seq"], 1, "first: {first}");
    assert_eq!(first["payload"]["text"], "hi");
    let second = subscriber.next().await;
    assert_eq!(second["seq"], 2);

    raw_ws
        .send(Message::Text(
            json!({ "type": "unsubscribe", "topic": "rp.1", "ref": "r2" })
                .to_string()
                .into(),
        ))
        .await
        .unwrap();
    let Some(Ok(Message::Text(next_raw))) = raw_ws.next().await else {
        panic!("expected unsubscribe reply without leaked procedure events");
    };
    let unsub_reply: Value = serde_json::from_str(&next_raw).unwrap();
    assert_eq!(
        (unsub_reply["ref"].as_str(), unsub_reply["ok"].as_bool()),
        (Some("r2"), Some(true)),
        "raw Socket on `rp.1` must never receive private procedure events: {unsub_reply}"
    );

    running.shutdown().await.unwrap();
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_reliable_subscription_refuses_to_start_without_the_plugin() {
    let error = App::new()
        .config(config())
        .start()
        .await
        .err()
        .expect("a reliable subscription needs ReliablePushPlugin");
    let text = format!("{error}");
    assert!(
        text.contains("reliable"),
        "the error names the missing plugin: {text}"
    );
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn http_sse_get_and_post_resume_from_last_event_id_and_reject_bad_cursors() {
    let cfg = config()
        .with_override("reliable_push.retention", 2)
        .unwrap();
    let running = App::new()
        .config(cfg)
        .plugin(ReliablePushPlugin::new())
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let open = |room_id: &'static str, use_post: bool, last_id: Option<&'static str>| {
        open_sse(&http, addr, room_id, use_post, last_id)
    };
    for (room_id, use_post) in [("sse-get", false), ("sse-post", true)] {
        let r1 = open(room_id, use_post, None).await;
        assert_eq!(r1.status(), 200);
        let mut s1 = (r1.bytes_stream().boxed(), String::new());
        say_room(&http, addr, room_id, "m1").await;
        assert_eq!(next_sse(&mut s1).await, (Some(1), Some(1), "m1".into()));
        drop(s1);
        for text in ["m2", "m3"] {
            say_room(&http, addr, room_id, text).await;
        }
        let r2 = open(room_id, use_post, Some("1")).await;
        assert_eq!(r2.status(), 200);
        let mut s2 = (r2.bytes_stream().boxed(), String::new());
        let (i2, i3) = (next_sse(&mut s2).await, next_sse(&mut s2).await);
        say_room(&http, addr, room_id, "m4").await;
        let i4 = next_sse(&mut s2).await;
        let expect = [(2, "m2"), (3, "m3"), (4, "m4")].map(|(n, t)| (Some(n), Some(n), t.into()));
        assert_eq!([i2, i3, i4], expect);
        drop(s2);
        let r3 = open(room_id, use_post, Some("4")).await;
        assert_eq!(r3.status(), 200);
        let mut s3 = (r3.bytes_stream().boxed(), String::new());
        say_room(&http, addr, room_id, "m5").await;
        assert_eq!(next_sse(&mut s3).await, (Some(5), Some(5), "m5".into()));
        drop(s3);
        for (cursor, status, code) in [
            ("not-a-seq", 400, "invalid_last_event_id"),
            (":1", 400, "invalid_last_event_id"),
            ("bad epoch:1", 400, "invalid_last_event_id"),
            ("1", 503, "topic_lagged"),
            ("99", 503, "topic_lagged"),
        ] {
            let resp = open(room_id, use_post, Some(cursor)).await;
            assert_eq!(resp.status().as_u16(), status);
            assert_eq!(resp.json::<Value>().await.unwrap()["error"], code);
        }
    }
    running.shutdown().await.unwrap();
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn topic_epoch_change_rejects_stale_cursor_over_sse_and_ws() {
    let http = reqwest::Client::builder().no_proxy().build().unwrap();

    // 第一代实例：写入 1、2 并获取 (epoch1, 2)。
    let app1 = App::new()
        .config(config())
        .plugin(ReliablePushPlugin::new())
        .start()
        .await
        .expect("start app1");
    let addr1 = app1.http_addr();
    let r1 = open_sse(&http, addr1, "epoch-room", false, None).await;
    assert_eq!(r1.status(), 200);
    let mut s1 = (r1.bytes_stream().boxed(), String::new());
    say_room(&http, addr1, "epoch-room", "old-1").await;
    say_room(&http, addr1, "epoch-room", "old-2").await;
    let (_, seq1, ep1_a, _) = next_sse_with_id(&mut s1).await;
    let (raw_id1, seq2, ep1_b, _) = next_sse_with_id(&mut s1).await;
    assert_eq!((seq1, seq2), (Some(1), Some(2)));
    let epoch1 = ep1_a.expect("live frame must include epoch");
    assert_eq!(Some(epoch1.as_str()), ep1_b.as_deref());
    let stale_cursor = raw_id1.expect("SSE id must carry <epoch>:<seq>");
    assert_eq!(stale_cursor, format!("{epoch1}:2"));
    drop(s1);
    app1.shutdown().await.unwrap();

    // 第二代实例（Memory 重建）：写入新 1、2 追平旧游标 2，生成 epoch2。
    let app2 = App::new()
        .config(config())
        .plugin(ReliablePushPlugin::new())
        .start()
        .await
        .expect("start app2");
    let addr2 = app2.http_addr();
    let r2 = open_sse(&http, addr2, "epoch-room", false, None).await;
    assert_eq!(r2.status(), 200);
    let mut s2 = (r2.bytes_stream().boxed(), String::new());
    say_room(&http, addr2, "epoch-room", "new-1").await;
    say_room(&http, addr2, "epoch-room", "new-2").await;
    let _ = next_sse_with_id(&mut s2).await;
    let (_, _, ep2, _) = next_sse_with_id(&mut s2).await;
    let epoch2 = ep2.expect("new instance must include epoch");
    assert_ne!(epoch1, epoch2);
    drop(s2);

    // SSE 带旧游标 <epoch1>:2 重连：即使新主题已追平到 seq=2，也必须返回 503 topic_lagged。
    let stale_sse = open_sse(&http, addr2, "epoch-room", false, Some(&stale_cursor)).await;
    assert_eq!(stale_sse.status().as_u16(), 503);
    assert_eq!(
        stale_sse.json::<Value>().await.unwrap()["error"],
        "topic_lagged"
    );

    // WS 带旧 (resume_from=2, resume_epoch=epoch1) 重连同样返回 topic_lagged 错误帧。
    let mut ws = Client::connect(addr2).await;
    let corr = ws.corr;
    ws.corr += 1;
    ws.send(json!({
        "corr": corr,
        "kind": "call",
        "name": "rp_it.room",
        "input": { "id": "epoch-room" },
        "resume_from": 2,
        "resume_epoch": epoch1,
    }))
    .await;
    let err_frame = ws.next().await;
    assert_eq!(err_frame["corr"], corr);
    assert_eq!(err_frame["kind"], "error");
    assert_eq!(err_frame["payload"]["error"], "topic_lagged");

    // 带当前代际 <epoch2>:1 重连正常补发 seq=2。
    let valid_cursor = format!("{epoch2}:1");
    let ok_sse = open_sse(&http, addr2, "epoch-room", false, Some(&valid_cursor)).await;
    assert_eq!(ok_sse.status(), 200);
    let mut s_ok = (ok_sse.bytes_stream().boxed(), String::new());
    let (id_ok, seq_ok, ep_ok, text_ok) = next_sse_with_id(&mut s_ok).await;
    assert_eq!(id_ok.as_deref(), Some(format!("{epoch2}:2").as_str()));
    assert_eq!(seq_ok, Some(2));
    assert_eq!(ep_ok.as_deref(), Some(epoch2.as_str()));
    assert_eq!(text_ok, "new-2");
    drop(s_ok);

    app2.shutdown().await.unwrap();
}
