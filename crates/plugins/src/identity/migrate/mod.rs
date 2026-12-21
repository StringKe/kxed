//! 存量旧表无损迁移器：支持旧 Fly 5 表拆迁、`kxed_oauth_identities` 与 `kxed_auth_passkeys` 幂等导入。

mod catalog;
pub mod legacy_fly;
mod legacy_fly_copy;
mod legacy_fly_ddl;
mod legacy_fly_read;
pub mod legacy_oauth;
pub mod legacy_passkey;

#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tests;

pub use legacy_fly::{
    detect_legacy_fly, migrate_legacy_fly, LegacyFlyMigrateOptions, LegacyFlyProbe,
    LegacyFlyReport, LegacyFlyTables,
};
pub use legacy_oauth::{migrate_legacy_oauth_identities, LegacyOAuthMigrateReport};
pub use legacy_passkey::{migrate_legacy_passkeys, LegacyPasskeyMigrateReport};
