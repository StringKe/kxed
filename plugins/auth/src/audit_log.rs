//! `AuthPlugin::with_audit_log()` 的观察者：认证事件写进 `#[audit(history)]` 同一张 `kxed_audit_log`，`kind = "auth"`，
//! subject 列是 guard 名，subject_id 是账户 id（用户名不存在的失败与限流为空串），actor 是事件里的操作者。

use crate::{AuthEvent, AuthObserver};
use kxed_core::plugin::PluginError;
use kxed_core::AppErr;
use kxed_plugin_seaorm::audit::__private::{write_log, LogLine, KIND_AUTH};
use sea_orm::{ConnectionTrait, DatabaseConnection};
use serde_json::json;

pub(crate) struct AuditLog(DatabaseConnection);

impl AuditLog {
    /// 表由应用 Migrator 里的 `audit::history_migrations()` 建，SeaOrmPlugin 先于 auth 启动并已迁移完。
    pub(crate) async fn checked(database: DatabaseConnection) -> Result<Self, PluginError> {
        let probe = database.execute_unprepared("SELECT 1 FROM kxed_audit_log WHERE 1 = 0");
        probe.await.map_err(|_| {
            PluginError::config("AuthPlugin::with_audit_log needs the kxed_audit_log table: put audit::history_migrations() first in the application Migrator")
        })?;
        Ok(Self(database))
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
        write_log(&self.0, line).await?;
        Ok(())
    }
}
