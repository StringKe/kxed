use super::*;

#[task(
    mode = "normal",
    output = u8,
    error = String,
    max_input = 64,
    max_result = 64,
    kind = 62002
)]
struct AppTaskProbe {
    value: u8,
}

impl NormalTask for AppTaskProbe {
    fn run(self, _ctx: TaskContext) -> TaskFuture<'static, std::result::Result<u8, String>> {
        Box::pin(async move { Ok(self.value) })
    }
}

#[tokio::test]
async fn default_app_runs_registered_tasks() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .start()
        .await
        .expect("app start");
    let service = running.state::<TaskService>().expect("TaskService");
    let handle = AppTaskProbe { value: 7 }
        .submit(&service, TaskOptions::new(64).unwrap())
        .await
        .expect("task admission");
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(7)
    );
    running.shutdown().await.expect("app shutdown");
}

#[tokio::test]
async fn n1_fabric_adapter_returns_local_route() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("runtime config"))
        .start()
        .await
        .expect("app start");
    let adapter = running
        .state::<crate::assembly::FabricTaskAdapter>()
        .expect("FabricTaskAdapter");
    assert_eq!(
        kxed_task::TaskRouteAdapter::route(adapter.as_ref(), None),
        kxed_task::TaskRoute::Local
    );
    running.shutdown().await.expect("app shutdown");
}
