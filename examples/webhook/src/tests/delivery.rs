//! 投递的结局：签名被对方验过、失败按 Task 重试、重试用尽进死信、对方拒收直接进死信、重复发货只投递一次。

use super::{settle, ship, start, subscriber, SECRET};
use kxed::crypto::{Webhook, WebhookScheme};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::task::DeadLetterQuery;
use kxed::testing::{DrainReport, TestApp};

/// `DrainReport` 是 non-exhaustive，按（成功、失败、死信）三元组比较。
fn settled(report: DrainReport) -> (u64, u64, u64) {
    (report.succeeded, report.failed, report.dead)
}

/// 死信里的失败文本区分两种结局：重试用尽写次数，对方拒收写 `Task failed`；后半句是 `ctx.http()` 的固定文案。
async fn dead_reasons(app: &TestApp) -> Vec<String> {
    let page = app
        .tasks()
        .unwrap()
        .dead_letters(DeadLetterQuery::default())
        .await
        .unwrap();
    page.letters
        .into_iter()
        .map(|letter| letter.failure.expect("a readable failure").message)
        .collect()
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_shipped_order_is_delivered_with_a_signature_the_subscriber_verifies() {
    let (address, receiver) = subscriber(SECRET, &[]).await;
    let app = start(address, 3).await;
    ship(&app, 42).await;
    assert_eq!(settled(settle(&app, &receiver, 1).await), (1, 0, 0));

    assert_eq!(receiver.verified(), [true]);
    let (headers, body) = receiver.last();
    let payload: Value = kxed::serde_json::from_slice(&body).unwrap();
    assert_eq!(
        payload,
        json!({ "id": "order-shipped-42", "type": "order.shipped", "order": 42 })
    );
    assert_eq!(headers["content-type"], "application/json");
    let webhook = Webhook::new(WebhookScheme::Kxed, SECRET).unwrap();
    webhook.verify(&headers, &body).unwrap();
    assert!(
        webhook.verify(&headers, b"{\"order\":43}").is_err(),
        "the signature covers the exact body"
    );
    app.shutdown().await.unwrap();
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn transient_failures_are_retried_and_every_attempt_is_signed() {
    let (address, receiver) = subscriber(SECRET, &[503, 502]).await;
    let app = start(address, 5).await;
    ship(&app, 7).await;
    let report = settle(&app, &receiver, 3).await;

    assert_eq!(receiver.verified(), [true, true, true]);
    assert_eq!(settled(report), (1, 0, 0));
    let bodies = receiver.bodies();
    assert!(
        bodies.windows(2).all(|pair| pair[0] == pair[1]),
        "every attempt carries the same event id: {bodies:?}"
    );
    assert!(dead_reasons(&app).await.is_empty());
    app.shutdown().await.unwrap();
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn an_unavailable_subscriber_exhausts_the_retries_and_the_delivery_is_dead_lettered() {
    let (address, receiver) = subscriber(SECRET, &[503; 8]).await;
    let app = start(address, 3).await;
    ship(&app, 9).await;
    let report = settle(&app, &receiver, 3).await;

    assert_eq!(receiver.count(), 3, "max_attempts counts the first request");
    assert_eq!(settled(report), (0, 0, 1));
    assert_eq!(
        dead_reasons(&app).await,
        ["Task exhausted 3 attempts: upstream service is unavailable"]
    );
    app.shutdown().await.unwrap();
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_refusal_is_dead_lettered_without_retrying() {
    let (address, receiver) = subscriber(SECRET, &[410]).await;
    let app = start(address, 5).await;
    ship(&app, 11).await;
    let report = settle(&app, &receiver, 1).await;

    assert_eq!(receiver.count(), 1);
    assert_eq!(settled(report), (0, 0, 1));
    assert_eq!(
        dead_reasons(&app).await,
        ["Task failed: upstream service rejected the request"]
    );
    app.shutdown().await.unwrap();
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_subscriber_with_another_secret_rejects_the_signature() {
    let (address, receiver) = subscriber("another-agreed-secret", &[]).await;
    let app = start(address, 5).await;
    ship(&app, 13).await;
    let report = settle(&app, &receiver, 1).await;

    assert_eq!(receiver.verified(), [false], "401 is not retried");
    assert_eq!(settled(report), (0, 0, 1));
    assert_eq!(
        dead_reasons(&app).await,
        ["Task failed: upstream service rejected the request"]
    );
    app.shutdown().await.unwrap();
}

/// 21 号发货两次、22 号一次：订阅方恰好收到两份，第二个 21 号被提交键挡下。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn shipping_the_same_order_twice_delivers_once() {
    let (address, receiver) = subscriber(SECRET, &[]).await;
    let app = start(address, 3).await;
    for order in [21, 21, 22] {
        ship(&app, order).await;
    }
    settle(&app, &receiver, 2).await;

    let mut orders: Vec<u64> = receiver
        .bodies()
        .iter()
        .map(|body| kxed::serde_json::from_slice::<Value>(body).unwrap()["order"].as_u64())
        .map(Option::unwrap)
        .collect();
    orders.sort_unstable();
    assert_eq!(orders, [21, 22]);
    app.shutdown().await.unwrap();
}
