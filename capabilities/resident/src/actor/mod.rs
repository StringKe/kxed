//! 单实体串行 loop：Activating -> Active -> Deactivating。`&mut self` 的独
//! 占性来自「每实体一个 task、一个 inbox」这个结构本身——同一时刻只有这一
//! 个 `tokio::spawn` 的任务持有 `&mut R`，不依赖任何锁。

use crate::error::ResidentCallError;
use crate::metrics::{ActivateOutcome, ResidentMetrics};
use crate::ownership::{ActivationGuard, OwnershipGuard};
use crate::table::{ResidentEnvelope, ResidentKey, ResidentTable};
use crate::{DeactivateReason, Resident, ResidentCtx, ResidentId};
use futures_util::FutureExt;
use kxed_core::plugin::AppState;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, Notify};
use tokio::task::AbortHandle;
use tokio::time::timeout;

mod cleanup;
mod run_loop;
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

/// 冷激活所需资源随 actor 移动；表内提交完成后才 spawn，取消清理因此不会重入分片写锁。
pub(crate) struct ActorArgs {
    pub id: ResidentId,
    pub fence: u64,
    pub receiver: mpsc::Receiver<ResidentEnvelope>,
    pub shutdown: Arc<Notify>,
    pub relocate: Arc<Notify>,
    /// 与 slot 共享的归属凭证；actor 在任何一条退出路径上都先撤销它，业务的
    /// 自驱 IO 因此总是先于 `deactivate` 停下。
    pub ownership: Arc<OwnershipGuard>,
    /// 每次执行业务回调之前的归属复核；已排队的 envelope 不证明本次激活仍然
    /// 有效，冻结恢复的进程只有租约会告诉它这件事。
    pub guard: ActivationGuard,
    /// 与 slot 共享的取消句柄回填点，见 [`crate::table::ResidentSlot::abort`]。
    pub abort: Arc<OnceLock<AbortHandle>>,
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
    let cleanup = cleanup::ActorCleanup::new(&args);
    let table = args.table.clone();
    let abort = args.abort.clone();
    let handle = table.tracker().spawn(async move {
        let _cleanup = cleanup;
        run::<R>(args).await;
    });
    // slot 已经在表里，取消句柄只能事后回填；短命 actor 可能先跑完，此时这次
    // set 写进一个即将被丢弃的 slot，无害。
    let _ = abort.set(handle.abort_handle());
}

enum ActivateFailure<E> {
    Timeout,
    Panic,
    Business(E),
    /// `activate` 还没返回就收到让出或关停信号。业务回调必须支持被取消，否则
    /// 一个永不返回的 `activate` 能把整个进程的退出拖满 `activate_timeout`。
    Interrupted,
}

async fn run<R: Resident>(args: ActorArgs) {
    let ActorArgs {
        id,
        fence,
        mut receiver,
        shutdown,
        relocate,
        ownership,
        guard,
        activate_timeout,
        call_timeout,
        deactivate_timeout,
        idle_timeout,
        state,
        metrics,
        ..
    } = args;

    let stop_flag = Arc::new(AtomicBool::new(false));
    let superseded_flag = Arc::new(AtomicBool::new(false));
    let activate_ctx = ResidentCtx::new(
        id.clone(),
        R::NAMESPACE,
        fence,
        stop_flag.clone(),
        superseded_flag.clone(),
        ownership.token(),
        state.clone(),
        metrics.clone(),
    );

    let mut resident =
        match run_activate::<R>(activate_ctx, activate_timeout, &shutdown, &relocate).await {
            Ok(resident) => {
                metrics.record_activate(ActivateOutcome::Ok);
                resident
            }
            Err(failure) => {
                ownership.revoke();
                metrics.record_activate(match &failure {
                    ActivateFailure::Timeout => ActivateOutcome::Timeout,
                    ActivateFailure::Panic => ActivateOutcome::Panic,
                    ActivateFailure::Business(_) => ActivateOutcome::Business,
                    ActivateFailure::Interrupted => ActivateOutcome::Interrupted,
                });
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
        ownership.token(),
        state,
        metrics.clone(),
    );
    let reason = run_loop::active_loop::<R>(
        &mut resident,
        &ctx,
        &mut receiver,
        &shutdown,
        &relocate,
        &guard,
        &metrics,
        call_timeout,
        idle_timeout,
    )
    .await;

    // Idle / Stopped / Superseded 这些不经 relocate 的退出同样是「本次激活不再
    // 持有归属」，撤销必须排在 deactivate 之前，业务才有机会先断开外部连接。
    ownership.revoke();
    let deactivated = timeout(
        deactivate_timeout,
        AssertUnwindSafe(async { resident.deactivate(reason).await }).catch_unwind(),
    )
    .await;
    match deactivated {
        Ok(Ok(())) => {}
        // panic 的收尾等于没落盘：接管方随后从存储读到的是上一次成功写入的旧
        // 状态。这是生命周期里唯一没有调用方能观察到的失败，必须自己出声。
        Ok(Err(_panic)) => {
            metrics.record_deactivate_panic();
            tracing::error!(
                namespace = R::NAMESPACE,
                "resident deactivate panicked; entity state may not have been persisted"
            );
        }
        Err(_elapsed) => metrics.record_deactivate_forced(),
    }
    metrics.record_deactivate(reason);
    receiver.close();
    while let Ok(envelope) = receiver.try_recv() {
        drain_after_deactivate::<R>(downcast::<R>(envelope), reason, &metrics);
    }
}

/// 让出与关停信号与 `activate` 同时参与等待：Activating 也是本次激活的一部分，
/// 不监听这两条信号会让一个卡住的 `activate` 把归属让出与进程退出拖满
/// `activate_timeout`，而那段时间新 owner 已经在服务同一个实体。
async fn run_activate<R: Resident>(
    ctx: ResidentCtx,
    deadline: Duration,
    shutdown: &Notify,
    relocate: &Notify,
) -> Result<R, ActivateFailure<R::Error>> {
    // 用户回调在返回 future 之前也可能 panic，构造与执行必须在同一边界内。
    let activating = timeout(
        deadline,
        AssertUnwindSafe(async { R::activate(ctx).await }).catch_unwind(),
    );
    let outcome = tokio::select! {
        biased;
        _ = shutdown.notified() => return Err(ActivateFailure::Interrupted),
        _ = relocate.notified() => return Err(ActivateFailure::Interrupted),
        outcome = activating => outcome,
    };
    match outcome {
        Err(_elapsed) => Err(ActivateFailure::Timeout),
        Ok(Err(_panic)) => Err(ActivateFailure::Panic),
        Ok(Ok(Err(business))) => Err(ActivateFailure::Business(business)),
        Ok(Ok(Ok(resident))) => Ok(resident),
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
        AssertUnwindSafe(async { R::handle(resident, call, ctx).await }).catch_unwind(),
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
                // 中断的激活从未进过 handler，换一个 owner 重试仍然可能成功。
                ActivateFailure::Interrupted => ResidentCallError::Unavailable,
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
