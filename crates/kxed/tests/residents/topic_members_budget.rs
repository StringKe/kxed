//! 三个真实进程组网：本测试进程的 App 并发发起远超名额的集群级 topic 成员查询，占满对端 ask 名额后其余查询返回 `Busy`；同一时刻发往另两个进程的 Resident 调用全部成功，Fabric 无任何 ask 因 `Overloaded` 被拒。
//! 声明了 `#[resident]`，所以放在 residents binary；子进程是本 binary 的 `node_entry` 用例。

use futures_util::future::join_all;
use kxed::app::{AddrFile, Running};
use kxed::config::ConfigLoader;
use kxed::prelude::*;
use kxed::presence::TopicMembersError;
use kxed::resident::ResidentRef;
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::fabric::FabricHandle;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const DB_ENV: &str = "KXED_TEST_MEMBERS_BUDGET_CHILD_DB";
const ADDR_ENV: &str = "KXED_TEST_MEMBERS_BUDGET_CHILD_ADDR";
const SEED_ENV: &str = "KXED_TEST_MEMBERS_BUDGET_CHILD_SEED";
const NODE: &str = "topic_members_budget::node_entry";
const ROOM: &str = "members-budget-room";
const POLL: Duration = Duration::from_millis(100);
/// HRW 把 32 个 id 全部放在本进程的概率是 3^-32，至少有一部分调用发往对端。
const ENTITIES: u32 = 32;
/// 一轮里同时发起的成员查询数：两个对端时每个查询占 2 个名额，64 个名额只够 32 个查询，其余必然 `Busy`。
const QUERIES_PER_ROUND: usize = 256;
const ROUNDS: usize = 20;

#[derive(Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
struct Bump;

struct Counter(u64);

#[resident(
    name = "kxed.tests.members_budget_counter",
    error = String,
    max_call = 64,
    max_reply = 64,
    idle = "1m",
)]
impl Resident for Counter {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, String> {
        Ok(Counter(0))
    }
}

#[kxed::handles]
impl Handles<Bump> for Counter {
    type Reply = u64;

    async fn handle(&mut self, _call: Bump, _ctx: &ResidentCtx) -> Result<u64, String> {
        self.0 += 1;
        Ok(self.0)
    }
}

fn node_config(db: &Path, addr_file: Option<&Path>, seed: String) -> ConfigLoader {
    let storage = format!("sqlite://{}?mode=rwc", db.display());
    let mut loader = crate::support::ephemeral()
        .with_override("tasks.storage.url", storage)
        .and_then(|loader| loader.with_override("fabric.seeds", vec![seed]))
        .and_then(|loader| loader.with_override("fabric.placement.expected_nodes", 3))
        .expect("cluster override");
    if let Some(addr_file) = addr_file {
        loader = loader
            .with_override("server.addr_file", addr_file.display().to_string())
            .expect("addr_file override");
    }
    loader
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "child process entry of the topic_members_budget test"]
async fn node_entry() {
    let env = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} must be set"));
    let addr_file = PathBuf::from(env(ADDR_ENV));
    let config = node_config(&PathBuf::from(env(DB_ENV)), Some(&addr_file), env(SEED_ENV));
    let running = App::new().config(config).start().await.expect("node start");
    std::future::pending::<()>().await;
    drop(running);
}

/// 丢弃即 SIGKILL。
struct Node(Child);

