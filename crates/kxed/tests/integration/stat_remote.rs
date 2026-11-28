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

/// 端口 0 上不可能有监听者，连接在 Linux 与 macOS 上都立即失败。释放后的临时端口会被并行用例重新监听；
/// 只 bind 不 listen 的端口在 macOS 上不回 RST，连接挂到命令超时，两者都不能当不可达地址。
fn refusing_port() -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], 0))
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
            one["total"]["node_count"].as_u64(),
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
            cluster["total"]["node_count"].as_u64(),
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
        cluster["total"]["fabric_live_nodes"],
        serde_json::json!([1]),
        "{cluster}"
    );

    let unreachable = refusing_port().to_string();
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
    let unreachable = refusing_port().to_string();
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
