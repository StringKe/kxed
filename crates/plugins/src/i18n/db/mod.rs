//! 数据库动态覆盖翻译：表结构迁移、无锁热读 [`DynamicTranslations`]、`every_process` 全节点广播刷新与兜底轮询。

mod event;
mod schema;
mod store;
#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tests;

pub use event::TranslationUpdated;
pub use schema::{translations_migrations, TRANSLATIONS_TABLE};
pub use store::{DynamicTranslations, TranslationEntry};

use kxed_core::plugin::{PluginResult, PluginStopToken};
use kxed_i18n::I18nError;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// 周期性兜底刷新动态翻译表：连续失败仅首次告警、恢复后记一条信息日志，停机时立即中止挂起查询。
pub(crate) async fn refresh_loop<F, Fut>(
    reload: F,
    interval: Duration,
    stop: PluginStopToken,
) -> PluginResult
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<(), I18nError>>,
{
    let failing = AtomicBool::new(false);
    loop {
        tokio::select! {
            () = stop.cancelled() => return Ok(()),
            () = tokio::time::sleep(interval) => {}
        }
        let reloaded = tokio::select! {
            () = stop.cancelled() => return Ok(()),
            reloaded = reload() => reloaded,
        };
        match reloaded {
            Ok(()) if failing.swap(false, Ordering::Relaxed) => {
                tracing::info!(
                    target: "kxed::i18n",
                    "dynamic translations table is readable again"
                );
            }
            Ok(()) => {}
            Err(error) if !failing.swap(true, Ordering::Relaxed) => {
                tracing::warn!(
                    target: "kxed::i18n",
                    error = %error,
                    "failed to reload dynamic translations; keeping last overlay snapshot"
                );
            }
            Err(_) => {}
        }
    }
}
