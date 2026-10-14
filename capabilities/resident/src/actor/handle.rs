use crate::error::ResidentCallError;
use crate::metrics::{HandleOutcome, HandleSource, OwnerLog, ResidentMetrics};
use crate::wire::WireError;
use crate::{Resident, ResidentCtx};
use kxed_core::{catch_handler_panic, CaughtPanic};
use std::time::Duration;
use tokio::time::timeout_at;

enum Interrupted {
    Timeout,
    Panic(CaughtPanic),
}

/// 第二项为真表示 handler 被 `call_timeout` 取消或 panic，本次激活随即以 `Interrupted` 停用。
pub(super) async fn run_call<R: Resident>(
    resident: &mut R,
    call: R::Call,
    ctx: &ResidentCtx,
    deadline: Duration,
    metrics: &ResidentMetrics,
) -> (Result<R::Reply, ResidentCallError<R::Error>>, bool) {
    let mut panic = None;
    let invoked = invoke(resident, call, ctx, deadline, metrics, HandleSource::Call).await;
    let interrupted = invoked.is_err();
    let (result, outcome) = match invoked {
        Err(Interrupted::Timeout) => (Err(ResidentCallError::Timeout), HandleOutcome::Timeout),
        Err(Interrupted::Panic(caught)) => {
            panic = Some(caught);
            (Err(ResidentCallError::Panic), HandleOutcome::Panic)
        }
        Ok(Err(business)) => match error_encoding::<R>(&business) {
            Ok(()) => (
                Err(ResidentCallError::Business(business)),
                HandleOutcome::Business,
            ),
            Err(failure) => undeliverable(&failure),
        },
        Ok(Ok(reply)) => match reply_encoding::<R>(&reply) {
            Ok(()) => (Ok(reply), HandleOutcome::Ok),
            Err(failure) => undeliverable(&failure),
        },
    };
    report::<R>(metrics, HandleSource::Call, outcome, panic);
    (result, interrupted)
}

/// handler 已经执行，副作用可能已提交；调用方必须能把它与发送前的 `TooLarge`/`Codec` 区分开，
/// 否则会把「已执行、应答丢失」当成「请求被拒」重发。owner 侧指标仍按编码失败原因分开计数。
fn undeliverable<T, E>(
    failure: &ResidentCallError<E>,
) -> (Result<T, ResidentCallError<E>>, HandleOutcome) {
    let outcome = match failure {
        ResidentCallError::TooLarge => HandleOutcome::TooLarge,
        _ => HandleOutcome::Codec,
    };
    (Err(ResidentCallError::ReplyUndeliverable), outcome)
}

/// reply 与业务错误都要跨进程交给调用方，共用 `MAX_ENCODED_REPLY_BYTES`；本机也按远端的编码检查，
/// 否则同一个结局在 N=1 是 `Business`，owner 在别的进程时变成 `ReplyUndeliverable`。
fn reply_encoding<R: Resident>(reply: &R::Reply) -> Result<(), ResidentCallError<R::Error>> {
    // `#[resident]` 的 reply 已在 handler 里按上限编码，失败原因随 reply 带回，序列化它只能看出「失败」。
    let encoded = (reply as &dyn std::any::Any).downcast_ref::<crate::ResidentReply>();
    if let Some(crate::ResidentReply(Err(WireError::TooLarge))) = encoded {
        return Err(ResidentCallError::TooLarge);
    }
    match postcard::experimental::serialized_size(reply) {
        Ok(size) if size <= R::MAX_ENCODED_REPLY_BYTES => Ok(()),
        Ok(_) => Err(ResidentCallError::TooLarge),
        Err(_) => Err(ResidentCallError::Codec),
    }
}

pub(super) fn error_encoding<R: Resident>(
    error: &R::Error,
) -> Result<(), ResidentCallError<R::Error>> {
    match crate::payload::encoded_len(error, R::MAX_ENCODED_REPLY_BYTES) {
        Ok(_) => Ok(()),
        Err(WireError::TooLarge) => Err(ResidentCallError::TooLarge),
        Err(_) => Err(ResidentCallError::Codec),
    }
}

