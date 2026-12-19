//! `#[audit(history)]` 审计日志与变更记录：update 与删除在同一事务内锁读修改前记录、执行语句并写入审计日志表，`audit::history` 与 `audit::history_in` 按时间倒序读取；`audit::record` 在同表写入业务审计记录。

#[cfg(any(feature = "seaorm-migration", test))]
pub(crate) mod append_only;
mod atomic;
mod comments;
mod diff;
mod encrypted;
#[cfg(feature = "seaorm-migration")]
mod migration;
mod payload_filter;
mod read;
mod record;
pub(crate) mod row;
mod search;
#[cfg(all(test, feature = "seaorm-sqlite"))]
mod search_tests;
mod store;
pub(crate) mod table;
mod tables;
mod write;

pub(crate) use atomic::{finish, recorded};
pub use atomic::{save_recorded, update_recorded};
pub use encrypted::{EncryptedProbe, IsEncrypted, NotEncrypted};
#[cfg(feature = "seaorm-migration")]
#[allow(unused_imports)]
pub use migration::{
    append_only_migrations, append_only_migrations_with, history_migrations,
    history_migrations_with,
};
#[allow(unused_imports)]
pub use read::{
    find_by_id_on, history, history_in, history_in_with, history_with, query_on, AuditLogActor,
    AuditLogCursor, AuditLogEntry, AuditLogOrder, AuditLogQuery, AuditPayloadFilter, Recorded,
    TenantRecorded,
};
#[allow(unused_imports)]
pub use record::{
    record, record_with, record_with_subject, record_with_subject_to, records, records_with,
    KIND_RECORD,
};
#[allow(unused_imports)]
pub use store::{AuditLogStore, AuditStoreFuture, SqlAuditLogStore};
#[allow(unused_imports)]
pub use tables::{
    is_valid_sql_identifier, AuditTables, AuditTablesError, DEFAULT_AUDIT_LOG_TABLE,
    MAX_SQL_IDENTIFIER_LEN,
};
pub(crate) use write::{affected, record_changes, record_rows};
#[allow(unused_imports)]
pub use write::{probe_table, recorded_save, write_log, write_log_to, write_logs_to, LogLine};

/// `kind` 列的取值：实体变更与认证事件写同一张表。
pub const KIND_ENTITY: &str = "entity";
pub const KIND_AUTH: &str = "auth";
