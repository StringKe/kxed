use super::{change, connect, get_text, next_json, spawn, until_text, wait_live_nodes, Socket};
use serde_json::Value;
use std::time::Duration;
use tokio::time::Instant;

/// membership 移出崩溃进程后，离开帧最迟在一个 Presence reconcile 周期（250ms）内送达订阅者。
const LEAVE_AFTER_REMOVAL: Duration = Duration::from_millis(250);

/// 读下一帧并记下收到的时刻。
async fn next_json_at(socket: &mut Socket) -> (Value, Instant) {
    let frame = next_json(socket).await;
    (frame, Instant::now())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sigkilled_process_leaves_presence_once_on_every_surviving_process() {
    let directory = tempfile::tempdir().expect("tempdir");
    let first = spawn(directory.path(), "first", None).await;
    let seed = first.addrs.fabric_gossip;
    let second = spawn(directory.path(), "second", seed).await;
    let crashed = spawn(directory.path(), "crashed", seed).await;
    for node in [&first, &second, &crashed] {
        wait_live_nodes(node, 3).await;
    }

    let mut observers = Vec::new();
    for survivor in [&first, &second] {
        let mut observer = connect(survivor, "/watch").await;
        until_text(&mut observer, "watching").await;
        observers.push(observer);
    }
    let mut tracker = connect(&crashed, "/track").await;
    until_text(&mut tracker, "tracked").await;
    for (observer, survivor) in observers.iter_mut().zip([&first, &second]) {
        assert_eq!(next_json(observer).await, change("joined", "crashed"));
        assert_eq!(
            get_text(survivor.http(), "/members").await,
            r#"crashed={"name":"crashed"}"#
        );
    }

    // SIGKILL 不撤销跟踪也不宣告 Departing，存活进程只能等 membership 判死后移除这名成员。
    drop(crashed);
    let [first_observer, second_observer] = &mut observers[..] else {
        unreachable!("two survivors")
    };
    let (first_removed, (first_leave, first_left), second_removed, (second_leave, second_left)) = tokio::join!(
        wait_live_nodes(&first, 2),
        next_json_at(first_observer),
        wait_live_nodes(&second, 2),
        next_json_at(second_observer),
    );
    for (leave, left, removed) in [
        (first_leave, first_left, first_removed),
        (second_leave, second_left, second_removed),
    ] {
        assert_eq!(leave, change("left", "crashed"));
        let lag = left.saturating_duration_since(removed);
        assert!(
            lag <= LEAVE_AFTER_REMOVAL,
            "the leave arrived {lag:?} after membership removed the process"
        );
    }
    for survivor in [&first, &second] {
        assert_eq!(get_text(survivor.http(), "/members").await, "");
    }

    // 下一名成员的加入是每个订阅者在离开之后收到的下一帧，期间没有第二次离开。
    let mut late = connect(&first, "/track").await;
    until_text(&mut late, "tracked").await;
    for observer in &mut observers {
        assert_eq!(next_json(observer).await, change("joined", "first"));
    }
    drop(tracker);
}
