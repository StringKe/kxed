//! `#[audit(history)]` 的变更历史：update 与删除在同一个事务里读旧行、执行语句并写 `kxed_audit_log`，
//! `audit::history` 与 `audit::history_in` 按时间倒序读回。

mod atomic;
mod diff;
mod encrypted;
#[cfg(feature = "migration")]
mod migration;
mod read;
pub(crate) mod row;
#[cfg(any(feature = "migration", test))]
pub(crate) mod table;
mod write;

pub(crate) use atomic::{finish, recorded};
pub use atomic::{save_recorded, update_recorded};
pub use encrypted::{EncryptedProbe, IsEncrypted, NotEncrypted};
#[cfg(feature = "migration")]
pub use migration::history_migrations;
pub use read::{history, history_in, AuditLogEntry, Recorded, TenantRecorded};
pub(crate) use write::{affected, record_rows};
pub use write::{recorded_save, write_log, LogLine};

/// `kind` 列的取值：实体变更与认证事件写同一张表。
pub const KIND_ENTITY: &str = "entity";
pub const KIND_AUTH: &str = "auth";
