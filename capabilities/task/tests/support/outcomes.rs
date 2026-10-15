use kxed_task::{NormalTask, TaskCtx, TaskMode, TaskSpec};
use serde::{Deserialize, Serialize, Serializer};
use std::sync::atomic::{AtomicUsize, Ordering};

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
