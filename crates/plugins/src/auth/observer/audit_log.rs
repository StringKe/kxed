//! `AuthPlugin::with_audit_log()` 内置观察者：将认证事件经 [`AuditLogStore`] 写入与 `#[audit(history)]` 共用的审计日志表（`kind = "auth"`，`subject` 列为 guard 名，`subject_id` 为账户标识）。

use super::{AuthEvent, AuthObserver};
use crate::seaorm::audit::history::{
    AuditLogStore, AuditTables, LogLine, SqlAuditLogStore, KIND_AUTH,
};
use kxed_core::plugin::PluginError;
use kxed_core::AppErr;
use sea_orm::DatabaseConnection;
use serde_json::json;
use std::sync::Arc;

pub(crate) struct AuditLog {
    store: Arc<dyn AuditLogStore>,
}

impl AuditLog {
    /// 启动时探测默认审计日志表已由应用的 `audit::history_migrations()` 创建完成。
    pub(crate) async fn checked(database: DatabaseConnection) -> Result<Self, PluginError> {
        Self::checked_with_tables(database, AuditTables::default()).await
    }

    /// 启动时探测指定 [`AuditTables`] 已创建完成。
    pub(crate) async fn checked_with_tables(
        database: DatabaseConnection,
        tables: AuditTables,
    ) -> Result<Self, PluginError> {
        let table_name = tables.audit_log.clone();
        let store: Arc<dyn AuditLogStore> = Arc::new(SqlAuditLogStore::new(database, tables));
        store.probe().await.map_err(|_| {
            PluginError::config(format!(
                "AuthPlugin::with_audit_log needs the {table_name} table: put audit::history_migrations() first in the application Migrator"
            ))
        })?;
        Ok(Self { store })
    }

    /// 使用已校验或自定义 [`AuditLogStore`] 构造认证审计观察者。
    #[allow(dead_code)]
    pub(crate) fn with_store(store: Arc<dyn AuditLogStore>) -> Self {
        Self { store }
    }
}

impl AuthObserver for AuditLog {
    async fn observe(&self, event: &AuthEvent) -> Result<(), AppErr> {
        let (tenant, changes) = match event {
            AuthEvent::LoggedIn {
                tenant, remember, ..
            } => (tenant.as_deref(), json!({ "remember": remember })),
            AuthEvent::TokenIssued { tenant, device, .. } => {
                (tenant.as_deref(), json!({ "device": device }))
            }
            AuthEvent::Revoked { revoked, .. } => (None, json!({ "revoked": revoked })),
            _ => (None, json!({})),
        };
        let line = LogLine {
            kind: KIND_AUTH,
            subject: event.guard().as_str(),
            subject_id: event.subject().unwrap_or_default(),
            tenant_id: tenant.unwrap_or_default(),
            action: event.action(),
            changes,
            actor: event.actor(),
        };
        self.store.write(line).await?;
        Ok(())
    }
}
