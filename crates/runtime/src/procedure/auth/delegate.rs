//! dispatch、task 与 resident 位置：接收进程完成入口检查后，把调用方随载荷带到执行进程；执行进程重跑 role、permission、`Found` 与 `can`，不重跑限流与校验。身份没有认证会话，时效只由 `authorized_until` 保证。

use super::Caller;
use super::gate::admit;
use crate::procedure::{Checks, ProcedureBind, ProcedureDescriptor, authorize_bound};
use kxed_core::audit::{Actor, within_actor};
use kxed_core::{AppCtx, AppErr, CallRetry, GuardName, IdempotencyKeyHeader, TaskIdentity};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DEFAULT_LIFETIME: Duration = Duration::from_secs(24 * 3600);

tokio::task_local! {
    static IDEMPOTENCY: Option<Arc<str>>;
}

/// 随载荷传到执行进程的发起人：`TaskIdentity` 只在框架 payload 解码里能读回，请求体伪造不了。
#[doc(hidden)]
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DelegatedCaller {
    who: TaskIdentity,
    authorized_until: u64,
    #[serde(with = "kxed_core::audit::actor_wire")]
    actor: Option<Actor>,
}

/// 身份没有到期时刻时的授权期限，认证插件按 guard 的 `session_lifetime` 提供；缺省 24 小时。
#[derive(Clone, Debug, Default)]
pub struct DelegationLifetimes(BTreeMap<GuardName, Duration>);

impl DelegationLifetimes {
    pub fn new(lifetimes: impl IntoIterator<Item = (GuardName, Duration)>) -> Self {
        Self(lifetimes.into_iter().collect())
    }

    fn of(&self, guard: &GuardName) -> Duration {
        self.0.get(guard).copied().unwrap_or(DEFAULT_LIFETIME)
    }
}

/// 接收进程：从已通过入口检查的 ctx 取发起人，`authorized_until` 取身份的到期时刻，没有时取现在加 guard 的登录期限。
#[doc(hidden)]
pub fn delegate(ctx: &AppCtx) -> Result<DelegatedCaller, AppErr> {
    let who = ctx.identity().ok_or_else(AppErr::unauthorized)?;
    let until = who.expires_at().unwrap_or_else(|| {
        let lifetimes = ctx.state::<DelegationLifetimes>().unwrap_or_default();
        SystemTime::now() + lifetimes.of(who.guard())
    });
    Ok(DelegatedCaller {
        who: who.for_task(),
        authorized_until: unix(until),
        actor: Some(Actor::from_identity(&who)),
    })
}

/// 执行进程拿到的函数体 ctx：身份写在新建的请求上下文里，审计操作者是发起人。
#[doc(hidden)]
pub struct DelegatedScope {
    pub scope: AppCtx,
    pub checks: Checks,
    actor: Actor,
}

impl DelegatedScope {
    pub fn run<F: Future>(&self, future: F) -> impl Future<Output = F::Output> {
        within_actor(self.actor.clone(), future)
    }
}

/// 超过 `authorized_until` 是 401 `authentication_stale`：重试结果不变，所以不重发。
#[doc(hidden)]
pub async fn admit_delegated(
    ctx: &AppCtx,
    descriptor: &'static ProcedureDescriptor,
    delegated: DelegatedCaller,
) -> Result<DelegatedScope, AppErr> {
    if unix(SystemTime::now()) > delegated.authorized_until {
        return Err(AppErr::authentication_stale());
    }
    let actor = delegated
        .actor
        .unwrap_or_else(|| Actor::from_identity(&delegated.who));
    let caller = Caller::delegated(delegated.who);
    let admitted = admit(ctx, &caller, descriptor).await?;
    Ok(DelegatedScope {
        scope: admitted.scope,
        checks: admitted.checks,
        actor,
    })
}

/// 接收进程先取一次记录并判 `can`，没有权限的调用不占用执行节点与 worker；执行进程会再判一次。
#[doc(hidden)]
pub async fn precheck_bound<B: ProcedureBind>(
    ctx: &AppCtx,
    key: &B::Key,
    can: &[&[&str]],
    checks: Checks,
) -> Result<(), AppErr>
where
    B::Key: Clone,
{
    let bound = B::bind(ctx, key.clone()).await?;
    if checks.policy {
        authorize_bound(ctx, can, bound.resource()).await?;
    }
    Ok(())
}

