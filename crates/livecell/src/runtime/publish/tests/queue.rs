//! 页锁队列上的 info：顺序、排队上限、拒绝只摘一页，以及 handler 内对自身 topic 发布不自锁。

use super::{cell, command, feed_runtime, morph_html, next_push, open, until, TOPIC};
use crate::{ClientKind, Effect, LivecellLimits, Viewer};
use serde_json::json;

#[tokio::test]
async fn a_page_handles_messages_in_publish_order_after_the_command_holding_its_lock() {
    let runtime = feed_runtime(LivecellLimits::default());
    let alice = Viewer::authenticated("alice");
    let (mounted, mut socket) = open(&runtime, "/feed", &alice).await;
    let cell = cell(&runtime, &mounted.page);
    let busy = cell.lock().await;
    for value in 1..=3 {
        assert_eq!(runtime.publish(TOPIC, "added", value).await.unwrap(), 1);
    }
    drop(busy);
    for expected in ["[1]", "[1, 2]", "[1, 2, 3]"] {
        assert!(morph_html(&next_push(&mut socket).await).contains(expected));
    }
}

#[tokio::test]
async fn a_full_page_queue_skips_the_message_for_that_page() {
    let limits = LivecellLimits {
        max_queued_commands_per_page: 1,
        ..LivecellLimits::default()
    };
    let runtime = feed_runtime(limits);
    let alice = Viewer::authenticated("alice");
    let (mounted, _socket) = open(&runtime, "/feed", &alice).await;
    let cell = cell(&runtime, &mounted.page);
    let busy = cell.lock().await;
    let queued = tokio::spawn({
        let runtime = runtime.clone();
        let message = command(&mounted, ClientKind::Event, "quiet", mounted.revision);
        let alice = alice.clone();
        async move { runtime.handle(message, &alice).await }
    });
    for _ in 0..64 {
        tokio::task::yield_now().await;
    }
    assert_eq!(runtime.publish(TOPIC, "added", 5).await.unwrap(), 1);
    until(|| runtime.metrics_snapshot().command_busy_reject_total == 1).await;
    drop(busy);
    queued.await.unwrap().unwrap();

    let shown = command(&mounted, ClientKind::Event, "show", mounted.revision + 1);
    let response = runtime.handle(shown, &alice).await.unwrap();
    assert!(
        matches!(&response.effects[0], Effect::Morph { html, .. } if html.contains("alice saw [0]"))
    );
}

#[tokio::test]
async fn a_forbidden_info_retires_only_that_page() {
    let runtime = feed_runtime(LivecellLimits::default());
    let alice = Viewer::authenticated("alice");
    let (_, mut alice_socket) = open(&runtime, "/feed", &alice).await;
    let (mallory_page, _) = open(&runtime, "/feed", &Viewer::authenticated("mallory")).await;

    assert_eq!(runtime.publish(TOPIC, "added", 3).await.unwrap(), 2);

    assert!(morph_html(&next_push(&mut alice_socket).await).contains("alice saw [3]"));
    until(|| {
        !runtime
            .inner
            .pages
            .read()
            .unwrap()
            .contains_key(&mallory_page.page)
    })
    .await;
    assert_eq!(runtime.metrics_snapshot().pages, 1);
}

#[tokio::test]
async fn a_handler_can_publish_to_a_topic_its_own_page_subscribes_to() {
    let runtime = feed_runtime(LivecellLimits::default());
    let alice = Viewer::authenticated("alice");
    let (mounted, mut socket) = open(&runtime, "/feed", &alice).await;
    let message = command(&mounted, ClientKind::Event, "publish", mounted.revision);

    let response = runtime.handle(message, &alice).await.unwrap();

    assert_eq!(response.returns, vec![json!(1)]);
    assert!(morph_html(&next_push(&mut socket).await).contains("alice saw [9]"));
}
