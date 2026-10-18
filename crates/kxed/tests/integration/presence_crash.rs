//! 两个真实进程组网后 SIGKILL 其中一个：存活进程上的 presence topic 订阅者收到崩溃进程名下成员的
//! `presence_diff` 离开，`topic_presence` 的成员表随之移除它。子进程是本测试 binary 的 `node` 用例。

use futures_util::StreamExt;
use kxed::app::AddrFile;
use kxed::config::ConfigLoader;
use kxed::prelude::*;
use kxed_core::testing::EVENT_LIMIT;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;
use tokio_tungstenite::tungstenite::Message;

type Socket =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

const ROOM: &str = "presence.room";
const POLL: Duration = Duration::from_millis(20);
const STORAGE_ENV: &str = "KXED_TEST_PRESENCE_CHILD_STORAGE";
const ADDR_ENV: &str = "KXED_TEST_PRESENCE_CHILD_ADDR";
const NAME_ENV: &str = "KXED_TEST_PRESENCE_CHILD_NAME";
const SEED_ENV: &str = "KXED_TEST_PRESENCE_CHILD_SEED";
const NODE: &str = "presence_crash::node_entry";

/// 以本进程名作 uid 登记进 `ROOM`，之后只等对端。
async fn track(mut socket: Ws) -> Result<(), AppErr> {
    let name = std::env::var(NAME_ENV).expect("node name");
    socket.bind(name.as_str())?;
    socket.join_with(ROOM, &json!({ "name": name }))?;
    socket.send_text("tracked")?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

/// 只加入 `ROOM` 不登记成员，收到成员变化帧。
async fn watch(mut socket: Ws) -> Result<(), AppErr> {
    socket.join(ROOM)?;
    socket.send_text("watching")?;
    while socket.recv().await?.is_some() {}
    Ok(())
}

async fn members(ctx: AppCtx) -> Result<String, AppErr> {
    let presence = ctx.topic_presence(ROOM, 16)?;
    let members: Vec<String> = presence
        .members
        .iter()
        .map(|member| {
            format!(
                "{}={}",
                String::from_utf8_lossy(&member.uid.0),
                String::from_utf8_lossy(&member.meta)
            )
        })
        .collect();
    Ok(members.join(";"))
}

fn node_config(storage: String, addr_file: &Path, seed: Option<String>) -> ConfigLoader {
    let mut loader = crate::ephemeral::config();
    for (key, value) in [
        ("tasks.storage.url", storage),
        ("server.addr_file", addr_file.display().to_string()),
        ("fabric.detector.gossip_interval", "100ms".to_owned()),
        ("fabric.cluster.id", crate::support::cluster_id()),
    ] {
        loader = loader.with_override(key, value).expect("override");
    }
    if let Some(seed) = seed {
        loader = loader
            .with_override("fabric.seeds", vec![seed])
            .expect("seeds override")
            .with_override("fabric.placement.expected_nodes", 2)
            .expect("expected_nodes override");
    }
    loader
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "child process entry of the presence crash test"]
async fn node_entry() {
    let env = |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name:?} must be set"));
    let addr_file = PathBuf::from(env(ADDR_ENV));
    let loader = node_config(env(STORAGE_ENV), &addr_file, std::env::var(SEED_ENV).ok());
    let running = App::new()
        .config(loader)
        .ws("/track", track)
        .ws("/watch", watch)
        .routes(|router| {
            router.route("/members", get(members));
        })
        .start()
        .await
        .expect("node start");
    std::future::pending::<()>().await;
    drop(running);
}

/// 丢弃即 SIGKILL：`Child::kill` 在 Unix 上发送 SIGKILL，进程不走停机流程。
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
    fn http(&self) -> SocketAddr {
        self.addrs.http
    }

    fn ws(&self) -> SocketAddr {
        self.addrs.ws.unwrap_or(self.addrs.http)
    }
}

