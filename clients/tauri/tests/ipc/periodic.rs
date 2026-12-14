//! 周期复查循环：跨过一个 `idle_timeout` 后本机调用仍放行，失败后在快照到期前多次重试。

use crate::network::Link;
use crate::support::{
    desktop, expired, keychain, remote, remote_probed, sign_in, until, whoami, Local, Probe,
};
use serde_json::json;
use std::time::{Duration, Instant};

/// 循环每 `IDLE / 2` 复查一次，三次复查跨过 1.5 个 `IDLE`；失败后每 `IDLE / 8` 重试，到期前有四次机会。
const IDLE: Duration = Duration::from_secs(2);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_periodic_recheck_keeps_local_calls_working_across_an_idle_timeout() {
    let probe = Probe::default();
    let (mut far, address) = remote_probed(true, probe.clone()).await;
    let mut near = Local {
        idle: Some(IDLE),
        ..Local::mixed(&address)
    }
    .boot()
    .await;
    let keychain = keychain();
    let desktop = desktop(&near, &keychain);
    sign_in(&desktop, "ann").await;
    let signed_in = Instant::now();
    let after_sign_in = probe.currents();
    let polling = desktop.spawn_recheck();

    until(async || {
        assert_eq!(
            whoami(&desktop).await,
            Ok(json!("ann")),
            "the snapshot never lapses while the loop runs"
        );
        probe.currents() >= after_sign_in + 3
    })
    .await;
    polling.abort();
    assert!(
        signed_in.elapsed() > IDLE,
        "the loop ran past one idle timeout"
    );
    assert!(
        keychain.load().unwrap().is_some(),
        "rechecks keep the sign-in"
    );
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_recheck_is_retried_before_the_snapshot_expires() {
    let (mut far, address) = remote(true).await;
    let link = Link::to(&address, true).await;
    let mut near = Local {
        idle: Some(IDLE),
        ..Local::mixed(&link.address)
    }
    .boot()
    .await;
    let desktop = desktop(&near, &keychain());
    sign_in(&desktop, "ann").await;

    link.set_open(false);
    let before = link.attempts();
    let polling = desktop.spawn_recheck();
    until(async || expired(&desktop).await).await;
    let tried = link.attempts() - before;
    assert!(
        tried >= 3,
        "the recheck fails at IDLE / 2 and is retried before IDLE, got {tried} attempts"
    );

    link.set_open(true);
    until(async || !expired(&desktop).await).await;
    assert_eq!(whoami(&desktop).await, Ok(json!("ann")));
    polling.abort();
    near.shutdown().await.unwrap();
    far.shutdown().await.unwrap();
}
