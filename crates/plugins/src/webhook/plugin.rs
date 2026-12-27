use super::events::{WebhookEventHook, WebhookEventSink};
use super::memory::MemoryWebhookOutboxStore;
use super::tables::WebhookTables;
use super::types::WebhookOutboxStore;
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    CapabilityHint, Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult,
    PluginRun, ProcessLocalProbe,
};
use kxed_core::{ProcessLocalSurface, ProcessLocalUse};
use std::sync::Arc;
#[cfg(feature = "webhook-sql")]
use std::time::Duration;

#[cfg(feature = "webhook-sql")]
const DEDUPE_PRUNE_INTERVAL: Duration = Duration::from_secs(300);
#[cfg(feature = "webhook-sql")]
const DEDUPE_PRUNE_BATCH_SIZE: u32 = 500;

/// 声明签名 Webhook Outbox 插件已注册的能力标记。
pub struct WebhookCapability;

impl PluginCapability for WebhookCapability {
    const HINT: Option<CapabilityHint> =
        Some(CapabilityHint::new("WebhookPlugin::new()", "webhook"));
}

/// 出站签名 Webhook Outbox 官方插件：注册迁移（启用 `webhook-sql` 时）、装配 Outbox Store、入站去重清理与 Webhook 投递能力。
#[derive(Default)]
pub struct WebhookPlugin {
    custom_store: Option<Arc<dyn WebhookOutboxStore>>,
    event_sink: Option<Arc<dyn WebhookEventSink>>,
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

    /// 注入标准脱敏事件接收器（用于接入统一事件总线或外部审计管线）。
    #[must_use]
    pub fn with_event_sink(mut self, sink: Arc<dyn WebhookEventSink>) -> Self {
        self.event_sink = Some(sink);
        self
    }

    /// 为 SQL Outbox 与入站去重表设置统一表名前缀（如 `"app"` 或 `"app_"` -> `app_webhook_outbox` / `app_webhook_inbound_dedupe`）。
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

    /// 逐表覆写 Webhook Outbox 与入站去重 SQL 表名配置。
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
                    move || {
                        let mut migrations =
                            crate::webhook::webhook_outbox_migrations_with_tables(tables.clone());
                        migrations.extend(crate::webhook::inbound_dedupe_migrations(Some(
                            tables.inbound_dedupe.as_str(),
                        )));
                        migrations
                    },
                ));
            }
        }
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        if let Some(custom) = &self.custom_store {
            let reason = match custom.check_process_local() {
                Ok(false) => return Ok(Vec::new()),
                Ok(true) => "webhook uses a process-local outbox store (in-memory store or in-memory SQLite) injected via WebhookPlugin::with_store(...); pass a shared store such as SqlWebhookOutboxStore on a shared database (with webhook-sql) for multi-process safety, or set fabric.allow_process_local = [\"task_storage\"]".to_string(),
                Err(reason) => format!(
                    "webhook is unable to verify whether its SQLite database is a process-local in-memory database ({reason}); switch to a shared database, ensure an idle connection is available for preflight probing, or set fabric.allow_process_local = [\"task_storage\"]"
                ),
            };
            return Ok(vec![ProcessLocalUse::new(
                ProcessLocalSurface::TaskStorage,
                reason,
            )]);
        }
        #[cfg(feature = "webhook-sql")]
        if probe.is_registered::<crate::seaorm::SeaOrmPlugin>() {
            match crate::seaorm::check_database_process_local(probe)? {
                Ok(false) => return Ok(Vec::new()),
                Ok(true) => {
                    return Ok(vec![ProcessLocalUse::new(
                        ProcessLocalSurface::TaskStorage,
                        "webhook uses SeaOrmPlugin backed by an in-memory SQLite database, which is process-local; point database.url at a shared database for multi-process safety, or set fabric.allow_process_local = [\"task_storage\"]",
                    )]);
                }
                Err(reason) => {
                    return Ok(vec![ProcessLocalUse::new(
                        ProcessLocalSurface::TaskStorage,
                        crate::seaorm::format_indeterminate_reason(
                            "webhook",
                            "task_storage",
                            &reason,
                        ),
                    )]);
                }
            }
        }
        let _ = probe;
        Ok(vec![ProcessLocalUse::new(
            ProcessLocalSurface::TaskStorage,
            "webhook uses an in-memory outbox store when SeaOrmPlugin is not registered; register SeaOrmPlugin with webhook-sql or pass a shared WebhookPlugin::with_store(...) for cluster safety, or set fabric.allow_process_local = [\"task_storage\"]",
        )])
    }

    fn check_type_config(_probe: &ProcessLocalProbe) -> PluginResult {
        Ok(())
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        self.validate_tables()
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.register_trace_contributor(Arc::new(super::trace::WebhookTraceContributor))?;
        ctx.register_trace_contributor(Arc::new(crate::outbox::trace::OutboxTraceContributor))?;
        self.validate_tables()?;
        if let Some(sink) = self.event_sink.clone() {
            ctx.provide(WebhookEventHook::new(sink))?;
        }
        let command = CommandProcess::is_active(&ctx.app_state());
        let store: Arc<dyn WebhookOutboxStore> = if let Some(custom) = self.custom_store.clone() {
            custom
        } else {
            #[cfg(feature = "webhook-sql")]
            {
                if let Some(db) = ctx.app_state().get::<sea_orm::DatabaseConnection>() {
                    // 只读命令进程严禁在 start() 中执行建表 DDL。
                    if !command {
                        super::SqlWebhookOutboxStore::migrate_with_tables(&db, &self.tables)
                            .await
                            .map_err(|err| {
                                PluginError::context("webhook outbox table migration", err)
                            })?;
                        super::SqlInboundDedupeStore::migrate_table(
                            &db,
                            &self.tables.inbound_dedupe,
                        )
                        .await
                        .map_err(|err| {
                            PluginError::context("webhook inbound dedupe table migration", err)
                        })?;
                    }
                    let sql_store = super::SqlWebhookOutboxStore::new((*db).clone())
                        .with_tables(self.tables.clone())
                        .map_err(|err| PluginError::config(err.to_string()))?;
                    let dedupe_store =
                        super::SqlInboundDedupeStore::with_tables((*db).clone(), &self.tables)
                            .map_err(|err| PluginError::config(err.to_string()))?;
                    ctx.provide(dedupe_store.clone())?;
                    if !command {
                        let stop = ctx.stop_token();
                        ctx.spawn_worker("webhook-inbound-dedupe-prune", async move {
                            loop {
                                tokio::select! {
                                    () = stop.cancelled() => return Ok(()),
                                    () = tokio::time::sleep(DEDUPE_PRUNE_INTERVAL) => {}
                                }
                                let now_ms = kxed_core::clock::now()
                                    .duration_since(std::time::UNIX_EPOCH)
                                    .map_or(0, kxed_utils::time::duration_ms_i64);
                                if let Err(error) = dedupe_store
                                    .prune_expired(now_ms, DEDUPE_PRUNE_BATCH_SIZE)
                                    .await
                                {
                                    tracing::warn!(%error, "webhook inbound dedupe expiry prune failed");
                                }
                            }
                        })?;
                    }
                    Arc::new(sql_store)
                } else {
                    Arc::new(MemoryWebhookOutboxStore::new())
                }
            }
            #[cfg(not(feature = "webhook-sql"))]
            {
                let _ = command;
                Arc::new(MemoryWebhookOutboxStore::new())
            }
        };
        ctx.provide::<Arc<dyn WebhookOutboxStore>>(store)?;
        Ok(())
    }
}
