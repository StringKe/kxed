//! `HttpChannel::post_json`：经 `HttpClientPlugin` 把通道正文 POST 到固定 URL，2xx 不看回包即送达，上游 5xx 退避重试、4xx 进死信。

use crate::support::{manual_with, seaorm, sqlite, until_async, user, FakePush};
use kxed_core::testing::PluginHarness;
use kxed_plugins::http_client::{
    FakeResponse, HttpClientPlugin, HttpFake, Method, MAX_RESPONSE_BYTES,
};
use kxed_plugins::notify::{
    Channels, HttpChannel, Notification, NotifyPlugin, NotifyRelay, NotifyStore, Recipient,
    RelayReport,
};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// 路径里的令牌段在错误与死信原因里只记长度。
const HOOK: &str = "https://hooks.example.com/services/T01/aB3xK9qLm2Zt7Wv5Ns8Rc4Yd";

struct Deployed {
    version: &'static str,
}

impl Notification for Deployed {
    const NAME: &'static str = "deployed";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().custom("slack")
    }

    fn to_database(&self) -> Value {
        json!({ "version": self.version })
    }

    fn to_channel(&self, _channel: &str) -> Value {
        json!({ "text": format!("deployed {}", self.version) })
    }
}

/// 依次回应 `statuses`，用完后回 200。
fn webhook(statuses: &'static [u16]) -> HttpFake {
    let calls = Arc::new(AtomicUsize::new(0));
    HttpFake::new().route(Method::POST, HOOK, move |_| {
        let call = calls.fetch_add(1, Ordering::SeqCst);
        FakeResponse::status(statuses.get(call).copied().unwrap_or(200))
    })
}

fn channel_harness(url: &str, hook: &str) -> PluginHarness {
    PluginHarness::new()
        .config_override("database.url", url)
        .config_override("notify.poll_interval", "10ms")
        .config_override("notify.max_backoff", "20ms")
        .state(FakePush::new().installed())
        .plugin(seaorm())
        .plugin(HttpClientPlugin::new())
        .plugin(NotifyPlugin::new().with_channel("slack", HttpChannel::post_json(hook)))
}

fn harness(url: &str, fake: &HttpFake) -> PluginHarness {
    channel_harness(url, HOOK).state(fake.clone())
}

fn response(status: &str, body: &[u8]) -> Vec<u8> {
    let head = format!(
        "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    [head.as_bytes(), body].concat()
}

/// 本机上游：每个连接读完请求后写出 `reply` 并关闭，返回 webhook URL 与收到的请求数。`HttpFake` 不经过回包读取，造不出超大回包。
async fn upstream(reply: Vec<u8>) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/hook", listener.local_addr().unwrap());
    let hits = Arc::new(AtomicUsize::new(0));
    let counter = hits.clone();
    let reply = Arc::new(reply);
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            counter.fetch_add(1, Ordering::SeqCst);
            let reply = reply.clone();
            tokio::spawn(async move {
                read_request(&mut socket).await;
                // 客户端读到上限或看到声明的长度超限就断开，写不完是预期结局。
                socket.write_all(&reply).await.ok();
                socket.shutdown().await.ok();
            });
        }
    });
    (url, hits)
}

async fn read_request(socket: &mut TcpStream) {
    let mut request = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let read = socket.read(&mut chunk).await.unwrap();
        assert!(read > 0, "the client hung up before sending the request");
        request.extend_from_slice(&chunk[..read]);
        let Some(end) = request.windows(4).position(|window| window == b"\r\n\r\n") else {
            continue;
        };
        let head = String::from_utf8_lossy(&request[..end]).to_ascii_lowercase();
        let length: usize = head
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .map_or(0, |value| value.trim().parse().unwrap());
        if request.len() >= end + 4 + length {
            return;
        }
    }
}

async fn first_round(hook: &str) -> (RelayReport, usize) {
    let db = sqlite();
    let mut running = manual_with(channel_harness(&db.url, hook)).await;
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    store
        .notify(&user("42"), Deployed { version: "1.3.0" })
        .await
        .unwrap();
    let report = relay.run_once(&running.app_state()).await.unwrap();
    let letters = store.dead_letters(Some("slack"), None, 10).await.unwrap();
    running.shutdown().await.unwrap();
    (report, letters.len())
}

