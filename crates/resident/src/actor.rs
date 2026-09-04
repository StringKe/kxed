//! 单实体串行 loop：Activating -> Active -> Deactivating。`&mut self` 的独
//! 占性来自「每实体一个 task、一个 inbox」这个结构本身——同一时刻只有这一
//! 个 `tokio::spawn` 的任务持有 `&mut R`，不依赖任何锁。

use crate::error::ResidentCallError;
use crate::metrics::{ActivateOutcome, ResidentMetrics};
use crate::table::{ResidentEnvelope, ResidentKey, ResidentTable};
use crate::{DeactivateReason, Resident, ResidentCtx, ResidentId};
use futures_util::FutureExt;
use kxed_core::plugin::AppState;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, Notify};
use tokio::time::timeout;

#[cfg(test)]
mod tests;

/// actor 邮箱里按 `R` 类型化的消息；投递方与消费方由同一个 `R::KIND` 钉在
/// 同一个 slot 上，因此 downcast 回这个类型总是成功。
pub(crate) enum Envelope<R: Resident> {
    Call {
        call: R::Call,
        reply: oneshot::Sender<Result<R::Reply, ResidentCallError<R::Error>>>,
    },
    Notify {
        call: R::Call,
    },
    Stop {
        reply: oneshot::Sender<bool>,
    },
}

/// 冷激活一个新实体所需的全部资源；由 `service.rs` 在持有分片写锁期间构造
/// 并立即 `tokio::spawn`。
pub(crate) struct ActorArgs {
    pub id: ResidentId,
    pub fence: u64,
    pub receiver: mpsc::Receiver<ResidentEnvelope>,
    pub shutdown: Arc<Notify>,
    pub relocate: Arc<Notify>,
    pub activate_timeout: Duration,
    pub call_timeout: Duration,
    pub deactivate_timeout: Duration,
    /// 已解析的空闲超时：声明里写了 `idle` 就是声明值，省略时是进程级
    /// `residents.idle_timeout`（见 `contract::effective_idle_timeout`）。
    pub idle_timeout: Duration,
    pub state: AppState,
    pub metrics: Arc<ResidentMetrics>,
    pub table: Arc<ResidentTable>,
    pub key: ResidentKey,
    pub digest: [u8; 16],
}

pub(crate) fn spawn<R: Resident>(args: ActorArgs) {
    tokio::spawn(run::<R>(args));
}

enum ActivateFailure<E> {
    Timeout,
    Panic,
    Business(E),
}

async fn run<R: Resident>(args: ActorArgs) {
    let ActorArgs {
        id,
        fence,
        mut receiver,
        shutdown,
        relocate,
        activate_timeout,
        call_timeout,
        deactivate_timeout,
        idle_timeout,
        state,
        metrics,
        table,
        key,
        digest,
    } = args;

    let stop_flag = Arc::new(AtomicBool::new(false));
    let superseded_flag = Arc::new(AtomicBool::new(false));
    let activate_ctx = ResidentCtx::new(
        id.clone(),
        R::NAMESPACE,
        fence,
        stop_flag.clone(),
        superseded_flag.clone(),
        state.clone(),
        metrics.clone(),
    );

    let mut resident = match run_activate::<R>(activate_ctx, activate_timeout).await {
        Ok(resident) => {
            metrics.record_activate(ActivateOutcome::Ok);
            resident
        }
        Err(failure) => {
            metrics.record_activate(match &failure {
                ActivateFailure::Timeout => ActivateOutcome::Timeout,
                ActivateFailure::Panic => ActivateOutcome::Panic,
                ActivateFailure::Business(_) => ActivateOutcome::Business,
            });
            table.remove_if_fence_matches(&key, &digest, fence);
            receiver.close();
            while let Ok(envelope) = receiver.try_recv() {
                reply_activate_failure(downcast::<R>(envelope), &failure, &metrics);
            }
            return;
        }
    };

    let ctx = ResidentCtx::new(
        id,
        R::NAMESPACE,
        fence,
        stop_flag,
        superseded_flag,
        state,
        metrics.clone(),
    );
    let reason = active_loop::<R>(
        &mut resident,
        &ctx,
        &mut receiver,
        &shutdown,
        &relocate,
        call_timeout,
        idle_timeout,
    )
    .await;

    let deactivated = timeout(
        deactivate_timeout,
        AssertUnwindSafe(resident.deactivate(reason)).catch_unwind(),
    )
    .await;
    if deactivated.is_err() {
        metrics.record_deactivate_forced();
    }
    metrics.record_deactivate(reason);
    table.remove_if_fence_matches(&key, &digest, fence);
    receiver.close();
    while let Ok(envelope) = receiver.try_recv() {
        drain_after_deactivate::<R>(downcast::<R>(envelope), reason, &metrics);
    }
}

async fn run_activate<R: Resident>(
    ctx: ResidentCtx,
    deadline: Duration,
) -> Result<R, ActivateFailure<R::Error>> {
    match timeout(deadline, AssertUnwindSafe(R::activate(ctx)).catch_unwind()).await {
        Err(_elapsed) => Err(ActivateFailure::Timeout),
        Ok(Err(_panic)) => Err(ActivateFailure::Panic),
        Ok(Ok(Err(business))) => Err(ActivateFailure::Business(business)),
        Ok(Ok(Ok(resident))) => Ok(resident),
    }
}

