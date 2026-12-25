use super::support::{Client, SseStream, config, next_sse_with_id, open_sse, say_room};
use futures_util::StreamExt;
use kxed::app::{AddrFile, Running};
use kxed::http::Request;
use kxed::http::RequestContext;
use kxed::http::middleware::Next;
use kxed::identity::{GuardName, Identity};
use kxed::plugin::{HttpStage, Plugin, PluginResult, PluginRun};
use kxed::plugins::reliable_push::ReliablePushPlugin;
use kxed::prelude::*;
use kxed::procedure::RpcRouter;
use kxed_core::testing::EVENT_LIMIT;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Cursors = Arc<Mutex<Vec<Option<String>>>>;

#[derive(Clone)]
enum Endpoint {
    Relay,
    Upstream(Cursors),
}

impl Plugin for Endpoint {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        if matches!(self, Self::Relay) {
            ctx.require_state::<RpcRouter>()?
                .set_token(Some("test-router".to_owned().into()));
        }
        let endpoint = self.clone();
        ctx.http_transform(HttpStage::Authentication, move |graphs| {
            graphs.layer_all(kxed::http::middleware::from_fn(
                move |request: Request, next: Next| {
                    match &endpoint {
                        Endpoint::Relay
                            if request.headers().contains_key("x-test-user")
                                || request.uri().path() == "/_rpc/ws" =>
                        {
                            let identity =
                                Identity::new(GuardName::new("user").unwrap(), "ann", "bearer")
                                    .unwrap();
                            request
                                .extensions()
                                .get::<RequestContext>()
                                .unwrap()
                                .set_identity(Arc::new(identity))
                                .unwrap();
                        }
                        Endpoint::Upstream(cursors)
                            if request.uri().path() == "/_rpc/rp_it.room" =>
                        {
                            assert_eq!(request.headers()["authorization"], "Bearer test-router");
                            assert!(!request.headers().contains_key("x-test-user"));
                            let cursor = request
                                .headers()
                                .get("last-event-id")
                                .map(|value| value.to_str().unwrap().to_owned());
                            eprintln!("上游收到 Last-Event-ID {cursor:?}");
                            cursors.lock().unwrap().push(cursor);
                        }
                        _ => {}
                    }
                    next.run(request)
                },
            ))
        })
    }
}

const SOURCE: &str = "KXED_TEST_RELAY_SOURCE";
const ADDRESS: &str = "KXED_TEST_RELAY_ADDR";
const RELAY: &str = "remote::a_forwarded_subscription_replays_only_missed_upstream_events";
const POLL: Duration = Duration::from_millis(10);

async fn run_relay(port: u16) {
    let cfg = config()
        .with_override("server.addr_file", std::env::var(ADDRESS).unwrap())
        .unwrap()
        .with_override("rpc.remote", format!("http://127.0.0.1:{port}"))
        .unwrap()
        .with_override("rpc.local", json!(["rp_it.say_in"]))
        .unwrap();
    let near = App::new()
        .config(cfg)
        .plugin(ReliablePushPlugin::new())
        .plugin(Endpoint::Relay)
        .start()
        .await
        .unwrap();
    std::io::stdin().read_line(&mut String::new()).unwrap();
    near.shutdown().await.unwrap();
}

struct Relay {
    child: Child,
    http: SocketAddr,
    _dir: tempfile::TempDir,
}

impl Drop for Relay {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Relay {
    async fn spawn(source: SocketAddr) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("relay.json");
        let child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", RELAY, "--nocapture"])
            .env(SOURCE, source.port().to_string())
            .env(ADDRESS, &path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut relay = Self {
            child,
            http: source,
            _dir: dir,
        };
        relay.http = tokio::time::timeout(EVENT_LIMIT, async {
            loop {
                if let Ok(ready) = AddrFile::read(&path) {
                    assert_eq!(ready.pid, relay.child.id());
                    return ready.http;
                }
                assert!(
                    relay.child.try_wait().unwrap().is_none(),
                    "relay exited before startup"
                );
                tokio::time::sleep(POLL).await;
            }
        })
        .await
        .expect("relay ready");
        relay
    }

