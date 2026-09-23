use super::*;

#[derive(Clone)]
struct DefaultLifecycleProbe {
    phases: std::sync::Arc<std::sync::Mutex<Vec<&'static str>>>,
}

impl kxed::plugin::Plugin for DefaultLifecycleProbe {
    fn start<'a>(&'a mut self, _ctx: kxed::plugin::PluginStart) -> kxed::plugin::PluginFuture<'a> {
        let phases = self.phases.clone();
        Box::pin(async move {
            phases.lock().unwrap().push("start");
            Ok(())
        })
    }

    fn ready<'a>(&'a mut self, _ctx: kxed::plugin::PluginReady) -> kxed::plugin::PluginFuture<'a> {
        let phases = self.phases.clone();
        Box::pin(async move {
            phases.lock().unwrap().push("ready");
            Ok(())
        })
    }

    fn drain<'a>(&'a mut self, _ctx: kxed::plugin::PluginDrain) -> kxed::plugin::PluginFuture<'a> {
        let phases = self.phases.clone();
        Box::pin(async move {
            phases.lock().unwrap().push("drain");
            Ok(())
        })
    }

    fn shutdown<'a>(
        &'a mut self,
        _ctx: kxed::plugin::PluginShutdown,
    ) -> kxed::plugin::PluginFuture<'a> {
        let phases = self.phases.clone();
        Box::pin(async move {
            phases.lock().unwrap().push("shutdown");
            Ok(())
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn default_assembly_and_custom_plugin_share_one_lifecycle() {
    use kxed::plugin::PluginId;

    let phases = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let running = App::new()
        .runtime_config(test_runtime_config(true, true, true))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .plugin(DefaultLifecycleProbe {
            phases: phases.clone(),
        })
        .start()
        .await
        .expect("default assembly");

    let statuses = running.plugin_statuses();
    assert!(statuses.iter().all(|status| status.ready));
    let names = statuses
        .iter()
        .map(|status| status.plugin)
        .collect::<Vec<_>>();
    status_position(&names, PluginId::of::<DefaultLifecycleProbe>().name());

    running.shutdown().await.expect("default set shutdown");
    assert_eq!(
        *phases.lock().unwrap(),
        ["start", "ready", "drain", "shutdown"]
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn config_switches_keep_the_default_assembly_startable() {
    use kxed::plugin::PluginId;

    let running = App::new()
        .runtime_config(test_runtime_config(true, false, false))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .start()
        .await
        .expect("capability-pruned default set");
    let names = running
        .plugin_statuses()
        .into_iter()
        .map(|status| status.plugin)
        .collect::<Vec<_>>();

    assert!(!names.is_empty());
    assert!(!names.contains(&PluginId::of::<DefaultLifecycleProbe>().name()));
    running.shutdown().await.expect("pruned set shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scheduling_without_execution_still_starts_task_plugin() {
    let running = App::new()
        .runtime_config(test_runtime_config(true, false, true))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .start()
        .await
        .expect("scheduling-only default set");
    running.state::<TaskService>().expect("TaskService");
    running.shutdown().await.expect("scheduling-only shutdown");
}

fn status_position(names: &[&'static str], expected: &'static str) -> usize {
    names
        .iter()
        .position(|name| *name == expected)
        .unwrap_or_else(|| panic!("missing plugin status for {expected}"))
}

#[task(
    mode = "normal",
    output = u32,
    error = String,
    max_input = 64,
    max_result = 64,
    kind = 63501
)]
struct DrainOrderTask(u32);

impl NormalTask for DrainOrderTask {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<Self::Output, Self::Error>> {
        Box::pin(async move { Ok(self.0) })
    }
}

struct TaskBarrierProbe {
    observed: std::sync::Arc<std::sync::Mutex<Option<bool>>>,
}

impl kxed::plugin::Plugin for TaskBarrierProbe {
    fn drain<'a>(&'a mut self, ctx: kxed::plugin::PluginDrain) -> kxed::plugin::PluginFuture<'a> {
        Box::pin(async move {
            let service = ctx.state::<TaskService>()?;
            let submitted = DrainOrderTask(1)
                .submit(&service, TaskOptions::new(64).unwrap())
                .await;
            let closed = matches!(submitted, Err(kxed::TaskSubmitError::Closed));
            *self.observed.lock().unwrap() = Some(closed);
            Ok(())
        })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_task_barrier_closes_external_admission_before_custom_plugins_drain() {
    let observed = std::sync::Arc::new(std::sync::Mutex::new(None));
    let running = App::new()
        .runtime_config(test_runtime_config(true, true, true))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .plugin(TaskBarrierProbe {
            observed: observed.clone(),
        })
        .start()
        .await
        .expect("default assembly");

    running.shutdown().await.expect("shutdown");
    assert_eq!(*observed.lock().unwrap(), Some(true));
}
