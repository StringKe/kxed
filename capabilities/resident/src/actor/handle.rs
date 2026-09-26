use crate::error::ResidentCallError;
use crate::metrics::{HandleOutcome, HandleSource, ResidentMetrics};
use crate::{Resident, ResidentCtx};
use futures_util::FutureExt;
use std::panic::AssertUnwindSafe;
use std::time::Duration;
use tokio::time::timeout;

pub(super) async fn run_call<R: Resident>(
    resident: &mut R,
    call: R::Call,
    ctx: &ResidentCtx,
    deadline: Duration,
    metrics: &ResidentMetrics,
) -> Result<R::Reply, ResidentCallError<R::Error>> {
    let result = match invoke(resident, call, ctx, deadline).await {
        Err(HandleOutcome::Timeout) => Err(ResidentCallError::Timeout),
        Err(_panic) => Err(ResidentCallError::Panic),
        Ok(Err(business)) => Err(ResidentCallError::Business(business)),
        Ok(Ok(reply)) => match postcard::experimental::serialized_size(&reply) {
            Ok(size) if size <= R::MAX_ENCODED_REPLY_BYTES => Ok(reply),
            Ok(_) => Err(ResidentCallError::TooLarge),
            Err(_) => Err(ResidentCallError::Codec),
        },
    };
    let outcome = match &result {
        Ok(_) => HandleOutcome::Ok,
        Err(ResidentCallError::Business(_)) => HandleOutcome::Business,
        Err(ResidentCallError::Timeout) => HandleOutcome::Timeout,
        Err(ResidentCallError::TooLarge) => HandleOutcome::TooLarge,
        Err(ResidentCallError::Codec) => HandleOutcome::Codec,
        Err(_) => HandleOutcome::Panic,
    };
    report::<R>(metrics, HandleSource::Call, outcome);
    result
}

/// notify 没有回执，reply 直接丢弃，不做编码上限检查。
pub(super) async fn run_notify<R: Resident>(
    resident: &mut R,
    call: R::Call,
    ctx: &ResidentCtx,
    deadline: Duration,
    metrics: &ResidentMetrics,
) {
    let outcome = match invoke(resident, call, ctx, deadline).await {
        Err(failure) => failure,
        Ok(Err(_business)) => HandleOutcome::Business,
        Ok(Ok(_reply)) => HandleOutcome::Ok,
    };
    report::<R>(metrics, HandleSource::Notify, outcome);
}

async fn invoke<R: Resident>(
    resident: &mut R,
    call: R::Call,
    ctx: &ResidentCtx,
    deadline: Duration,
) -> Result<Result<R::Reply, R::Error>, HandleOutcome> {
    match timeout(
        deadline,
        AssertUnwindSafe(async { R::handle(resident, call, ctx).await }).catch_unwind(),
    )
    .await
    {
        Err(_elapsed) => Err(HandleOutcome::Timeout),
        Ok(Err(_panic)) => Err(HandleOutcome::Panic),
        Ok(Ok(result)) => Ok(result),
    }
}

/// 远端调用方只拿到分类后的错误，notify 连错误都拿不到；owner 侧日志是定位 handler
/// 自身问题的唯一线索。call 的业务错误已交给调用方，不重复记录。
fn report<R: Resident>(metrics: &ResidentMetrics, source: HandleSource, outcome: HandleOutcome) {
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
        HandleOutcome::Panic => tracing::error!(namespace, source, "resident handler panicked"),
        HandleOutcome::Timeout => tracing::warn!(
            namespace,
            source,
            "resident handler exceeded call_timeout and was cancelled; entity state may be partially updated"
        ),
        HandleOutcome::TooLarge => tracing::warn!(
            namespace,
            source,
            "resident reply exceeds MAX_ENCODED_REPLY_BYTES"
        ),
        HandleOutcome::Codec => {
            tracing::warn!(namespace, source, "resident reply failed to encode")
        }
    }
}
