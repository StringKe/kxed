use crate::task::{MapChildOutcome, MapCtx, MapReport, ReduceCtx, TaskCtx, TaskFailure, TaskMode};
use kxed_core::{CallFailure, FailureClass};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::future::Future;
use std::pin::Pin;

/// 装箱异步任务执行 future。
pub type TaskFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
/// Map 子任务的终态结果类型缩写。
pub type ChildOutcomeOf<C> = MapChildOutcome<<C as TaskSpec>::Output, <C as TaskSpec>::Error>;

/// 后台任务的静态元信息与序列化契约，通常由 `#[kxed::task]` 自动实现。
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a task",
    label = "`{Self}` is not declared with `#[kxed::task]`",
    note = "derive `Serialize` and `Deserialize` on `{Self}` and write `#[kxed::task]` on its `impl NormalTask for {Self}` block"
)]
pub trait TaskSpec: Serialize + DeserializeOwned + Send + Sync + 'static {
    type Output: Serialize + DeserializeOwned + Send + Sync + 'static;
    type Error: Serialize + DeserializeOwned + Send + Sync + 'static;

    /// 由 `NAME` 派生的 64 位稳定标识，供持久化记录与跨进程执行路由定位处理器。
    const KEY: u64;
    /// 跨进程声明名，对应 `#[task(name = "..")]`，缺省取类型名；死信与积压统计按此名称归类。
    const NAME: &'static str;
    /// 声明别名列表；携带别名或由别名派生键的持久化记录与入站请求同样路由至当前任务声明。
    const ALIASES: &'static [&'static str] = &[];
    /// 协议预留的声明代数，固定为 `1`；载荷按字段名编码并遵循 serde 兼容规则。
    #[doc(hidden)]
    const VERSION: u32 = 1;
    const MODE: TaskMode;
    const MAX_ENCODED_INPUT_BYTES: usize;
    /// 编码结果字节上限（含终态账本信封开销），用于准入容量预留与线路校验。
    const MAX_ENCODED_RESULT_BYTES: usize;
    /// 持久存储下 NormalTask 最终失败或丢失后是否转入 `TaskStatus::Dead`。
    const DEAD_LETTER: bool = false;
    /// 默认调度优先级；单次提交可通过 `.priority(..)` 覆盖，Cron 触发固定使用此值。
    const PRIORITY: crate::task::TaskPriority = crate::task::TaskPriority::Normal;
    /// NormalTask 所属队列名；声明过的队列自动生效，`tasks.queues` 仅用于调整并发度或启停状态。
    const QUEUE: &'static str = crate::task::DEFAULT_TASK_QUEUE;
    /// 默认重试策略，对应 `#[task(retry = "at_least_once")]`；Cron 触发同样沿用此配置。
    const RETRY: crate::task::RetryPolicy = crate::task::RetryPolicy::none();
    /// 是否定义了 `NormalTask::failed` 失败回调；启用后最终失败与钩子任务在同一次存储写入中原子接纳。
    #[doc(hidden)]
    const FAILED_HOOK: bool = false;
    /// 持久存储下共享存储集群的全局启动速率上限，由 `#[task(rate = "60/1m")]` 设置。
    const RATE: Option<crate::task::TaskRate> = None;
    /// 持久存储下共享存储集群的全局并发执行上限，由 `#[task(global_concurrency = 2)]` 设置。
    const GLOBAL_CONCURRENCY: Option<u32> = None;
    /// 慢任务告警阈值，由 `#[task(slow = "5s")]` 设置；`Some(Duration::ZERO)` 关闭本声明告警，`None` 继承全局配置。
    #[doc(hidden)]
    const SLOW_THRESHOLD: Option<std::time::Duration> = None;
    /// 标识声明是否启用了唯一键约束，供显式内存模式在注册期做前置校验。
    #[doc(hidden)]
    const UNIQUE: bool = false;
    /// 唯一锁保持阶段，可通过 `#[task(unique = "..", unique_until = "started")]` 设为 `UntilStarted`。
    const UNIQUE_POLICY: crate::task::UniquePolicy = crate::task::UniquePolicy::UntilFinished;
    /// 唯一锁自接纳起算的有效时长，窗口到期后放行同键新提交；由 `#[task(unique = "..", unique_period = "10m")]` 设置。
    const UNIQUE_PERIOD: Option<std::time::Duration> = None;
    /// 同键记录仍挡着新提交时的处置，`#[task(unique = "..", unique_on_conflict = "replace")]` 改为 `Replace`。
    const UNIQUE_CONFLICT: crate::task::UniqueConflict = crate::task::UniqueConflict::Keep;
    #[doc(hidden)]
    const EXCLUSIVE: bool = false;
    /// `#[task(encrypted)]` 置为 true：输入用 `app.key` 派生的 `Crypto` 加密后才离开提交方，purpose 是声明名。
    #[doc(hidden)]
    const ENCRYPTED: bool = false;
    /// 框架自己的 Task（如 durable Event 投递）置为 false，`App::task_middleware` 登记的应用中间件不包它。
    #[doc(hidden)]
    const APP_MIDDLEWARE: bool = true;
    /// 声明的互斥键被占用时后到的怎么处置，`#[task(exclusive = "..", exclusive_policy = "skip")]` 改为 `Skip`。
    const EXCLUSIVE_POLICY: crate::task::ExclusivePolicy = crate::task::ExclusivePolicy::Queue;

    /// 需要持久 Task 存储的声明：显式内存模式的注册与 `config check` 预检按它给出同一个错误。
    #[doc(hidden)]
    fn storage_refusal() -> Option<crate::task::TaskRegisterError> {
        use crate::task::TaskRegisterError as Refused;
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
    /// 窗口与冲突处置另由 `UNIQUE_PERIOD`、`UNIQUE_CONFLICT` 声明，提交处用 `.unique_period(..)` 与 `.unique_on_conflict(..)` 覆盖。
    fn unique_key(&self) -> Option<String> {
        None
    }

    /// 计算当前任务实例的互斥键：同键任务全局至多并发执行一条，冲突策略由 `EXCLUSIVE_POLICY` 或提交期 `.exclusive_or_*` 指定。
    fn exclusive_key(&self) -> Option<String> {
        None
    }

    /// 提取业务错误的 [`CallFailure`] 视图以决定重试分类；未实现时默认按 `Indeterminate` 处理。
    fn call_failure(_error: &Self::Error) -> Option<&(dyn CallFailure + 'static)> {
        None
    }

    /// 计算业务错误的失败分类，供 `RetryPolicy` 判断是否允许重试。
    #[doc(hidden)]
    fn failure_class(error: &Self::Error) -> FailureClass {
        Self::call_failure(error).map_or(FailureClass::Indeterminate, |failure| failure.class())
    }
}

/// 单步后台任务契约：标注 `#[task]` 即可自动注册，通过 [`AppCtxTasks::submit`](crate::task::AppCtxTasks::submit) 提交执行。
/// ```no_run
/// use kxed_core::{AppCtx, AppErr};
/// use kxed_runtime::task::{task, AppCtxTasks, NormalTask, TaskCtx};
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

    /// 任务结算为 `Failed`（含进入死信）后触发的补偿钩子，在持久化存储下与终态写入原子接纳。
    fn failed(
        self,
        ctx: &TaskCtx,
        failure: TaskFailure<Self::Error>,
    ) -> impl Future<Output = ()> + Send {
        let _ = (ctx, failure);
        async {}
    }
}

/// 扇出子图任务契约：由 `map` 阶段发射一批 `Child` 子任务，汇总产出 [`MapReport`]。
pub trait MapTask: TaskSpec<Output = MapReport> {
    type Child: NormalTask;

    fn map(self, ctx: &MapCtx<Self::Child>)
        -> impl Future<Output = Result<(), Self::Error>> + Send;
}

/// 两阶段 MapReduce 子图任务契约：`map` 阶段可变更新根状态并在封存后持久化检查点，全部子任务终结后由 `reduce` 汇总输出。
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
