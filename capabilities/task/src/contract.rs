use crate::{MapChildOutcome, MapCtx, MapReport, ReduceCtx, TaskCtx, TaskMode};
use kxed_core::{CallFailure, FailureClass};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::future::Future;
use std::pin::Pin;

pub type TaskFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type ChildOutcomeOf<C> = MapChildOutcome<<C as TaskSpec>::Output, <C as TaskSpec>::Error>;

#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a task",
    label = "`{Self}` is not declared with `#[kxed::task]`",
    note = "add `#[kxed::task]` or `#[kxed::task(..)]` with arguments to the struct declaration of `{Self}`"
)]
pub trait TaskSpec: Serialize + DeserializeOwned + Send + Sync + 'static {
    type Output: Serialize + DeserializeOwned + Send + Sync + 'static;
    type Error: Serialize + DeserializeOwned + Send + Sync + 'static;

    /// `IDENTITY` 的 64 位稳定键，持久化记录与远端执行请求按它找 handler。
    const KEY: u64;
    const IDENTITY: &'static str;
    /// 改名前的旧 identity；持久化记录或滚动升级中的旧进程用旧 identity 时仍能匹配到本 Task。
    const ALIASES: &'static [&'static str] = &[];
    const VERSION: u32;
    const MODE: TaskMode;
    const MAX_ENCODED_INPUT_BYTES: usize;
    /// 结果上限覆盖 terminal ledger envelope，保证声明容量与实际 wire 所有权一致。
    const MAX_ENCODED_RESULT_BYTES: usize;
    /// 只对持久存储下的 Normal Task 生效：最终失败或丢失时进入 `TaskStatus::Dead`。
    const DEAD_LETTER: bool = false;
    /// 提交未指定 `TaskOptions::with_priority` 时的优先级；Cron occurrence 总用它。
    const PRIORITY: crate::TaskPriority = crate::TaskPriority::Normal;
    /// 只对 Normal Task 生效；`default` 以外的队列必须在 `TaskSettings::queues` 中配置。
    const QUEUE: &'static str = crate::DEFAULT_TASK_QUEUE;
    /// 提交未调用 `TaskOptions::with_retry` 时的重试策略，`#[task(retry = "at_least_once")]` 设置它；Cron occurrence 同样适用。
    const RETRY: crate::RetryPolicy = crate::RetryPolicy::none();

    /// handler 错误的 `CallFailure` 视图，`NormalTask::should_retry` 的默认实现按它的分类判定；
    /// `#[task]` 在错误类型实现了 `CallFailure` 时生成，没有实现时为 `None`；声明 `retry = "at_least_once"` 时宏要求必须实现。
    fn call_failure(_error: &Self::Error) -> Option<&(dyn CallFailure + 'static)> {
        None
    }
}

/// 实现方直接写 `async fn run(self, ctx: &TaskCtx) -> Result<..>`；
/// trait 声明成返回 `impl Future + Send`，Send 由编译器在 impl 处检查。
/// `#[task]` 声明即注册，提交用 [`AppCtxTasks::submit`](crate::AppCtxTasks::submit)，失败原因见 [`TaskService::submit`](crate::TaskService::submit)。
/// ```no_run
/// use kxed_core::{AppCtx, AppErr};
/// use kxed_task::{task, AppCtxTasks, NormalTask, TaskCtx, TaskOptions, TaskOutcome};
///
/// #[task(output = u32, max_input = 4096, max_result = 64)]
/// struct WordCount {
///     text: String,
/// }
///
/// impl NormalTask for WordCount {
///     async fn run(self, _ctx: &TaskCtx) -> Result<u32, AppErr> {
///         u32::try_from(self.text.split_whitespace().count()).map_err(AppErr::internal)
///     }
/// }
///
/// async fn count(ctx: &AppCtx, text: String) -> Result<u32, Box<dyn std::error::Error>> {
///     let handle = ctx.submit(WordCount { text }, TaskOptions::default()).await?;
///     match handle.result().await?.as_ref() {
///         TaskOutcome::Succeeded(words) => Ok(*words),
///         other => Err(format!("word count ended as {:?}", other.status()).into()),
///     }
/// }
/// # fn main() {}
/// ```
pub trait NormalTask: TaskSpec {
    fn run(self, ctx: &TaskCtx) -> impl Future<Output = Result<Self::Output, Self::Error>> + Send;

    /// 返回 false 表示确定性错误：即使 `RetryPolicy` 选入了 `Business` 也不再重试，
    /// 结局是 `TaskFailure::Business` 而不是 `RetryExhausted`。默认按 [`CallFailure::retry_class`] 判定，与 durable Event 订阅同一口径：
    /// `Settled` 不重试；只在提交点 `with_retry` 选入 `Business` 时，没有 `CallFailure` 的错误类型一律可重试。覆写时调用同一个方法以保持一致。
    fn should_retry(error: &Self::Error) -> bool {
        Self::call_failure(error)
            .is_none_or(|failure| failure.retry_class() != FailureClass::Settled)
    }
}

pub trait MapTask: TaskSpec<Output = MapReport> {
    type Child: NormalTask;

    fn map(self, ctx: &MapCtx<Self::Child>)
        -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// map 改过的 root 值在 seal 后作为 mapper 完成态检查点持久化，恢复后的 reduce 从它重建，
/// 所以 map 取 `&mut self`；reduce 是最后一个阶段，直接消费 root。
pub trait MapReduceTask: TaskSpec {
    type Child: NormalTask;

    fn map(
        &mut self,
        ctx: &MapCtx<Self::Child>,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send;

    fn reduce(
        self,
        ctx: &ReduceCtx<ChildOutcomeOf<Self::Child>>,
    ) -> impl Future<Output = Result<Self::Output, Self::Error>> + Send;
}
