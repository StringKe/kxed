use crate::auth::oauth::OAuthError;
#[cfg(any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm")))]
use crate::sql_identifier::derived_index_name;
use crate::sql_identifier::is_valid_sql_identifier;

/// 外部身份绑定表名常量，跨 SQLite、PostgreSQL 与 MySQL 保持一致。
pub const OAUTH_IDENTITIES_TABLE: &str = "kxed_oauth_identities";

/// OAuth 外部身份绑定 SQL 表名配置；默认使用 `kxed_oauth_identities`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OAuthTables {
    pub identities: String,
}

impl Default for OAuthTables {
    fn default() -> Self {
        Self {
            identities: OAUTH_IDENTITIES_TABLE.to_owned(),
        }
    }
}

impl OAuthTables {
    /// 显式指定外部身份绑定表名；严格校验符合 `^[a-zA-Z_][a-zA-Z0-9_]{0,62}$`。
    pub fn new(identities: impl Into<String>) -> Result<Self, OAuthError> {
        let tables = Self {
            identities: identities.into(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 按统一前缀生成表名（如 `"app"` 或 `"app_"` -> `app_oauth_identities`）。
    pub fn with_prefix(prefix: &str) -> Result<Self, OAuthError> {
        if prefix.is_empty() {
            return Err(OAuthError::invalid_input(
                "OAuth table prefix must not be empty",
            ));
        }
        let sep = if prefix.ends_with('_') { "" } else { "_" };
        Self::new(format!("{prefix}{sep}oauth_identities"))
    }

    /// 校验表名是否为合法 SQL 标识符（`^[a-zA-Z_][a-zA-Z0-9_]{0,62}$`）。
    pub fn validate(&self) -> Result<(), OAuthError> {
        if !is_valid_sql_identifier(&self.identities) {
            return Err(OAuthError::invalid_input(format!(
                "invalid SQL table identifier for `identities`: {:?} (must match ^[a-zA-Z_][a-zA-Z0-9_]{{0,62}}$)",
                self.identities
            )));
        }
        Ok(())
    }

    #[cfg(any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm")))]
    pub(crate) fn external_index(&self) -> String {
        derived_index_name(&self.identities, "external")
    }

    #[cfg(any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm")))]
    pub(crate) fn subject_index(&self) -> String {
        derived_index_name(&self.identities, "subject")
    }
}
