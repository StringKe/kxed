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