pub(crate) fn with_idempotency<F: Future>(
    key: Option<Arc<str>>,
    future: F,
) -> impl Future<Output = F::Output> {
    IDEMPOTENCY.scope(key, future)
}

/// 请求带 `Idempotency-Key` 时的 Task 键：租户段带字节长度前缀排在调用方可控键之前，消除 `:` 分隔符碰撞。
#[doc(hidden)]
pub fn idempotency_key(ctx: &AppCtx) -> Result<Option<String>, AppErr> {
    let Some(key) = IDEMPOTENCY.try_with(Clone::clone).ok().flatten() else {
        return Ok(None);
    };
    let scoped = IdempotencyKeyHeader::scope(ctx.request_context(), &key)?;
    let tenant = ctx
        .identity()
        .and_then(|who| who.tenant().map(ToOwned::to_owned));
    Ok(Some(match tenant {
        Some(tenant) => format!("@{}:{tenant}:{}", tenant.len(), scoped.as_str()),
        None => scoped.as_str().to_owned(),
    }))
}

/// dispatch 位置的 query 重复执行不改变结果，结果未知的失败也重发；mutation 不经过这里。
#[doc(hidden)]
pub async fn retry_idempotent<I, T, F, Fut>(input: I, mut call: F) -> Result<T, AppErr>
where
    I: Serialize + serde::de::DeserializeOwned,
    F: FnMut(I) -> Fut,
    Fut: Future<Output = Result<T, AppErr>>,
{
    let raw = serde_json::to_vec(&input).map_err(AppErr::internal)?;
    let mut first = Some(input);
    let retry = CallRetry::new(3)
        .backoff(Duration::from_millis(100))
        .max_backoff(Duration::from_secs(1))
        .idempotent();
    retry
        .run(|| {
            let next = match first.take() {
                Some(input) => Ok(input),
                None => serde_json::from_slice(&raw).map_err(AppErr::internal),
            };
            let attempt = next.map(&mut call);
            async move { attempt?.await }
        })
        .await
}

fn unix(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::StatusCode;
    use serde::{Deserialize, Serialize};
    use std::cell::Cell;

    #[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
    struct QueryInput {
        id: u64,
        tag: String,
    }

    #[tokio::test(start_paused = true)]
    async fn retry_idempotent_returns_immediately_on_first_success() {
        let calls = Cell::new(0);
        let started = tokio::time::Instant::now();
        let output = retry_idempotent(
            QueryInput {
                id: 7,
                tag: "fast".into(),
            },
            |input| {
                calls.set(calls.get() + 1);
                async move { Ok((input.id, input.tag)) }
            },
        )
        .await
        .expect("first attempt succeeds");

        assert_eq!(output, (7, "fast".to_string()));
        assert_eq!(calls.get(), 1);
        assert_eq!(started.elapsed(), Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn retry_idempotent_replays_input_across_transient_and_indeterminate_errors() {
        let calls = Cell::new(0);
        let started = tokio::time::Instant::now();
        let output = retry_idempotent(
            QueryInput {
                id: 42,
                tag: "replay".into(),
            },
            |input| {
                let attempt = calls.get() + 1;
                calls.set(attempt);
                async move {
                    assert_eq!(
                        input,
                        QueryInput {
                            id: 42,
                            tag: "replay".into(),
                        }
                    );
                    match attempt {
                        1 => Err(AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "busy")),
                        2 => Err(AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "unknown")),
                        _ => Ok(input.id),
                    }
                }
            },
        )
        .await
        .expect("third attempt succeeds");

        assert_eq!(output, 42);
        assert_eq!(calls.get(), 3);
        // 第 1 次失败等 [50ms, 100ms]，第 2 次失败等 [100ms, 200ms]
        let elapsed = started.elapsed();
        assert!(
            elapsed >= Duration::from_millis(150) && elapsed <= Duration::from_millis(300),
            "unexpected elapsed: {elapsed:?}"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn retry_idempotent_does_not_retry_settled_errors() {
        let calls = Cell::new(0);
        let err = retry_idempotent(
            QueryInput {
                id: 9,
                tag: "settled".into(),
            },
            |_input| {
                calls.set(calls.get() + 1);
                async { Err::<(), _>(AppErr::new(StatusCode::BAD_REQUEST, "invalid")) }
            },
        )
        .await
        .expect_err("settled error must stop immediately");

        assert_eq!(err.status(), StatusCode::BAD_REQUEST);
        assert_eq!(calls.get(), 1);
    }
}