impl Drop for Node {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

async fn spawn(directory: &Path, name: &str, seed: &str) -> Node {
    let addr_file = directory.join(format!("{name}.addr"));
    let output = std::fs::File::create(directory.join(format!("{name}.out"))).expect("output");
    let mut child = Command::new(std::env::current_exe().expect("test executable"))
        .args(["--exact", NODE, "--ignored", "--nocapture"])
        .env(DB_ENV, directory.join("tasks.sqlite"))
        .env(ADDR_ENV, &addr_file)
        .env(SEED_ENV, seed)
        .env(crate::support::CLUSTER_ENV, crate::support::cluster_id())
        .stdin(Stdio::null())
        .stdout(output.try_clone().expect("output"))
        .stderr(output)
        .spawn()
        .expect("spawn node");
    tokio::time::timeout(EVENT_LIMIT, async {
        while AddrFile::read(&addr_file).is_err() {
            if let Some(status) = child.try_wait().expect("node status") {
                panic!("{name} exited with {status} before becoming ready");
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{name} did not become ready"));
    Node(child)
}

/// 三个进程都在 membership 里、每个 id 都调用成功后，返回归属对端的 id。
async fn remote_residents(running: &Running) -> Vec<ResidentRef<Counter>> {
    let fabric = running.state::<FabricHandle>().expect("FabricHandle state");
    let mut last = Vec::new();
    let settled = tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let references: Vec<_> = (0..ENTITIES)
                .map(|entity| running.resident::<Counter>(format!("m{entity}")))
                .collect();
            let calls = join_all(references.iter().map(|reference| reference.call(Bump))).await;
            last = calls.into_iter().filter_map(Result::err).collect();
            if fabric.live_nodes().len() == 3 && last.is_empty() {
                return references;
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await;
    let references = settled.unwrap_or_else(|_| panic!("placement never settled: {last:?}"));
    references
        .into_iter()
        .filter(|reference| !reference.is_owned_local().expect("ownership view"))
        .collect()
}

async fn overloaded_asks(running: &Running) -> String {
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    let metrics = client
        .get(format!("http://{}/metrics", running.http_addr()))
        .send()
        .await
        .expect("metrics request")
        .text()
        .await
        .expect("metrics body");
    metrics
        .lines()
        .find(|line| line.starts_with(r#"kxed_fabric_ask_reject_total{reason="overloaded"}"#))
        .expect("the overloaded ask series")
        .to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn resident_calls_succeed_while_member_queries_hold_their_whole_ask_budget() {
    let directory = tempfile::tempdir().expect("tempdir");
    let addr_file = directory.path().join("driver.addr");
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").expect("reserve driver gossip port");
    let seed = socket
        .local_addr()
        .expect("driver gossip address")
        .to_string();
    let config = node_config(
        &directory.path().join("tasks.sqlite"),
        Some(&addr_file),
        seed.clone(),
    )
    .with_override("fabric.gossip.bind", seed)
    .expect("driver gossip bind");
    drop(socket);
    let running = App::new()
        .config(config)
        .start()
        .await
        .expect("driver start");
    let fabric = running.state::<FabricHandle>().expect("FabricHandle state");
    assert_eq!(fabric.placement_quorum(), 2, "three-node majority quorum");
    let seed = fabric.gossip_advertise().expect("gossip bound").to_string();
    let _first = spawn(directory.path(), "first", &seed).await;
    let _second = spawn(directory.path(), "second", &seed).await;
    let remote = remote_residents(&running).await;
    assert!(!remote.is_empty(), "every resident landed on the driver");

    let (mut busy, mut answered) = (0, 0);
    for _ in 0..ROUNDS {
        // join_all 在第一轮 poll 里依次取名额，应答回来之前名额只减不增，超出的查询同步返回 Busy。
        let queries = join_all((0..QUERIES_PER_ROUND).map(|_| running.topic_members(ROOM, 16)));
        let calls = join_all(remote.iter().map(|reference| reference.call(Bump)));
        let (queries, calls) = tokio::join!(queries, calls);
        for query in queries {
            match query {
                Ok(_) => answered += 1,
                Err(TopicMembersError::Busy) => busy += 1,
                Err(other) => panic!("unexpected member query error: {other:?}"),
            }
        }
        for call in calls {
            call.expect("a resident call while member queries hold their budget");
        }
    }
    assert!(busy > 0, "member queries never exhausted their budget");
    assert!(answered > 0, "no member query got its peer asks");
    assert_eq!(
        overloaded_asks(&running).await,
        r#"kxed_fabric_ask_reject_total{reason="overloaded"} 0"#
    );
    running.shutdown().await.expect("driver shutdown");
}
