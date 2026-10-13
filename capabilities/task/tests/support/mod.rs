#![allow(dead_code)]

pub mod actor;
pub mod adapters;
pub mod app_context;
pub mod cron;
#[cfg(feature = "storage-sqlite")]
pub mod durable;
pub mod graph;
pub mod logs;
pub mod metrics;

use kxed_task::{NormalTask, TaskCtx, TaskMode, TaskSpec, TaskStatus};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use tokio::sync::Notify;

static GATES: LazyLock<Mutex<HashMap<u64, Arc<Gate>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// 进程级登记，`cargo test` 同进程跑全部用例：id 在整个 integration 二进制里只能归一个用例。
pub fn gate(id: u64) -> Arc<Gate> {
    let mut gates = GATES.lock().unwrap_or_else(|error| error.into_inner());
    gates.entry(id).or_default().clone()
}

/// 打开后保持打开：handler 还没开始等时放行也不会丢，测试不必先确认 handler 已在等。
#[derive(Default)]
pub struct Gate {
    open: AtomicBool,
    notify: Notify,
}

impl Gate {
    pub fn open(&self) {
        self.open.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub async fn wait(&self) {
        loop {
            let mut notified = std::pin::pin!(self.notify.notified());
            notified.as_mut().enable();
            if self.open.load(Ordering::SeqCst) {
                return;
            }
            notified.await;
        }
    }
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

    const KEY: u64 = 41_001;
    const NAME: &'static str = "test.gate";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 4_096;
    const MAX_ENCODED_RESULT_BYTES: usize = 4_096;
}

impl NormalTask for GateTask {
    async fn run(self, context: &TaskCtx) -> Result<Self::Output, Self::Error> {
        let signal = gate(self.id);
        if !self.cooperative {
            signal.wait().await;
            return Ok(self.padding.len());
        }
        loop {
            if context.is_cancelled() {
                return Err("cancelled".to_owned());
            }
            let notified = signal.wait();
            if context.is_cancelled() {
                return Err("cancelled".to_owned());
            }
            tokio::select! {
                _ = notified => return Ok(self.padding.len()),
                _ = tokio::task::yield_now() => {},
            }
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EchoTask(pub Vec<u8>);

impl TaskSpec for EchoTask {
    type Output = Vec<u8>;
    type Error = String;

    const KEY: u64 = 41_002;
    const NAME: &'static str = "test.echo";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 4_096;
    const MAX_ENCODED_RESULT_BYTES: usize = 4_096;
}

impl NormalTask for EchoTask {
    async fn run(self, _context: &TaskCtx) -> Result<Self::Output, Self::Error> {
        Ok(self.0)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PanicTask;

impl TaskSpec for PanicTask {
    type Output = u8;
    type Error = String;

    const KEY: u64 = 41_003;
    const NAME: &'static str = "test.panic";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 256;
}

impl NormalTask for PanicTask {
    async fn run(self, _context: &TaskCtx) -> Result<Self::Output, Self::Error> {
        panic!("intentional Task panic")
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

    const KEY: u64 = 41_004;
    const NAME: &'static str = "test.counting";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 256;
}

impl NormalTask for CountingTask {
    async fn run(self, _context: &TaskCtx) -> Result<Self::Output, Self::Error> {
        COUNTING_RUNS.fetch_add(1, Ordering::AcqRel);
        Ok(self.0)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OriginTask;

impl TaskSpec for OriginTask {
    type Output = kxed_task::TaskOrigin;
    type Error = String;

    const KEY: u64 = 41_005;
    const NAME: &'static str = "test.origin";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 256;
}

impl NormalTask for OriginTask {
    async fn run(self, context: &TaskCtx) -> Result<Self::Output, Self::Error> {
        Ok(context.origin().clone())
    }
}

pub async fn wait_for<T: TaskSpec>(handle: &kxed_task::TaskHandle<T>, expected: TaskStatus) {
    // 用真实时钟兜底而不是固定 yield 次数。start_paused 让 tokio 时钟停摆，只有
    // std Instant 还在走；机器被门禁的全量测试压满时，固定次数会在状态可见之前用完。
    let deadline = std::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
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

/// 业务载荷（Task 输入、结果、业务错误）与框架一样按 CBOR 编码；外层 wire 信封仍是 postcard。
pub fn payload<T: Serialize>(value: &T) -> bytes::Bytes {
    let mut bytes = Vec::new();
    ciborium::ser::into_writer(value, &mut bytes).expect("test payload encodes");
    bytes.into()
}

pub fn read_payload<T: DeserializeOwned>(bytes: &[u8]) -> T {
    ciborium::de::from_reader(bytes).expect("test payload decodes")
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
    const KEY: u64 = 42_001;
    const NAME: &'static str = "test.bad-output";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for BadOutputTask {
    async fn run(self, _context: &TaskCtx) -> Result<BadOutput, String> {
        Ok(BadOutput)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FlakyTask {
    pub fail_before: u32,
}

impl TaskSpec for FlakyTask {
    type Output = u32;
    type Error = String;
    const KEY: u64 = 42_002;
    const NAME: &'static str = "test.flaky";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for FlakyTask {
    async fn run(self, context: &TaskCtx) -> Result<u32, String> {
        if context.attempt() < self.fail_before {
            Err(format!("attempt {}", context.attempt()))
        } else {
            Ok(context.attempt())
        }
    }
}

pub static TIMEOUT_STARTS: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct TimeoutTask;

impl TaskSpec for TimeoutTask {
    type Output = ();
    type Error = String;
    const KEY: u64 = 42_003;
    const NAME: &'static str = "test.timeout";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 128;
}

impl NormalTask for TimeoutTask {
    async fn run(self, _context: &TaskCtx) -> Result<(), String> {
        TIMEOUT_STARTS.fetch_add(1, Ordering::AcqRel);
        std::future::pending().await
    }
}

/// 把 `TaskCtx` 的 identity 原样带回结果，用来断言同一 handler 在 N=1 与
/// N>1 下观测到的 TaskId、attempt、origin、deadline 与幂等 key 完全一致。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservedContext {
    pub id: String,
    pub attempt: u32,
    pub origin: kxed_task::TaskOrigin,
    pub idempotency_key: Option<String>,
    pub has_deadline: bool,
    pub app_deadline: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IdentityTask;

impl TaskSpec for IdentityTask {
    type Output = ObservedContext;
    type Error = String;
    const KEY: u64 = 42_004;
    const NAME: &'static str = "test.identity";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl NormalTask for IdentityTask {
    async fn run(self, context: &TaskCtx) -> Result<ObservedContext, String> {
        Ok(ObservedContext {
            id: context.id().to_string(),
            attempt: context.attempt(),
            origin: context.origin().clone(),
            idempotency_key: context.idempotency_key().map(|key| key.as_str().to_owned()),
            has_deadline: context.deadline().is_some(),
            app_deadline: AsRef::<kxed_core::AppCtx>::as_ref(context)
                .deadline()
                .is_some(),
        })
    }
}
