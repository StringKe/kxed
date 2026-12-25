mod delivery;

use kxed::bytes::Bytes;
use kxed::crypto::{Webhook, WebhookScheme};
use kxed::http::{HeaderMap, Router, StatusCode};
use kxed::testing::{DrainReport, TestApp};
use kxed::tokio::net::TcpListener;
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

const SECRET: &str = "local-test-secret";

/// 对方收到的一次请求；`verified` 是对方用自己的密钥验签的结论。
struct Received {
    headers: HeaderMap,
    body: Bytes,
    verified: bool,
}

/// 订阅方：每个请求先验签，验过的按 `script` 依次回状态码，脚本用完回 200；没验过的回 401。
struct Receiver {
    webhook: Webhook,
    script: Mutex<VecDeque<u16>>,
    received: Mutex<Vec<Received>>,
}

impl Receiver {
    fn count(&self) -> usize {
        self.received.lock().unwrap().len()
    }

    fn verified(&self) -> Vec<bool> {
        let received = self.received.lock().unwrap();
        received.iter().map(|request| request.verified).collect()
    }

    fn last(&self) -> (HeaderMap, Bytes) {
        let received = self.received.lock().unwrap();
        let request = received.last().expect("the subscriber got a request");
        (request.headers.clone(), request.body.clone())
    }

    fn bodies(&self) -> Vec<Bytes> {
        let received = self.received.lock().unwrap();
        received
            .iter()
            .map(|request| request.body.clone())
            .collect()
    }
}

async fn accept(receiver: Arc<Receiver>, headers: HeaderMap, body: Bytes) -> StatusCode {
    let verified = receiver.webhook.verify(&headers, &body).is_ok();
    receiver.received.lock().unwrap().push(Received {
        headers,
        body,
        verified,
    });
    if !verified {
        return StatusCode::UNAUTHORIZED;
    }
    let status = receiver.script.lock().unwrap().pop_front().unwrap_or(200);
    StatusCode::from_u16(status).unwrap()
}

async fn subscriber(secret: &str, script: &[u16]) -> (SocketAddr, Arc<Receiver>) {
    let receiver = Arc::new(Receiver {
        webhook: Webhook::new(WebhookScheme::Kxed, secret).unwrap(),
        script: Mutex::new(script.iter().copied().collect()),
        received: Mutex::default(),
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let mut router = Router::new();
    let receiver_for_route = receiver.clone();
    router.post("/hooks/orders", move |headers: HeaderMap, body: Bytes| {
        let receiver = receiver_for_route.clone();
        async move { accept(receiver, headers, body).await }
    });
    let router = router.into_http().unwrap();
    kxed::tokio::spawn(async move { kxed::http::serve(listener, router).await });
    (address, receiver)
}

/// 退避压到 10ms：用尽 3 次只要几十毫秒，缺省的 10 次与 500ms 在这里等不起。
async fn start(address: SocketAddr, max_attempts: u32) -> TestApp {
    let loader = kxed::testing::config()
        .with_override("webhooks.subscriber.secret", SECRET)
        .unwrap()
        .with_override(
            "webhook_delivery.url",
            format!("http://{address}/hooks/orders"),
        )
        .unwrap()
        .with_override("webhook_delivery.max_attempts", max_attempts)
        .unwrap()
        .with_override("webhook_delivery.backoff_ms", 10)
        .unwrap();
    TestApp::start(super::app().config(loader)).await.unwrap()
}

async fn ship(app: &TestApp, order: u64) {
    app.post(&format!("/orders/{order}/shipped"))
        .await
        .assert_status(202);
}

/// 退避等待中的重试不在积压里，`drain_tasks` 不会等它：先等订阅方收到预期的请求数，再等最后一次 attempt 结算。
async fn settle(app: &TestApp, receiver: &Receiver, requests: usize) -> DrainReport {
    app.wait_until("the subscriber received every attempt", |_| {
        receiver.count() >= requests
    })
    .await;
    app.drain_tasks().await
}
