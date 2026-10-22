//! `HttpChannel::post_json`：经 `HttpClientPlugin` 把通道正文 POST 到固定 URL，上游 5xx 退避重试、4xx 进死信。

use crate::support::{manual_with, seaorm, sqlite, until_async, user, FakePush};
use kxed_core::testing::PluginHarness;
use kxed_plugin_http_client::{FakeResponse, HttpClientPlugin, HttpFake, Method};
use kxed_plugin_notify::{
    Channels, HttpChannel, Notification, NotifyPlugin, NotifyRelay, NotifyStore, Recipient,
};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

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

fn harness(url: &str, fake: &HttpFake) -> PluginHarness {
    PluginHarness::new()
        .config_override("database.url", url)
        .config_override("notify.poll_interval", "10ms")
        .config_override("notify.max_backoff", "20ms")
        .state(FakePush::new().installed())
        .state(fake.clone())
        .plugin(seaorm())
        .plugin(HttpClientPlugin::new())
        .plugin(NotifyPlugin::new().with_channel("slack", HttpChannel::post_json(HOOK)))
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
