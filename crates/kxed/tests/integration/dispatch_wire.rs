//! 跨进程 dispatch 帧带 identity + version 信封，接收侧 fail-closed。
//! 帧头的 64 位键只是路由号，identity 或版本对不上必须拒绝，
//! 而不是把字节按新定义错解成一次业务调用。

use bytes::Bytes;
use kxed::__private::{DispatchReply, DISPATCH_KIND};
use kxed::{dispatch, App, AppErr, ConfigLoader, RuntimeConfig};
use kxed_fabric::{
    AskErr, AskHandlerError, Dest, Envelope, FabricConfig, FabricHandle, MailboxHandler, NodeId,
};
use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const DISPATCH_VERSION: u32 = 3;
const DISPATCH_IDENTITY: &str = concat!(env!("CARGO_CRATE_NAME"), "::", "echo_dispatch");

const PANIC_IDENTITY: &str = concat!(env!("CARGO_CRATE_NAME"), "::", "panic_dispatch");

#[dispatch(version = 3)]
async fn echo_dispatch(_ctx: &kxed::AppCtx, value: u32) -> Result<u32, AppErr> {
    Ok(value + 1)
}

#[dispatch]
async fn panic_dispatch(_ctx: &kxed::AppCtx, value: u32) -> Result<u32, AppErr> {
    panic!("remote dispatch fuse {value}");
}

struct Silent;

impl MailboxHandler for Silent {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(
        &self,
        _envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async { Err(AskHandlerError::from(Bytes::from_static(b"unused"))) })
    }
}

async fn start_caller() -> (FabricHandle, String) {
    // 端口交给内核在 bind 时选：先预留再 bind 会在两步之间留一个窗口，
    // 并行用例可能抢到同一个号，boot 随机以 AddrInUse 失败。
    let ephemeral: SocketAddr = "127.0.0.1:0".parse().unwrap();
    let config = FabricConfig {
        node_id: NodeId(0xD15),
        generation: 1,
        cluster_id: "kxed".to_string(),
        capabilities: Default::default(),
        cluster_bind: ephemeral,
        gossip_bind: ephemeral,
        cluster_advertise: ephemeral,
        gossip_advertise: ephemeral,
        placement_quorum: 1,
        retire_deadline: Duration::from_secs(3),
        seeds: Vec::new(),
        psk: None,
        explicit_identity: true,
        detector: Default::default(),
    };
    let fabric = FabricHandle::boot(config, Arc::new(Silent))
        .await
        .expect("caller Fabric boot");
    let seed = fabric
        .gossip_advertise()
        .expect("caller gossip bound")
        .to_string();
    (fabric, seed)
}

