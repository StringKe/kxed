use crate::contract::TaskFuture;
use crate::storage::{Exclusive, ExclusivePolicy, Unique};
use crate::{
    CancellationToken, IdempotencyKey, InstanceTrigger, RetryPolicy, TaskAffinity, TaskHandle,
    TaskOptions, TaskPriority, TaskService, TaskSpec, TaskSubmitError, UniquePolicy,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime};

mod chain;
mod cron;
#[cfg(test)]
mod tests;

use chain::Chain;
pub use cron::IntoCronSchedule;

type Submitted<'a, T> = TaskFuture<'a, Result<TaskHandle<T>, TaskSubmitError>>;
type Keys = (
    Option<String>,
    Option<(String, ExclusivePolicy)>,
    Option<(String, UniquePolicy)>,
);
type Admit<'a, T> = Box<dyn FnOnce(Arc<TaskService>, Admission<T>) -> Submitted<'a, T> + Send + 'a>;

struct Admission<T> {
    task: T,
    when: When,
    options: TaskOptions,
}

#[derive(Clone, Copy)]
enum When {
    Now,
    At(SystemTime),
    After(Duration),
}

/// `ctx.submit(task)` 返回的提交 future，链式设置后 `.await` 才真正接纳。
/// 选项都可省略：重试、优先级与结果上限缺省取 `#[task]` 声明，键的合法性在 `.await` 时判定。
/// 它本身是 `Future`：`let _ = ctx.submit(t);` 触发 clippy 的 `let_underscore_future`，没有 `.await` 就丢弃时写一条 warn。
#[must_use = "a Task is submitted only when the Submit future is awaited"]
pub struct Submit<'a, T> {
    service: Option<Arc<TaskService>>,
    pending: Pending<T>,
    key: Option<String>,
    exclusive: Option<String>,
    /// 取自声明，`.exclusive(k)` 只换键，`.exclusive_or_skip(k)` 与 `.exclusive_or_queue(k)` 才改它。
    exclusive_policy: ExclusivePolicy,
    unique: Option<String>,
    /// 取自声明，`.unique(k)` 只换键，`.unique_until_started(k)` 与 `.unique_until_finished(k)` 才改它。
    unique_policy: UniquePolicy,
    chain: Chain,
    admit: Option<Admit<'a, T>>,
    running: Option<Submitted<'a, T>>,
}

/// 首次 poll 前持有接纳参数；从未 poll 就被丢弃说明调用方漏了 `.await`，Task 没有提交。
struct Pending<T> {
    task: &'static str,
    admission: Option<Admission<T>>,
}

impl<T> Drop for Pending<T> {
    fn drop(&mut self) {
        if self.admission.is_some() {
            tracing::warn!(
                task = self.task,
                "ctx.submit(..) was dropped without .await; the Task was not submitted"
            );
        }
    }
}

impl<'a, T: TaskSpec> Submit<'a, T> {
    pub(crate) fn new(service: Option<Arc<TaskService>>, task: T) -> Self {
        Self {
            service,
            exclusive: task.exclusive_key(),
            exclusive_policy: T::EXCLUSIVE_POLICY,
            unique: task.unique_key(),
            unique_policy: T::UNIQUE_POLICY,
            pending: Pending {
                task: T::NAME,
                admission: Some(Admission {
                    task,
                    when: When::Now,
                    options: TaskOptions::default(),
                }),
            },
            key: None,
            chain: Chain::default(),
            admit: Some(Box::new(
                |service: Arc<TaskService>, admission: Admission<T>| -> Submitted<'a, T> {
                    Box::pin(admit(service, admission))
                },
            )),
            running: None,
        }
    }

    /// 在调用方的 sea-orm 事务里接纳：事务回滚则 Task 不存在。要求 SQL Task 存储，且不能同时设 `cancellation`。
    /// 与 `emit(..).within(..)` 一样只收事务：传普通连接时接纳与业务写入不再同成同败。
    #[cfg(feature = "storage-sql")]
    #[cfg_attr(docsrs, doc(cfg(feature = "storage-sql")))]
    pub fn within<'c>(self, transaction: &'c sea_orm::DatabaseTransaction) -> Submit<'c, T> {
        Submit {
            service: self.service,
            pending: self.pending,
            key: self.key,
            exclusive: self.exclusive,
            exclusive_policy: self.exclusive_policy,
            unique: self.unique,
            unique_policy: self.unique_policy,
            chain: self.chain,
            admit: Some(Box::new(
                move |service: Arc<TaskService>, admission: Admission<T>| -> Submitted<'c, T> {
                    Box::pin(async move {
                        let trigger = admission.when.trigger(&service)?;
                        let Admission { task, options, .. } = admission;
                        service
                            .admit_within(transaction, task, trigger, options)
                            .await
                    })
                },
            )),
            running: None,
        }
    }
}

