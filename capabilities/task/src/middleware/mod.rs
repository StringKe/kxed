use crate::{TaskCtx, TaskFuture};
use kxed_core::AppErr;
use std::sync::Arc;

#[cfg(test)]
mod tests;

/// 包住每次 Normal Task attempt 的共用逻辑，按 `App::task_middleware` 的登记顺序由外向内执行。
/// 返回 `Err` 时本次 attempt 失败，按 `CallFailure::class` 交给 `RetryPolicy`；不调用 `next.run()` 时 handler 不运行。
/// ```
/// use kxed_task::{TaskCtx, TaskFuture, TaskMiddleware, TaskNext};
/// use kxed_core::AppErr;
///
/// struct Tenant;
///
/// impl TaskMiddleware for Tenant {
///     fn handle<'a>(&'a self, ctx: &'a TaskCtx, next: TaskNext<'a>) -> TaskFuture<'a, Result<(), AppErr>> {
///         Box::pin(async move {
///             tracing::info!(task_id = %ctx.id(), "attempt starts");
///             next.run().await
///         })
///     }
/// }
/// ```
pub trait TaskMiddleware: Send + Sync + 'static {
    fn handle<'a>(
        &'a self,
        ctx: &'a TaskCtx,
        next: TaskNext<'a>,
    ) -> TaskFuture<'a, Result<(), AppErr>>;
}

pub(crate) type Chain = Arc<[Arc<dyn TaskMiddleware>]>;

/// 框架自己的 Task（`TaskSpec::APP_MIDDLEWARE` 为 false）不经过应用中间件。
pub(crate) fn for_runner(chain: &Chain, runner: &dyn crate::registry::ErasedRunner) -> Chain {
    if runner.app_middleware() {
        chain.clone()
    } else {
        Chain::default()
    }
}

/// 链中剩下的中间件与 handler。`run` 在 handler 跑完后返回 `Ok(())`，handler 自己的成功或失败照常结算；
/// 内层中间件返回的 `Err` 原样向外传。
pub struct TaskNext<'a> {
    rest: &'a [Arc<dyn TaskMiddleware>],
    ctx: &'a TaskCtx,
    handler: TaskFuture<'a, ()>,
}

impl<'a> TaskNext<'a> {
    pub fn run(self) -> TaskFuture<'a, Result<(), AppErr>> {
        match self.rest.split_first() {
            None => Box::pin(async move {
                self.handler.await;
                Ok(())
            }),
            Some((first, rest)) => first.handle(
                self.ctx,
                TaskNext {
                    rest,
                    ctx: self.ctx,
                    handler: self.handler,
                },
            ),
        }
    }
}

impl std::fmt::Debug for TaskNext<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("TaskNext")
            .field("remaining", &self.rest.len())
            .finish_non_exhaustive()
    }
}

/// 中间件链对一次 attempt 的裁决：`ran` 表示 handler 是否已经跑完。
pub(crate) enum Verdict<T> {
    Ran(T),
    Refused { error: AppErr, ran: bool },
}

/// 中间件返回 `Ok` 却没调用 `next` 时 handler 没有运行，按确定未执行处理。
pub(crate) async fn wrap<T: Send>(
    chain: &[Arc<dyn TaskMiddleware>],
    ctx: &TaskCtx,
    handler: TaskFuture<'_, T>,
) -> Verdict<T> {
    if chain.is_empty() {
        return Verdict::Ran(handler.await);
    }
    let slot = std::sync::Mutex::new(None);
    let filled = &slot;
    let inner: TaskFuture<'_, ()> = Box::pin(async move {
        let value = handler.await;
        *filled.lock().unwrap_or_else(|error| error.into_inner()) = Some(value);
    });
    let next = TaskNext {
        rest: chain,
        ctx,
        handler: inner,
    };
    let result = next.run().await;
    let value = slot.into_inner().unwrap_or_else(|error| error.into_inner());
    match (result, value) {
        (Ok(()), Some(value)) => Verdict::Ran(value),
        (Ok(()), None) => Verdict::Refused {
            error: AppErr::new(
                kxed_core::StatusCode::SERVICE_UNAVAILABLE,
                "Task middleware returned Ok without calling next",
            ),
            ran: false,
        },
        (Err(error), value) => Verdict::Refused {
            error,
            ran: value.is_some(),
        },
    }
}
