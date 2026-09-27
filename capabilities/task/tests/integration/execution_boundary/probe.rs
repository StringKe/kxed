use kxed_task::{
    ChildKey, ChildOutcomeOf, MapContext, MapReduceTask, NormalTask, ReduceContext, TaskContext,
    TaskFuture, TaskMode, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use tokio::sync::Notify;

#[derive(Default)]
pub struct Observed {
    pub started: Notify,
    pub release: Notify,
    pub effects: AtomicUsize,
}

impl Observed {
    async fn wait_then_apply(&self) {
        self.started.notify_one();
        self.release.notified().await;
        self.effects.fetch_add(1, Ordering::Relaxed);
    }
}

pub fn observed(id: u64) -> Arc<Observed> {
    static OBSERVED: LazyLock<Mutex<HashMap<u64, Arc<Observed>>>> =
        LazyLock::new(|| Mutex::new(HashMap::new()));
    OBSERVED.lock().unwrap().entry(id).or_default().clone()
}

#[derive(Serialize, Deserialize)]
pub struct Probe {
    pub id: u64,
    pub wait: bool,
    pub record: bool,
}

impl TaskSpec for Probe {
    type Output = u64;
    type Error = String;
    const KIND: u16 = 45_206;
    const IDENTITY: &'static str = "test.execution-deadline.probe";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for Probe {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<u64, String>> {
        Box::pin(async move {
            if self.wait {
                observed(self.id).wait_then_apply().await;
            } else if self.record {
                observed(self.id).effects.fetch_add(1, Ordering::Relaxed);
            }
            Ok(self.id)
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stage {
    Mapper,
    Child,
    Reducer,
}

#[derive(Serialize, Deserialize)]
pub struct GraphProbe {
    pub id: u64,
    pub stage: Stage,
}

impl TaskSpec for GraphProbe {
    type Output = u64;
    type Error = String;
    const KIND: u16 = 45_207;
    const IDENTITY: &'static str = "test.execution-deadline.graph";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::MapReduce;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl MapReduceTask for GraphProbe {
    type Child = Probe;

    fn map<'a>(&'a mut self, context: MapContext<Probe>) -> TaskFuture<'a, Result<(), String>> {
        Box::pin(async move {
            if self.stage == Stage::Mapper {
                observed(self.id).wait_then_apply().await;
            }
            context
                .emit(
                    ChildKey::new("child").unwrap(),
                    Probe {
                        id: self.id,
                        wait: self.stage == Stage::Child,
                        record: false,
                    },
                )
                .await
                .map_err(|error| error.to_string())?;
            context.seal().await.map_err(|error| error.to_string())
        })
    }

    fn reduce<'a>(
        &'a mut self,
        _: ReduceContext<ChildOutcomeOf<Probe>>,
    ) -> TaskFuture<'a, Result<u64, String>> {
        Box::pin(async move {
            if self.stage == Stage::Reducer {
                observed(self.id).wait_then_apply().await;
            }
            Ok(self.id)
        })
    }
}
