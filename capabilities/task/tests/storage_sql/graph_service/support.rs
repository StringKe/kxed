use super::super::service_support::{settings, settled, Probe, ProbeState};
use kxed_core::plugin::PluginManager;
use kxed_task::storage::TaskStore;
use kxed_task::{
    ChildKey, ChildOutcomeOf, MapContext, MapReduceTask, MapReport, MapTask, ReduceContext,
    TaskFuture, TaskMode, TaskOutcome, TaskService, TaskSettings, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

#[derive(Default)]
pub struct Stages {
    pub maps: AtomicUsize,
    pub emitted: AtomicUsize,
    pub reducers: AtomicUsize,
    pub paused: AtomicUsize,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub enum Pause {
    None,
    Map,
    Sealed,
    Reduce,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Fold {
    pub children: u8,
    pub offset: u32,
    pub failures: u32,
    pub pause: Pause,
    pub padding: Vec<u8>,
    pub grow: bool,
    pub hold_children: bool,
}

impl Fold {
    pub fn new(children: u8) -> Self {
        Self {
            children,
            offset: 10,
            failures: 0,
            pause: Pause::None,
            padding: Vec::new(),
            grow: false,
            hold_children: false,
        }
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    pub offset: u32,
    pub children: Vec<(String, u32, u32)>,
}

impl TaskSpec for Fold {
    type Output = Summary;
    type Error = String;
    const KIND: u16 = 44_310;
    const IDENTITY: &'static str = "test.stored-fold";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::MapReduce;
    const MAX_ENCODED_INPUT_BYTES: usize = 256;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl MapReduceTask for Fold {
    type Child = Probe;

    fn map<'a>(&'a mut self, context: MapContext<Probe>) -> TaskFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let stages = context.task().app().state::<Stages>().unwrap();
            let host = context.task().app().state::<ProbeState>().unwrap().host;
            stages.maps.fetch_add(1, Ordering::AcqRel);
            for child in 0..self.children {
                context
                    .emit(
                        ChildKey::new(child.to_string()).unwrap(),
                        Probe {
                            wait: self.hold_children,
                            failures: self.failures,
                        },
                    )
                    .await
                    .map_err(|error| error.to_string())?;
                stages.emitted.fetch_add(1, Ordering::AcqRel);
                if child == 0 && host == 1 && matches!(self.pause, Pause::Map) {
                    stages.paused.fetch_add(1, Ordering::AcqRel);
                    std::future::pending::<()>().await;
                }
            }
            context.seal().await.map_err(|error| error.to_string())?;
            if host == 1 && matches!(self.pause, Pause::Sealed) {
                stages.paused.fetch_add(1, Ordering::AcqRel);
                std::future::pending::<()>().await;
            }
            self.offset += 100;
            if self.grow {
                self.padding.resize(512, 0);
            }
            Ok(())
        })
    }

    fn reduce<'a>(
        &'a mut self,
        mut context: ReduceContext<ChildOutcomeOf<Probe>>,
    ) -> TaskFuture<'a, Result<Summary, String>> {
        Box::pin(async move {
            let stages = context.task().app().state::<Stages>().unwrap();
            let host = context.task().app().state::<ProbeState>().unwrap().host;
            stages.reducers.fetch_add(1, Ordering::AcqRel);
            let mut children = Vec::new();
            while let Some(child) = context.next().await.map_err(|error| error.to_string())? {
                let TaskOutcome::Succeeded((executor, _)) = child.outcome.as_ref() else {
                    return Err("child failed".to_owned());
                };
                children.push((child.child_key.to_string(), *executor, child.attempts));
                if host == 1 && matches!(self.pause, Pause::Reduce) {
                    stages.paused.fetch_add(1, Ordering::AcqRel);
                    std::future::pending::<()>().await;
                }
            }
            Ok(Summary {
                offset: self.offset,
                children,
            })
        })
    }
}

#[derive(Serialize, Deserialize)]
pub struct Batch {
    pub children: u8,
    pub failures: u32,
    pub seal: bool,
}

impl TaskSpec for Batch {
    type Output = MapReport;
    type Error = String;
    const KIND: u16 = 44_311;
    const IDENTITY: &'static str = "test.stored-batch";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Map;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl MapTask for Batch {
    type Child = Probe;

    fn map(self, context: MapContext<Probe>) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async move {
            for child in 0..self.children {
                context
                    .emit(
                        ChildKey::new(child.to_string()).unwrap(),
                        Probe {
                            wait: false,
                            failures: self.failures,
                        },
                    )
                    .await
                    .map_err(|error| error.to_string())?;
            }
            if self.seal {
                context.seal().await.map_err(|error| error.to_string())?;
            }
            Ok(())
        })
    }
}

pub struct Host {
    pub service: TaskService,
    pub stages: Arc<Stages>,
    pub children: Arc<ProbeState>,
    _manager: PluginManager,
}

impl Host {
    pub async fn new(store: Arc<dyn TaskStore>, host: u32, settings: TaskSettings) -> Self {
        let mut manager = PluginManager::new();
        let stages = manager.provide(Stages::default()).unwrap();
        let children = manager.provide(ProbeState::new(host)).unwrap();
        let service = TaskService::with_storage(settings, manager.app_state(), store)
            .await
            .unwrap();
        service.register_normal::<Probe>().unwrap();
        service.register_map::<Batch>().unwrap();
        service.register_map_reduce::<Fold>().unwrap();
        Self {
            service,
            stages,
            children,
            _manager: manager,
        }
    }
}

pub fn single_slot() -> TaskSettings {
    let mut settings = settings();
    settings.running_concurrency = 1;
    settings.ready_items = 1;
    settings.result_items = 1;
    settings.graph_per_root_children = 8;
    settings.graph_per_root_in_flight = 1;
    settings.graph_reorder_window = 1;
    settings
}

pub async fn result<T: TaskSpec>(
    handle: &kxed_task::TaskHandle<T>,
) -> Arc<TaskOutcome<T::Output, T::Error>> {
    match tokio::time::timeout(std::time::Duration::from_secs(10), settled(handle)).await {
        Ok(Ok(result)) => result,
        Ok(Err(error)) => panic!(
            "result read failed: {error}, status: {:?}",
            handle.status().await
        ),
        Err(_) => panic!("result wait timed out, status: {:?}", handle.status().await),
    }
}
