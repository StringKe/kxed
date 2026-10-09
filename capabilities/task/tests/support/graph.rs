use super::gate;
use kxed_task::{
    ChildKey, MapCtx, MapReduceTask, MapReport, MapTask, NormalTask, ReduceCtx, TaskCtx, TaskMode,
    TaskSpec,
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
    /// 返回分类为 `Settled` 的错误，任何重试档都不重试。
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
    const KEY: u64 = 44_001;
    const IDENTITY: &'static str = "test.graph-child";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 256;
    const MAX_ENCODED_RESULT_BYTES: usize = 256;

    fn failure_class(error: &String) -> kxed_core::FailureClass {
        if error == "permanent" {
            kxed_core::FailureClass::Settled
        } else {
            kxed_core::FailureClass::Indeterminate
        }
    }
}

impl NormalTask for GraphChild {
    async fn run(self, context: &TaskCtx) -> Result<u8, String> {
        match self.behavior {
            ChildBehavior::Ok(value) => Ok(value),
            ChildBehavior::Err => Err("child-error".to_owned()),
            ChildBehavior::Gate(id, value) => {
                gate(id).wait().await;
                Ok(value)
            }
            ChildBehavior::FailFirst(_value) if context.attempt() == 0 => Err("retry".to_owned()),
            ChildBehavior::FailFirst(value) => Ok(value),
            ChildBehavior::Panic => panic!("graph child panic"),
            ChildBehavior::Permanent => Err("permanent".to_owned()),
        }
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
    const KEY: u64 = 44_002;
    const IDENTITY: &'static str = "test.map-plan";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Map;
    const MAX_ENCODED_INPUT_BYTES: usize = 4_096;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl MapTask for MapPlan {
    type Child = GraphChild;

    async fn map(self, context: &MapCtx<GraphChild>) -> Result<(), String> {
        for (key, behavior) in self.children {
            context
                .emit_child(ChildKey::new(key).unwrap(), GraphChild { behavior })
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
    const KEY: u64 = 44_003;
    const IDENTITY: &'static str = "test.reduce-plan";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::MapReduce;
    const MAX_ENCODED_INPUT_BYTES: usize = 4_096;
    const MAX_ENCODED_RESULT_BYTES: usize = 4_096;
}

impl MapReduceTask for ReducePlan {
    type Child = GraphChild;

    async fn map(&mut self, context: &MapCtx<GraphChild>) -> Result<(), String> {
        for (key, behavior) in self.children.clone() {
            context
                .emit_child(ChildKey::new(key).unwrap(), GraphChild { behavior })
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
    }

    async fn reduce(
        self,
        context: &ReduceCtx<kxed_task::ChildOutcomeOf<GraphChild>>,
    ) -> Result<ReduceSummary, String> {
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
    const KEY: u64 = 44_004;
    const IDENTITY: &'static str = "test.counting-child";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for CountingChild {
    async fn run(self, _: &TaskCtx) -> Result<u8, String> {
        Ok(self.0)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DuplicateMap;

impl TaskSpec for DuplicateMap {
    type Output = MapReport;
    type Error = String;
    const KEY: u64 = 44_005;
    const IDENTITY: &'static str = "test.duplicate-map";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Map;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl MapTask for DuplicateMap {
    type Child = CountingChild;

    async fn map(self, context: &MapCtx<CountingChild>) -> Result<(), String> {
        let key = ChildKey::new("same").unwrap();
        context
            .emit_child(key.clone(), CountingChild(1))
            .await
            .unwrap();
        if matches!(
            context.emit_child(key, CountingChild(2)).await,
            Err(kxed_task::MapEmitError::DuplicateKey(_))
        ) {
            DUPLICATE_RESULT.store(1, Ordering::Release);
        }
        context.seal().await.unwrap();
        Ok(())
    }
}
