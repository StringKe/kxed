#[cfg(feature = "domain-events-sql")]
use kxed_core::database::derived_index_name;
use kxed_core::database::{TableNameError, prefixed_table_name, validate_distinct_table_names};
use kxed_core::plugin::{PluginError, PluginResult, ProcessLocalProbe};

/// 默认事务 Outbox 表名。
pub const DOMAIN_OUTBOX_TABLE: &str = "kxed_domain_outbox";
/// 默认消费端幂等 Inbox 表名。
pub const DOMAIN_INBOX_TABLE: &str = "kxed_domain_inbox";
/// 默认消费端乱序版本裁决水位表名。
pub const DOMAIN_WATERMARK_TABLE: &str = "kxed_domain_watermark";

/// SQL 领域事件存储使用的三张物理表名，默认 `kxed_domain_outbox`、`kxed_domain_inbox` 与 `kxed_domain_watermark`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DomainEventTables {
    /// 事务 Outbox 表名。
    pub outbox: String,
    /// 消费端幂等 Inbox 表名。
    pub inbox: String,
    /// 消费端版本裁决水位表名。
    pub watermark: String,
}

impl Default for DomainEventTables {
    fn default() -> Self {
        Self {
            outbox: DOMAIN_OUTBOX_TABLE.to_owned(),
            inbox: DOMAIN_INBOX_TABLE.to_owned(),
            watermark: DOMAIN_WATERMARK_TABLE.to_owned(),
        }
    }
}