    async fn shutdown(mut self) {
        drop(self.child.stdin.take());
        tokio::time::timeout(EVENT_LIMIT, async {
            loop {
                if let Some(status) = self.child.try_wait().unwrap() {
                    assert!(status.success());
                    break;
                }
                tokio::time::sleep(POLL).await;
            }
        })
        .await
        .expect("relay stopped");
    }
}

async fn services() -> (Relay, Running, reqwest::Client, Cursors) {
    let cursors = Cursors::default();
    let far = App::new()
        .config(config())
        .plugin(ReliablePushPlugin::new())
        .plugin(Endpoint::Upstream(cursors.clone()))
        .start()
        .await
        .unwrap();
    let near = Relay::spawn(far.http).await;
    let mut headers = reqwest::header::HeaderMap::new();
    headers.insert("x-test-user", "ann".parse().unwrap());
    let http = reqwest::Client::builder()
        .no_proxy()
        .default_headers(headers)
        .build()
        .unwrap();
    eprintln!("本机 {}，上游 {}", near.http, far.http);
    (near, far, http, cursors)
}

fn stream(response: reqwest::Response) -> SseStream {
    assert_eq!(response.status(), 200);
    assert_eq!(response.headers()["content-type"], "text/event-stream");
    (response.bytes_stream().boxed(), String::new())
}

async fn item(sse: &mut SseStream, seq: u64, text: &str) -> String {
    let frame = next_sse_with_id(sse).await;
    eprintln!("客户端收到 {frame:?}");
    let epoch = frame.2.clone().expect("reliable event epoch");
    assert_eq!(
        frame,
        (
            Some(format!("{epoch}:{seq}")),
            Some(seq),
            Some(epoch.clone()),
            text.into()
        )
    );
    epoch
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_forwarded_subscription_replays_only_missed_upstream_events() {
    if let Ok(port) = std::env::var(SOURCE) {
        return run_relay(port.parse().unwrap()).await;
    }
    let (near, far, http, cursors) = services().await;
    let (relay, source) = (near.http, far.http_addr());
    let room = "relay";
    let anon = reqwest::Client::builder().no_proxy().build().unwrap();
    let denied = open_sse(&anon, relay, room, true, Some("1")).await;
    assert_eq!(denied.status(), 401);
    let invalid = open_sse(&http, relay, room, true, Some("bad epoch:1")).await;
    assert_eq!(invalid.status(), 400);
    assert_eq!(
        invalid.json::<Value>().await.unwrap()["error"],
        "invalid_last_event_id"
    );
    assert!(cursors.lock().unwrap().is_empty());
    let mut first = stream(open_sse(&http, relay, room, false, None).await);
    say_room(&http, source, room, "first").await;
    let epoch = item(&mut first, 1, "first").await;
    drop(first);
    say_room(&http, source, room, "missed").await;
    let cursor = format!("{epoch}:1");
    let resumed = open_sse(&http, relay, room, true, Some(&cursor)).await;
    eprintln!("客户端用 {cursor} 重连，返回 {}", resumed.status());
    assert_eq!(*cursors.lock().unwrap(), [None, Some(cursor)]);
    let mut resumed = stream(resumed);
    assert_eq!(item(&mut resumed, 2, "missed").await, epoch);
    say_room(&http, source, room, "live").await;
    assert_eq!(item(&mut resumed, 3, "live").await, epoch);
    drop(resumed);
    for cursor in ["stale:2".to_owned(), u64::MAX.to_string()] {
        let stale = open_sse(&http, relay, room, false, Some(&cursor)).await;
        assert_eq!(stale.status(), 503);
        let body = stale.json::<Value>().await.unwrap();
        eprintln!("游标 {cursor} 超出范围 {body}");
        assert_eq!(body["error"], "topic_lagged");
        assert_eq!(cursors.lock().unwrap().last(), Some(&Some(cursor)));
    }
    let history = ["first", "missed", "live"];
    for after in 0..=history.len() {
        for id in [after.to_string(), format!("{epoch}:{after}")] {
            let response = http
                .post(format!("http://{relay}/_rpc/rp_it.room"))
                .header("last-event-id", &id)
                .json(&json!({"id": room, "ready": true}))
                .send()
                .await
                .unwrap();
            assert_eq!(cursors.lock().unwrap().last(), Some(&Some(id)));
            let mut replay = stream(response);
            for (offset, text) in history.iter().enumerate().skip(after) {
                assert_eq!(item(&mut replay, offset as u64 + 1, text).await, epoch);
            }
            assert_eq!(
                next_sse_with_id(&mut replay).await,
                (None, None, None, "ready".into())
            );
        }
    }
    near.shutdown().await;
    far.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_relay_does_not_mix_in_local_events_for_a_remote_topic() {
    let (near, far, http, _) = services().await;
    let room = "isolated";
    let mut live = stream(open_sse(&http, near.http, room, true, None).await);
    say_room(&http, near.http, room, "local").await;
    say_room(&http, far.http, room, "upstream").await;
    item(&mut live, 1, "upstream").await;
    drop(live);
    near.shutdown().await;
    far.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_relay_translates_ws_resume_fields_into_an_upstream_sse_cursor() {
    let (near, far, http, cursors) = services().await;
    let room = "ws";
    let mut ws = Client::connect(near.http).await;
    let corr = ws
        .call("rp_it.room", json!({"id": room, "ready": true}))
        .await;
    let first = tokio::time::timeout(EVENT_LIMIT, ws.next()).await.unwrap();
    assert_eq!(first["payload"]["text"], "ready", "{first}");
    say_room(&http, far.http, room, "first").await;
    let event = tokio::time::timeout(EVENT_LIMIT, ws.next()).await.unwrap();
    eprintln!("WS 首次收到 {event}");
    assert_eq!(event["corr"], corr);
    assert_eq!(event["seq"], 1);
    let epoch = event["epoch"].as_str().unwrap();
    drop(ws);
    say_room(&http, far.http, room, "missed").await;
    let mut ws = Client::connect(near.http).await;
    ws.send(
        json!({"corr": 2, "kind": "call", "name": "rp_it.room", "input": {"id": room},
                   "resume_epoch": epoch, "resume_from": 1}),
    )
    .await;
    let replay = tokio::time::timeout(EVENT_LIMIT, ws.next()).await.unwrap();
    eprintln!("WS 重连收到 {replay}");
    assert_eq!(*cursors.lock().unwrap(), [None, Some(format!("{epoch}:1"))]);
    assert_eq!(
        replay,
        json!({"corr": 2, "kind": "item", "payload": {"text": "missed"},
                             "epoch": epoch, "seq": 2})
    );
    ws.send(
        json!({"corr": 3, "kind": "call", "name": "rp_it.room", "input": {"id": room},
                   "resume_epoch": "bad\nepoch", "resume_from": 1}),
    )
    .await;
    let invalid = tokio::time::timeout(EVENT_LIMIT, ws.next()).await.unwrap();
    eprintln!("WS 无效代际 {invalid}");
    assert_eq!(invalid["corr"], 3);
    assert_eq!(invalid["payload"]["error"], "invalid_last_event_id");
    assert_eq!(invalid["payload"]["status"], 400);
    assert_eq!(*cursors.lock().unwrap(), [None, Some(format!("{epoch}:1"))]);
    say_room(&http, far.http, room, "live").await;
    let live = tokio::time::timeout(EVENT_LIMIT, ws.next()).await.unwrap();
    eprintln!("WS 实时收到 {live}");
    assert_eq!(
        live,
        json!({"corr": 2, "kind": "item", "payload": {"text": "live"},
                           "epoch": epoch, "seq": 3})
    );
    drop(ws);
    near.shutdown().await;
    far.shutdown().await.unwrap();
}