async fn admit<T: TaskSpec>(
    service: Arc<TaskService>,
    Admission {
        task,
        when,
        options,
    }: Admission<T>,
) -> Result<TaskHandle<T>, TaskSubmitError> {
    let trigger = when.trigger(&service)?;
    service.admit(task, trigger, options).await
}

impl When {
    fn trigger(self, service: &TaskService) -> Result<InstanceTrigger, TaskSubmitError> {
        Ok(match self {
            Self::Now => InstanceTrigger::Now,
            Self::At(at) => InstanceTrigger::at(at),
            Self::After(delay) => {
                InstanceTrigger::after(delay).map_err(|error| service.fail(error.into()))?
            }
        })
    }
}

impl<T> Submit<'_, T> {
    pub fn at(self, when: SystemTime) -> Self {
        self.admission(|admission| admission.when = When::At(when))
    }

    pub fn after(self, delay: Duration) -> Self {
        self.admission(|admission| admission.when = When::After(delay))
    }

    /// 幂等键：同键重提返回第一次接纳的 Task。只在客户端会重发同一请求时需要；handler 内去重用 `TaskCtx::delivery_key`。
    pub fn key(mut self, key: impl Into<String>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// 键可有可无时用，例如客户端可选的 `Idempotency-Key` 头：`None` 等于不设键，链式写法不必拆开。
    pub fn maybe_key(mut self, key: Option<impl Into<String>>) -> Self {
        self.key = key.map(Into::into);
        self
    }

    /// 同键的 Task 同一时刻至多执行一条，后到的这一条等同键的那一条结束，对应 Laravel 的 `WithoutOverlapping`；
    /// 对共用 Task 存储的全部进程生效。只换 `#[task(exclusive = ..)]` 声明的键，处置沿用 `exclusive_policy`。需要持久 Task 存储。
    pub fn exclusive(mut self, key: impl Into<String>) -> Self {
        self.exclusive = Some(key.into());
        self
    }

    /// 与 `.exclusive` 相同，但同键已有一条在执行时，这一条轮到执行时直接以 `Cancelled` 结束，对应 `dontRelease()`。
    pub fn exclusive_or_skip(mut self, key: impl Into<String>) -> Self {
        self.exclusive = Some(key.into());
        self.exclusive_policy = ExclusivePolicy::Skip;
        self
    }

    /// 与 `.exclusive` 相同，但不论声明的 `exclusive_policy` 是什么，后到的这一条都排队。
    pub fn exclusive_or_queue(mut self, key: impl Into<String>) -> Self {
        self.exclusive = Some(key.into());
        self.exclusive_policy = ExclusivePolicy::Queue;
        self
    }

    /// 同名 Task 同键的那一条在声明的阶段内不再入队，`.await` 返回那一条的 handle；只换 `#[task(unique = ..)]` 声明的键，
    /// 阶段沿用 `unique_until`（缺省挡到结束）。需要持久 Task 存储。与 `.key` 无关：幂等键认同一请求的重发，唯一键认同一件事。
    pub fn unique(mut self, key: impl Into<String>) -> Self {
        self.unique = Some(key.into());
        self
    }

    /// 与 `.unique` 相同，但只挡到同键的那一条开始执行，对应 Laravel 的 `ShouldBeUniqueUntilProcessing`。
    pub fn unique_until_started(mut self, key: impl Into<String>) -> Self {
        self.unique = Some(key.into());
        self.unique_policy = UniquePolicy::UntilStarted;
        self
    }

    /// 与 `.unique` 相同，但不论声明的 `unique_until` 是什么，都挡到同键的那一条结束，对应 Laravel 的 `ShouldBeUnique`。
    pub fn unique_until_finished(mut self, key: impl Into<String>) -> Self {
        self.unique = Some(key.into());
        self.unique_policy = UniquePolicy::UntilFinished;
        self
    }

    /// 这一条 `Succeeded` 后提交 `next`；多次 `.then` 依次串成一条链，每一环与前一环的终态在同一次存储写入里接纳。需要持久 Task 存储。
    pub fn then<U: TaskSpec>(mut self, next: U) -> Self {
        self.chain.then(next);
        self
    }

    /// 链上任一环结算为 `Failed`（含进入死信）时提交 `fallback`；取消、超过期限与丢失不触发。需要持久 Task 存储。
    pub fn catch<U: TaskSpec>(mut self, fallback: U) -> Self {
        self.chain.catch(fallback);
        self
    }

    /// 覆盖声明的重试策略，`RetryPolicy::none()` 关闭重试。
    pub fn retry(self, retry: RetryPolicy) -> Self {
        self.options(|options| options.with_retry(retry))
    }

    /// 总执行时限，与 `deadline` 二选一。
    pub fn timeout(self, timeout: Duration) -> Self {
        self.options(|options| options.with_timeout(timeout))
    }

    pub fn deadline(self, deadline: SystemTime) -> Self {
        self.options(|options| options.with_deadline(deadline))
    }

    pub fn priority(self, priority: TaskPriority) -> Self {
        self.options(|options| options.with_priority(priority))
    }

    /// 与某个实体同进程执行；放置面 degraded 时退回普通执行路由，见 SPEC 第 7.7 节。
    pub fn affinity(self, affinity: TaskAffinity) -> Self {
        self.options(|options| options.with_affinity(affinity))
    }

    pub fn cancellation(self, cancellation: CancellationToken) -> Self {
        self.options(|options| options.with_cancellation(cancellation))
    }

    /// 把这次提交的结果上限收得比声明的 `max_result` 更紧，不能放宽。
    pub fn max_result(self, bytes: usize) -> Self {
        self.options(|options| options.with_max_result(bytes))
    }

    fn options(self, apply: impl FnOnce(TaskOptions) -> TaskOptions) -> Self {
        self.admission(|admission| {
            admission.options = apply(std::mem::take(&mut admission.options))
        })
    }

    fn admission(mut self, apply: impl FnOnce(&mut Admission<T>)) -> Self {
        if let Some(admission) = self.pending.admission.as_mut() {
            apply(admission);
        }
        self
    }
}

