use kxed::prelude::*;
use kxed_plugin_security::{RateLimiter, RateQuota};
use std::sync::LazyLock;

/// 每个账户每秒补 1 次、最多攒 2 次。配额参数非法是代码错误，进程第一次用到时就失败。
static EXPORT_QUOTA: LazyLock<RateQuota> =
    LazyLock::new(|| RateQuota::new("notes-export", 1, 2).expect("valid export quota"));

/// Security 层在认证之前运行，只能按来源计数；导出这类昂贵接口在认证之后再按账户限一次，
/// 同一出口 IP 后面的不同账户各有额度。超限时回 429 `rate_limited` 并带 `Retry-After`。
pub(crate) async fn export_notes(ctx: AppCtx) -> Result<StatusCode, AppErr> {
    let identity = ctx.identity().ok_or_else(AppErr::unauthorized)?;
    ctx.require_state::<RateLimiter>()?
        .check(&EXPORT_QUOTA, identity.subject())
        .await?;
    Ok(StatusCode::ACCEPTED)
}
