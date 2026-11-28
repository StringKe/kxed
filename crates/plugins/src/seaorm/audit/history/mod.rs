//! `#[audit(history)]` 审计日志与变更记录：update 与删除在同一事务内锁读修改前记录、执行语句并写入 `kxed_audit_log`，`audit::history` 与 `audit::history_in` 按时间倒序读取；`audit::record` 在同表写入业务审计记录。

#[cfg(any(feature = "seaorm-migration", test))]
pub(crate) mod append_only;
mod atomic;
mod diff;
mod encrypted;
#[cfg(feature = "seaorm-migration")]
mod migration;
mod read;
mod record;
pub(crate) mod row;
#[cfg(any(feature = "seaorm-migration", test))]
pub(crate) mod table;
mod write;

pub(crate) use atomic::{finish, recorded};
pub use atomic::{save_recorded, update_recorded};
pub use encrypted::{EncryptedProbe, IsEncrypted, NotEncrypted};
#[cfg(feature = "seaorm-migration")]
pub use migration::{append_only_migrations, history_migrations};
pub use read::{history, history_in, AuditLogEntry, Recorded, TenantRecorded};
pub use record::{record, records, KIND_RECORD};
pub(crate) use write::{affected, record_changes, record_rows};
pub use write::{recorded_save, write_log, LogLine};

/// `kind` 列的取值：实体变更与认证事件写同一张表。
pub const KIND_ENTITY: &str = "entity";
pub const KIND_AUTH: &str = "auth";
