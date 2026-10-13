//! 三个 relay 子进程，父进程持续提交变更期间 SIGKILL 一个、SIGSTOP 另一个超过三倍租约再恢复。

use super::{
    assert_index_matches, drained, setup, teardown, write, Churn, Endpoints, Relays, LEASE,
};
use std::time::{Duration, Instant};

const RUN: Duration = Duration::from_secs(12);

#[tokio::test]
#[ignore = "requires KXED_TEST_SEARCH_DATABASE_URL and KXED_TEST_SEARCH_ELASTICSEARCH_URL"]
async fn relays_survive_kill_and_stop() {
    let ends = Endpoints::from_env("kxed_search_proc", "kxedp");
    let (db, search) = setup(&ends).await;
    let mut relays = Relays::spawn(&[ends.clone(), ends.clone(), ends.clone()]);
    let mut churn = Churn::new();
    let started = Instant::now();
    let (mut killed, mut stopped, mut resumed) = (false, false, false);
    while started.elapsed() < RUN {
        let (id, rev) = churn.next();
        write(&db, &search, id, rev, false).await;
        let elapsed = started.elapsed();
        if !killed && elapsed > LEASE {
            relays.kill(0);
            killed = true;
        }
        if !stopped && elapsed > LEASE + LEASE / 2 {
            relays.signal(1, "-STOP");
            stopped = true;
        }
        if !resumed && elapsed > LEASE + LEASE / 2 + LEASE * 3 {
            relays.signal(1, "-CONT");
            resumed = true;
        }
    }
    drained(&search, "the backlog to drain after kill and stop").await;
    assert_index_matches(&db, &search).await;
    drop(relays);
    teardown(&ends, &search).await;
}
