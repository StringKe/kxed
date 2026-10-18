use super::collector::Collector;
use super::{ADDR_ENV, DB_ENV, NAME_ENV, OTLP_ENV, SEED_ENV};
use kxed::app::AddrFile;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use kxed_core::testing::EVENT_LIMIT as LIMIT;
const NODE: &str = "otel_propagation::node_entry";
const TRACE_ID: &str = "4bf92f3577b34da6a3ce929d0e0e4736";

struct Node {
    child: Child,
    addrs: AddrFile,
}

impl Drop for Node {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Node {
    /// SIGTERM 让 `run` 走完正常退出，OTLP batch 在 provider drop 时刷出。
    #[allow(unsafe_code)]
    fn terminate(mut self) {
        let pid = libc::pid_t::try_from(self.child.id()).expect("pid");
        // SAFETY: kill(2) 只读参数，pid 是本测试持有、尚未 wait 的子进程。
        assert_eq!(unsafe { libc::kill(pid, libc::SIGTERM) }, 0);
        let status = self.child.wait().expect("wait node");
        assert!(status.success(), "node exited with {status}");
    }
}

async fn spawn(directory: &Path, name: &str, otlp: &str, seed: Option<String>) -> Node {
    let addr_file = directory.join(format!("{name}.addr"));
    let _ = std::fs::remove_file(&addr_file);
    let output = std::fs::File::create(directory.join(format!("{name}.out"))).expect("output");
    let mut command = Command::new(std::env::current_exe().expect("test executable"));
    command
        .args(["--exact", NODE, "--ignored", "--nocapture"])
        .env(OTLP_ENV, otlp)
        .env(NAME_ENV, name)
        .env(DB_ENV, directory.join("tasks.sqlite"))
        .env(ADDR_ENV, &addr_file)
        .env(crate::support::CLUSTER_ENV, crate::support::cluster_id())
        .stdin(Stdio::null())
        .stdout(output.try_clone().expect("output"))
        .stderr(output);
    if let Some(seed) = seed {
        command.env(SEED_ENV, seed);
    }
    let mut child = command.spawn().expect("spawn node");
    let addrs = tokio::time::timeout(LIMIT, async {
        loop {
            if let Some(status) = child.try_wait().expect("node status") {
                panic!("{name} exited with {status} before becoming ready");
            }
            if let Ok(addrs) = AddrFile::read(&addr_file) {
                return addrs;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{name} did not become ready"));
    Node { child, addrs }
}

fn gossip(node: &Node) -> String {
    node.addrs
        .fabric_gossip
        .expect("gossip address")
        .to_string()
}

async fn chain(node: &Node) {
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    let traceparent = format!("00-{TRACE_ID}-00f067aa0ba902b7-01");
    tokio::time::timeout(LIMIT, async {
        loop {
            let response = client
                .post(format!("http://{}/chain", node.addrs.http))
                .header("traceparent", &traceparent)
                .send()
                .await;
            if response.is_ok_and(|response| response.status().is_success()) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("the chain request succeeds once placement converges");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn one_trace_spans_http_event_resident_and_task_across_processes() {
    let directory = tempfile::tempdir().expect("tempdir");
    let collector = Collector::default();
    let otlp = format!("http://{}", collector.serve().await);
    let first = spawn(directory.path(), "node-a", &otlp, None).await;
    let b = spawn(directory.path(), "node-b", &otlp, Some(gossip(&first))).await;
    drop(first);
    let a = spawn(directory.path(), "node-a", &otlp, Some(gossip(&b))).await;
    chain(&a).await;
    // 远端 Task 由存储轮询领取，等到 B 上出现 task.run 后再停机。
    tokio::time::timeout(LIMIT, async {
        loop {
            let ran = collector
                .spans()
                .iter()
                .any(|span| span.service == "node-b" && span.name == "task.run");
            if ran {
                return;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("node-b exports a task.run span");
    a.terminate();
    b.terminate();

    let spans = collector.spans();
    for name in ["event.handle", "resident.handle", "task.run"] {
        assert!(
            spans.iter().any(|span| span.service == "node-b"
                && span.name == name
                && span.trace_id == TRACE_ID),
            "node-b has no {name} span in trace {TRACE_ID}: {spans:#?}"
        );
    }
    assert!(
        spans
            .iter()
            .any(|span| span.service == "node-a" && span.trace_id == TRACE_ID),
        "node-a exports the HTTP span: {spans:#?}"
    );
    let logs = collector.logs();
    assert!(
        logs.iter().any(|log| log.service == "node-b"
            && log.name.contains("otel ping observed")
            && log.trace_id == TRACE_ID),
        "node-b exports the subscriber log inside the trace: {logs:#?}"
    );
}
