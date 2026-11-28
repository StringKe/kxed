//! `ctx.subscribe_topic`：服务端代码经本进程 topic 表收到 broadcast，读得慢时在有界队列处丢新消息并计数，订阅流（裸读、`into_events` 或交给 `Streamed`）都以 `topic_lagged` 结束，客户端重新订阅后继续收到。

use futures_util::{FutureExt, StreamExt};
use kxed::app::Running;
use kxed::prelude::*;
use kxed::presence::{TopicMessage, TopicSubscription};
use kxed_core::testing::EVENT_LIMIT;
use std::time::Duration;

const QUEUE: usize = 64;
const OVERFLOW: usize = 8;

#[event]
pub struct TopicShipped {
    pub order: u64,
}

fn app() -> App {
    App::new().config(crate::ephemeral::config())
}

async fn dropped(running: &Running) -> u64 {
    let metrics = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client")
        .get(format!("http://{}/metrics", running.http_addr()))
        .send()
        .await
        .expect("metrics")
        .text()
        .await
        .expect("metrics body");
    metrics
        .lines()
        .find_map(|line| line.strip_prefix("kxed_topic_subscription_drop_total "))
        .and_then(|value| value.trim().parse().ok())
        .expect("the drop counter is exported before any drop")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn subscribe_topic_receives_broadcasts() {
    let running = app().start().await.expect("start");
    let mut orders = running.app().subscribe_topic("orders").expect("subscribe");
    let mut other = running
        .app()
        .subscribe_topic("invoices")
        .expect("subscribe");
    running
        .app()
        .broadcast("orders", TopicShipped { order: 42 })
        .await
        .expect("broadcast");

    let message = tokio::time::timeout(EVENT_LIMIT, orders.next())
        .await
        .expect("a message in time")
        .expect("the subscription stays open")
        .expect("nothing was dropped");
    assert_eq!(message.topic, "orders");
    assert!(message.is("TopicShipped"));
    assert_eq!(message.decode::<TopicShipped>().expect("decode").order, 42);
    // 见证：orders 的广播先发，若错投到 invoices，这个订阅先读到的就是它而不是 7。
    running
        .app()
        .broadcast("invoices", TopicShipped { order: 7 })
        .await
        .expect("broadcast");
    let witness = tokio::time::timeout(EVENT_LIMIT, other.next())
        .await
        .expect("a message in time")
        .expect("the subscription stays open")
        .expect("nothing was dropped");
    assert_eq!(witness.topic, "invoices");
    assert_eq!(witness.decode::<TopicShipped>().expect("decode").order, 7);

    drop(orders);
    tokio::time::timeout(EVENT_LIMIT, async {
        while running.app().topic_connection_count_local("orders") != 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("dropping the subscription leaves the topic");
    running.shutdown().await.expect("shutdown");
    let ended = tokio::time::timeout(EVENT_LIMIT, other.next()).await;
    assert!(ended.expect("the stream ends after shutdown").is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn subscribe_topic_drops_and_counts_when_the_queue_is_full() {
    let running = app().start().await.expect("start");
    let baseline = dropped(&running).await;
    let mut slow = running.app().subscribe_topic("orders").expect("subscribe");
    for order in 0..(QUEUE + OVERFLOW) as u64 {
        running
            .app()
            .broadcast("orders", TopicShipped { order })
            .await
            .expect("the slow subscriber does not make broadcast busy");
    }
    tokio::time::timeout(EVENT_LIMIT, async {
        while dropped(&running).await < baseline + OVERFLOW as u64 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the overflow is counted");
    assert_eq!(dropped(&running).await, baseline + OVERFLOW as u64);

    let mut kept: Vec<TopicMessage> = Vec::new();
    while let Some(Some(Ok(message))) = slow.next().now_or_never() {
        kept.push(message);
    }
    let orders: Vec<u64> = kept
        .iter()
        .map(|message| message.decode::<TopicShipped>().expect("decode").order)
        .collect();
    assert_eq!(orders, (0..QUEUE as u64).collect::<Vec<_>>());
    running.shutdown().await.expect("shutdown");
}

/// 订阅后一直不读，广播超出缓冲 `OVERFLOW` 条并等到这些丢帧都已计数，此时订阅一定已被标为丢帧。
async fn overflowed(running: &Running, topic: &str) -> TopicSubscription {
    let baseline = dropped(running).await;
    let subscription = running.app().subscribe_topic(topic).expect("subscribe");
    for order in 0..(QUEUE + OVERFLOW) as u64 {
        running
            .app()
            .broadcast(topic, TopicShipped { order })
            .await
            .expect("broadcast");
    }
    tokio::time::timeout(EVENT_LIMIT, async {
        while dropped(running).await < baseline + OVERFLOW as u64 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the overflow is counted");
    subscription
}

/// 裸订阅同样不会无声丢帧：已入队的 64 条先交付，随后是 `topic_lagged` 错误，之后流结束。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_bare_lagged_subscription_delivers_the_queue_then_reports_topic_lagged() {
    let running = app().start().await.expect("start");
    let mut subscription = overflowed(&running, "bare").await;
    for expected in 0..QUEUE as u64 {
        let message = subscription
            .next()
            .await
            .expect("a queued message")
            .expect("not lagged yet");
        assert_eq!(
            message.decode::<TopicShipped>().expect("decode").order,
            expected
        );
    }
    let lagged = tokio::time::timeout(EVENT_LIMIT, subscription.next())
        .await
        .expect("the lag is reported in time")
        .expect("an error item")
        .expect_err("topic_lagged after the queued messages");
    assert_eq!(lagged.code(), Some("topic_lagged"));
    assert!(subscription.next().await.is_none());
    running.shutdown().await.expect("shutdown");
}

/// 返回 `Streamed` 的常见写法：裸订阅逐条 `decode` 后交给 `Streamed::new`，丢帧照样以 `topic_lagged` 到达消费端。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_mapped_subscription_inside_streamed_reports_topic_lagged() {
    let running = app().start().await.expect("start");
    let subscription = overflowed(&running, "streamed").await;
    let mut streamed = Streamed::new(
        subscription.map(|message| message.and_then(|message| message.decode::<TopicShipped>())),
    );
    let mut delivered = 0;
    let lagged = loop {
        let next = tokio::time::timeout(EVENT_LIMIT, streamed.next()).await;
        match next.expect("the stream reports the lag in time") {
            Some(Ok(_)) => delivered += 1,
            Some(Err(error)) => break error,
            None => panic!("the stream ended without reporting topic_lagged"),
        }
    };
    assert_eq!(delivered, QUEUE);
    assert_eq!(lagged.code(), Some("topic_lagged"));
    assert!(streamed.next().await.is_none());
    running.shutdown().await.expect("shutdown");
}

/// 客户端收到 `topic_lagged` 后重新订阅：新订阅没有丢过帧，收到之后广播的消息。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn subscribing_again_after_topic_lagged_receives_later_messages() {
    let running = app().start().await.expect("start");
    let mut stale = overflowed(&running, "resume")
        .await
        .into_events::<TopicShipped>();
    let lagged = loop {
        match tokio::time::timeout(EVENT_LIMIT, stale.next()).await {
            Ok(Some(Ok(_))) => {}
            Ok(Some(Err(error))) => break error,
            Ok(None) => panic!("the subscription ended without reporting topic_lagged"),
            Err(_) => panic!("topic_lagged did not arrive within EVENT_LIMIT"),
        }
    };
    assert_eq!(lagged.code(), Some("topic_lagged"));
    drop(stale);

    let mut fresh = running
        .app()
        .subscribe_topic("resume")
        .expect("subscribe again")
        .into_events::<TopicShipped>();
    running
        .app()
        .broadcast("resume", TopicShipped { order: 1000 })
        .await
        .expect("broadcast");
    let event = tokio::time::timeout(EVENT_LIMIT, fresh.next())
        .await
        .expect("a message in time")
        .expect("the subscription stays open")
        .expect("the new subscription has not lagged");
    assert_eq!(event.order, 1000);
    running.shutdown().await.expect("shutdown");
}

/// subscription 的写法：已入队的 64 条先交付，丢过帧的订阅随后以 `topic_lagged` 结束，之后没有元素。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_lagged_subscription_delivers_the_queue_then_reports_topic_lagged() {
    let running = app().start().await.expect("start");
    let subscription = overflowed(&running, "lagging").await;

    let mut events = subscription.into_events::<TopicShipped>();
    for expected in 0..QUEUE as u64 {
        let event = events
            .next()
            .await
            .expect("a queued event")
            .expect("decoded");
        assert_eq!(event.order, expected);
    }
    let lagged = tokio::time::timeout(EVENT_LIMIT, events.next())
        .await
        .expect("the lag is reported in time")
        .expect("an error item");
    let Err(lagged) = lagged else {
        panic!("expected topic_lagged after the queued events");
    };
    assert_eq!(lagged.code(), Some("topic_lagged"));
    assert!(events.next().await.is_none());
    running.shutdown().await.expect("shutdown");
}
