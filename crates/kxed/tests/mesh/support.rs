use kxed::app::Running;
use kxed::config::ConfigLoader;
use kxed::plugins::mesh::{AppCtxMesh, MeshConfig, MeshPeerConfig, MeshPlugin};
use kxed::prelude::*;
use kxed_core::SecretString;
use kxed_core::testing::{EVENT_LIMIT, PluginHarness, RunningPluginHarness};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

pub const PSK_PRIMARY: &str = "0123456789abcdef0123456789abcdef";
pub const PSK_PREVIOUS: &str = "fedcba9876543210fedcba9876543210";
pub const PSK_WRONG: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
pub const POLL_STEP: Duration = Duration::from_millis(20);
pub const RECONNECT_BACKOFF: Duration = Duration::from_millis(50);
pub const HEARTBEAT_INTERVAL: Duration = Duration::from_millis(200);
pub const REJECT_OBSERVE_WINDOW: Duration = Duration::from_millis(250);

/// 构造隔离端口与指定 `app.slug` 的测试配置。
pub fn app_config(slug: &str, http_bind: Option<SocketAddr>) -> ConfigLoader {
    let bind = http_bind
        .map(|addr| addr.to_string())
        .unwrap_or_else(|| "127.0.0.1:0".to_owned());
    [
        ("app.slug", slug),
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
        ("server.http.bind", bind.as_str()),
        ("server.tcp.bind", "127.0.0.1:0"),
        ("server.udp.bind", "127.0.0.1:0"),
        ("tasks.storage.url", "sqlite::memory:"),
    ]
    .into_iter()
    .fold(ConfigLoader::testing(), |loader, (k, v)| {
        loader.with_override(k, v).expect("ephemeral config")
    })
}

/// 构造 `MeshConfig`，可指定 PSK、轮转旧密钥、白名单、实例 ID 与拨号对端表。
/// 当未配置 `peers` 时默认开启独立私网监听 `127.0.0.1:0`；纯出站节点保持 `bind = None`。
pub fn mesh_config(
    psk: &str,
    previous_psks: &[&str],
    allow_peers: &[&str],
    instance_id: &str,
    peers: Vec<(&str, Vec<String>)>,
) -> MeshConfig {
    let bind = peers.is_empty().then(|| "127.0.0.1:0".to_owned());
    mesh_config_with_bind(psk, previous_psks, allow_peers, instance_id, bind, peers)
}

/// 构造带显式 `mesh.bind` 独立监听地址的 `MeshConfig`（支持同时接听与拨号或固定端口重启）。
pub fn mesh_config_with_bind(
    psk: &str,
    previous_psks: &[&str],
    allow_peers: &[&str],
    instance_id: &str,
    bind: Option<String>,
    peers: Vec<(&str, Vec<String>)>,
) -> MeshConfig {
    let mut cfg = MeshConfig::default();
    cfg.enabled = true;
    cfg.bind = bind;
    cfg.psk = Some(SecretString::from(psk.to_owned()));
    cfg.previous_psks = previous_psks
        .iter()
        .map(|s| SecretString::from((*s).to_owned()))
        .collect();
    cfg.allow_peers = allow_peers.iter().map(|s| (*s).to_owned()).collect();
    cfg.instance_id = Some(instance_id.to_owned());
    cfg.heartbeat_interval = HEARTBEAT_INTERVAL;
    cfg.reconnect_backoff = RECONNECT_BACKOFF;
    cfg.peers = peers
        .into_iter()
        .map(|(k, urls)| (k.to_owned(), MeshPeerConfig::new(urls)))
        .collect::<BTreeMap<_, _>>();
    cfg
}

pub fn mesh_addr_of(node: &Running) -> SocketAddr {
    node.mesh_addr()
        .expect("mesh listener must be bound on independent port")
}

pub fn mesh_url(addr: SocketAddr) -> String {
    format!("ws://{addr}/_mesh/v1")
}

/// 启动一个挂载了 `MeshPlugin` 的完整 `kxed::App` 监听实例。
pub async fn start_node(slug: &str, http_bind: Option<SocketAddr>, plugin: MeshPlugin) -> Running {
    App::new()
        .without_logging()
        .config(app_config(slug, http_bind))
        .plugin(plugin)
        .start()
        .await
        .expect("start kxed mesh node")
}

/// 启动一个同进程对等实例（经 `PluginHarness` 运行完整 `MeshPlugin` 生命周期，不占 `APP_SLOT`）。
pub struct PeerNode {
    harness: RunningPluginHarness,
    ctx: AppCtx,
}

impl PeerNode {
    pub fn app(&self) -> &AppCtx {
        &self.ctx
    }

    pub async fn shutdown(mut self) {
        let _ = self.harness.shutdown().await;
    }
}

pub async fn start_peer(slug: &str, plugin: MeshPlugin) -> PeerNode {
    let harness = PluginHarness::new()
        .config_override("app.slug", slug)
        .plugin(plugin)
        .boot()
        .await
        .expect("start peer mesh harness");
    let ctx = AppCtx::new(harness.app_state());
    PeerNode { harness, ctx }
}

/// 轮询等待 `ctx` 看到至少 `expected` 个指定 `slug` 的在线非排水实例。
pub async fn wait_for_peers(ctx: &AppCtx, slug: &str, expected: usize) {
    let deadline = Instant::now() + EVENT_LIMIT;
    loop {
        let count = ctx
            .mesh()
            .peers()
            .iter()
            .filter(|p| p.slug == slug && !p.draining)
            .count();
        if count >= expected {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {expected} healthy peers of `{slug}`; current={:?}",
            ctx.mesh().peers()
        );
        tokio::time::sleep(POLL_STEP).await;
    }
}

/// 轮询等待 `ctx` 看到指定 `slug` 的具体 `instance_id` 处于在线非排水状态。
pub async fn wait_for_healthy_instance(ctx: &AppCtx, slug: &str, instance_id: &str) {
    let deadline = Instant::now() + EVENT_LIMIT;
    loop {
        let ready = ctx
            .mesh()
            .peers()
            .iter()
            .any(|p| p.slug == slug && p.instance_id == instance_id && !p.draining);
        if ready {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for healthy peer {slug}/{instance_id}; current={:?}",
            ctx.mesh().peers()
        );
        tokio::time::sleep(POLL_STEP).await;
    }
}

/// 轮询等待某实例被标记为 draining。
pub async fn wait_for_draining(ctx: &AppCtx, slug: &str, instance_id: &str) {
    let deadline = Instant::now() + EVENT_LIMIT;
    loop {
        let is_draining = ctx
            .mesh()
            .peers()
            .iter()
            .any(|p| p.slug == slug && p.instance_id == instance_id && p.draining);
        if is_draining {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {slug}/{instance_id} to enter draining; current={:?}",
            ctx.mesh().peers()
        );
        tokio::time::sleep(POLL_STEP).await;
    }
}
