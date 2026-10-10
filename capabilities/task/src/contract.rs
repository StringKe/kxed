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
    note = "derive `Serialize` and `Deserialize` on `{Self}` and write `#[kxed::task]` on its `impl NormalTask for {Self}` block"
)]
pub trait TaskSpec: Serialize + DeserializeOwned + Send + Sync + 'static {
    type Output: Serialize + DeserializeOwned + Send + Sync + 'static;
    type Error: Serialize + DeserializeOwned + Send + Sync + 'static;

    /// `IDENTITY` 的 64 位稳定键，持久化记录与远端执行请求按它找 handler。
    const KEY: u64;
    const IDENTITY: &'static str;
    /// 改名前的旧 identity；持久化记录或滚动升级中的旧进程用旧 identity 时仍能匹配到本 Task。
    const ALIASES: &'static [&'static str] = &[];
    /// 载荷按字段名编码，兼容性只按 serde 规则判断，声明不再带版本号。
    #[doc(hidden)]
    const VERSION: u32 = 1;
    const MODE: TaskMode;
    const MAX_ENCODED_INPUT_BYTES: usize;
    /// 结果上限覆盖 terminal ledger envelope，保证声明容量与实际 wire 所有权一致。
    const MAX_ENCODED_RESULT_BYTES: usize;
    /// 只对持久存储下的 Normal Task 生效：最终失败或丢失时进入 `TaskStatus::Dead`。
    const DEAD_LETTER: bool = false;
    /// 提交未写 `.priority(..)` 时的优先级；Cron occurrence 总用它。
    const PRIORITY: crate::TaskPriority = crate::TaskPriority::Normal;
    /// 只对 Normal Task 生效；声明过的队列自动存在，`tasks.queues` 只用来改并发数。
    const QUEUE: &'static str = crate::DEFAULT_TASK_QUEUE;
    /// 提交未写 `.retry(..)` 时的重试策略，`#[task(retry = "at_least_once")]` 设置它；Cron occurrence 同样适用。
    const RETRY: crate::RetryPolicy = crate::RetryPolicy::none();

    /// handler 错误的 `CallFailure` 视图，业务错误按它的 `class()` 决定是否重试；没有实现时按 `Indeterminate` 处理。
    /// `#[task]` 在错误类型实现了 `CallFailure` 时生成；声明 `retry = "at_least_once"` 时宏要求必须实现。
    fn call_failure(_error: &Self::Error) -> Option<&(dyn CallFailure + 'static)> {
        None
    }

    /// 业务错误的失败分类：`RetryPolicy` 按 `class.can_retry(policy.is_idempotent())` 决定是否重试。
    #[doc(hidden)]
    fn failure_class(error: &Self::Error) -> FailureClass {
        Self::call_failure(error).map_or(FailureClass::Indeterminate, |failure| failure.class())
    }
}

/// 实现方直接写 `async fn run(self, ctx: &TaskCtx) -> Result<..>`；
/// trait 声明成返回 `impl Future + Send`，Send 由编译器在 impl 处检查。
/// `#[task]` 声明即注册，提交用 [`AppCtxTasks::submit`](crate::AppCtxTasks::submit)。
/// ```no_run
/// use kxed_core::{AppCtx, AppErr};
/// use kxed_task::{task, AppCtxTasks, NormalTask, TaskCtx};
///
/// #[derive(serde::Serialize, serde::Deserialize)]
/// struct WordCount {
///     text: String,
/// }
///
/// #[task]
/// impl NormalTask for WordCount {
///     async fn run(self, _ctx: &TaskCtx) -> Result<u32, AppErr> {
///         u32::try_from(self.text.split_whitespace().count()).map_err(AppErr::internal)
///     }
/// }
///
/// async fn count(ctx: &AppCtx, text: String) -> Result<u32, AppErr> {
///     Ok(ctx.submit(WordCount { text }).await?.output().await?)
/// }
/// # fn main() {}
/// ```
pub trait NormalTask: TaskSpec {
    fn run(self, ctx: &TaskCtx) -> impl Future<Output = Result<Self::Output, Self::Error>> + Send;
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

/// `#[task]` 的探针把 `kxed::Result` 的错误类型映射到 [`__KxedResultInTask`]，其余映射到 [`__TaskErrorChecked`]；
/// 失败的约束落在本 trait 上，报错首行给出改法，而不是 serde 的实现清单。
#[doc(hidden)]
#[diagnostic::on_unimplemented(
    message = "`kxed::Result` cannot be a Task result: Task errors are stored with the task record and must be Serialize + Deserialize",
    label = "write `Result<O, AppErr>` here",
    note = "`kxed::Result` boxes `dyn Error` and is only for `main`; a Task returns `Result<O, AppErr>` or its own error type with `#[derive(Serialize, Deserialize)]`"
)]
pub trait __TaskErrorAccepted {}

#[doc(hidden)]
pub struct __TaskErrorChecked;

#[doc(hidden)]
pub struct __KxedResultInTask;

impl __TaskErrorAccepted for __TaskErrorChecked {}

/// `#[task]` 遇到 `Result<O>` 这类单参数别名时，经它取出别名里真实的错误类型。
#[doc(hidden)]
pub trait __TaskResult {
    type Error;
}

impl<O, E> __TaskResult for Result<O, E> {
    type Error = E;
}
