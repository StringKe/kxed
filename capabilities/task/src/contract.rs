use crate::{MapChildOutcome, MapCtx, MapReport, ReduceCtx, TaskCtx, TaskFailure, TaskMode};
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

    /// `NAME` 的 64 位稳定键，持久化记录与远端执行请求按它找 handler。
    const KEY: u64;
    /// 声明的跨进程名字，即 `#[task(name = "..")]`，缺省为类型名；死信与 backlog 按它筛选。
    const NAME: &'static str;
    /// 改名前的旧名字；持久化记录或滚动升级中的旧进程用旧名字时仍能匹配到本 Task。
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
    /// impl 块写了 `async fn failed` 时 `#[task]` 置为 true，最终失败才接纳钩子记录；手写 `TaskSpec` 时自己设置。
    #[doc(hidden)]
    const FAILED_HOOK: bool = false;
    /// 只对持久存储下的 Normal Task 生效：共用存储的全部进程每个窗口合计至多开始执行这么多条，`#[task(rate = "60/1m")]` 设置它。
    const RATE: Option<crate::TaskRate> = None;
    /// 只对持久存储下的 Normal Task 生效：共用存储的全部进程合计至多同时执行这么多条，`#[task(global_concurrency = 2)]` 设置它。
    const GLOBAL_CONCURRENCY: Option<u32> = None;
    /// `#[task(slow = "5s")]` 设置它，覆盖 `tasks.slow_threshold`；`Some(Duration::ZERO)` 对本声明关闭，`None` 沿用全局值。
    #[doc(hidden)]
    const SLOW_THRESHOLD: Option<std::time::Duration> = None;
    /// `#[task(unique = ..)]` 与 `#[task(exclusive = ..)]` 置为 true，显式内存模式据此在注册时拒绝；手写 `TaskSpec` 时自己设置。
    #[doc(hidden)]
    const UNIQUE: bool = false;
    /// 声明的唯一键挡到哪个阶段，`#[task(unique = "..", unique_until = "started")]` 改为 `UntilStarted`。
    const UNIQUE_POLICY: crate::UniquePolicy = crate::UniquePolicy::UntilFinished;
    #[doc(hidden)]
    const EXCLUSIVE: bool = false;
    /// `#[task(encrypted)]` 置为 true：输入用 `app.key` 派生的 `Crypto` 加密后才离开提交方，purpose 是声明名。
    #[doc(hidden)]
    const ENCRYPTED: bool = false;
    /// 框架自己的 Task（如 durable Event 投递）置为 false，`App::task_middleware` 登记的应用中间件不包它。
    #[doc(hidden)]
    const APP_MIDDLEWARE: bool = true;
    /// 声明的互斥键被占用时后到的怎么处置，`#[task(exclusive = "..", exclusive_policy = "skip")]` 改为 `Skip`。
    const EXCLUSIVE_POLICY: crate::ExclusivePolicy = crate::ExclusivePolicy::Queue;

    /// 需要持久 Task 存储的声明：显式内存模式的注册与 `config check` 预检按它给出同一个错误。
    #[doc(hidden)]
    fn storage_refusal() -> Option<crate::TaskRegisterError> {
        use crate::TaskRegisterError as Refused;
        let key = Self::KEY;
        if Self::DEAD_LETTER {
            Some(Refused::DeadLetterRequiresDurable { key })
        } else if Self::FAILED_HOOK {
            Some(Refused::FailedHookRequiresDurable { key })
        } else if Self::RATE.is_some() || Self::GLOBAL_CONCURRENCY.is_some() {
            Some(Refused::LimitRequiresDurable { key })
        } else if Self::UNIQUE {
            Some(Refused::UniqueRequiresDurable { key })
        } else if Self::EXCLUSIVE {
            Some(Refused::ExclusiveRequiresDurable { key })
        } else {
            None
        }
    }

    /// 这个实例的唯一键：同名 Task 同键的记录还没结束时再次提交不入队，`.await` 返回那一条的 handle。
    /// `#[task(unique = "order:{order_id}")]` 生成它，提交处的 `.unique(..)`、`.unique_until_started(..)` 与 `.unique_until_finished(..)` 覆盖它；需要持久 Task 存储。
    fn unique_key(&self) -> Option<String> {
        None
    }

    /// 这个实例的互斥键：同键的 Task 同一时刻至多执行一条，后到的按 `EXCLUSIVE_POLICY` 处置。`#[task(exclusive = "account:{account_id}")]` 生成它，
    /// 提交处的 `.exclusive(..)`、`.exclusive_or_skip(..)` 与 `.exclusive_or_queue(..)` 覆盖它；只对经 `submit` 的提交生效，需要持久 Task 存储。
    fn exclusive_key(&self) -> Option<String> {
        None
    }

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
///         u32::try_from(self.text.split_whitespace().count())
///             .map_err(|_| AppErr::unprocessable("text has too many words"))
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

    /// 结算为 `Failed`（含进入死信）后至少运行一次：钩子记录与失败终态在同一次存储写入里接纳，`ctx.origin()` 是 `TaskOrigin::Failed(原 id)`。
    /// 取消、超过期限与丢失不触发；需要持久 Task 存储，显式内存模式在注册时拒绝。
    fn failed(
        self,
        ctx: &TaskCtx,
        failure: TaskFailure<Self::Error>,
    ) -> impl Future<Output = ()> + Send {
        let _ = (ctx, failure);
        async {}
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

/// `#[task]` 遇到 `Result<O>` 这类单参数别名时，经它取出别名里真实的错误类型。
#[doc(hidden)]
pub trait __TaskResult {
    type Error;
}

impl<O, E> __TaskResult for Result<O, E> {
    type Error = E;
}
