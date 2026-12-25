//! `i18n::db` 表名配置与 SQL 标识符校验。

use super::schema::TRANSLATIONS_TABLE;
pub use crate::sql_identifier::{MAX_SQL_IDENTIFIER_LEN, is_valid_sql_identifier};
use kxed_i18n::I18nError;

/// 默认动态翻译表名后缀。
pub const TRANSLATIONS_TABLE_SUFFIX: &str = "translations";

/// 生成不超过 63 字节的合法 SQL 索引名：`idx_{table}_{suffix}`，超长时截断表名并附 8 位 FNV-1a 哈希防冲突。
#[allow(dead_code)]
pub(crate) fn bounded_index_name(table: &str, suffix: &str) -> String {
    let full = format!("idx_{table}_{suffix}");
    if full.len() <= MAX_SQL_IDENTIFIER_LEN {
        return full;
    }
    let tag = crate::sql_identifier::fnv1a_hex8(full.as_bytes());
    let overhead = "idx_".len() + 1 + tag.len() + 1 + suffix.len();
    let keep = MAX_SQL_IDENTIFIER_LEN.saturating_sub(overhead);
    format!("idx_{}_{}_{}", &table[..keep.min(table.len())], tag, suffix)
}

/// `SqlTranslationStore` 使用的动态翻译表名配置；`Default` 保留 `kxed_translations`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct I18nTables {
    pub translations: String,
}

impl Default for I18nTables {
    fn default() -> Self {
        Self {
            translations: TRANSLATIONS_TABLE.to_owned(),
        }
    }
}

impl I18nTables {
    /// 显式指定动态翻译表名，并严格校验符合 `^[a-zA-Z_][a-zA-Z0-9_]{0,62}$`。
    pub fn new(translations: impl Into<String>) -> Result<Self, I18nError> {
        let tables = Self {
            translations: translations.into(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 按统一前缀生成动态翻译表名（如 `"app"` 或 `"app_"` -> `app_translations`）。
    pub fn with_prefix(prefix: &str) -> Result<Self, I18nError> {
        if prefix.is_empty() {
            return Err(I18nError::Storage {
                operation: "i18n tables".to_owned(),
                message: "i18n table prefix must not be empty".to_owned(),
            });
        }
        let sep = if prefix.ends_with('_') { "" } else { "_" };
        Self::new(format!("{prefix}{sep}{TRANSLATIONS_TABLE_SUFFIX}"))
    }

    /// 校验当前表名配置是否为合法 SQL 标识符。
    pub fn validate(&self) -> Result<(), I18nError> {
        if !is_valid_sql_identifier(&self.translations) {
            return Err(I18nError::Storage {
                operation: "i18n tables".to_owned(),
                message: format!(
                    "invalid SQL table identifier for `translations`: {:?} (must match ^[a-zA-Z_][a-zA-Z0-9_]{{0,62}}$)",
                    self.translations
                ),
            });
        }
        Ok(())
    }

    /// 派生动态翻译表的辅助索引名（长度严格不超过 63 字节）。
    pub fn translations_updated_at_index(&self) -> String {
        bounded_index_name(&self.translations, "updated_at")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn i18n_tables_default_prefix_and_validation() {
        assert_eq!(I18nTables::default().translations, "kxed_translations");
        assert_eq!(
            I18nTables::with_prefix("app").unwrap(),
            I18nTables::with_prefix("app_").unwrap()
        );
        assert_eq!(
            I18nTables::with_prefix("app").unwrap().translations,
            "app_translations"
        );
        assert!(I18nTables::with_prefix("").is_err());
        assert!(I18nTables::with_prefix("1bad").is_err());
        assert!(I18nTables::with_prefix("bad-name").is_err());
        assert!(I18nTables::new("a".repeat(64)).is_err());

        let long = I18nTables::new("a".repeat(63)).unwrap();
        let idx = long.translations_updated_at_index();
        assert!(idx.len() <= MAX_SQL_IDENTIFIER_LEN, "{idx}");
        assert!(is_valid_sql_identifier(&idx), "{idx}");
    }
}