impl DomainEventTables {
    /// 逐表指定表名并校验合法性与互异性。
    pub fn new(
        outbox: impl Into<String>,
        inbox: impl Into<String>,
        watermark: impl Into<String>,
    ) -> Result<Self, TableNameError> {
        let tables = Self {
            outbox: outbox.into(),
            inbox: inbox.into(),
            watermark: watermark.into(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 按统一前缀生成表名：`<prefix>_domain_outbox`、`<prefix>_domain_inbox` 与 `<prefix>_domain_watermark`（若前缀已带 `_` 则不重复添加）。
    pub fn with_prefix(prefix: &str) -> Result<Self, TableNameError> {
        let outbox = prefixed_table_name(prefix, "domain_outbox")?;
        let inbox = prefixed_table_name(prefix, "domain_inbox")?;
        let watermark = prefixed_table_name(prefix, "domain_watermark")?;
        Self::new(outbox, inbox, watermark)
    }

    /// 校验全部表名均符合 SQL 标识符规范且互不重复。
    pub fn validate(&self) -> Result<(), TableNameError> {
        validate_distinct_table_names(&[
            self.outbox.as_str(),
            self.inbox.as_str(),
            self.watermark.as_str(),
        ])
    }

    #[cfg(feature = "domain-events-sql")]
    pub(crate) fn outbox_replay_index(&self) -> String {
        if self.outbox == DOMAIN_OUTBOX_TABLE {
            "kxed_domain_outbox_replay".to_owned()
        } else {
            derived_index_name(&self.outbox, "replay")
        }
    }

    #[cfg(feature = "domain-events-sql")]
    pub(crate) fn outbox_history_index(&self) -> String {
        if self.outbox == DOMAIN_OUTBOX_TABLE {
            "kxed_domain_outbox_history".to_owned()
        } else {
            derived_index_name(&self.outbox, "history")
        }
    }

    #[cfg(feature = "domain-events-sql")]
    pub(crate) fn outbox_partition_index(&self) -> String {
        if self.outbox == DOMAIN_OUTBOX_TABLE {
            "kxed_domain_outbox_partition".to_owned()
        } else {
            derived_index_name(&self.outbox, "partition")
        }
    }

    #[cfg(feature = "domain-events-sql")]
    pub(crate) fn outbox_indexes(&self) -> [(String, &'static str); 5] {
        let claim = if self.outbox == DOMAIN_OUTBOX_TABLE {
            "kxed_domain_outbox_claim".to_owned()
        } else {
            derived_index_name(&self.outbox, "claim")
        };
        let owner = if self.outbox == DOMAIN_OUTBOX_TABLE {
            "kxed_domain_outbox_owner".to_owned()
        } else {
            derived_index_name(&self.outbox, "owner")
        };
        [
            (claim, "status, next_attempt_at_ms, lease_until_ms, id"),
            (owner, "lease_owner"),
            (
                self.outbox_replay_index(),
                "status, event_name, occurred_at_ms, id",
            ),
            (
                self.outbox_history_index(),
                "event_name, occurred_at_ms, id",
            ),
            (self.outbox_partition_index(), "status, partition_key, id"),
        ]
    }

    #[cfg(feature = "domain-events-sql")]
    pub(crate) fn inbox_indexes(&self) -> [(String, &'static str); 1] {
        if self.inbox == DOMAIN_INBOX_TABLE {
            [(
                "kxed_domain_inbox_processed_idx".to_owned(),
                "consumer_group, processed_at_ms",
            )]
        } else {
            [(
                derived_index_name(&self.inbox, "processed_idx"),
                "consumer_group, processed_at_ms",
            )]
        }
    }

    #[cfg(feature = "domain-events-sql")]
    pub(crate) fn outbox_event_id_unique(&self) -> String {
        if self.outbox == DOMAIN_OUTBOX_TABLE {
            "kxed_domain_outbox_event_id_uq".to_owned()
        } else {
            derived_index_name(&self.outbox, "event_id_uq")
        }
    }

    #[cfg(feature = "domain-events-sql")]
    pub(crate) fn inbox_dedup_unique(&self) -> String {
        if self.inbox == DOMAIN_INBOX_TABLE {
            "kxed_domain_inbox_dedup_uq".to_owned()
        } else {
            derived_index_name(&self.inbox, "dedup_uq")
        }
    }
}

/// `DomainEventsPlugin` 表名覆写状态：按「逐表指定 > 插件显式前缀 > `AppStorageDefaults` > 组件默认」解析。
#[derive(Default)]
pub(crate) struct DomainEventTableOverride {
    prefix: Option<String>,
    explicit: Option<Result<DomainEventTables, TableNameError>>,
}

impl DomainEventTableOverride {
    pub(crate) fn set_prefix(&mut self, prefix: &str) {
        self.prefix = Some(prefix.to_owned());
    }

    pub(crate) fn set_tables(&mut self, tables: DomainEventTables) {
        self.explicit = Some(tables.validate().map(|()| tables));
    }

    pub(crate) fn resolve(&self, probe: &ProcessLocalProbe) -> PluginResult<DomainEventTables> {
        let map_err = |error: TableNameError| PluginError::config(error.to_string());
        if let Some(explicit) = &self.explicit {
            return explicit.clone().map_err(map_err);
        }
        if let Some(prefix) = &self.prefix {
            return DomainEventTables::with_prefix(prefix).map_err(map_err);
        }
        if let Some(default_prefix) = probe.storage_defaults().table_prefix() {
            return DomainEventTables::with_prefix(default_prefix).map_err(map_err);
        }
        Ok(DomainEventTables::default())
    }

    #[cfg(feature = "domain-events-sql")]
    pub(crate) fn resolve_for_build(
        &self,
        probe: &ProcessLocalProbe,
        resolved: &std::sync::Mutex<Option<DomainEventTables>>,
    ) -> PluginResult {
        let tables = self.resolve(probe)?;
        *resolved.lock().unwrap_or_else(|e| e.into_inner()) = Some(tables);
        Ok(())
    }

    #[cfg(feature = "domain-events-sql")]
    pub(crate) fn publish_migrations(
        &self,
        resolved: std::sync::Arc<std::sync::Mutex<Option<DomainEventTables>>>,
        declaration: &mut kxed_core::plugin::PluginDeclaration,
    ) {
        let fallback = self
            .explicit
            .as_ref()
            .and_then(|res| res.as_ref().ok().cloned())
            .or_else(|| {
                self.prefix
                    .as_deref()
                    .and_then(|p| DomainEventTables::with_prefix(p).ok())
            })
            .unwrap_or_default();
        declaration.publish(crate::seaorm::PluginMigrations::new(
            "domain_events",
            crate::seaorm::PRIORITY_PLUGIN,
            move || {
                let tables = resolved
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone()
                    .unwrap_or_else(|| fallback.clone());
                crate::domain_events::store::domain_events_migrations_with_tables(tables)
            },
        ));
    }
}
