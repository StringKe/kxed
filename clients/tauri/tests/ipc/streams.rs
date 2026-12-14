//! 流的取消、刷新与未确认窗口。`test.local.slow` 每 20ms 产出一个元素。

use crate::support::{call, code, desktop, keychain, kinds, stream, until, Frames, Local};
use kxed_core::testing::EVENT_LIMIT;
use kxed_tauri::{Desktop, DesktopOptions, WINDOW};
use serde_json::Value;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 取消令牌置位后帧必须在这个期限内停止：设计要求 100ms。
const CANCEL_BOUND: Duration = Duration::from_millis(100);

/// 取消后再观察这么久，覆盖 3 个元素周期，足够看出 producer 是否还在产出。
const SETTLE: Duration = Duration::from_millis(60);

fn frames() -> Frames {
    Arc::new(Mutex::new(Vec::new()))
}

fn count(frames: &Frames) -> usize {
    frames.lock().unwrap().len()
}

fn open(
    desktop: &Desktop,
    name: &'static str,
    call_id: &'static str,
    frames: &Frames,
) -> tokio::task::JoinHandle<Result<Value, Value>> {
    let desktop = desktop.clone();
    let frames = frames.clone();
    tokio::spawn(async move { stream(&desktop, name, call_id, &frames).await })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancel_stops_the_frames_at_once_and_the_producer_at_the_next_element() {
    let mut near = Local::only().boot().await;
    let desktop = desktop(&near, &keychain());
    let received = frames();
    let running = open(&desktop, "test.local.slow", "slow", &received);
    until(async || count(&received) >= 3).await;

    let cancelled = Instant::now();
    desktop.cancel("main", "slow");
    let ended = tokio::time::timeout(CANCEL_BOUND, running).await;
    assert!(
        ended.is_ok(),
        "the call ends within {CANCEL_BOUND:?} of the cancel"
    );
    assert!(cancelled.elapsed() < CANCEL_BOUND);
    let delivered = count(&received);
    let produced = crate::produced();
    tokio::time::sleep(SETTLE).await;
    assert_eq!(count(&received), delivered, "no frame after the cancel");
    assert!(
        crate::produced() <= produced + 1,
        "the producer stops at the next element boundary"
    );
    assert_eq!(desktop.open_calls(), 0);
    near.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_page_load_cancels_every_stream_of_that_webview() {
    let mut near = Local::only().boot().await;
    let desktop = desktop(&near, &keychain());
    let first = frames();
    let second = frames();
    let one = open(&desktop, "test.local.slow", "one", &first);
    let two = open(&desktop, "test.local.flood", "two", &second);
    until(async || count(&first) >= 1 && count(&second) >= 1).await;
    desktop.cancel_webview("main");
    assert!(tokio::time::timeout(CANCEL_BOUND, one).await.is_ok());
    assert!(tokio::time::timeout(CANCEL_BOUND, two).await.is_ok());
    assert_eq!(desktop.open_calls(), 0);
    near.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn unacknowledged_frames_stop_at_the_window_and_an_ack_releases_more() {
    let mut near = Local::only().boot().await;
    let desktop = desktop(&near, &keychain());
    let received = frames();
    let running = open(&desktop, "test.local.flood", "flood", &received);
    until(async || count(&received) == WINDOW).await;
    tokio::time::sleep(SETTLE).await;
    assert_eq!(
        count(&received),
        WINDOW,
        "the producer waits once the window is full"
    );
    desktop.ack("main", "flood", 32);
    until(async || count(&received) == WINDOW + 32).await;
    desktop.ack("main", "flood", 1_000_000);
    until(async || count(&received) == WINDOW * 2 + 32).await;
    tokio::time::sleep(SETTLE).await;
    assert_eq!(
        count(&received),
        WINDOW * 2 + 32,
        "an oversized ack does not widen the window"
    );
    desktop.cancel("main", "flood");
    running.await.unwrap().unwrap();
    near.shutdown().await.unwrap();
}

/// 生产里是 30 秒的 `LAG_LIMIT`，这里只缩短期限，路径相同。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_subscription_that_never_acks_gets_topic_lagged_and_closes() {
    let mut near = Local::only().boot().await;
    let options = DesktopOptions::new().lag_limit(Duration::from_millis(100));
    let desktop = Desktop::new(near.app(), keychain(), options).unwrap();
    let received = frames();
    let running = open(&desktop, "test.local.flood", "flood", &received);
    let ended = tokio::time::timeout(EVENT_LIMIT, running).await;
    ended
        .expect("the call closes once the lag limit passes")
        .unwrap()
        .unwrap();

    let kinds = kinds(&received);
    assert_eq!(kinds.len(), WINDOW + 1, "{kinds:?}");
    assert!(kinds[..WINDOW].iter().all(|kind| kind == "item"));
    assert_eq!(kinds[WINDOW], "error");
    let last = received.lock().unwrap().last().cloned().unwrap();
    assert_eq!(last["payload"]["error"], "topic_lagged");
    assert_eq!(last["payload"]["status"], 503);
    assert_eq!(desktop.open_calls(), 0);
    near.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stream_refused_before_it_opens_carries_the_http_status() {
    let mut near = Local::only().boot().await;
    let desktop = desktop(&near, &keychain());
    let received = frames();
    open(&desktop, "test.local.count", "refused", &received)
        .await
        .unwrap()
        .unwrap();

    assert_eq!(kinds(&received), ["error"]);
    let only = received.lock().unwrap()[0].clone();
    assert_eq!(only["payload"]["status"], 401, "{only}");
    near.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_stream_without_a_channel_is_rejected() {
    let mut near = Local::only().boot().await;
    let desktop = desktop(&near, &keychain());
    let rejected = call(&desktop, "test.local.flood", Value::Null)
        .await
        .unwrap_err();
    assert_eq!(code(&rejected), (400, "rpc_channel_required"));
    near.shutdown().await.unwrap();
}
