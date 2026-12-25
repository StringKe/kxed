//! Fly 账户表前缀与命名校验契约。
//! 严禁提供默认表名或 `fly_*` 兜底：调用方必须显式传入 [`AccountTables`]（底层表结构由统一四表身份内核承载）。

use std::collections::HashSet;

/// SQL 标识符最大长度（PostgreSQL/MySQL 通用安全上限 63 字节）。
pub const MAX_SQL_IDENTIFIER_LEN: usize = 63;

/// [`AccountTables`] 校验错误。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AccountTablesError {
    #[error("account table prefix must not be empty")]
    EmptyPrefix,
    #[error(
        "invalid SQL table identifier for `{field}`: {value:?} (must match ^[a-zA-Z_][a-zA-Z0-9_]{{0,62}}$)"
    )]
    InvalidIdentifier { field: &'static str, value: String },
    #[error("duplicate account table name: {name:?} (all 5 tables must be distinct)")]
    DuplicateTableName { name: String },
}

/// 严格校验 SQL 标识符：`^[a-zA-Z_][a-zA-Z0-9_]{0,62}$`。
pub fn is_valid_sql_identifier(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_SQL_IDENTIFIER_LEN {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}

/// Fly 账户表命名契约；无 `Default` 实现，调用方必须显式声明表名或前缀。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountTables {
    pub users: String,
    pub tenants: String,
    pub memberships: String,
    pub login_limits: String,
    pub recovery_codes: String,
}

impl AccountTables {
    /// 显式指定 5 张表名；严格校验每张表名符合 `^[a-zA-Z_][a-zA-Z0-9_]{0,62}$` 且互不重复。
    pub fn new(
        users: impl Into<String>,
        tenants: impl Into<String>,
        memberships: impl Into<String>,
        login_limits: impl Into<String>,
        recovery_codes: impl Into<String>,
    ) -> Result<Self, AccountTablesError> {
        let tables = Self {
            users: users.into(),
            tenants: tenants.into(),
            memberships: memberships.into(),
            login_limits: login_limits.into(),
            recovery_codes: recovery_codes.into(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 按统一前缀生成表名配置（如 `"app"` 或 `"app_"` -> 前缀 `"app"`）。
    pub fn with_prefix(prefix: &str) -> Result<Self, AccountTablesError> {
        if prefix.is_empty() {
            return Err(AccountTablesError::EmptyPrefix);
        }
        let sep = if prefix.ends_with('_') { "" } else { "_" };
        Self::new(
            format!("{prefix}{sep}users"),
            format!("{prefix}{sep}tenants"),
            format!("{prefix}{sep}memberships"),
            format!("{prefix}{sep}login_limits"),
            format!("{prefix}{sep}recovery_codes"),
        )
    }

    /// 推导映射至统一四表身份内核 `IdentityTables::with_prefix` 的表前缀。
    pub fn table_prefix(&self) -> String {
        if let Some(prefix) = self.users.strip_suffix("_users") {
            if !prefix.is_empty() {
                return prefix.to_owned();
            }
        }
        self.users.clone()
    }

    fn validate(&self) -> Result<(), AccountTablesError> {
        let entries = [
            ("users", &self.users),
            ("tenants", &self.tenants),
            ("memberships", &self.memberships),
            ("login_limits", &self.login_limits),
            ("recovery_codes", &self.recovery_codes),
        ];
        let mut seen = HashSet::with_capacity(entries.len());
        for (field, value) in entries {
            if !is_valid_sql_identifier(value) {
                return Err(AccountTablesError::InvalidIdentifier {
                    field,
                    value: value.clone(),
                });
            }
            if !seen.insert(value.as_str()) {
                return Err(AccountTablesError::DuplicateTableName {
                    name: value.clone(),
                });
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