/// 2xx 即送达，不看回包：超过 `MAX_RESPONSE_BYTES` 与不是 UTF-8 的回包都记为送达，只发一次，没有死信。
#[tokio::test]
async fn a_success_status_is_delivered_whatever_the_body() {
    for body in [vec![0u8; MAX_RESPONSE_BYTES + 1], vec![0xff, 0xfe, 0x80]] {
        let (hook, hits) = upstream(response("200 OK", &body)).await;
        let (report, letters) = first_round(&hook).await;
        assert_eq!((report.delivered, letters), (1, 0), "{} bytes", body.len());
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }
}

/// 非 2xx 的超大回包仍按状态分类：500 退避重试，不按回包过大进死信。
#[tokio::test]
async fn an_oversized_error_body_is_retried_by_its_status() {
    let body = vec![0u8; MAX_RESPONSE_BYTES + 1];
    let (hook, _) = upstream(response("500 Internal Server Error", &body)).await;
    let (report, letters) = first_round(&hook).await;
    assert_eq!((report.retried, report.dead_lettered, letters), (1, 0, 0));
}

#[tokio::test]
async fn the_http_channel_posts_the_body_and_retries_a_server_error_under_one_key() {
    let db = sqlite();
    let fake = webhook(&[500]);
    let mut running = manual_with(harness(&db.url, &fake)).await;
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    let state = running.app_state();
    store
        .notify(&user("42"), Deployed { version: "1.2.0" })
        .await
        .unwrap();

    let first = relay.run_once(&state).await.unwrap();
    assert_eq!((first.claimed, first.retried), (1, 1));
    until_async("the retry to be delivered", async || {
        relay.run_once(&state).await.unwrap().delivered == 1
    })
    .await;

    let sent = fake.sent();
    assert_eq!(sent.len(), 2);
    let keys: Vec<&str> = sent
        .iter()
        .map(|request| request.header("idempotency-key").unwrap())
        .collect();
    assert_eq!(keys[0], keys[1]);
    assert!(keys[0].parse::<u64>().is_ok(), "{}", keys[0]);
    assert_eq!(
        sent[1].json::<Value>().unwrap(),
        json!({ "text": "deployed 1.2.0" })
    );
    running.shutdown().await.unwrap();
}

/// 上游 4xx 首次即进死信，原因带 `http_client_rejected`，不带路径里的令牌。
#[tokio::test]
async fn a_rejected_webhook_is_dead_lettered_without_its_token() {
    let db = sqlite();
    let fake = webhook(&[404]);
    let mut running = manual_with(harness(&db.url, &fake)).await;
    let store = running.require_state::<NotifyStore>().unwrap();
    let relay = running.require_state::<NotifyRelay>().unwrap();
    store
        .notify(&user("42"), Deployed { version: "1.2.1" })
        .await
        .unwrap();

    let report = relay.run_once(&running.app_state()).await.unwrap();
    assert_eq!(report.dead_lettered, 1);
    let letters = store.dead_letters(Some("slack"), None, 10).await.unwrap();
    let reason = &letters[0].reason;
    assert!(reason.starts_with("http_client_rejected: "), "{reason}");
    assert!(!reason.contains("aB3xK9qLm2Zt7Wv5Ns8Rc4Yd"), "{reason}");
    running.shutdown().await.unwrap();
}

/// `HttpChannel` 声明依赖 `HttpClientPlugin`，没有注册时启动失败，不会到投递时才发现。
#[tokio::test]
async fn the_http_channel_requires_the_http_client_plugin() {
    let db = sqlite();
    let harness = PluginHarness::new()
        .config_override("database.url", db.url.as_str())
        .state(FakePush::new().installed())
        .plugin(seaorm())
        .plugin(NotifyPlugin::new().with_channel("slack", HttpChannel::post_json(HOOK)));
    match harness.boot().await {
        Ok(mut running) => {
            running.shutdown().await.unwrap();
            panic!("boot must fail without HttpClientPlugin");
        }
        Err(error) => assert!(
            error.to_string().contains("HttpClientCapability"),
            "{error}"
        ),
    }
}
