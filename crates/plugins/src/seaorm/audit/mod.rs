//! 业务实体的审计列：`#[audit]` 注入字段，本模块负责盖章、软删除、可见性过滤、建表列与启动检查。

mod batch;
pub(crate) mod history;
mod pipeline;
#[cfg(test)]
mod pipeline_tests;
mod pipeline_types;
mod registry;
mod schema;
#[cfg(test)]
mod schema_tests;
mod stamp;
mod time;

pub use batch::{
    find_deleted, find_visible, force_delete, insert_many_stamped, prune_deleted, restore,
    soft_delete, update_many_recorded, update_many_stamped,
};
pub use history::{
    AuditLogActor, AuditLogCursor, AuditLogEntry, AuditLogOrder, AuditLogQuery, AuditLogStore,
    AuditPayloadFilter, AuditStoreFuture, AuditTables, AuditTablesError, DEFAULT_AUDIT_LOG_TABLE,
    SqlAuditLogStore, history, history_in, history_in_with, history_with, record, record_with,
    record_with_subject, record_with_subject_to, records, records_with,
};
#[cfg(feature = "seaorm-migration")]
#[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
pub use history::{
    append_only_migrations, append_only_migrations_with, history_migrations,
    history_migrations_with,
};
pub use kxed_core::audit::*;
pub use pipeline::AuditPipeline;
pub use pipeline_types::{
    AuditPipelineConfig, AuditPipelineError, AuditRecord, DEFAULT_AUDIT_PIPELINE_BATCH_SIZE,
    DEFAULT_AUDIT_PIPELINE_CAPACITY, DEFAULT_AUDIT_PIPELINE_FLUSH_INTERVAL,
};
pub(crate) use registry::check_entities;
pub use schema::{
    AuditSchemaOptions, add_columns, columns, columns_with_comments,
    columns_with_comments_and_options, columns_with_default_comments,
    columns_with_default_comments_and_options, columns_with_options, default_audit_column_comment,
};
pub use sea_orm::prelude::{DateTimeUtc, Uuid};
pub use stamp::{before_delete, before_save, now};
pub use time::{
    format_rfc3339_utc, from_system_time, from_unix_micros, from_unix_secs, parse_rfc3339,
    parse_rfc3339_lenient, to_system_time, to_unix_micros, to_unix_secs, truncate_micros,
};

use sea_orm::EntityTrait;

/// 实体 `*_by_id` 列的类型族，决定写库时 actor 按哪种 `ActorIdKind` 转换。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditIdType {
    BigInt,
    Uuid,
    Text,
}

impl AuditIdType {
    /// 字符串 id 按列宽上限 255 转换；`audit.actor_id_length` 只约束框架内部表。
    pub const fn actor_id_kind(self) -> ActorIdKind {
        match self {
            Self::BigInt => ActorIdKind::BigInt,
            Self::Uuid => ActorIdKind::Uuid,
            Self::Text => ActorIdKind::Varchar(255),
        }
    }

    pub const fn matches(self, kind: ActorIdKind) -> bool {
        matches!(
            (self, kind),
            (Self::BigInt, ActorIdKind::BigInt)
                | (Self::Uuid, ActorIdKind::Uuid)
                | (Self::Text, ActorIdKind::Varchar(_))
        )
    }
}

/// 九个审计列在实体 `Column` 枚举里的对应项。
#[derive(Clone, Copy, Debug)]
pub struct AuditColumns<C> {
    pub created_at: C,
    pub created_by_id: C,
    pub created_by_type: C,
    pub updated_at: C,
    pub updated_by_id: C,
    pub updated_by_type: C,
    pub deleted_at: C,
    pub deleted_by_id: C,
    pub deleted_by_type: C,
}

impl<C: Copy> AuditColumns<C> {
    fn created(&self) -> [C; 3] {
        [self.created_at, self.created_by_id, self.created_by_type]
    }

    fn updated(&self) -> [C; 3] {
        [self.updated_at, self.updated_by_id, self.updated_by_type]
    }

    fn deleted(&self) -> [C; 3] {
        [self.deleted_at, self.deleted_by_id, self.deleted_by_type]
    }
}

/// 由 `#[audit]` 实现；本模块的写入、软删除与查询函数只接受审计实体。
pub trait Audited: EntityTrait {
    const ID: AuditIdType;
    const COLUMNS: AuditColumns<Self::Column>;
    /// `#[audit(history)]`：update 与删除写入 `kxed_audit_log` 审计日志。
    const HISTORY: bool = false;
    /// `#[audit(redact)]` 标记的列，变更记录中仅登记列名。
    const REDACTED: &'static [Self::Column] = &[];
    /// 字段类型是 `Encrypted<T>` 或 `Option<Encrypted<T>>` 的列（含经类型别名声明的），变更记录中仅登记列名。
    #[doc(hidden)]
    fn is_encrypted(_column: Self::Column) -> bool {
        false
    }
    /// 同时写了 `#[tenant]` 时的租户列，审计日志据此登记所属租户。
    #[doc(hidden)]
    const TENANT_COLUMN: Option<Self::Column> = None;
}

#[doc(hidden)]
pub struct AuditedEntity {
    pub table: &'static str,
    pub id: AuditIdType,
}

inventory::collect!(AuditedEntity);

#[doc(hidden)]
pub mod __private {
    pub use super::history::{
        EncryptedProbe, IsEncrypted, KIND_AUTH, KIND_ENTITY, KIND_RECORD, LogLine, NotEncrypted,
        Recorded, TenantRecorded, recorded_save, save_recorded, update_recorded, write_log,
    };
    pub use crate::seaorm::AsConnection;
    pub use inventory;
    pub use sea_orm;
    pub use sea_orm::prelude::async_trait;
}
