//! `ResidentRef` 的无状态辅助：截止时间夹取、调用大小校验、错误映射与选路等待。

use crate::resident::error::{ResidentCallError, ResidentError};
use crate::resident::service::{ResidentService, RouteError, RouteTarget};
use crate::resident::{Resident, ResidentId};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// `call_until` 的截止时间由业务传入，`Duration::MAX` 常被当作「不设截止」；`Instant + Duration` 溢出会在调用方 task 里 panic。夹到 30 年，剩余时长再传给 Fabric `ask` 做一次加法也不会溢出。
pub(super) fn deadline_after(budget: Duration) -> Instant {
    const FAR_FUTURE: Duration = Duration::from_secs(30 * 365 * 24 * 60 * 60);
    Instant::now() + budget.min(FAR_FUTURE)
}

/// 返回编码后的字节数，供邮箱字节预算计费。
pub(super) fn check_call_size<R: Resident>(
    call: &R::Call,
) -> Result<usize, ResidentCallError<R::Error>> {
    match postcard::experimental::serialized_size(call) {
        Ok(size) if size <= R::MAX_ENCODED_CALL_BYTES => Ok(size),
        Ok(_) => Err(ResidentCallError::TooLarge),
        Err(_) => Err(ResidentCallError::Codec),
    }
}

pub(super) fn map_resident_error<E>(error: ResidentError) -> ResidentCallError<E> {
    match error {
        ResidentError::Closed => ResidentCallError::Closed,
        ResidentError::Unavailable => ResidentCallError::Unavailable,
        ResidentError::Busy => ResidentCallError::Busy,
        ResidentError::NotRegistered => ResidentCallError::NotRegistered,
        ResidentError::InvalidId(error) => ResidentCallError::InvalidId(error),
    }
}

/// `route()` 与「等 primed」的唯一交汇点：`Bootstrapping` 不是终局，在 `deadline` 内等放置视图完成首次刷新后重新 `route`，deadline 到了仍未 primed 才是真正的 `Unavailable`。非集群路径恒为 `Local`，不会走到等待。
pub(super) async fn resolve_route<R: Resident>(
    service: &Arc<ResidentService>,
    id: &ResidentId,
    encoded_len: usize,
    deadline: Instant,
) -> Result<RouteTarget, ResidentCallError<R::Error>> {
    loop {
        match service.route::<R>(id, encoded_len) {
            Ok(target) => return Ok(target),
            Err(RouteError::Resident(error)) => return Err(map_resident_error(error)),
            Err(RouteError::MailboxBytes) => return Err(ResidentCallError::Busy),
            Err(RouteError::Bootstrapping) => {
                if !service.placement().wait_primed(deadline).await {
                    return Err(ResidentCallError::Unavailable);
                }
            }
        }
    }
}
