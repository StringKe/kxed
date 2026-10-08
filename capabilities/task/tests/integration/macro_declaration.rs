use kxed_core::plugin::AppState;
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr};
use kxed_task::{
    task, AppCtxTasks, ChildOutcomeOf, CronSchedule, CronScheduleError, MapCtx, MapReduceTask,
    MapReport, MapTask, NormalTask, ReduceCtx, TaskCtx, TaskOptions, TaskOutcome, TaskPlugin,
    TaskService, TaskSettings, TaskSpec, TaskSubmitError,
};
use std::time::Duration;

#[task(output = u32, max_input = 128, max_result = 128)]
struct Increment(u32);

impl NormalTask for Increment {
    async fn run(self, _ctx: &TaskCtx) -> Result<Self::Output, Self::Error> {
        Ok(self.0 + 1)
    }
}

#[task(child = Increment, max_input = 128, max_result = 256)]
struct EmptyMap;

impl MapTask for EmptyMap {
    type Child = Increment;

    async fn map(self, ctx: &MapCtx<Self::Child>) -> Result<(), AppErr> {
        ctx.seal().await.map_err(AppErr::internal)
    }
}

#[task(
    child = Increment,
    output = u32,
    max_input = 128,
    max_result = 256,
    aliases = ["macro_declaration::LegacyReduce"]
)]
struct EmptyReduce;

impl MapReduceTask for EmptyReduce {
    type Child = Increment;

    async fn map(&mut self, ctx: &MapCtx<Self::Child>) -> Result<(), AppErr> {
        ctx.seal().await.map_err(AppErr::internal)
    }

    async fn reduce(self, ctx: &ReduceCtx<ChildOutcomeOf<Self::Child>>) -> Result<u32, AppErr> {
        assert!(ctx.next().await.map_err(AppErr::internal)?.is_none());
        Ok(7)
    }
}

/// 省略 `error` 取 `AppErr`，键由 identity 派生，别名登记到同一条声明。
#[test]
fn defaults_derive_the_key_from_the_identity_and_register_aliases() {
    assert_eq!(
        <Increment as TaskSpec>::KEY,
        kxed_task::key_of(<Increment as TaskSpec>::IDENTITY)
    );
    let tasks = kxed_task::validate_registry().unwrap();
    assert_eq!(
        tasks
            .get(kxed_task::key_of("macro_declaration::LegacyReduce"))
            .map(|declaration| declaration.identity),
        Some(<EmptyReduce as TaskSpec>::IDENTITY)
    );
    let _: fn(TaskOutcome<u32, AppErr>) =
        |_outcome: TaskOutcome<<Increment as TaskSpec>::Output, <Increment as TaskSpec>::Error>| {};
}

#[tokio::test]
async fn macro_declarations_are_submitted_through_the_app_context() {
    let mut app = PluginHarness::new()
        .plugin(TaskPlugin::new(TaskSettings::default()))
        .boot()
        .await
        .unwrap();
    let ctx = app.app().clone();
    let handle = ctx
        .submit(Increment(41), TaskOptions::default().with_max_result(128))
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(42)
    );
    let map = ctx
        .submit(EmptyMap, TaskOptions::default().with_max_result(256))
        .await
        .unwrap();
    assert_eq!(
        map.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(MapReport::default())
    );
    let reduce = ctx
        .submit(EmptyReduce, TaskOptions::default().with_max_result(256))
        .await
        .unwrap();
    assert_eq!(
        reduce.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(7)
    );
    assert_eq!(
        kxed_task::validate_registry()
            .unwrap()
            .get(<Increment as TaskSpec>::KEY)
            .map(|declaration| declaration.identity),
        Some(<Increment as TaskSpec>::IDENTITY)
    );
    let held = app.require_state::<TaskService>().unwrap();
    app.shutdown().await.unwrap();

    // 停机后仍持有 service 的调用方同样被拒绝：关闭由 TaskService 自身的准入闸门保证。
    assert_eq!(
        held.submit(
            Increment(1),
            kxed_task::InstanceTrigger::Now,
            TaskOptions::default().with_max_result(128)
        )
        .await
        .err(),
        Some(TaskSubmitError::Closed)
    );
    assert_eq!(
        ctx.submit(Increment(1), TaskOptions::default().with_max_result(128))
            .await
            .err(),
        Some(TaskSubmitError::Closed)
    );
    let schedule = CronSchedule::parse("0 * * * * *").unwrap();
    assert_eq!(
        ctx.schedule_cron(
            Increment(1),
            schedule,
            TaskOptions::default().with_max_result(128)
        )
        .await
        .err(),
        Some(CronScheduleError::Closed)
    );
}

#[tokio::test]
async fn an_app_context_without_a_task_service_reports_closed() {
    let ctx = AppCtx::new(AppState::default());
    assert_eq!(
        ctx.submit(Increment(1), TaskOptions::default().with_max_result(128))
            .await
            .err(),
        Some(TaskSubmitError::Closed)
    );
    assert_eq!(
        ctx.submit_after(
            Increment(1),
            Duration::from_secs(1),
            TaskOptions::default().with_max_result(128)
        )
        .await
        .err(),
        Some(TaskSubmitError::Closed)
    );
}
