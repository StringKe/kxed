//! 单实体串行执行任务：驱动 `Activating -> Active -> Deactivating` 状态转换，以单任务独占信箱保证 `&mut R` 无锁互斥。

use crate::resident::contract::ExitRequest;
use crate::resident::error::ResidentCallError;
use crate::resident::metrics::{ActivateOutcome, OwnerLog, ResidentMetrics};
use crate::resident::ownership::{ActivationGuard, OwnershipGuard};
use crate::resident::table::{
    MailboxPermit, ResidentEnvelope, ResidentKey, ResidentTable, ShutdownSignal,
};
use crate::resident::{DeactivateReason, Resident, ResidentCtx, ResidentId};
use kxed_core::audit::{Actor, within_actor};
use kxed_core::plugin::AppState;
use kxed_core::{CaughtPanic, catch_handler_panic};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tokio::sync::{Notify, mpsc, oneshot};
use tokio::task::AbortHandle;
use tokio::time::timeout;

mod cleanup;
mod deactivate;
mod handle;
mod pending;
mod run_loop;
#[cfg(test)]
mod tests;

pub(crate) use pending::{PendingCall, mailbox_charge};

/// 按实体类型 `R` 装箱的邮箱信封。
pub(crate) enum Envelope<R: Resident> {
    Call(PendingCall<R>),
    Notify {
        call: R::Call,
        _budget: Option<MailboxPermit>,
        span: tracing::Span,
    },
    Stop {
        reply: oneshot::Sender<bool>,
    },
}

/// 单次本地调用的投递结局：`Returned` 原样退回未进入 `handle` 的调用以供重试，`Done` 表示终局结果。
pub(crate) enum CallReply<R: Resident> {
    Done(Result<R::Reply, ResidentCallError<R::Error>>),
    Returned(ResidentCallError<R::Error>, R::Call),
}

/// 启动单个实体 actor 任务所需的运行期句柄与超时参数。
pub(crate) struct ActorArgs {
    pub id: ResidentId,
    pub fence: u64,
    pub receiver: mpsc::Receiver<ResidentEnvelope>,
    pub shutdown: Arc<ShutdownSignal>,
    pub relocate: Arc<Notify>,
    pub ownership: Arc<OwnershipGuard>,
    pub guard: ActivationGuard,
    pub abort: Arc<OnceLock<AbortHandle>>,
    pub activate_timeout: Duration,
    pub call_timeout: Duration,
    pub deactivate_timeout: Duration,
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
        within_actor(Actor::resident(), run::<R>(args)).await;
    });
    let _ = abort.set(handle.abort_handle());
}

enum ActivateFailure<E> {
    Timeout,
    Panic(CaughtPanic),
    Business(E),
    /// 业务错误超出 `MAX_ENCODED_REPLY_BYTES` 或编码失败，本地与远端统一按该错误返回。
    Unencodable(ResidentCallError<E>),
    /// `activate` 期间收到关停、让出信号或归属令牌失效。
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

    let exit = Arc::new(ExitRequest::default());
    let activate_ctx = ResidentCtx::new(
        id.clone(),
        R::NAME,
        fence,
        exit.clone(),
        guard.token(),
        state.clone(),
        metrics.clone(),
    );

    let activated = {
        let _timer = metrics.start_activate();
        run_activate::<R>(activate_ctx, activate_timeout, &shutdown, &relocate, &guard).await
    };
    let mut resident = match activated {
        Ok(resident) => {
            metrics.record_activate(ActivateOutcome::Ok);
            resident
        }
        Err(failure) => {
            ownership.revoke();
            report_activate_failure::<R>(&failure, &metrics);
            receiver.close();
            while let Ok(envelope) = receiver.try_recv() {
                reply_activate_failure(downcast::<R>(envelope), &failure, &metrics);
            }
            return;
        }
    };

