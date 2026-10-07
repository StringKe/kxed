use crate::plugin::{Plugin, PluginResult, PluginRun};
use crate::{App, FabricHandle, RuntimeConfig};
use std::time::Duration;

const FAILURE: &str = "Fabric service mesh-loop (7) exited before shutdown";

/// Fabric 自有 task 失败后 `/readyz` 永久 503，宿主必须像 plugin 终局失败一样得到通知并在停机时报告。
#[tokio::test]
async fn a_fabric_task_failure_resolves_terminal_failure() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .start()
        .await
        .expect("app start");
    let quiet = tokio::time::timeout(Duration::from_millis(50), running.terminal_failure()).await;
    assert!(quiet.is_err(), "a healthy App reported a terminal failure");

    running.runtime.fabric.inject_task_failure(FAILURE);
    let failures = tokio::time::timeout(Duration::from_secs(2), running.terminal_failure())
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
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .start()
        .await
        .expect("app start");
    assert_eq!(running.reset_fabric_peak_live_nodes(), 1);
    running.shutdown().await.expect("app shutdown");
}

async fn start_error(app: App) -> String {
    let app = app.runtime_config(RuntimeConfig::ephemeral().expect("runtime config"));
    match app.start().await {
        Ok(running) => {
            running.shutdown().await.expect("app shutdown");
            panic!("a repeated single-slot call must fail start");
        }
        Err(error) => error.to_string(),
    }
}

async fn noop_tcp(_: crate::Tcp) -> std::result::Result<(), crate::AppErr> {
    Ok(())
}

async fn noop_udp(_: crate::Udp) -> std::result::Result<(), crate::AppErr> {
    Ok(())
}

async fn noop_ws(_: crate::Ws) -> std::result::Result<(), crate::AppErr> {
    Ok(())
}

fn tcp() -> crate::TcpService {
    crate::TcpService::new(noop_tcp)
}

fn udp() -> crate::UdpService {
    crate::UdpService::new(noop_udp)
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
    assert!(start_error(udp_twice)
        .await
        .contains("App::udp(\"voice\") is registered twice"));
    let invalid = start_error(App::new().tcp("Game Room", tcp())).await;
    assert!(invalid.contains("[a-z0-9_]"), "{invalid}");

    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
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
    let twice = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"));
    let message = twice.start().await.err().expect("start fails").to_string();
    assert!(message.contains("App::runtime_config"), "{message}");
}

#[tokio::test]
async fn single_calls_of_every_slot_start() {
    let addr: std::net::SocketAddr = "127.0.0.1:0".parse().unwrap();
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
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

fn runtime_with(overrides: &[(&str, serde_json::Value)]) -> RuntimeConfig {
    let mut loader = crate::ConfigLoader::testing();
    let base = [
        ("fabric.cluster.bind", serde_json::json!("127.0.0.1:0")),
        ("fabric.gossip.bind", serde_json::json!("127.0.0.1:0")),
        ("tasks.storage.url", serde_json::json!("sqlite::memory:")),
    ];
    for (path, value) in base.iter().chain(overrides) {
        loader = loader.with_override(path, value).expect("override");
    }
    RuntimeConfig::from_repository(loader.load().expect("repository")).expect("runtime config")
}

/// 预检与 start 对同一份配置给出同一结论：公网绑定缺 SecurityPlugin、strict 下的未认领 namespace 都失败。
#[tokio::test]
async fn the_config_check_rejects_what_start_rejects() {
    let public = vec![("server.http.bind", serde_json::json!("0.0.0.0:0"))];
    let unclaimed = vec![
        ("server.http.bind", serde_json::json!("127.0.0.1:0")),
        ("servr.http.bind", serde_json::json!("127.0.0.1:1")),
    ];
    for (overrides, expected) in [(public, "without SecurityPlugin"), (unclaimed, "servr")] {
        let report = App::new()
            .runtime_config(runtime_with(&overrides))
            .check_config();
        assert!(
            report.errors.iter().any(|error| error.contains(expected)),
            "{report}"
        );
        let started = App::new().runtime_config(runtime_with(&overrides)).start();
        let message = started.await.err().expect("start fails").to_string();
        assert!(message.contains(expected), "{expected}: {message}");
    }
}

#[test]
fn the_config_check_accepts_what_start_accepts() {
    let lenient = [
        ("server.http.bind", serde_json::json!("127.0.0.1:0")),
        ("servr.http.bind", serde_json::json!("127.0.0.1:1")),
        ("config.strict", serde_json::json!(false)),
    ];
    let report = App::new()
        .runtime_config(runtime_with(&lenient))
        .check_config();
    assert!(report.is_ok(), "{report}");
    assert_eq!(report.unclaimed, ["servr"]);
    let acknowledged = [
        ("server.http.bind", serde_json::json!("0.0.0.0:0")),
        (
            "server.http.allow_without_security",
            serde_json::json!(true),
        ),
        ("server.management.bind", serde_json::json!("127.0.0.1:0")),
    ];
    let report = App::new()
        .runtime_config(runtime_with(&acknowledged))
        .check_config();
    assert!(report.is_ok(), "{report}");
}

/// `App::http_bind` 覆盖配置地址，预检按覆盖后的地址判定。
#[test]
fn the_config_check_judges_the_app_bind_override() {
    let loopback = [("server.http.bind", serde_json::json!("127.0.0.1:0"))];
    let report = App::new()
        .runtime_config(runtime_with(&loopback))
        .http_bind("0.0.0.0:0".parse().unwrap())
        .check_config();
    assert!(
        report
            .errors
            .iter()
            .any(|error| error.contains("without SecurityPlugin")),
        "{report}"
    );
}

#[cfg(feature = "security")]
#[test]
fn the_config_check_requires_a_trusted_proxy_policy_for_a_public_security_bind() {
    use crate::plugins::security::SecurityPlugin;
    let public = [
        ("server.http.bind", serde_json::json!("0.0.0.0:0")),
        ("server.management.bind", serde_json::json!("127.0.0.1:0")),
    ];
    let report = App::new()
        .runtime_config(runtime_with(&public))
        .plugin(SecurityPlugin::new())
        .check_config();
    assert!(
        report
            .errors
            .iter()
            .any(|error| error.contains("security.trusted_proxy.policy")),
        "{report}"
    );
    let mut declared = public.to_vec();
    declared.push(("security.trusted_proxy.policy", serde_json::json!("peer")));
    let report = App::new()
        .runtime_config(runtime_with(&declared))
        .plugin(SecurityPlugin::new())
        .check_config();
    assert!(report.is_ok(), "{report}");
    // 经 `App::plugins` 注册的 SecurityPlugin 同样计入，与 start 一致。
    let mut registry = crate::plugin::PluginRegistry::new();
    registry.register(SecurityPlugin::new());
    let report = App::new()
        .runtime_config(runtime_with(&declared))
        .plugins(registry)
        .check_config();
    assert!(report.is_ok(), "{report}");
}

#[tokio::test]
async fn app_run_exits_with_an_error_after_a_fabric_task_fails() {
    let run = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .plugin(FailFabricAfterReady)
        .run();
    let result = tokio::time::timeout(Duration::from_secs(10), run)
        .await
        .expect("App::run must stop instead of serving 503 forever");
    let error = result.expect_err("a Fabric task failure must fail the process");
    let message = error.to_string();
    assert!(message.contains("failed terminally"), "{message}");
    assert!(message.contains(FAILURE), "{message}");
}
