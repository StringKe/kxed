use crate::settings::flags::FeaturesError;
use crate::settings::groups::SettingsError;
use kxed_core::plugin::{PluginError, PluginResult, PluginStopToken};
use std::future::Future;
use std::time::Duration;

/// 读不到表时保留上一份快照，故障与恢复各写一条日志，不随间隔逐次刷屏。
/// 进行中的重读也随 stop 放弃：黑洞里的连接让查询一直挂着，等它会耗尽停机预算，关池也等不到连接归还。
pub(super) async fn refresh<F, Fut>(
    reload: F,
    interval: Duration,
    stop: PluginStopToken,
) -> PluginResult
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<(), String>>,
{
    crate::seaorm::sql::run_reload_loop(
        reload,
        interval,
        stop,
        || tracing::info!("settings and feature overrides are readable again"),
        |error| {
            tracing::warn!(%error, "settings or feature overrides could not be reloaded; keeping the last snapshot");
        },
    )
    .await
}

pub(super) fn missing_groups_table(error: SettingsError) -> PluginError {
    match error {
        SettingsError::Unavailable => PluginError::message(error.to_string()),
        _ => PluginError::message(
            "the settings table is missing or outdated: put SettingsPlugin::migrations() into the Migrator registered with SeaOrmPlugin::new().migrate::<Migrator>(lock), or run `migrate up`",
        ),
    }
}

pub(super) fn missing_flags_table(error: FeaturesError) -> PluginError {
    match error {
        FeaturesError::Unavailable | FeaturesError::OverridesExhausted => {
            PluginError::message(error.to_string())
        }
        _ => PluginError::message(
            "the feature override table is missing or outdated: put SettingsPlugin::migrations() into the Migrator registered with SeaOrmPlugin::new().migrate::<Migrator>(lock), or run `migrate up`",
        ),
    }
}
