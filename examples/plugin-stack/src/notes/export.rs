use kxed::prelude::*;
use kxed_plugins::security::RateQuota;

/// 每个账户每分钟补 1 次、最多攒 2 次。配额参数非法时编译失败。
const EXPORT_QUOTA: RateQuota = RateQuota::per_minute("notes-export", 1, 2);

/// Security 层在认证之前运行，只能按来源计数；procedure 上的 `rate_limit` 在认证之后按登录身份计数，同一出口 IP 后面的不同账户各有额度。超限时回 429 `rate_limited` 并带 `Retry-After`。
#[mutation(
    name = "notes.export",
    post = "/private/notes/export",
    status = 202,
    rate_limit = EXPORT_QUOTA
)]
pub(crate) async fn export_notes(_ctx: &AppCtx) -> Result<(), AppErr> {
    Ok(())
}