async fn active_loop<R: Resident>(
    resident: &mut R,
    ctx: &ResidentCtx,
    receiver: &mut mpsc::Receiver<ResidentEnvelope>,
    shutdown: &Notify,
    relocate: &Notify,
    call_timeout: Duration,
    idle_timeout: Duration,
) -> DeactivateReason {
    loop {
        // `biased` 让让出信号优先于邮箱：被判定迁移的实例继续处理已排队的调
        // 用，会把「标记 Relocated 即让出」的时限拉长到新 owner 已经激活之后。
        let envelope = tokio::select! {
            biased;
            _ = shutdown.notified() => return DeactivateReason::Shutdown,
            // watch loop 差分 pass 的主动信号：只做资源回收，不承担安全
            // 性——即使这个分支从未触发，`admit()` 仍然会在下一次调用时
            // 正确拒绝一个已经不归本机的 key。
            _ = relocate.notified() => return DeactivateReason::Relocated,
            received = receive_with_idle(receiver, idle_timeout) => match received {
                Some(envelope) => envelope,
                None => return DeactivateReason::Idle,
            },
        };
        match downcast::<R>(envelope) {
            Envelope::Stop { reply } => {
                let _ = reply.send(true);
                return DeactivateReason::Stopped;
            }
            Envelope::Notify { call } => {
                let _ = run_call::<R>(resident, call, ctx, call_timeout).await;
            }
            Envelope::Call { call, reply } => {
                let result = run_call::<R>(resident, call, ctx, call_timeout).await;
                let _ = reply.send(result);
            }
        }
        if ctx.superseded() {
            return DeactivateReason::Superseded;
        }
        if ctx.stopping() {
            return DeactivateReason::Stopped;
        }
    }
}

async fn receive_with_idle(
    receiver: &mut mpsc::Receiver<ResidentEnvelope>,
    idle_timeout: Duration,
) -> Option<ResidentEnvelope> {
    if idle_timeout.is_zero() {
        receiver.recv().await
    } else {
        timeout(idle_timeout, receiver.recv()).await.unwrap_or(None)
    }
}

async fn run_call<R: Resident>(
    resident: &mut R,
    call: R::Call,
    ctx: &ResidentCtx,
    deadline: Duration,
) -> Result<R::Reply, ResidentCallError<R::Error>> {
    let outcome = match timeout(
        deadline,
        AssertUnwindSafe(R::handle(resident, call, ctx)).catch_unwind(),
    )
    .await
    {
        Err(_elapsed) => Err(ResidentCallError::Timeout),
        Ok(Err(_panic)) => Err(ResidentCallError::Panic),
        Ok(Ok(Err(business))) => Err(ResidentCallError::Business(business)),
        Ok(Ok(Ok(reply))) => match postcard::experimental::serialized_size(&reply) {
            Ok(size) if size <= R::MAX_ENCODED_REPLY_BYTES => Ok(reply),
            Ok(_) => Err(ResidentCallError::TooLarge),
            Err(_) => Err(ResidentCallError::Codec),
        },
    };
    if matches!(outcome, Err(ResidentCallError::Panic)) {
        tracing::error!(namespace = R::NAMESPACE, "resident handler panicked");
    }
    outcome
}

fn downcast<R: Resident>(envelope: ResidentEnvelope) -> Envelope<R> {
    *envelope.downcast::<Envelope<R>>().unwrap_or_else(|_| {
        unreachable!("resident actor received an envelope for a different Resident type")
    })
}

fn reply_activate_failure<R: Resident>(
    envelope: Envelope<R>,
    failure: &ActivateFailure<R::Error>,
    metrics: &ResidentMetrics,
) {
    match envelope {
        Envelope::Call { reply, .. } => {
            let error = match failure {
                ActivateFailure::Timeout => ResidentCallError::Timeout,
                ActivateFailure::Panic => ResidentCallError::Panic,
                ActivateFailure::Business(business) => {
                    ResidentCallError::Activate(business.clone())
                }
            };
            let _ = reply.send(Err(error));
        }
        Envelope::Notify { .. } => metrics.record_mailbox_dropped(),
        Envelope::Stop { reply } => {
            let _ = reply.send(false);
        }
    }
}

/// 正常停用后排队但从未开始执行的调用的结局：`Superseded` 让 Call 拿到与
/// 触发停用同样的 `Superseded`；其余原因下 Call 拿到 `Unavailable`（换一个
/// owner 重试可能成功）；Notify 没有回执渠道，只计一次 mailbox drop。
fn drain_after_deactivate<R: Resident>(
    envelope: Envelope<R>,
    reason: DeactivateReason,
    metrics: &ResidentMetrics,
) {
    match envelope {
        Envelope::Call { reply, .. } => {
            let error = if reason == DeactivateReason::Superseded {
                ResidentCallError::Superseded
            } else {
                ResidentCallError::Unavailable
            };
            let _ = reply.send(Err(error));
        }
        Envelope::Notify { .. } => metrics.record_mailbox_dropped(),
        Envelope::Stop { reply } => {
            let _ = reply.send(true);
        }
    }
}
