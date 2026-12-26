//! 设置与特性开关的表名配置、严格标识符校验与单条合并建表迁移。

use crate::seaorm::sea_orm::{ConnectionTrait, DbErr};
use crate::seaorm::sea_orm_migration::async_trait::async_trait;
use crate::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};
use crate::settings::flags::store::{create_features_statement, create_write_lock_statements};
use crate::settings::groups::store::create_settings_statement;
use kxed_core::database::{
    TableNameError, derived_index_name, prefixed_table_name, validate_distinct_table_names,
    validate_table_name,
};
use std::fmt;

/// 默认设置表名。
pub const DEFAULT_SETTINGS_TABLE: &str = "kxed_settings";
/// 默认特性开关覆盖表名。
pub const DEFAULT_FEATURES_TABLE: &str = "kxed_features";
/// 默认特性开关跨进程写入锁表名。
pub const DEFAULT_FEATURES_WRITE_LOCK_TABLE: &str = "kxed_features_write_lock";

/// [`SettingsTables`] 校验错误。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingsTablesError {
    EmptyPrefix,
    InvalidIdentifier { field: &'static str, value: String },
    DuplicateTableName { name: String },
}

impl fmt::Display for SettingsTablesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyPrefix => f.write_str("settings table prefix must not be empty"),
            Self::InvalidIdentifier { field, value } => write!(
                f,
                "invalid SQL table identifier for `{field}`: {value:?} (must match ^[a-zA-Z_][a-zA-Z0-9_]{{0,62}}$)"
            ),
            Self::DuplicateTableName { name } => write!(
                f,
                "duplicate settings table name: {name:?} (all 3 tables must be distinct)"
            ),
        }
    }
}

impl std::error::Error for SettingsTablesError {}

impl From<SettingsTablesError> for DbErr {
    fn from(error: SettingsTablesError) -> Self {
        DbErr::Custom(error.to_string())
    }
}

/// 设置组与特性开关使用的 3 张表名配置；[`Default`] 为 `kxed_settings`、`kxed_features`、`kxed_features_write_lock`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsTables {
    pub settings: String,
    pub features: String,
    pub features_write_lock: String,
}

impl Default for SettingsTables {
    fn default() -> Self {
        Self {
            settings: DEFAULT_SETTINGS_TABLE.to_owned(),
            features: DEFAULT_FEATURES_TABLE.to_owned(),
            features_write_lock: DEFAULT_FEATURES_WRITE_LOCK_TABLE.to_owned(),
        }
    }
}

