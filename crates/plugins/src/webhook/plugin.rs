use super::memory::MemoryWebhookOutboxStore;
use super::tables::WebhookTables;
use super::types::WebhookOutboxStore;
use kxed_core::plugin::{
    CapabilityHint, Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult,
    PluginRun, ProcessLocalProbe,
};
use std::sync::Arc;

/// 声明签名 Webhook Outbox 插件已注册的能力标记。
pub struct WebhookCapability;

impl PluginCapability for WebhookCapability {
    const HINT: Option<CapabilityHint> =
        Some(CapabilityHint::new("WebhookPlugin::new()", "webhook"));
}

/// 出站签名 Webhook Outbox 官方插件：注册迁移（启用 `webhook-sql` 时）、装配 Outbox Store 并声明 Webhook 投递能力。
#[derive(Default)]
pub struct WebhookPlugin {
    custom_store: Option<Arc<dyn WebhookOutboxStore>>,
    tables: WebhookTables,
    table_error: Option<String>,
}

impl WebhookPlugin {
    /// 创建默认 Webhook 插件实例。
    pub fn new() -> Self {
        Self::default()
    }

    /// 直接注入自定义 [`WebhookOutboxStore`] 实现（启动时优先使用，跳过默认 SQL/内存存储装配）。
    #[must_use]
    pub fn with_store(mut self, store: Arc<dyn WebhookOutboxStore>) -> Self {
        self.custom_store = Some(store);
        self
    }

    /// 为 SQL Outbox 存储设置统一表名前缀（如 `"app"` 或 `"app_"` -> `app_webhook_outbox`）。
    #[must_use]
    pub fn with_table_prefix(mut self, prefix: impl AsRef<str>) -> Self {
        match WebhookTables::with_prefix(prefix.as_ref()) {
            Ok(tables) => {
                self.tables = tables;
                self.table_error = None;
            }
            Err(err) => {
                self.table_error = Some(err.to_string());
            }
        }
        self
    }

    /// 逐表覆写 Webhook Outbox SQL 表名配置（默认 `kxed_webhook_outbox`）。
    #[must_use]
    pub fn with_tables(mut self, tables: WebhookTables) -> Self {
        self.tables = tables;
        self.table_error = None;
        self
    }

    fn validate_tables(&self) -> PluginResult {
        if let Some(err) = &self.table_error {
            return Err(PluginError::config(err.clone()));
        }
        self.tables
            .validate()
            .map_err(|err| PluginError::config(err.to_string()))
    }
}

impl Plugin for WebhookPlugin {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.provide_capability::<WebhookCapability>();
        #[cfg(feature = "http-client")]
        declaration.after::<crate::http_client::HttpClientPlugin>();
        #[cfg(feature = "webhook-sql")]
        if self.custom_store.is_none() {
            declaration.after::<crate::seaorm::SeaOrmPlugin>();
            #[cfg(feature = "seaorm-migration")]
            if self.table_error.is_none() && self.tables.validate().is_ok() {
                let tables = self.tables.clone();
                declaration.publish(crate::seaorm::PluginMigrations::new(
                    "webhook",
                    crate::seaorm::PRIORITY_PLUGIN,
                    move || crate::webhook::webhook_outbox_migrations_with_tables(tables.clone()),
                ));
            }
        }
    }

    fn check_config(&self, _probe: &ProcessLocalProbe) -> PluginResult {
        self.validate_tables()
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        self.validate_tables()?;
        let store: Arc<dyn WebhookOutboxStore> = if let Some(custom) = self.custom_store.clone() {
            custom
        } else {
            #[cfg(feature = "webhook-sql")]
            {
                if let Some(db) = ctx.app_state().get::<sea_orm::DatabaseConnection>() {
                    super::SqlWebhookOutboxStore::migrate_with_tables(&db, &self.tables)
                        .await
                        .map_err(|err| {
                            PluginError::context("webhook outbox table migration", err)
                        })?;
                    let sql_store = super::SqlWebhookOutboxStore::new((*db).clone())
                        .with_tables(self.tables.clone())
                        .map_err(|err| PluginError::config(err.to_string()))?;
                    Arc::new(sql_store)
                } else {
                    Arc::new(MemoryWebhookOutboxStore::new())
                }
            }
            #[cfg(not(feature = "webhook-sql"))]
            {
                Arc::new(MemoryWebhookOutboxStore::new())
            }
        };
        ctx.provide::<Arc<dyn WebhookOutboxStore>>(store)?;
        Ok(())
    }
}
