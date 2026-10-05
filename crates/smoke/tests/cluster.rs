#![cfg(unix)]
//! `TestCluster` 用正式 binary 起多进程集群：成员互见、SIGSTOP 冻结与恢复、kill 后原位重启。

use kxed::testing::TestCluster;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const MEMBERSHIP: Duration = Duration::from_secs(30);

async fn healthz(addr: SocketAddr) -> std::io::Result<String> {
    let mut stream = tokio::net::TcpStream::connect(addr).await?;
    let request = format!("GET /healthz HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await?;
    let mut response = String::new();
    stream.read_to_string(&mut response).await?;
    Ok(response)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nodes_form_a_cluster_freeze_resume_and_restart_in_place() {
    let mut cluster = TestCluster::builder(env!("CARGO_BIN_EXE_kxed-smoke"))
        .nodes(2)
        .start()
        .await
        .expect("start cluster");
    cluster
        .wait_live_nodes(0, 2, MEMBERSHIP)
        .await
        .expect("node 0 sees both members");
    cluster
        .wait_live_nodes(1, 2, MEMBERSHIP)
        .await
        .expect("node 1 sees both members");

    let frozen = cluster.node(0).expect("node 0 addresses").http;
    cluster.stop(0).expect("SIGSTOP node 0");
    let stalled = tokio::time::timeout(Duration::from_millis(500), healthz(frozen)).await;
    assert!(stalled.is_err(), "a stopped node must not answer");
    cluster.resume(0).expect("SIGCONT node 0");
    let answered = tokio::time::timeout(Duration::from_secs(10), healthz(frozen)).await;
    assert!(answered
        .expect("resumed node answers")
        .expect("healthz")
        .starts_with("HTTP/1.1 200"));

    let before = cluster.node(1).expect("node 1 addresses").pid;
    cluster.kill(1).expect("kill node 1");
    assert!(cluster.node(1).is_none());
    cluster.restart(1).await.expect("restart node 1");
    let restarted = cluster.node(1).expect("restarted node addresses");
    assert_ne!(restarted.pid, before);
    let response = healthz(restarted.http)
        .await
        .expect("healthz after restart");
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
}