/// 只把接纳参数移出、从不把它钉住，所以 `Submit` 对任何 `T` 都可以是 `Unpin`。
impl<T> Unpin for Submit<'_, T> {}

/// 不约束 `T: TaskSpec`：约束只写在 `submit` 上，缺 `#[task]` 时报错落在提交处，不会附带「去掉 .await」的误导建议。
impl<'a, T: 'static> Future for Submit<'a, T> {
    type Output = Result<TaskHandle<T>, TaskSubmitError>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        let running = match this.running {
            Some(ref mut running) => running,
            None => {
                let (Some(admission), Some(admit)) =
                    (this.pending.admission.take(), this.admit.take())
                else {
                    unreachable!("Submit keeps its admission until the first poll starts it")
                };
                let exclusive = this
                    .exclusive
                    .take()
                    .map(|key| (key, this.exclusive_policy));
                let unique = this.unique.take().map(|key| (key, this.unique_policy));
                let keys = (this.key.take(), exclusive, unique);
                let chain = std::mem::take(&mut this.chain);
                this.running
                    .insert(start(this.service.take(), keys, chain, admission, admit))
            }
        };
        running.as_mut().poll(cx)
    }
}

fn start<'a, T>(
    service: Option<Arc<TaskService>>,
    (key, exclusive, unique): Keys,
    chain: Chain,
    mut admission: Admission<T>,
    admit: Admit<'a, T>,
) -> Submitted<'a, T>
where
    T: 'static,
{
    let Some(service) = service else {
        return Box::pin(std::future::ready(Err(TaskSubmitError::Closed)));
    };
    let keys = key.map(IdempotencyKey::new).transpose().and_then(|key| {
        let exclusive = exclusive.map(|(key, policy)| Exclusive::new(key, policy));
        let unique = unique.map(|(key, policy)| Unique::new(key, policy));
        Ok((key, exclusive.transpose()?, unique.transpose()?))
    });
    let (key, exclusive, unique) = match keys {
        Ok(keys) => keys,
        Err(error) => return Box::pin(std::future::ready(Err(service.fail(error.into())))),
    };
    let followers = match chain.build(&service) {
        Ok(followers) => followers,
        Err(error) => return Box::pin(std::future::ready(Err(service.fail(error)))),
    };
    let mut options = std::mem::take(&mut admission.options)
        .with_exclusive(exclusive)
        .with_unique(unique)
        .with_followers(followers);
    if let Some(key) = key {
        options = options.with_idempotency_key(key);
    }
    admission.options = options;
    admit(service, admission)
}
