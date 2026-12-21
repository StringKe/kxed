//! `SqlIdentityStore` 单元测试与 TiDB 真机审计套件。

#[cfg(feature = "seaorm-sqlite")]
mod sqlite;
#[cfg(feature = "seaorm-sqlite")]
mod tenancy;
#[cfg(feature = "seaorm-mysql")]
mod tidb;

#[cfg(feature = "seaorm-sqlite")]
pub(super) fn ts(secs: i64) -> crate::identity::compat::UtcTimestamp {
    crate::identity::compat::UtcTimestamp::from_unix_micros(secs * 1_000_000 + 123_456)
}