async fn spawn(directory: &Path, name: &str, seed: Option<SocketAddr>) -> Node {
    let addr_file = directory.join(format!("{name}.addr"));
    let output = std::fs::File::create(directory.join(format!("{name}.out"))).expect("node output");
    let storage = format!(
        "sqlite://{}?mode=rwc",
        directory.join("tasks.sqlite").display()
    );
    let mut command = Command::new(std::env::current_exe().expect("test executable"));
    command
        .args(["--exact", NODE, "--ignored", "--nocapture"])
        .env(STORAGE_ENV, storage)
        .env(ADDR_ENV, &addr_file)
        .env(NAME_ENV, name)
        .env(crate::support::CLUSTER_ENV, crate::support::cluster_id())
        .stdin(Stdio::null())
        .stdout(output.try_clone().expect("node output"))
        .stderr(output);
    if let Some(seed) = seed {
        command.env(SEED_ENV, seed.to_string());
    }
    let mut child = command.spawn().expect("spawn node");
    let ready = tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            if let Some(status) = child.try_wait().expect("node status") {
                panic!("{name} exited with {status} before becoming ready");
            }
            if let Ok(addrs) = AddrFile::read(&addr_file) {
                return addrs;
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await;
    match ready {
        Ok(addrs) => Node { child, addrs },
        Err(_) => {
            let _ = child.kill();
            let _ = child.wait();
            panic!("{name} did not become ready");
        }
    }
}

async fn get_text(addr: SocketAddr, path: &str) -> String {
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("client");
    let response = client
        .get(format!("http://{addr}{path}"))
        .send()
        .await
        .expect("request");
    assert_eq!(response.status(), 200, "{path}");
    response.text().await.expect("body")
}

/// 等到节点的 membership 看到 `expected` 个存活节点。
async fn wait_live_nodes(node: &Node, expected: u64) {
    let line = format!("kxed_fabric_live_nodes {expected}");
    let mut last = String::new();
    let seen = tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            last = get_text(node.http(), "/metrics").await;
            if last.lines().any(|metric| metric.trim() == line) {
                return;
            }
            tokio::time::sleep(POLL).await;
        }
    })
    .await;
    if seen.is_err() {
        let observed: Vec<_> = last
            .lines()
            .filter(|metric| metric.starts_with("kxed_fabric_live_nodes"))
            .collect();
        panic!("expected `{line}`, last saw {observed:?}");
    }
}

async fn connect(node: &Node, path: &str) -> Socket {
    let (socket, _) = tokio_tungstenite::connect_async(format!("ws://{}{path}", node.ws()))
        .await
        .expect("WebSocket upgrade");
    socket
}

async fn next_text(socket: &mut Socket) -> String {
    loop {
        let message = tokio::time::timeout(EVENT_LIMIT, socket.next())
            .await
            .expect("a frame in time")
            .expect("open socket")
            .expect("WebSocket read");
        match message {
            Message::Ping(_) | Message::Pong(_) => {}
            Message::Text(text) => return text.as_str().to_owned(),
            other => panic!("expected a text frame, got {other:?}"),
        }
    }
}

/// 跳过成员变化帧，读到 handler 发出的 `text`。
async fn until_text(socket: &mut Socket, text: &str) {
    while next_text(socket).await != text {}
}

async fn next_json(socket: &mut Socket) -> Value {
    serde_json::from_str(&next_text(socket).await).expect("JSON frame")
}

fn change(kind: &str) -> Value {
    let member = json!([{"id": "crashed", "info": {"name": "crashed"}}]);
    let (joins, leaves) = match kind {
        "joined" => (member, json!([])),
        _ => (json!([]), member),
    };
    json!({"type": "presence_diff", "topic": ROOM, "joins": joins, "leaves": leaves})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_sigkilled_process_leaves_presence_on_the_surviving_process() {
    let directory = tempfile::tempdir().expect("tempdir");
    let survivor = spawn(directory.path(), "survivor", None).await;
    let crashed = spawn(directory.path(), "crashed", survivor.addrs.fabric_gossip).await;
    wait_live_nodes(&survivor, 2).await;
    wait_live_nodes(&crashed, 2).await;

    let mut observer = connect(&survivor, "/watch").await;
    until_text(&mut observer, "watching").await;
    let mut tracker = connect(&crashed, "/track").await;
    until_text(&mut tracker, "tracked").await;
    assert_eq!(next_json(&mut observer).await, change("joined"));
    assert_eq!(
        get_text(survivor.http(), "/members").await,
        r#"crashed={"name":"crashed"}"#
    );

    // SIGKILL 不撤销跟踪也不宣告 Departing，存活进程只能等 membership 判死后移除这名成员。
    drop(crashed);
    assert_eq!(next_json(&mut observer).await, change("left"));
    assert_eq!(get_text(survivor.http(), "/members").await, "");
    drop(tracker);
}
