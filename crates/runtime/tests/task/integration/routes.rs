use kxed_core::testing::{PluginHarness, EVENT_LIMIT};
use kxed_core::AppErr;
use kxed_runtime::task::{
    task, AppCtxTasks, NormalTask, TaskCtx, TaskOutcome, TaskPlugin, TaskServiceError, TaskSettings,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use tokio::sync::{Notify, Semaphore};

static HOLDING: Notify = Notify::const_new();
static HELD: AtomicBool = AtomicBool::new(false);
static RELEASE: Semaphore = Semaphore::const_new(0);
static BULK_RAN: AtomicUsize = AtomicUsize::new(0);

/// 占住 `test-routes` 队列唯一的名额，直到测试放行。
#[derive(Serialize, Deserialize)]
struct RouteHolder;

#[task(
    name = "test.routes.holder",
    queue = "test-routes",
    max_input = 64,
    max_result = 64
)]
impl NormalTask for RouteHolder {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        HELD.store(true, Ordering::Release);
        HOLDING.notify_one();
        RELEASE.acquire().await.map_err(AppErr::internal)?.forget();
        Ok(())
    }
}

/// 声明在 `default` 队列，由 `tasks.routes` 改投到 `test-routes`。
#[derive(Serialize, Deserialize)]
struct RoutedBulk(u32);

#[task(name = "test.routes.bulk", max_input = 64, max_result = 64)]
impl NormalTask for RoutedBulk {
    async fn run(self, _ctx: &TaskCtx) -> Result<u32, AppErr> {
        BULK_RAN.fetch_add(1, Ordering::AcqRel);
        Ok(self.0)
    }
}

/// 留在 `default` 队列的对照：它执行完时，改投的那条若仍在 `default` 也早该执行了。
#[derive(Serialize, Deserialize)]
struct UnroutedProbe(u32);

#[task(name = "test.routes.probe", max_input = 64, max_result = 64)]
impl NormalTask for UnroutedProbe {
    async fn run(self, _ctx: &TaskCtx) -> Result<u32, AppErr> {
        Ok(self.0)
    }
}

fn routed(task: &str, queue: &str) -> TaskSettings {
    let mut settings = TaskSettings::default();
    settings.concurrency = 4;
    settings.map_per_root_in_flight = 4;
    settings.queues_default_concurrency = Some(1);
    settings.routes.insert(task.to_owned(), queue.to_owned());
    settings
}

/// 改投后的 Task 受目标队列的并发约束：目标队列满时它留在原位，`default` 里提交更晚的照常执行，放行后它才执行。
#[tokio::test]
async fn routes_move_a_task_under_the_target_queue_bound() {
    let mut app = PluginHarness::new()
        .plugin(TaskPlugin::new(routed("test.routes.bulk", "test-routes")))
        .boot()
        .await
        .unwrap();
    let ctx = app.app().clone();
    let holder = ctx.submit(RouteHolder).await.unwrap();
    if !HELD.load(Ordering::Acquire) {
        tokio::time::timeout(EVENT_LIMIT, HOLDING.notified())
            .await
            .expect("the holder starts");
    }
    let bulk = ctx.submit(RoutedBulk(7)).await.unwrap();
    let probe = ctx.submit(UnroutedProbe(9)).await.unwrap();
    let probed = tokio::time::timeout(EVENT_LIMIT, probe.outcome()).await;
    assert_eq!(
        probed.unwrap().unwrap().as_ref(),
        &TaskOutcome::Succeeded(9)
    );
    assert_eq!(BULK_RAN.load(Ordering::Acquire), 0);
    RELEASE.add_permits(1);
    let bulked = tokio::time::timeout(EVENT_LIMIT, bulk.outcome()).await;
    assert_eq!(
        bulked.unwrap().unwrap().as_ref(),
        &TaskOutcome::Succeeded(7)
    );
    let held = tokio::time::timeout(EVENT_LIMIT, holder.outcome()).await;
    assert_eq!(held.unwrap().unwrap().as_ref(), &TaskOutcome::Succeeded(()));
    app.shutdown().await.unwrap();
}

/// 不存在的 Task 名与没有声明的目标队列：预检与启动给出同一条带名字的错误。
#[tokio::test]
async fn routes_to_unknown_tasks_or_queues_fail_closed() {
    for (task, queue) in [
        ("test.routes.absent", "test-routes"),
        ("test.routes.bulk", "test-routse"),
    ] {
        let plugin = TaskPlugin::new(routed(task, queue));
        let config = kxed_core::ConfigLoader::testing().load().unwrap();
        let probe = kxed_core::plugin::ProcessLocalProbe::new(config, Vec::new());
        let checked = kxed_core::plugin::Plugin::check_config(&plugin, &probe)
            .unwrap_err()
            .to_string();
        let booted = PluginHarness::new()
            .plugin(TaskPlugin::new(routed(task, queue)))
            .boot()
            .await
            .err()
            .unwrap();
        assert!(booted.is_configuration(), "{booted}");
        let expected = TaskServiceError::UndeclaredRoute {
            task: task.to_owned(),
            queue: queue.to_owned(),
        }
        .to_string();
        assert!(checked.contains(&expected), "{checked}");
        assert!(booted.to_string().contains(&expected), "{booted}");
    }
}
