use kxed_core::plugin::{Plugin, PluginDependencies, PluginFuture, PluginStart};
use kxed_core::ConfigSection;
use kxed_task::{
    ChildKey, ChildOutcomeOf, MapContext, MapReduceTask, MapReport, MapTask, NormalTask,
    ReduceContext, TaskContext, TaskFuture, TaskMode, TaskOrigin, TaskOutcome, TaskPlugin,
    TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;

#[derive(Serialize, Deserialize)]
pub struct BusinessConfig {
    pub limit: u32,
}

impl ConfigSection for BusinessConfig {
    const NAMESPACE: &'static str = "task_business";

    fn defaults() -> serde_json::Value {
        serde_json::json!({"limit": 3})
    }
}

pub struct BusinessService {
    pub host: u32,
    pub stages: Mutex<Vec<&'static str>>,
}

pub struct BusinessPlugin(pub u32);

impl Plugin for BusinessPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.after::<TaskPlugin>();
    }

    fn start<'a>(&'a mut self, context: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            context.provide(BusinessService {
                host: self.0,
                stages: Mutex::new(Vec::new()),
            })?;
            Ok(())
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub host: u32,
    pub limit: u32,
    pub cron: bool,
}

async fn observe(context: &TaskContext, stage: &'static str) -> Result<Snapshot, String> {
    let app = context.app();
    if app.request_context().is_some() || app.identity().is_some() {
        return Err("Task inherited a request scope".to_owned());
    }
    let service = app
        .state::<BusinessService>()
        .ok_or_else(|| "business service missing".to_owned())?;
    let config = app
        .config::<BusinessConfig>()
        .map_err(|error| error.to_string())?;
    tokio::task::yield_now().await;
    service.stages.lock().unwrap().push(stage);
    Ok(Snapshot {
        host: service.host,
        limit: config.limit,
        cron: matches!(context.origin(), TaskOrigin::Cron(_)),
    })
}

#[derive(Serialize, Deserialize)]
pub struct ReadBusiness;

impl TaskSpec for ReadBusiness {
    type Output = Snapshot;
    type Error = String;
    const KIND: u16 = 45_401;
    const IDENTITY: &'static str = "test.task-business";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 256;
}

impl NormalTask for ReadBusiness {
    fn run(self, context: TaskContext) -> TaskFuture<'static, Result<Snapshot, String>> {
        Box::pin(async move { observe(&context, "normal").await })
    }
}

#[derive(Default, Serialize, Deserialize)]
pub struct BusinessReduce {
    mapped: Option<Snapshot>,
}

impl TaskSpec for BusinessReduce {
    type Output = Vec<Snapshot>;
    type Error = String;
    const KIND: u16 = 45_402;
    const IDENTITY: &'static str = "test.task-business-reduce";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::MapReduce;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 256;
}

impl MapReduceTask for BusinessReduce {
    type Child = ReadBusiness;

    fn map<'a>(
        &'a mut self,
        context: MapContext<ReadBusiness>,
    ) -> TaskFuture<'a, Result<(), String>> {
        Box::pin(async move {
            self.mapped = Some(observe(context.task(), "map-reduce-map").await?);
            context
                .emit(ChildKey::new("business").unwrap(), ReadBusiness)
                .await
                .map_err(|error| error.to_string())?;
            context.seal().await.map_err(|error| error.to_string())
        })
    }

    fn reduce<'a>(
        &'a mut self,
        mut context: ReduceContext<ChildOutcomeOf<ReadBusiness>>,
    ) -> TaskFuture<'a, Result<Vec<Snapshot>, String>> {
        Box::pin(async move {
            let mut snapshots = vec![self.mapped.take().unwrap()];
            while let Some(child) = context.next().await.map_err(|error| error.to_string())? {
                let TaskOutcome::Succeeded(value) = child.outcome.as_ref() else {
                    return Err(format!("child failed: {:?}", child.outcome));
                };
                snapshots.push(value.clone());
            }
            snapshots.push(observe(context.task(), "reduce").await?);
            Ok(snapshots)
        })
    }
}

#[derive(Serialize, Deserialize)]
pub struct BusinessMap;

impl TaskSpec for BusinessMap {
    type Output = MapReport;
    type Error = String;
    const KIND: u16 = 45_403;
    const IDENTITY: &'static str = "test.task-business-map";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Map;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 256;
}

impl MapTask for BusinessMap {
    type Child = ReadBusiness;

    fn map(self, context: MapContext<ReadBusiness>) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async move {
            observe(context.task(), "map").await?;
            context
                .emit(ChildKey::new("business").unwrap(), ReadBusiness)
                .await
                .map_err(|error| error.to_string())?;
            context.seal().await.map_err(|error| error.to_string())
        })
    }
}
