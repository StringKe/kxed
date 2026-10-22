//! `ctx.subscribe_topic`：服务端代码经本进程 topic 表收到 broadcast，读得慢时在有界队列处丢新消息并计数。

use futures_util::{FutureExt, StreamExt};
use kxed::app::Running;
use kxed::prelude::*;
use kxed::presence::TopicMessage;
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
        .expect("the subscription stays open");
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
        .expect("the subscription stays open");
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
    assert_eq!(ended.expect("the stream ends after shutdown"), None);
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
    while let Some(Some(message)) = slow.next().now_or_never() {
        kept.push(message);
    }
    let orders: Vec<u64> = kept
        .iter()
        .map(|message| message.decode::<TopicShipped>().expect("decode").order)
        .collect();
    assert_eq!(orders, (0..QUEUE as u64).collect::<Vec<_>>());
    running.shutdown().await.expect("shutdown");
}
