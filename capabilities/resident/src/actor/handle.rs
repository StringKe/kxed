use crate::error::ResidentCallError;
use crate::metrics::{HandleOutcome, HandleSource, ResidentMetrics};
use crate::{Resident, ResidentCtx};
use kxed_core::{catch_handler_panic, CaughtPanic};
use serde::Serialize;
use std::time::Duration;
use tokio::time::timeout;

enum Interrupted {
    Timeout,
    Panic(CaughtPanic),
}

pub(super) async fn run_call<R: Resident>(
    resident: &mut R,
    call: R::Call,
    ctx: &ResidentCtx,
    deadline: Duration,
    metrics: &ResidentMetrics,
) -> Result<R::Reply, ResidentCallError<R::Error>> {
    let mut panic = None;
    let result = match invoke(resident, call, ctx, deadline).await {
        Err(Interrupted::Timeout) => Err(ResidentCallError::Timeout),
        Err(Interrupted::Panic(caught)) => {
            panic = Some(caught);
            Err(ResidentCallError::Panic)
        }
        Ok(Err(business)) => match reply_encoding::<R, _>(&business) {
            Ok(()) => Err(ResidentCallError::Business(business)),
            Err(failure) => Err(failure),
        },
        Ok(Ok(reply)) => reply_encoding::<R, _>(&reply).map(|()| reply),
    };
    let outcome = match &result {
        Ok(_) => HandleOutcome::Ok,
        Err(ResidentCallError::Business(_)) => HandleOutcome::Business,
        Err(ResidentCallError::Timeout) => HandleOutcome::Timeout,
        Err(ResidentCallError::TooLarge) => HandleOutcome::TooLarge,
        Err(ResidentCallError::Codec) => HandleOutcome::Codec,
        Err(_) => HandleOutcome::Panic,
    };
    report::<R>(metrics, HandleSource::Call, outcome, panic);
    result
}

/// reply 与业务错误都要跨进程交给调用方，共用 `MAX_ENCODED_REPLY_BYTES`；本机也检查，
/// 否则同一个结局在 N=1 是 `Business`，owner 在别的进程时变成 `TooLarge` 或 `Codec`。
pub(super) fn reply_encoding<R: Resident, T: Serialize>(
    value: &T,
) -> Result<(), ResidentCallError<R::Error>> {
    match postcard::experimental::serialized_size(value) {
        Ok(size) if size <= R::MAX_ENCODED_REPLY_BYTES => Ok(()),
        Ok(_) => Err(ResidentCallError::TooLarge),
        Err(_) => Err(ResidentCallError::Codec),
    }
}

/// notify 没有回执，reply 直接丢弃，不做编码上限检查。
pub(super) async fn run_notify<R: Resident>(
    resident: &mut R,
    call: R::Call,
    ctx: &ResidentCtx,
    deadline: Duration,
    metrics: &ResidentMetrics,
) {
    let (outcome, panic) = match invoke(resident, call, ctx, deadline).await {
        Err(Interrupted::Timeout) => (HandleOutcome::Timeout, None),
        Err(Interrupted::Panic(caught)) => (HandleOutcome::Panic, Some(caught)),
        Ok(Err(_business)) => (HandleOutcome::Business, None),
        Ok(Ok(_reply)) => (HandleOutcome::Ok, None),
    };
    report::<R>(metrics, HandleSource::Notify, outcome, panic);
}

async fn invoke<R: Resident>(
    resident: &mut R,
    call: R::Call,
    ctx: &ResidentCtx,
    deadline: Duration,
) -> Result<Result<R::Reply, R::Error>, Interrupted> {
    match timeout(
        deadline,
        catch_handler_panic(async { R::handle(resident, call, ctx).await }),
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
    let namespace = R::NAMESPACE;
    let (source, business_is_silent) = match source {
        HandleSource::Call => ("call", true),
        HandleSource::Notify => ("notify", false),
    };
    match outcome {
        HandleOutcome::Ok => {}
        HandleOutcome::Business if business_is_silent => {}
        HandleOutcome::Business => {
            tracing::warn!(namespace, source, "resident notify handler returned an error")
        }
        HandleOutcome::Panic => tracing::error!(
            namespace,
            source,
            location = panic.and_then(|caught| caught.location).as_deref(),
            "resident handler panicked"
        ),
        HandleOutcome::Timeout => tracing::warn!(
            namespace,
            source,
            "resident handler exceeded call_timeout and was cancelled; entity state may be partially updated"
        ),
        HandleOutcome::TooLarge => tracing::warn!(
            namespace,
            source,
            "resident reply or business error exceeds MAX_ENCODED_REPLY_BYTES"
        ),
        HandleOutcome::Codec => {
            tracing::warn!(
                namespace,
                source,
                "resident reply or business error failed to encode"
            )
        }
    }
}
