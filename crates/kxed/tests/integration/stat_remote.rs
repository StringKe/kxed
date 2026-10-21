//! `stat --remote` 与 `--cluster` 连到运行中进程的 management `/stat`：路径、JSON 字段与退出码由真实端点与命令两端一起证明。

use kxed::config::ConfigLoader;
use kxed::prelude::*;
use kxed::serde_json::{self, Value};
use kxed::testing::CommandOutcome;
use std::net::SocketAddr;

async fn stat(argv: &[&str]) -> CommandOutcome {
    App::new()
        .without_logging()
        .config(ConfigLoader::testing())
        .call(std::iter::once("stat").chain(argv.iter().copied()))
        .await
}

fn document(outcome: &CommandOutcome) -> Value {
    serde_json::from_str(&outcome.stdout).unwrap_or_else(|error| {
        panic!(
            "stdout is not one JSON document ({error}): {}",
            outcome.stdout
        )
    })
}

/// 绑定后立即释放的回环端口，连接会被拒绝。
fn closed_port() -> SocketAddr {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    listener.local_addr().expect("local addr")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stat_remote_reads_the_snapshot_of_a_running_process() {
    let running = App::new()
        .config(crate::ephemeral::config())
        .management_bind("127.0.0.1:0".parse().unwrap())
        .start()
        .await
        .expect("start");
    let management = running
        .management_addr()
        .expect("management listener")
        .to_string();
    let pid = u64::from(std::process::id());

    let one = stat(&["--remote", management.as_str(), "--json"]).await;
    assert_eq!(one.code, 0, "{}", one.stderr);
    let one = document(&one);
    assert_eq!(
        (
            one["total"]["nodes"].as_u64(),
            one["total"]["reachable"].as_u64()
        ),
        (Some(1), Some(1)),
        "{one}"
    );
    assert_eq!(one["nodes"][0]["node"], management.as_str(), "{one}");
    assert_eq!(
        one["nodes"][0]["stat"]["process"]["pid"].as_u64(),
        Some(pid),
        "{one}"
    );
    assert!(one["nodes"][0]["error"].is_null(), "{one}");

    let cluster = stat(&["--remote", management.as_str(), "--cluster", "--json"]).await;
    assert_eq!(cluster.code, 0, "{}", cluster.stderr);
    let cluster = document(&cluster);
    assert_eq!(
        (
            cluster["total"]["nodes"].as_u64(),
            cluster["total"]["reachable"].as_u64()
        ),
        (Some(1), Some(1)),
        "{cluster}"
    );
    assert_eq!(
        cluster["nodes"][0]["stat"]["process"]["pid"].as_u64(),
        Some(pid),
        "{cluster}"
    );
    assert_eq!(
        cluster["total"]["fabric_live"],
        serde_json::json!([1]),
        "{cluster}"
    );

    let unreachable = closed_port().to_string();
    let mixed = stat(&[
        "--remote",
        management.as_str(),
        "--remote",
        unreachable.as_str(),
    ])
    .await;
    assert_eq!(mixed.code, 69, "{}", mixed.stderr);
    assert!(mixed.stdout.contains("TOTAL"), "{}", mixed.stdout);
    assert!(
        mixed.stdout.contains("ERROR: cannot connect"),
        "{}",
        mixed.stdout
    );

    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stat_remote_exits_unavailable_when_no_node_answers() {
    let unreachable = closed_port().to_string();
    for argv in [
        &["--remote", unreachable.as_str(), "--json"][..],
        &["--remote", unreachable.as_str(), "--cluster", "--json"][..],
    ] {
        let outcome = stat(argv).await;
        assert_eq!(outcome.code, 69, "{argv:?}: {}", outcome.stderr);
        let document = document(&outcome);
        assert_eq!(
            document["total"]["reachable"].as_u64(),
            Some(0),
            "{argv:?}: {document}"
        );
        let error = document["nodes"][0]["error"].as_str().unwrap_or_default();
        assert!(error.contains("cannot connect"), "{argv:?}: {document}");
    }
}
