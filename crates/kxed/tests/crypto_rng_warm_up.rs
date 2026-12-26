//! 应用就绪后第一次取 aws-lc 随机数，不再承担熵源初始化。
//! 初始化全进程只做一次，所以独立成单独的测试 target，且只放这一条用例。
#![cfg(feature = "tls")]

use std::time::{Duration, Instant};

use kxed::prelude::*;

/// 初始化约 20 毫秒，之后每次只要几微秒；取两者之间，留足调度抖动。
const LIMIT: Duration = Duration::from_millis(2);

#[tokio::test]
async fn first_random_after_start_does_not_pay_for_entropy_setup() {
    let loader = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .and_then(|loader| loader.with_override("fabric.cluster.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("fabric.gossip.bind", "127.0.0.1:0"))
        .and_then(|loader| loader.with_override("server.http.bind", "127.0.0.1:0"))
        .expect("overrides");
    let running = App::new().config(loader).start().await.expect("start app");

    let started = Instant::now();
    aws_lc_rs::rand::fill(&mut [0u8; 16]).expect("random bytes");
    let first = started.elapsed();

    running.shutdown().await.expect("shutdown");
    assert!(first < LIMIT, "就绪后第一次取随机数用了 {first:?}");
}
