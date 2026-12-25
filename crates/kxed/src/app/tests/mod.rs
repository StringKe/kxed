use crate::net::{Tcp, TcpService, Udp, UdpService, Ws};
use crate::plugin::{Plugin, PluginResult, PluginRun};
use crate::server::RuntimeConfig;
use crate::{App, AppErr};
use kxed_core::ConfigLoader;
use kxed_runtime::fabric::FabricHandle;
use std::time::Duration;

mod graph_check;
mod plugin_config;
#[cfg(any(feature = "static-files", feature = "tls", feature = "tls-ring"))]
mod serve_check;
mod unregistered_owner;

const FAILURE: &str = "Fabric service mesh-loop (7) exited before shutdown";

fn ephemeral() -> ConfigLoader {
    RuntimeConfig::ephemeral().expect("ephemeral config")
}

/// Fabric 自有 task 失败后 `/readyz` 永久 503，宿主必须像 plugin 终局失败一样得到通知并在停机时报告。
#[tokio::test]
async fn a_fabric_task_failure_resolves_terminal_failure() {
    let running = App::new()
        .config(ephemeral())
        .start()
        .await
        .expect("app start");
    let quiet = tokio::time::timeout(Duration::from_millis(50), running.terminal_failure()).await;
    assert!(quiet.is_err(), "a healthy App reported a terminal failure");

    running.runtime.fabric.inject_task_failure(FAILURE);
    let failures =
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, running.terminal_failure())
            .await
            .expect("a Fabric task failure must resolve terminal_failure");
    assert_eq!(failures, vec![("fabric", vec![FAILURE.to_string()])]);
    let shutdown = running.shutdown().await;
    assert!(
        shutdown.is_err_and(|error| error.to_string().contains(FAILURE)),
        "App shutdown must report the Fabric task failure"
    );
}

/// 单进程的活节点数就是本机，复位后高水位为 1。
#[tokio::test]
async fn running_resets_the_fabric_peak() {
    let running = App::new()
        .config(ephemeral())
        .start()
        .await
        .expect("app start");
    assert_eq!(running.reset_fabric_peak_live_nodes(), 1);
    running.shutdown().await.expect("app shutdown");
}

async fn start_error(app: App) -> String {
    let app = app.config(ephemeral());
    match app.start().await {
        Ok(running) => {
            running.shutdown().await.expect("app shutdown");
            panic!("a repeated single-slot call must fail start");
        }
        Err(error) => error.to_string(),
    }
}

async fn noop_tcp(_: Tcp) -> std::result::Result<(), AppErr> {
    Ok(())
}

async fn noop_udp(_: Udp) -> std::result::Result<(), AppErr> {
    Ok(())
}

pub(super) async fn noop_ws(_: Ws) -> std::result::Result<(), AppErr> {
    Ok(())
}

pub(super) fn tcp() -> TcpService {
    TcpService::new(noop_tcp)
}

fn udp() -> UdpService {
    UdpService::new(noop_udp)
}

/// 同名监听在绑定任何端口之前失败，错误带两处注册位置；不同名的监听各自绑定。
#[tokio::test]
async fn a_listener_name_registered_twice_fails_before_binding_with_both_call_sites() {
    let first_line = line!() + 1;
    let app = App::new().tcp("game", tcp()).tcp("game", tcp());
    let message = start_error(app).await;
    let file = file!();
    assert!(
        message.contains("App::tcp(\"game\") is registered twice"),
        "{message}"
    );
    assert!(
        message.contains(&format!("{file}:{first_line}")),
        "{message}"
    );
    let udp_twice = App::new().udp("voice", udp()).udp("voice", udp());
    assert!(
        start_error(udp_twice)
            .await
            .contains("App::udp(\"voice\") is registered twice")
    );
    let invalid = start_error(App::new().tcp("Game Room", tcp())).await;
    assert!(invalid.contains("[a-z0-9_]"), "{invalid}");

    let running = App::new()
        .config(ephemeral())
        .tcp("game", tcp())
        .tcp("admin", tcp())
        .udp("game", udp())
        .start()
        .await
        .expect("distinct names start");
    let (game, admin) = (running.tcp_addr("game"), running.tcp_addr("admin"));
    assert!(game.is_some() && admin.is_some() && game != admin);
    assert!(running.udp_addr("game").is_some());
    assert_eq!(running.udp_addr("admin"), None);
    running.shutdown().await.expect("app shutdown");
}

