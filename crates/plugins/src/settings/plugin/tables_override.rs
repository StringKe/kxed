//! `SettingsPlugin` 表名与审计表名覆写与迁移发布逻辑。

use crate::seaorm::audit::history::{AuditTables, AuditTablesError};
use crate::settings::tables::{SettingsTables, SettingsTablesError};
use kxed_core::plugin::{AppState, PluginError, PluginResult, ProcessLocalProbe};
#[cfg(feature = "seaorm-migration")]
use std::sync::{Arc, Mutex};

/// `SettingsPlugin` 表名与审计表名覆写状态，统一按「逐表指定 > 插件显式前缀 > 全局默认值 > 组件默认」解析。
#[derive(Default)]
pub(crate) struct SettingsTableOverride {
    prefix: Option<String>,
    explicit: Option<Result<SettingsTables, SettingsTablesError>>,
    audit_prefix: Option<String>,
    explicit_audit: Option<Result<AuditTables, AuditTablesError>>,
}

impl SettingsTableOverride {
    pub(crate) fn set_prefix(&mut self, prefix: &str) {
        self.prefix = Some(prefix.to_owned());
    }

    pub(crate) fn set_tables(&mut self, tables: SettingsTables) {
        self.explicit = Some(tables.validate().map(|()| tables));
    }

    pub(crate) fn set_audit_prefix(&mut self, prefix: &str) {
        self.audit_prefix = Some(prefix.to_owned());
    }

    pub(crate) fn set_audit_tables(&mut self, tables: AuditTables) {
        self.explicit_audit = Some(tables.validate().map(|()| tables));
    }

    pub(crate) fn preview_tables(&self) -> SettingsTables {
        self.explicit
            .as_ref()
            .and_then(|res| res.as_ref().ok().cloned())
            .or_else(|| {
                self.prefix
                    .as_deref()
                    .and_then(|p| SettingsTables::with_prefix(p).ok())
            })
            .unwrap_or_default()
    }

    pub(crate) fn resolve_tables(&self, probe: &ProcessLocalProbe) -> PluginResult<SettingsTables> {
        if let Some(explicit) = &self.explicit {
            return explicit.clone().map_err(PluginError::config);
        }
        if let Some(prefix) = &self.prefix {
            return SettingsTables::with_prefix(prefix).map_err(PluginError::config);
        }
        if let Some(default_prefix) = probe.storage_defaults().table_prefix() {
            return SettingsTables::with_prefix(default_prefix).map_err(PluginError::config);
        }
        Ok(SettingsTables::default())
    }

    pub(crate) fn resolve_audit_tables(
        &self,
        probe: &ProcessLocalProbe,
        state: Option<&AppState>,
    ) -> PluginResult<AuditTables> {
        if let Some(explicit) = &self.explicit_audit {
            return explicit.clone().map_err(PluginError::config);
        }
        if let Some(prefix) = &self.audit_prefix {
            return AuditTables::with_prefix(prefix).map_err(PluginError::config);
        }
        if let Some(from_state) = state.and_then(|s| s.get::<AuditTables>()) {
            from_state.validate().map_err(PluginError::config)?;
            return Ok((*from_state).clone());
        }
        if let Some(default_prefix) = probe.storage_defaults().audit_table_prefix() {
            return AuditTables::with_prefix(default_prefix).map_err(PluginError::config);
        }
        Ok(AuditTables::default())
    }

    #[cfg(feature = "seaorm-migration")]
    pub(crate) fn publish_migrations(
        &self,
        uses_sql: bool,
        audit_log: bool,
        resolved_tables: Arc<Mutex<Option<SettingsTables>>>,
        resolved_audit: Arc<Mutex<Option<AuditTables>>>,
        dependencies: &mut kxed_core::plugin::PluginDeclaration,
    ) {
        if uses_sql {
            let fallback = self.preview_tables();
            dependencies.publish(crate::seaorm::PluginMigrations::new(
                "settings",
                crate::seaorm::PRIORITY_PLUGIN,
                move || {
                    let tables = resolved_tables
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone()
                        .unwrap_or_else(|| fallback.clone());
                    crate::settings::SettingsPlugin::migrations_with(tables)
                },
            ));
        }
        if audit_log {
            dependencies.publish(crate::seaorm::PluginMigrations::new(
                "settings",
                crate::seaorm::PRIORITY_AUDIT,
                move || {
                    let audit_tables = resolved_audit
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone()
                        .unwrap_or_default();
                    crate::seaorm::audit::history::history_migrations_with(audit_tables)
                },
            ));
        }
    }

    #[cfg(feature = "seaorm-migration")]
    pub(crate) fn resolve_for_build(
        &self,
        uses_sql: bool,
        audit_log: bool,
        probe: &ProcessLocalProbe,
        state: &AppState,
        resolved_tables: &Mutex<Option<SettingsTables>>,
        resolved_audit: &Mutex<Option<AuditTables>>,
    ) -> PluginResult {
        if uses_sql {
            let tables = self.resolve_tables(probe)?;
            *resolved_tables.lock().unwrap_or_else(|e| e.into_inner()) = Some(tables);
        }
        if audit_log {
            let audit_tables = self.resolve_audit_tables(probe, Some(state))?;
            *resolved_audit.lock().unwrap_or_else(|e| e.into_inner()) = Some(audit_tables);
        }
        Ok(())
    }
}
