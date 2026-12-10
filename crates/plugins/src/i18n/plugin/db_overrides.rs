use super::I18nPlugin;
use crate::i18n::db::{refresh_loop, DynamicTranslations};
use crate::i18n::I18nConfig;
use crate::seaorm::sea_orm::DatabaseConnection;
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};
use kxed_i18n::I18n;
use kxed_runtime::event::EventService;
use std::sync::Arc;

impl I18nPlugin {
    pub(super) async fn start_database_overrides(
        &self,
        ctx: &PluginRun,
        config: &I18nConfig,
        i18n: Arc<I18n>,
    ) -> PluginResult {
        if let Some(error) = &self.tables_error {
            return Err(PluginError::config(error.clone()));
        }
        let events = ctx.app_state().get::<EventService>();
        let dynamic = if let Some(custom) = self.translation_store.clone() {
            DynamicTranslations::with_store(custom, i18n, events)
        } else {
            let db = ctx.require_state::<DatabaseConnection>()?;
            let tables = self.tables.clone().unwrap_or_default();
            DynamicTranslations::with_tables(db, tables, i18n, events)
                .map_err(|error| PluginError::config(error.to_string()))?
        };
        let store = ctx.provide(dynamic)?;
        // 命令进程执行 `migrate up` 时表尚未建立，只暴露句柄而不启动首次读取与后台刷新。
        if CommandProcess::is_active(&ctx.app_state()) {
            return Ok(());
        }
        store.reload().await.map_err(|error| {
            PluginError::message(format!(
                "the dynamic translations table is missing or unreadable ({error}): put translations_migrations() or I18nPlugin::migrations() into the Migrator registered with SeaOrmPlugin, or run `migrate up`"
            ))
        })?;
        let reload = move || {
            let store = Arc::clone(&store);
            async move { store.reload().await }
        };
        ctx.spawn(
            "i18n-db-refresh",
            refresh_loop(reload, config.db.refresh_interval, ctx.stop_token()),
        )
    }
}
