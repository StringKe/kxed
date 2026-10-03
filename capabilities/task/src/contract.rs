use crate::{MapChildOutcome, MapContext, MapReport, ReduceContext, TaskContext, TaskMode};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::future::Future;
use std::pin::Pin;

pub type TaskFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type ChildOutcomeOf<C> = MapChildOutcome<<C as TaskSpec>::Output, <C as TaskSpec>::Error>;

pub trait TaskSpec: Serialize + DeserializeOwned + Send + Sync + 'static {
    type Output: Serialize + DeserializeOwned + Send + Sync + 'static;
    type Error: Serialize + DeserializeOwned + Send + Sync + 'static;

    const KIND: u16;
    const IDENTITY: &'static str;
    const VERSION: u32;
    const MODE: TaskMode;
    const MAX_ENCODED_INPUT_BYTES: usize;
    /// 结果上限覆盖 terminal ledger envelope，保证声明容量与实际 wire 所有权一致。
    const MAX_ENCODED_RESULT_BYTES: usize;
}

pub trait NormalTask: TaskSpec {
    fn run(self, context: TaskContext) -> TaskFuture<'static, Result<Self::Output, Self::Error>>;

    /// 返回 false 表示确定性错误：即使 `RetryPolicy` 选入了 `Business` 也不再重试，
    /// 结局是 `TaskFailure::Business` 而不是 `RetryExhausted`。
    fn is_retryable(_error: &Self::Error) -> bool {
        true
    }
}

pub trait MapTask: TaskSpec<Output = MapReport> {
    type Child: NormalTask;

    fn map(self, context: MapContext<Self::Child>) -> TaskFuture<'static, Result<(), Self::Error>>;
}

pub trait MapReduceTask: TaskSpec {
    type Child: NormalTask;

    fn map<'a>(
        &'a mut self,
        context: MapContext<Self::Child>,
    ) -> TaskFuture<'a, Result<(), Self::Error>>;

    fn reduce<'a>(
        &'a mut self,
        context: ReduceContext<ChildOutcomeOf<Self::Child>>,
    ) -> TaskFuture<'a, Result<Self::Output, Self::Error>>;
}
