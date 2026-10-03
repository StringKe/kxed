use super::gate;
use kxed_task::{
    ChildKey, MapContext, MapReduceTask, MapReport, MapTask, NormalTask, ReduceContext,
    TaskContext, TaskFuture, TaskMode, TaskSpec,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::LazyLock;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ChildBehavior {
    Ok(u8),
    Err,
    Gate(u64, u8),
    FailFirst(u8),
    Panic,
    /// 返回 `GraphChild::is_retryable` 判为永久的错误。
    Permanent,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GraphChild {
    pub behavior: ChildBehavior,
}

impl GraphChild {
    pub fn ok(value: u8) -> Self {
        Self {
            behavior: ChildBehavior::Ok(value),
        }
    }
}

impl TaskSpec for GraphChild {
    type Output = u8;
    type Error = String;
    const KIND: u16 = 44_001;
    const IDENTITY: &'static str = "test.graph-child";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 256;
    const MAX_ENCODED_RESULT_BYTES: usize = 256;
}

impl NormalTask for GraphChild {
    fn run(self, context: TaskContext) -> TaskFuture<'static, Result<u8, String>> {
        Box::pin(async move {
            match self.behavior {
                ChildBehavior::Ok(value) => Ok(value),
                ChildBehavior::Err => Err("child-error".to_owned()),
                ChildBehavior::Gate(id, value) => {
                    gate(id).notified().await;
                    Ok(value)
                }
                ChildBehavior::FailFirst(_value) if context.attempt() == 0 => {
                    Err("retry".to_owned())
                }
                ChildBehavior::FailFirst(value) => Ok(value),
                ChildBehavior::Panic => panic!("graph child panic"),
                ChildBehavior::Permanent => Err("permanent".to_owned()),
            }
        })
    }

    fn is_retryable(error: &String) -> bool {
        error != "permanent"
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MapPlan {
    pub children: Vec<(String, ChildBehavior)>,
    pub seal: bool,
    pub fail_mapper: bool,
}

impl TaskSpec for MapPlan {
    type Output = MapReport;
    type Error = String;
    const KIND: u16 = 44_002;
    const IDENTITY: &'static str = "test.map-plan";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Map;
    const MAX_ENCODED_INPUT_BYTES: usize = 4_096;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl MapTask for MapPlan {
    type Child = GraphChild;

    fn map(self, context: MapContext<GraphChild>) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async move {
            for (key, behavior) in self.children {
                context
                    .emit(ChildKey::new(key).unwrap(), GraphChild { behavior })
                    .await
                    .map_err(|error| error.to_string())?;
            }
            if self.seal {
                context.seal().await.map_err(|error| error.to_string())?;
            }
            if self.fail_mapper {
                Err("mapper-error".to_owned())
            } else {
                Ok(())
            }
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReduceSummary {
    pub keys: Vec<String>,
    pub states: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReducePlan {
    pub children: Vec<(String, ChildBehavior)>,
    pub seal: bool,
    pub fail_mapper: bool,
}

pub static REDUCE_CALLS: AtomicUsize = AtomicUsize::new(0);
pub static REDUCE_TEST: LazyLock<tokio::sync::Mutex<()>> =
    LazyLock::new(|| tokio::sync::Mutex::new(()));

impl TaskSpec for ReducePlan {
    type Output = ReduceSummary;
    type Error = String;
    const KIND: u16 = 44_003;
    const IDENTITY: &'static str = "test.reduce-plan";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::MapReduce;
    const MAX_ENCODED_INPUT_BYTES: usize = 4_096;
    const MAX_ENCODED_RESULT_BYTES: usize = 4_096;
}

impl MapReduceTask for ReducePlan {
    type Child = GraphChild;

    fn map<'a>(
        &'a mut self,
        context: MapContext<GraphChild>,
    ) -> TaskFuture<'a, Result<(), String>> {
        Box::pin(async move {
            for (key, behavior) in self.children.clone() {
                context
                    .emit(ChildKey::new(key).unwrap(), GraphChild { behavior })
                    .await
                    .map_err(|error| error.to_string())?;
            }
            if self.seal {
                context.seal().await.map_err(|error| error.to_string())?;
            }
            if self.fail_mapper {
                Err("mapper-error".to_owned())
            } else {
                Ok(())
            }
        })
    }

    fn reduce<'a>(
        &'a mut self,
        mut context: ReduceContext<kxed_task::ChildOutcomeOf<GraphChild>>,
    ) -> TaskFuture<'a, Result<ReduceSummary, String>> {
        Box::pin(async move {
            REDUCE_CALLS.fetch_add(1, Ordering::AcqRel);
            let mut keys = Vec::new();
            let mut states = Vec::new();
            while let Some(child) = context.next().await.map_err(|error| error.to_string())? {
                keys.push(child.child_key.to_string());
                let state = match child.outcome.as_ref() {
                    kxed_task::TaskOutcome::Succeeded(_) => "ok",
                    kxed_task::TaskOutcome::Failed(_) => "failed",
                    kxed_task::TaskOutcome::Cancelled => "cancelled",
                    kxed_task::TaskOutcome::DeadlineExceeded => "deadline",
                    kxed_task::TaskOutcome::Lost => "lost",
                };
                states.push(state.to_owned());
            }
            Ok(ReduceSummary { keys, states })
        })
    }
}

pub static CHILD_SERIALIZATIONS: AtomicUsize = AtomicUsize::new(0);
pub static DUPLICATE_RESULT: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Debug)]
pub struct CountingChild(pub u8);

impl Serialize for CountingChild {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        CHILD_SERIALIZATIONS.fetch_add(1, Ordering::AcqRel);
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for CountingChild {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        u8::deserialize(deserializer).map(Self)
    }
}

impl TaskSpec for CountingChild {
    type Output = u8;
    type Error = String;
    const KIND: u16 = 44_004;
    const IDENTITY: &'static str = "test.counting-child";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for CountingChild {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<u8, String>> {
        Box::pin(async move { Ok(self.0) })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DuplicateMap;

impl TaskSpec for DuplicateMap {
    type Output = MapReport;
    type Error = String;
    const KIND: u16 = 44_005;
    const IDENTITY: &'static str = "test.duplicate-map";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Map;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl MapTask for DuplicateMap {
    type Child = CountingChild;

    fn map(self, context: MapContext<CountingChild>) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async move {
            let key = ChildKey::new("same").unwrap();
            context.emit(key.clone(), CountingChild(1)).await.unwrap();
            if matches!(
                context.emit(key, CountingChild(2)).await,
                Err(kxed_task::MapEmitError::DuplicateKey(_))
            ) {
                DUPLICATE_RESULT.store(1, Ordering::Release);
            }
            context.seal().await.unwrap();
            Ok(())
        })
    }
}
