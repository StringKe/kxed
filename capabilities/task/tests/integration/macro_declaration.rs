use kxed_core::plugin::AppState;
use kxed_core::testing::PluginHarness;
use kxed_core::AppCtx;
use kxed_task::{
    task, AppCtxTasks, ChildOutcomeOf, CronSchedule, CronScheduleError, MapContext, MapReduceTask,
    MapReport, MapTask, NormalTask, ReduceContext, TaskContext, TaskOptions, TaskOutcome,
    TaskPlugin, TaskService, TaskSettings, TaskSubmitError,
};
use std::time::Duration;

#[task(
    mode = "normal",
    output = u32,
    error = String,
    max_input = 128,
    max_result = 128
)]
struct Increment(u32);

impl NormalTask for Increment {
    async fn run(self, _context: TaskContext) -> Result<Self::Output, Self::Error> {
        Ok(self.0 + 1)
    }
}

#[task(
    mode = "map",
    child = Increment,
    error = String,
    max_input = 128,
    max_result = 256,
    kind = 61002
)]
struct EmptyMap;

impl MapTask for EmptyMap {
    type Child = Increment;

    async fn map(self, context: MapContext<Self::Child>) -> Result<(), Self::Error> {
        context.seal().await.map_err(|error| error.to_string())
    }
}

#[task(
    mode = "map_reduce",
    child = Increment,
    output = u32,
    error = String,
    max_input = 128,
    max_result = 256,
    kind = 61003
)]
struct EmptyReduce;

impl MapReduceTask for EmptyReduce {
    type Child = Increment;

    async fn map(&mut self, context: MapContext<Self::Child>) -> Result<(), Self::Error> {
        context.seal().await.map_err(|error| error.to_string())
    }

    async fn reduce(
        self,
        mut context: ReduceContext<ChildOutcomeOf<Self::Child>>,
    ) -> Result<Self::Output, Self::Error> {
        assert!(context
            .next()
            .await
            .map_err(|error| error.to_string())?
            .is_none());
        Ok(7)
    }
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
        .submit(Increment(41), TaskOptions::new(128).unwrap())
        .await
        .unwrap();
    assert_eq!(
        handle.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(42)
    );
    let map = ctx
        .submit(EmptyMap, TaskOptions::new(256).unwrap())
        .await
        .unwrap();
    assert_eq!(
        map.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(MapReport::default())
    );
    let reduce = ctx
        .submit(EmptyReduce, TaskOptions::new(256).unwrap())
        .await
        .unwrap();
    assert_eq!(
        reduce.result().await.unwrap().as_ref(),
        &TaskOutcome::Succeeded(7)
    );
    assert_eq!(
        kxed_task::validate_registry()
            .unwrap()
            .get(<Increment as kxed_task::TaskSpec>::KIND)
            .map(|declaration| declaration.identity),
        Some(<Increment as kxed_task::TaskSpec>::IDENTITY)
    );
    let held = app.require_state::<TaskService>().unwrap();
    app.shutdown().await.unwrap();

    // 停机后仍持有 service 的调用方同样被拒绝：关闭由 TaskService 自身的准入闸门保证。
    assert_eq!(
        held.submit(
            Increment(1),
            kxed_task::InstanceTrigger::Now,
            TaskOptions::new(128).unwrap()
        )
        .await
        .err(),
        Some(TaskSubmitError::Closed)
    );
    assert_eq!(
        ctx.submit(Increment(1), TaskOptions::new(128).unwrap())
            .await
            .err(),
        Some(TaskSubmitError::Closed)
    );
    let schedule = CronSchedule::parse("0 * * * * *").unwrap();
    assert_eq!(
        ctx.schedule_cron(Increment(1), schedule, TaskOptions::new(128).unwrap())
            .await
            .err(),
        Some(CronScheduleError::Closed)
    );
}

#[tokio::test]
async fn an_app_context_without_a_task_service_reports_closed() {
    let ctx = AppCtx::new(AppState::default());
    assert_eq!(
        ctx.submit(Increment(1), TaskOptions::new(128).unwrap())
            .await
            .err(),
        Some(TaskSubmitError::Closed)
    );
    assert_eq!(
        ctx.submit_after(
            Increment(1),
            Duration::from_secs(1),
            TaskOptions::new(128).unwrap()
        )
        .await
        .err(),
        Some(TaskSubmitError::Closed)
    );
}
