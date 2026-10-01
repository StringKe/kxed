#![allow(dead_code)]

pub mod actor;
pub mod adapters;
pub mod cron;
#[cfg(feature = "storage-sqlite")]
pub mod durable;
pub mod graph;
pub mod logs;
pub mod metrics;

use kxed_task::{NormalTask, TaskContext, TaskFuture, TaskMode, TaskOptions, TaskSpec, TaskStatus};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use tokio::sync::Notify;

static GATES: LazyLock<Mutex<HashMap<u64, Arc<Notify>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn gate(id: u64) -> Arc<Notify> {
    let mut gates = GATES.lock().unwrap_or_else(|error| error.into_inner());
    gates
        .entry(id)
        .or_insert_with(|| Arc::new(Notify::new()))
        .clone()
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GateTask {
    pub id: u64,
    pub padding: Vec<u8>,
    pub cooperative: bool,
}

impl TaskSpec for GateTask {
    type Output = usize;
    type Error = String;

    const KIND: u16 = 41_001;
    const IDENTITY: &'static str = "test.gate";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 4_096;
    const MAX_ENCODED_RESULT_BYTES: usize = 4_096;
}

impl NormalTask for GateTask {
    fn run(self, context: TaskContext) -> TaskFuture<'static, Result<Self::Output, Self::Error>> {
        Box::pin(async move {
            let signal = gate(self.id);
            if !self.cooperative {
                signal.notified().await;
                return Ok(self.padding.len());
            }
            loop {
                if context.is_cancelled() {
                    return Err("cancelled".to_owned());
                }
                let notified = signal.notified();
                if context.is_cancelled() {
                    return Err("cancelled".to_owned());
                }
                tokio::select! {
                    _ = notified => return Ok(self.padding.len()),
                    _ = tokio::task::yield_now() => {},
                }
            }
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EchoTask(pub Vec<u8>);

impl TaskSpec for EchoTask {
    type Output = Vec<u8>;
    type Error = String;

    const KIND: u16 = 41_002;
    const IDENTITY: &'static str = "test.echo";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 4_096;
    const MAX_ENCODED_RESULT_BYTES: usize = 4_096;
}

impl NormalTask for EchoTask {
    fn run(self, _context: TaskContext) -> TaskFuture<'static, Result<Self::Output, Self::Error>> {
        Box::pin(async move { Ok(self.0) })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PanicTask;

impl TaskSpec for PanicTask {
    type Output = u8;
    type Error = String;

    const KIND: u16 = 41_003;
    const IDENTITY: &'static str = "test.panic";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 256;
}

impl NormalTask for PanicTask {
    fn run(self, _context: TaskContext) -> TaskFuture<'static, Result<Self::Output, Self::Error>> {
        Box::pin(async move { panic!("intentional Task panic") })
    }
}

pub static SERIALIZATIONS: AtomicUsize = AtomicUsize::new(0);
pub static COUNTING_RUNS: AtomicUsize = AtomicUsize::new(0);
pub static SERIAL_TEST: LazyLock<tokio::sync::Mutex<()>> =
    LazyLock::new(|| tokio::sync::Mutex::new(()));

#[derive(Clone, Debug)]
pub struct CountingTask(pub u8);

impl Serialize for CountingTask {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        SERIALIZATIONS.fetch_add(1, Ordering::AcqRel);
        self.0.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for CountingTask {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        u8::deserialize(deserializer).map(Self)
    }
}

impl TaskSpec for CountingTask {
    type Output = u8;
    type Error = String;

    const KIND: u16 = 41_004;
    const IDENTITY: &'static str = "test.counting";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 256;
}

impl NormalTask for CountingTask {
    fn run(self, _context: TaskContext) -> TaskFuture<'static, Result<Self::Output, Self::Error>> {
        Box::pin(async move {
            COUNTING_RUNS.fetch_add(1, Ordering::AcqRel);
            Ok(self.0)
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OriginTask;

impl TaskSpec for OriginTask {
    type Output = kxed_task::TaskOrigin;
    type Error = String;

    const KIND: u16 = 41_005;
    const IDENTITY: &'static str = "test.origin";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 256;
}

impl NormalTask for OriginTask {
    fn run(self, context: TaskContext) -> TaskFuture<'static, Result<Self::Output, Self::Error>> {
        let origin = context.origin().clone();
        Box::pin(async move { Ok(origin) })
    }
}

pub async fn wait_for<T: TaskSpec>(handle: &kxed_task::TaskHandle<T>, expected: TaskStatus) {
    // 用真实时钟兜底而不是固定 yield 次数。start_paused 让 tokio 时钟停摆，只有
    // std Instant 还在走；机器被门禁的全量测试压满时，固定次数会在状态可见之前用完。
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        if handle.status().await.unwrap() == expected {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "Task did not reach {expected:?}"
        );
        tokio::task::yield_now().await;
    }
}

pub async fn settle() {
    for _ in 0..8 {
        tokio::task::yield_now().await;
    }
}

pub fn options(bytes: usize) -> TaskOptions {
    TaskOptions::new(bytes).unwrap()
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct BadOutput;

impl Serialize for BadOutput {
    fn serialize<S>(&self, _serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        Err(serde::ser::Error::custom("intentional codec failure"))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BadOutputTask;

impl TaskSpec for BadOutputTask {
    type Output = BadOutput;
    type Error = String;
    const KIND: u16 = 42_001;
    const IDENTITY: &'static str = "test.bad-output";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for BadOutputTask {
    fn run(self, _context: TaskContext) -> TaskFuture<'static, Result<BadOutput, String>> {
        Box::pin(async move { Ok(BadOutput) })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FlakyTask {
    pub fail_before: u32,
}

impl TaskSpec for FlakyTask {
    type Output = u32;
    type Error = String;
    const KIND: u16 = 42_002;
    const IDENTITY: &'static str = "test.flaky";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for FlakyTask {
    fn run(self, context: TaskContext) -> TaskFuture<'static, Result<u32, String>> {
        Box::pin(async move {
            if context.attempt() < self.fail_before {
                Err(format!("attempt {}", context.attempt()))
            } else {
                Ok(context.attempt())
            }
        })
    }
}

pub static TIMEOUT_STARTS: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TimeoutTask;

impl TaskSpec for TimeoutTask {
    type Output = ();
    type Error = String;
    const KIND: u16 = 42_003;
    const IDENTITY: &'static str = "test.timeout";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for TimeoutTask {
    fn run(self, _context: TaskContext) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async move {
            TIMEOUT_STARTS.fetch_add(1, Ordering::AcqRel);
            std::future::pending().await
        })
    }
}

/// 把 `TaskContext` 的 identity 原样带回结果，用来断言同一 handler 在 N=1 与
/// N>1 下观测到的 TaskId、attempt、origin、deadline 与幂等 key 完全一致。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservedContext {
    pub id: String,
    pub attempt: u32,
    pub origin: kxed_task::TaskOrigin,
    pub idempotency_key: Option<String>,
    pub has_deadline: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IdentityTask;

impl TaskSpec for IdentityTask {
    type Output = ObservedContext;
    type Error = String;
    const KIND: u16 = 42_004;
    const IDENTITY: &'static str = "test.identity";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl NormalTask for IdentityTask {
    fn run(self, context: TaskContext) -> TaskFuture<'static, Result<ObservedContext, String>> {
        let observed = ObservedContext {
            id: context.id().to_string(),
            attempt: context.attempt(),
            origin: context.origin().clone(),
            idempotency_key: context.idempotency_key().map(|key| key.as_str().to_owned()),
            has_deadline: context.deadline().is_some(),
        };
        Box::pin(async move { Ok(observed) })
    }
}
