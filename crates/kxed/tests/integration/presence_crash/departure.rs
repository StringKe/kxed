use super::{connect, get_text, spawn, until_text, wait_live_nodes, Node, POLL};
use kxed_core::testing::EVENT_LIMIT;
use std::time::Duration;
use tokio::time::Instant;

/// membership 移出崩溃进程后，成员表在一个 Presence reconcile 周期（250ms）内去掉它；计入 20ms HTTP 轮询采样与共享 runner 调度抖动后按 500ms 判定。
const LEAVE_AFTER_REMOVAL: Duration = Duration::from_millis(500);

/// 轮询 `/members` 直到它等于 `expected`，返回观察到的时刻。
async fn wait_members(node: &Node, expected: &str) -> Instant {
    let seen = tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            if get_text(node.http(), "/members").await == expected {
                return Instant::now();
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await;
    seen.unwrap_or_else(|_| panic!("members never became {expected:?}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sigkilled_process_leaves_the_presence_table_once_on_every_surviving_process() {
    let directory = tempfile::tempdir().expect("tempdir");
    let first = spawn(directory.path(), "first", None).await;
    let seed = first.addrs.fabric_gossip;
    let second = spawn(directory.path(), "second", seed).await;
    let crashed = spawn(directory.path(), "crashed", seed).await;
    for node in [&first, &second, &crashed] {
        wait_live_nodes(node, 3).await;
    }

    let mut tracker = connect(&crashed, "/track").await;
    until_text(&mut tracker, "tracked").await;
    for survivor in [&first, &second] {
        wait_members(survivor, r#"crashed={"name":"crashed"}"#).await;
    }

    // SIGKILL 不撤销跟踪也不宣告 Departing，存活进程只能等 membership 判死后移除这名成员。
    drop(crashed);
    let (first_removed, first_left, second_removed, second_left) = tokio::join!(
        wait_live_nodes(&first, 2),
        wait_members(&first, ""),
        wait_live_nodes(&second, 2),
        wait_members(&second, ""),
    );
    for (left, removed) in [(first_left, first_removed), (second_left, second_removed)] {
        let lag = left.saturating_duration_since(removed);
        assert!(
            lag <= LEAVE_AFTER_REMOVAL,
            "the member left {lag:?} after membership removed the process"
        );
    }
    drop(tracker);
}