/// notify 没有回执，reply 直接丢弃，不做编码上限检查；返回值与 [`run_call`] 的第二项相同。
pub(super) async fn run_notify<R: Resident>(
    resident: &mut R,
    call: R::Call,
    ctx: &ResidentCtx,
    deadline: Duration,
    metrics: &ResidentMetrics,
) -> bool {
    let invoked = invoke(resident, call, ctx, deadline, metrics, HandleSource::Notify).await;
    let interrupted = invoked.is_err();
    let (outcome, panic) = match invoked {
        Err(Interrupted::Timeout) => (HandleOutcome::Timeout, None),
        Err(Interrupted::Panic(caught)) => (HandleOutcome::Panic, Some(caught)),
        Ok(Err(_business)) => (HandleOutcome::Business, None),
        Ok(Ok(_reply)) => (HandleOutcome::Ok, None),
    };
    report::<R>(metrics, HandleSource::Notify, outcome, panic);
    interrupted
}

async fn invoke<R: Resident>(
    resident: &mut R,
    call: R::Call,
    ctx: &ResidentCtx,
    deadline: Duration,
    metrics: &ResidentMetrics,
    source: HandleSource,
) -> Result<Result<R::Reply, R::Error>, Interrupted> {
    // 与 `tokio::time::timeout` 一样把装不进 `Instant` 的期限夹到 30 年。
    const FAR_FUTURE: Duration = Duration::from_secs(30 * 365 * 24 * 60 * 60);
    let timer = metrics.start_handle(source);
    match timeout_at(
        timer.started() + deadline.min(FAR_FUTURE),
        catch_handler_panic("resident", async { R::handle(resident, call, ctx).await }),
    )
    .await
    {
        Err(_elapsed) => Err(Interrupted::Timeout),
        Ok(Err(caught)) => Err(Interrupted::Panic(caught)),
        Ok(Ok(result)) => Ok(result),
    }
}

/// 远端调用方只拿到分类后的错误，notify 连错误都拿不到；owner 侧日志是定位 handler
/// 自身问题的唯一线索。call 的业务错误已交给调用方，不重复记录。
fn report<R: Resident>(
    metrics: &ResidentMetrics,
    source: HandleSource,
    outcome: HandleOutcome,
    panic: Option<CaughtPanic>,
) {
    metrics.record_handle(source, outcome);
    let resident = R::NAME;
    let event = match (source, outcome) {
        (_, HandleOutcome::Ok) | (HandleSource::Call, HandleOutcome::Business) => return,
        (HandleSource::Notify, HandleOutcome::Business) => OwnerLog::NotifyBusiness,
        (HandleSource::Call, HandleOutcome::Panic) => OwnerLog::CallPanic,
        (HandleSource::Notify, HandleOutcome::Panic) => OwnerLog::NotifyPanic,
        (HandleSource::Call, HandleOutcome::Timeout) => OwnerLog::CallTimeout,
        (HandleSource::Notify, HandleOutcome::Timeout) => OwnerLog::NotifyTimeout,
        (HandleSource::Call, HandleOutcome::TooLarge | HandleOutcome::Codec) => {
            OwnerLog::CallEncode
        }
        (HandleSource::Notify, HandleOutcome::TooLarge | HandleOutcome::Codec) => {
            OwnerLog::NotifyEncode
        }
    };
    let Some(suppressed) = metrics.admit_owner_log(resident, event) else {
        return;
    };
    let source = match source {
        HandleSource::Call => "call",
        HandleSource::Notify => "notify",
    };
    match outcome {
        HandleOutcome::Ok => {}
        HandleOutcome::Business => tracing::warn!(
            resident,
            source,
            suppressed,
            "resident notify handler returned an error"
        ),
        HandleOutcome::Panic => tracing::error!(
            resident,
            source,
            location = panic.and_then(|caught| caught.location).as_deref(),
            suppressed,
            "resident handler panicked"
        ),
        HandleOutcome::Timeout => tracing::warn!(
            resident,
            source,
            suppressed,
            "resident handler exceeded call_timeout and was cancelled; the activation ends and the next call reactivates"
        ),
        HandleOutcome::TooLarge => tracing::warn!(
            resident,
            source,
            suppressed,
            "resident reply or business error exceeds MAX_ENCODED_REPLY_BYTES"
        ),
        HandleOutcome::Codec => tracing::warn!(
            resident,
            source,
            suppressed,
            "resident reply or business error failed to encode"
        ),
    }
}