fn app_config(seed: String) -> RuntimeConfig {
    let repository = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap()
        .with_override("fabric.allow_process_local", ["task_storage"])
        .unwrap()
        .with_override("fabric.cluster.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("fabric.gossip.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.http.bind", "127.0.0.1:0")
        .unwrap()
        .with_override("server.public.enabled", false)
        .unwrap()
        .with_override("fabric.seeds", vec![seed])
        .unwrap()
        .with_override("fabric.placement.quorum", 2)
        .unwrap()
        .load()
        .unwrap();
    RuntimeConfig::from_repository(repository).unwrap()
}

/// 帧头键取 `routed` 的派生键，信封写 `identity`：两者不同即构造一份 identity 不符的帧。
fn keyed_frame(routed: &str, identity: &'static str, version: u32, value: u32) -> Bytes {
    let args = kxed::__private::postcard_bytes(&value).expect("argument encoding");
    kxed::__private::dispatch_request_bytes(
        kxed::__private::key_of(routed),
        identity,
        version,
        args,
    )
    .expect("dispatch envelope")
}

fn frame(identity: &'static str, version: u32, value: u32) -> Bytes {
    keyed_frame(identity, identity, version, value)
}

/// mesh session 在 membership 收敛之后还要再建一次连接：收敛即发 ask 会随机
/// 撞上 PeerDead/NoRoute，重试对同一个请求安全，PeerDead 的合同就是未送达。
async fn ask_until_routed(
    caller: &FabricHandle,
    target: NodeId,
    payload: Bytes,
) -> Result<Bytes, AskErr> {
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    loop {
        let result = caller
            .ask(
                Dest::Node(target),
                DISPATCH_KIND,
                payload.clone(),
                Duration::from_secs(5),
            )
            .await;
        match result {
            Err(AskErr::PeerDead | AskErr::NoRoute | AskErr::Busy | AskErr::Overloaded)
                if tokio::time::Instant::now() < deadline => {}
            other => return other,
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn metric(addr: SocketAddr, name: &str) -> u64 {
    let mut stream = tokio::net::TcpStream::connect(addr)
        .await
        .expect("metrics connect");
    let request = format!("GET /metrics HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("metrics request");
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .await
        .expect("metrics response");
    String::from_utf8_lossy(&response)
        .lines()
        .find(|line| line.starts_with(name))
        .and_then(|line| line.rsplit(' ').next().and_then(|value| value.parse().ok()))
        .unwrap_or_else(|| panic!("{name} is not exported"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_dispatch_frame_round_trips_and_a_version_mismatch_is_refused() {
    let (caller, seed) = start_caller().await;
    let app = App::new()
        .runtime_config(app_config(seed))
        .start()
        .await
        .expect("app start");
    let fabric = app.state::<FabricHandle>().expect("FabricHandle state");
    let target = fabric.local_id();

    let reply = ask_until_routed(
        &caller,
        target,
        frame(DISPATCH_IDENTITY, DISPATCH_VERSION, 41),
    )
    .await
    .expect("a matching envelope is executed");
    let decoded = kxed::__private::postcard_from::<DispatchReply<u32, String>>(&reply)
        .expect("reply decodes");
    assert!(
        matches!(decoded, DispatchReply::Ok(42)),
        "dispatch round-trip did not return the handler result"
    );
    for reason in ["decode", "identity", "version"] {
        assert_eq!(metric(app.http, &mismatch_series(reason)).await, 0);
    }

    let mismatched = ask_until_routed(
        &caller,
        target,
        frame(DISPATCH_IDENTITY, DISPATCH_VERSION + 1, 41),
    )
    .await
    .expect_err("a version mismatch must be refused");
    assert!(
        matches!(&mismatched, AskErr::Handler(body) if body.as_ref() == b"dispatch schema mismatch"),
        "unexpected rejection: {mismatched:?}"
    );

    let foreign = ask_until_routed(
        &caller,
        target,
        keyed_frame(
            DISPATCH_IDENTITY,
            "other::echo_dispatch",
            DISPATCH_VERSION,
            41,
        ),
    )
    .await
    .expect_err("a foreign identity must be refused");
    assert!(
        matches!(&foreign, AskErr::Handler(body) if body.as_ref() == b"dispatch schema mismatch"),
        "unexpected rejection: {foreign:?}"
    );

    let whole = frame(DISPATCH_IDENTITY, DISPATCH_VERSION, 41);
    let truncated = ask_until_routed(&caller, target, whole.slice(..whole.len() - 2))
        .await
        .expect_err("a truncated envelope must be refused");
    assert!(
        matches!(&truncated, AskErr::Handler(body) if body.as_ref() == b"dispatch schema mismatch"),
        "unexpected rejection: {truncated:?}"
    );

    for reason in ["decode", "identity", "version"] {
        assert_eq!(
            metric(app.http, &mismatch_series(reason)).await,
            1,
            "every refused frame is counted under its reason: {reason}"
        );
    }

    app.shutdown().await.expect("app shutdown");
}

fn mismatch_series(reason: &str) -> String {
    format!("kxed_dispatch_schema_mismatch_total{{reason=\"{reason}\"}}")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_remote_dispatch_panic_is_answered_and_counted_on_the_executing_process() {
    let (caller, seed) = start_caller().await;
    let app = App::new()
        .runtime_config(app_config(seed))
        .start()
        .await
        .expect("app start");
    let target = app
        .state::<FabricHandle>()
        .expect("FabricHandle state")
        .local_id();

    let panicked = ask_until_routed(&caller, target, frame(PANIC_IDENTITY, 1, 7))
        .await
        .expect_err("a panicking handler must not produce a reply value");
    let panics = metric(app.http, "kxed_handler_panic_total").await;
    app.shutdown().await.expect("app shutdown");
    caller.shutdown().await;

    assert!(
        matches!(&panicked, AskErr::Handler(body) if body.as_ref() == kxed_fabric::HANDLER_PANIC_PAYLOAD),
        "unexpected rejection: {panicked:?}"
    );
    assert_eq!(panics, 1);
}