impl SettingsTables {
    /// 显式指定 3 张表名；严格校验均符合 `^[a-zA-Z_][a-zA-Z0-9_]{0,62}$` 且互不重复。
    pub fn new(
        settings: impl Into<String>,
        features: impl Into<String>,
        features_write_lock: impl Into<String>,
    ) -> Result<Self, SettingsTablesError> {
        let tables = Self {
            settings: settings.into(),
            features: features.into(),
            features_write_lock: features_write_lock.into(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 按统一前缀生成 3 张表名（如 `"app"` 或 `"app_"` -> `app_settings` / `app_features` / `app_features_write_lock`）。
    pub fn with_prefix(prefix: &str) -> Result<Self, SettingsTablesError> {
        let map = |field: &'static str, suffix: &str| {
            prefixed_table_name(prefix, suffix).map_err(|err| match err {
                TableNameError::Empty => SettingsTablesError::EmptyPrefix,
                _ => SettingsTablesError::InvalidIdentifier {
                    field,
                    value: format!("{prefix}_{suffix}"),
                },
            })
        };
        Self::new(
            map("settings", "settings")?,
            map("features", "features")?,
            map("features_write_lock", "features_write_lock")?,
        )
    }

    /// 校验 3 张表名均合法且互不重复（复用 `kxed_core::database` 校验规则）。
    pub fn validate(&self) -> Result<(), SettingsTablesError> {
        let entries = [
            ("settings", self.settings.as_str()),
            ("features", self.features.as_str()),
            ("features_write_lock", self.features_write_lock.as_str()),
        ];
        for (field, value) in entries {
            if validate_table_name(value).is_err() {
                return Err(SettingsTablesError::InvalidIdentifier {
                    field,
                    value: value.to_owned(),
                });
            }
        }
        if let Err(TableNameError::Duplicate { name }) = validate_distinct_table_names(&[
            self.settings.as_str(),
            self.features.as_str(),
            self.features_write_lock.as_str(),
        ]) {
            return Err(SettingsTablesError::DuplicateTableName { name });
        }
        Ok(())
    }

    /// 生成不超过 63 字节的合法 SQL 索引名（`idx_{table}_{suffix}`）。
    pub fn derived_index_name(table: &str, suffix: &str) -> String {
        derived_index_name(table, suffix)
    }
}

/// 单条合并建表迁移：一次建立设置表、特性开关覆盖表与跨进程写入锁表（含锁行初始化）。
pub(crate) struct SettingsSchemaMigration {
    tables: SettingsTables,
    name: String,
}

impl SettingsSchemaMigration {
    pub(crate) fn new(tables: SettingsTables) -> Self {
        let name = if tables == SettingsTables::default() {
            "m20261023_000001_kxed_settings".to_owned()
        } else {
            format!("m20261023_000001_{}", tables.settings)
        };
        Self { tables, name }
    }
}

impl MigrationName for SettingsSchemaMigration {
    fn name(&self) -> &str {
        &self.name
    }
}

#[async_trait]
impl MigrationTrait for SettingsSchemaMigration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables.validate()?;
        let db = manager.get_connection();
        let dialect = crate::seaorm::dialect(db).await?;
        db.execute_unprepared(&create_settings_statement(dialect, &self.tables.settings))
            .await?;
        db.execute_unprepared(&create_features_statement(dialect, &self.tables.features))
            .await?;
        for stmt in create_write_lock_statements(dialect, &self.tables.features_write_lock) {
            db.execute_unprepared(&stmt).await?;
        }
        crate::settings::comments::ensure_comments(db, dialect, &self.tables).await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        self.tables.validate()?;
        let db = manager.get_connection();
        for table in [
            &self.tables.features_write_lock,
            &self.tables.features,
            &self.tables.settings,
        ] {
            db.execute_unprepared(&format!("DROP TABLE IF EXISTS {table}"))
                .await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_and_prefix_tables_validate() {
        let default = SettingsTables::default();
        assert_eq!(default.settings, "kxed_settings");
        assert_eq!(default.features, "kxed_features");
        assert_eq!(default.features_write_lock, "kxed_features_write_lock");
        assert!(default.validate().is_ok());

        let prefixed = SettingsTables::with_prefix("acme").unwrap();
        assert_eq!(prefixed.settings, "acme_settings");
        assert_eq!(prefixed.features, "acme_features");
        assert_eq!(prefixed.features_write_lock, "acme_features_write_lock");

        let trailing = SettingsTables::with_prefix("acme_").unwrap();
        assert_eq!(trailing, prefixed);

        assert_eq!(
            SettingsTables::with_prefix(""),
            Err(SettingsTablesError::EmptyPrefix)
        );
        assert!(matches!(
            SettingsTables::new("dup", "dup", "lock"),
            Err(SettingsTablesError::DuplicateTableName { .. })
        ));
        assert!(matches!(
            SettingsTables::new("bad-name", "ok_a", "ok_b"),
            Err(SettingsTablesError::InvalidIdentifier { .. })
        ));
    }

    #[test]
    fn derived_index_name_stays_within_63_bytes() {
        let long = "x".repeat(60);
        let idx = SettingsTables::derived_index_name(&long, "updated_at");
        assert!(
            idx.len() <= kxed_core::database::MAX_TABLE_NAME_LEN,
            "{idx}"
        );
        assert!(validate_table_name(&idx).is_ok(), "{idx}");
        assert!(matches!(
            SettingsTables::new("Dup", "dup", "lock"),
            Err(SettingsTablesError::DuplicateTableName { .. })
        ));
    }
}