/// 单值 setter 第二次调用不能静默覆盖第一次，start 报告方法名。
#[tokio::test]
async fn repeated_single_slot_calls_fail_start_with_the_method_name() {
    let addr: std::net::SocketAddr = "127.0.0.1:0".parse().unwrap();
    let cases: Vec<(&str, App)> = vec![
        (
            "App::metrics_text/metrics_renderer",
            App::new()
                .metrics_text("a 1\n")
                .metrics_renderer(String::new),
        ),
        ("App::http_bind", App::new().http_bind(addr).http_bind(addr)),
        ("App::version", App::new().version("1").version("2")),
        (
            "duplicate WebSocket route /chat",
            App::new().ws("/chat", noop_ws).ws("/chat", noop_ws),
        ),
    ];
    for (expected, app) in cases {
        let message = start_error(app).await;
        assert!(message.contains(expected), "{expected}: {message}");
    }
    let twice = App::new().config(ephemeral()).config(ephemeral());
    let message = twice.start().await.err().expect("start fails").to_string();
    assert!(message.contains("App::config"), "{message}");
}

#[tokio::test]
async fn single_calls_of_every_slot_start() {
    let addr: std::net::SocketAddr = "127.0.0.1:0".parse().unwrap();
    let running = App::new()
        .config(ephemeral())
        .tcp("main", tcp())
        .udp("main", udp())
        .metrics_text("a 1\n")
        .http_bind(addr)
        .version("1")
        .ws("/chat", noop_ws)
        .start()
        .await
        .expect("single calls start");
    running.shutdown().await.expect("app shutdown");
}

struct FailFabricAfterReady;

impl Plugin for FailFabricAfterReady {
    async fn ready(&mut self, ctx: PluginRun) -> PluginResult {
        let fabric = ctx.require_state::<FabricHandle>()?;
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            fabric.inject_task_failure(FAILURE);
        });
        Ok(())
    }
}

#[tokio::test]
async fn app_run_exits_with_an_error_after_a_fabric_task_fails() {
    let run = App::new()
        .config(ephemeral())
        .plugin(FailFabricAfterReady)
        .run();
    let result = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, run)
        .await
        .expect("App::run must stop instead of serving 503 forever");
    let error = result.expect_err("a Fabric task failure must fail the process");
    let message = error.to_string();
    assert!(message.contains("failed terminally"), "{message}");
    assert!(message.contains(FAILURE), "{message}");
}

#[tokio::test]
async fn app_injects_custom_fabric_discovery_and_static_membership() {
    use crate::fabric::{MembershipBackend, NodeId, StaticMembership, StaticPeerDiscovery};
    use std::net::SocketAddr;
    use std::sync::Arc;

    let hinted: SocketAddr = "127.0.0.1:19876".parse().unwrap();
    let backend = Arc::new(StaticMembership::new(NodeId(42), []));
    assert!(!backend.supports_ephemeral_kv());
    let discovery = Arc::new(
        StaticPeerDiscovery::new([hinted]).with_refresh_interval(Duration::from_millis(15)),
    );

    let running = App::new()
        .config(ephemeral())
        .fabric_discovery(discovery)
        .fabric_membership(backend.clone())
        .start()
        .await
        .expect("app with custom fabric discovery and membership starts");

    assert!(running.runtime.fabric.gossip_bound().is_none());
    running.runtime.fabric.set_queue_depth(12);
    running.runtime.fabric.set_connection_count(5);

    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !backend.hinted_peers().contains(&hinted)
            || backend.local_kv("accepting").as_deref() != Some("true")
        {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .expect("custom discovery hint and control-plane kv did not reach StaticMembership");

    tokio::time::sleep(Duration::from_millis(250)).await;
    assert_eq!(backend.local_kv("queue_depth"), None);
    assert_eq!(backend.local_kv("conn_count"), None);

    running.shutdown().await.expect("app shutdown");
    assert!(backend.is_closed());
}

#[tokio::test]
async fn repeated_fabric_membership_fails_start() {
    use crate::fabric::{NodeId, StaticMembership};
    use std::sync::Arc;

    let app = App::new()
        .fabric_membership(Arc::new(StaticMembership::new(NodeId(1), [])))
        .fabric_membership(Arc::new(StaticMembership::new(NodeId(2), [])));
    let message = start_error(app).await;
    assert!(
        message.contains("App::fabric_membership"),
        "expected App::fabric_membership error, got: {message}"
    );
}
