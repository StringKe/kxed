use crate::plugin::{PluginResult, PluginStopToken};
use crate::runtime::Runtime;
use std::sync::Arc;
use std::time::Duration;

const SUPERVISOR_POLL_INTERVAL: Duration = Duration::from_millis(50);

/// `runtime.begin_shutdown()` 才是让 graceful HTTP server 收口的信号，而 plugin stop token 要等 drain 的第一轮 request_stop 才置位。
/// 健康检查必须先看同一个信号，否则这段窗口里正常结束的 listener 任务会被记成 transport 异常退出，进程停机返回退出码 1。
pub(super) async fn supervise(runtime: Arc<Runtime>, stop: PluginStopToken) -> PluginResult {
    loop {
        // 先看任务再看停机信号：两次读之间开始的停机会让 listener 正常退出，反过来读会把它记成异常。
        let healthy = transport_tasks_healthy(&runtime);
        if stop.is_cancelled() || runtime.shutdown_requested() {
            return Ok(());
        }
        if !healthy {
            return Err("a transport task exited unexpectedly".into());
        }
        tokio::select! {
            biased;
            () = stop.cancelled() => return Ok(()),
            () = tokio::time::sleep(SUPERVISOR_POLL_INTERVAL) => {}
        }
    }
}

pub(super) fn transport_tasks_healthy(runtime: &Runtime) -> bool {
    runtime.task_errors.lock().is_empty()
        && runtime.tasks.lock().iter().all(|task| !task.is_finished())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::PluginStopSignal;
    use crate::runtime::{boot_runtime, RuntimeTask};
    use kxed_runtime::fabric::FabricSettings as InternalFabricConfig;

    async fn runtime_with_finished_task() -> Arc<Runtime> {
        let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
        let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
            .await
            .expect("runtime");
        let task = tokio::spawn(async {});
        while !task.is_finished() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        runtime.tasks.lock().push(RuntimeTask::Plain(task));
        runtime
    }

    #[tokio::test]
    async fn a_graceful_shutdown_is_not_reported_as_a_transport_failure() {
        let runtime = runtime_with_finished_task().await;
        runtime.begin_shutdown();
        let (_signal, stop) = PluginStopSignal::new();

        let result = tokio::time::timeout(
            kxed_core::testing::EVENT_LIMIT,
            supervise(runtime.clone(), stop),
        )
        .await
        .expect("supervisor returns");

        assert!(result.is_ok());
        runtime.shutdown().await.expect("shutdown");
    }

    /// 持锁把 supervisor 卡在授权检查与任务检查之间，停机与 listener 退出都落进这段窗口。
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_shutdown_that_starts_mid_check_is_not_reported_as_a_transport_failure() {
        let config = InternalFabricConfig::with_ephemeral_ports().expect("config");
        let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
            .await
            .expect("runtime");
        let listener = tokio::spawn(async {});
        while !listener.is_finished() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let (_signal, stop) = PluginStopSignal::new();
        let supervisor = {
            let mut tasks = runtime.tasks.lock();
            let supervisor = tokio::spawn(supervise(runtime.clone(), stop));
            std::thread::sleep(Duration::from_millis(200));
            runtime.begin_shutdown();
            tasks.push(RuntimeTask::Plain(listener));
            supervisor
        };

        let result = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, supervisor)
            .await
            .expect("supervisor returns")
            .expect("supervisor joins");

        assert!(result.is_ok(), "{result:?}");
        runtime.shutdown().await.expect("shutdown");
    }

    #[tokio::test]
    async fn a_transport_task_that_exits_while_running_is_still_reported() {
        let runtime = runtime_with_finished_task().await;
        let (_signal, stop) = PluginStopSignal::new();

        let result = tokio::time::timeout(
            kxed_core::testing::EVENT_LIMIT,
            supervise(runtime.clone(), stop),
        )
        .await
        .expect("supervisor returns")
        .expect_err("a finished transport task is a failure");

        assert!(result.to_string().contains("exited unexpectedly"));
        runtime.shutdown().await.expect("shutdown");
    }
}