    let ctx = ResidentCtx::new(
        id,
        R::NAME,
        fence,
        exit,
        guard.token(),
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

    // 先撤销归属并退回邮箱中未开始执行的请求，再运行 `deactivate`，避免排队调用方空等刷盘耗时。
    ownership.revoke();
    receiver.close();
    while let Ok(envelope) = receiver.try_recv() {
        settle_unstarted::<R>(downcast::<R>(envelope), reason, &metrics);
    }
    deactivate::run_deactivate(&mut resident, reason, &ctx, deactivate_timeout, &metrics).await;
}

/// 执行 `R::activate` 并同时监听关停、让出与归属失效信号，确保归属丧失或停机时立即中止激活。
async fn run_activate<R: Resident>(
    ctx: ResidentCtx,
    deadline: Duration,
    shutdown: &ShutdownSignal,
    relocate: &Notify,
    guard: &ActivationGuard,
) -> Result<R, ActivateFailure<R::Error>> {
    let activating = timeout(
        deadline,
        catch_handler_panic(("resident", R::NAME), async { R::activate(&ctx).await }),
    );
    let token = guard.token();
    let outcome = tokio::select! {
        biased;
        _ = shutdown.notified() => return Err(ActivateFailure::Interrupted),
        _ = relocate.notified() => return Err(ActivateFailure::Interrupted),
        _ = token.lost() => return Err(ActivateFailure::Interrupted),
        outcome = activating => outcome,
    };
    match outcome {
        Err(_elapsed) => Err(ActivateFailure::Timeout),
        Ok(Err(panic)) => Err(ActivateFailure::Panic(panic)),
        Ok(Ok(Err(business))) => Err(match handle::error_encoding::<R>(&business) {
            Ok(()) => ActivateFailure::Business(business),
            Err(error) => ActivateFailure::Unencodable(error),
        }),
        Ok(Ok(Ok(resident))) => Ok(resident),
    }
}

fn report_activate_failure<R: Resident>(
    failure: &ActivateFailure<R::Error>,
    metrics: &ResidentMetrics,
) {
    let resident = R::NAME;
    let logged = match failure {
        ActivateFailure::Interrupted => None,
        _ => metrics.admit_owner_log(resident, OwnerLog::ActivateFailed),
    };
    let outcome = match failure {
        ActivateFailure::Timeout => {
            if let Some(suppressed) = logged {
                tracing::warn!(
                    resident,
                    suppressed,
                    "resident activate exceeded activate_timeout"
                );
            }
            ActivateOutcome::Timeout
        }
        ActivateFailure::Panic(panic) => {
            if let Some(suppressed) = logged {
                let location = panic.location.as_deref();
                tracing::error!(resident, location, suppressed, "resident activate panicked");
            }
            ActivateOutcome::Panic
        }
        ActivateFailure::Business(_) => {
            if let Some(suppressed) = logged {
                tracing::warn!(resident, suppressed, "resident activate returned an error");
            }
            ActivateOutcome::Business
        }
        ActivateFailure::Unencodable(error) => {
            if let Some(suppressed) = logged {
                let too_large = matches!(error, ResidentCallError::TooLarge);
                tracing::warn!(
                    resident,
                    too_large,
                    suppressed,
                    "resident activate returned an error that cannot be encoded within MAX_ENCODED_REPLY_BYTES"
                );
            }
            ActivateOutcome::Business
        }
        ActivateFailure::Interrupted => ActivateOutcome::Interrupted,
    };
    metrics.record_activate(outcome);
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
        Envelope::Call(pending) => match failure {
            ActivateFailure::Timeout => pending.finish(Err(ResidentCallError::Timeout)),
            ActivateFailure::Panic(_) => pending.finish(Err(ResidentCallError::Panic)),
            ActivateFailure::Business(business) => {
                pending.finish(Err(ResidentCallError::Activate(business.clone())))
            }
            ActivateFailure::Unencodable(error) => pending.finish(Err(error.clone())),
            ActivateFailure::Interrupted => pending.hand_back(ResidentCallError::Unavailable),
        },
        Envelope::Notify { .. } => metrics.record_mailbox_drop(),
        Envelope::Stop { reply } => {
            let _ = reply.send(false);
        }
    }
}

fn settle_unstarted<R: Resident>(
    envelope: Envelope<R>,
    reason: DeactivateReason,
    metrics: &ResidentMetrics,
) {
    match envelope {
        Envelope::Call(pending) if reason == DeactivateReason::Superseded => {
            pending.finish(Err(ResidentCallError::Superseded))
        }
        Envelope::Call(pending) => pending.hand_back(ResidentCallError::Unavailable),
        Envelope::Notify { .. } => metrics.record_mailbox_drop(),
        Envelope::Stop { reply } => {
            let _ = reply.send(true);
        }
    }
}
