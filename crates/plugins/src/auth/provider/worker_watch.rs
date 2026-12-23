//! 不跑后台任务的进程（`server.role = "web"`）从共享存储判断登出投递与过期清理有没有在别的进程运行：有积压才告警，正常的 web 与 worker 分开部署不出告警。

use super::plugin_store::EXPIRED_RETENTION_SECS;
use super::{OAuthProviderError, OAuthProviderService};
use kxed_core::plugin::{PluginResult, PluginRun};
use kxed_utils::log_gate::WarnWindow;
use std::sync::Arc;
use std::time::Duration;

/// 一个周期内没轮到、重启或换版的空档都不算没人处理，积压超过这么多个周期才算。
const MISSED_CYCLES: u32 = 6;
const REPEAT_WARNING: Duration = Duration::from_secs(60 * 60);

pub(super) fn spawn(
    ctx: &PluginRun,
    service: Arc<OAuthProviderService>,
    logout_interval: Duration,
    cleanup_interval: Duration,
) -> PluginResult {
    let stop = ctx.stop_token();
    let role = ctx.process_role();
    // 投递每两秒一轮，只按周期数算会把 worker 换版的空档当成没人处理。
    let logout_grace = logout_interval
        .saturating_mul(MISSED_CYCLES)
        .max(cleanup_interval);
    let cleanup_grace = cleanup_interval.saturating_mul(MISSED_CYCLES);
    ctx.spawn("oauth-provider-worker-watch", async move {
        let warnings = WarnWindow::new(REPEAT_WARNING);
        loop {
            tokio::select! {
                biased;
                () = stop.cancelled() => return Ok(()),
                () = tokio::time::sleep(cleanup_interval) => {}
            }
            // 存储读不到时由请求路径与健康检查报告，这里等下一轮。
            let Ok(Some(overdue)) = overdue_work(&service, logout_grace, cleanup_grace).await else {
                continue;
            };
            if let Some(suppressed) = warnings.admit() {
                tracing::warn!(
                    target: "kxed::oauth_provider",
                    %role,
                    overdue,
                    suppressed,
                    "oauth_provider background work is overdue and this process does not run it (`oauth-provider-logout-relay` and `oauth-provider-cleanup`); check that a `server.role = \"worker\"` instance sharing the same oauth_provider store is running"
                );
            }
        }
    })
}

/// 返回积压的那一类工作；两类都没有积压时为 `None`。
async fn overdue_work(
    service: &OAuthProviderService,
    logout_grace: Duration,
    cleanup_grace: Duration,
) -> Result<Option<&'static str>, OAuthProviderError> {
    let now = super::crypto::now_unix_secs()?;
    let before = |grace: Duration| now.saturating_sub(grace.as_secs().max(1) as i64);
    let store = service.store();
    if !store
        .due_logout_deliveries(before(logout_grace), 1)
        .await?
        .is_empty()
    {
        return Ok(Some("logout_delivery"));
    }
    let expired_before = before(cleanup_grace).saturating_sub(EXPIRED_RETENTION_SECS);
    Ok(store
        .has_expired(expired_before)
        .await?
        .then_some("expired_records"))
}
