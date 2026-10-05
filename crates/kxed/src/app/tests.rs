use crate::plugin::{Plugin, PluginFuture, PluginReady};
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

async fn noop_tcp(_: crate::Tcp, _: crate::ConnCtx) -> std::result::Result<(), crate::AppErr> {
    Ok(())
}

async fn noop_udp(_: crate::Datagram, _: crate::UdpCtx) -> std::result::Result<(), crate::AppErr> {
    Ok(())
}

async fn noop_ws(_: crate::Ws, _: crate::ConnCtx) -> std::result::Result<(), crate::AppErr> {
    Ok(())
}

/// 单值 setter 第二次调用不能静默覆盖第一次，start 报告方法名。
#[tokio::test]
async fn repeated_single_slot_calls_fail_start_with_the_method_name() {
    let addr: std::net::SocketAddr = "127.0.0.1:0".parse().unwrap();
    let cases: Vec<(&str, App)> = vec![
        ("App::on_tcp", App::new().on_tcp(noop_tcp).on_tcp(noop_tcp)),
        ("App::on_udp", App::new().on_udp(noop_udp).on_udp(noop_udp)),
        (
            "App::tcp_framer",
            App::new()
                .tcp_framer(crate::LengthPrefixTcpFramer)
                .tcp_framer(crate::LengthPrefixTcpFramer),
        ),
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
        .on_tcp(noop_tcp)
        .on_udp(noop_udp)
        .tcp_framer(crate::LengthPrefixTcpFramer)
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
    fn ready<'a>(&'a mut self, ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            let fabric = ctx.require_state::<FabricHandle>()?;
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(200)).await;
                fabric.inject_task_failure(FAILURE);
            });
            Ok(())
        })
    }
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
