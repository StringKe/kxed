//! 可选 SeaORM 账户脚手架的表名配置、列标识与行模型。
//! 严禁提供默认表名或 `fly_*` 兜底：调用方必须显式传入 [`AccountTables`]。

use sea_orm::sea_query::{self, Alias, Iden};
use sea_orm::{FromQueryResult, QueryResult};
use std::collections::HashSet;
use std::fmt;

/// SQL 标识符最大长度（PostgreSQL/MySQL 通用安全上限 63 字节）。
pub const MAX_SQL_IDENTIFIER_LEN: usize = 63;

/// [`AccountTables`] 校验错误。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum AccountTablesError {
    #[error("account table prefix must not be empty")]
    EmptyPrefix,
    #[error("invalid SQL table identifier for `{field}`: {value:?} (must match ^[a-zA-Z_][a-zA-Z0-9_]{{0,62}}$)")]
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

/// `SeaOrmAccountService` 使用的 5 张表名配置；无 `Default` 实现，调用方必须显式声明表名。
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

    /// 按统一前缀生成 5 张表名（如 `"app"` 或 `"app_"` -> `app_users` / `app_tenants` / `app_memberships` / `app_login_limits` / `app_recovery_codes`）。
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

    pub(crate) fn users_iden(&self) -> Alias {
        Alias::new(&self.users)
    }

    pub(crate) fn tenants_iden(&self) -> Alias {
        Alias::new(&self.tenants)
    }

    pub(crate) fn memberships_iden(&self) -> Alias {
        Alias::new(&self.memberships)
    }

    pub(crate) fn login_limits_iden(&self) -> Alias {
        Alias::new(&self.login_limits)
    }

    pub(crate) fn recovery_codes_iden(&self) -> Alias {
        Alias::new(&self.recovery_codes)
    }

    pub(crate) fn members_by_tenant_index(&self) -> String {
        bounded_index_name(&self.memberships, "tenant_user")
    }

    pub(crate) fn members_by_role_index(&self) -> String {
        bounded_index_name(&self.memberships, "tenant_role")
    }

    pub(crate) fn login_limits_window_index(&self) -> String {
        bounded_index_name(&self.login_limits, "window_start")
    }

    pub(crate) fn recovery_codes_user_index(&self) -> String {
        bounded_index_name(&self.recovery_codes, "user_id")
    }

    pub(crate) fn users_username_bytes_index(&self) -> String {
        bounded_index_name(&self.users, "username_bytes")
    }
}

/// 生成不超过 63 字节的合法 SQL 索引名：`idx_{table}_{suffix}`，超长时截断表名并附 8 位哈希防止冲突。
fn bounded_index_name(table: &str, suffix: &str) -> String {
    let full = format!("idx_{table}_{suffix}");
    if full.len() <= MAX_SQL_IDENTIFIER_LEN {
        return full;
    }
    let hash = blake3::hash(full.as_bytes()).to_hex();
    let tag = &hash.as_str()[..8];
    let overhead = "idx_".len() + 1 + tag.len() + 1 + suffix.len();
    let keep = MAX_SQL_IDENTIFIER_LEN.saturating_sub(overhead);
    format!("idx_{}_{}_{}", &table[..keep.min(table.len())], tag, suffix)
}

#[derive(Copy, Clone, Debug, Iden)]
pub enum UserCol {
    Id,
    Username,
    DisplayName,
    PasswordHash,
    Stamp,
    Disabled,
    MustChangePassword,
    ChallengeFailures,
    ChallengeWindow,
    TotpSecret,
    TotpPending,
    TotpPendingExpires,
    TotpLastStep,
}

impl UserCol {
    pub const ALL: [Self; 13] = [
        Self::Id,
        Self::Username,
        Self::DisplayName,
        Self::PasswordHash,
        Self::Stamp,
        Self::Disabled,
        Self::MustChangePassword,
        Self::ChallengeFailures,
        Self::ChallengeWindow,
        Self::TotpSecret,
        Self::TotpPending,
        Self::TotpPendingExpires,
        Self::TotpLastStep,
    ];
}

#[derive(Copy, Clone, Debug, Iden)]
pub enum TenantCol {
    Id,
    Name,
}

#[derive(Copy, Clone, Debug, Iden)]
pub enum MembershipCol {
    UserId,
    TenantId,
    Role,
}

#[derive(Copy, Clone, Debug, Iden)]
pub enum LoginLimitCol {
    Bucket,
    Failures,
    WindowStart,
}

#[derive(Copy, Clone, Debug, Iden)]
pub enum RecoveryCodeCol {
    Id,
    UserId,
    Salt,
    CodeHash,
    Pending,
}

#[derive(Clone, PartialEq, Eq, FromQueryResult)]
pub struct UserRow {
    pub id: i64,
    pub username: String,
    pub display_name: String,
    pub password_hash: String,
    pub stamp: String,
    pub disabled: bool,
    pub must_change_password: bool,
    pub challenge_failures: i64,
    pub challenge_window: i64,
    pub totp_secret: Option<String>,
    pub totp_pending: Option<String>,
    pub totp_pending_expires: i64,
    pub totp_last_step: i64,
}

impl fmt::Debug for UserRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UserRow")
            .field("id", &self.id)
            .field("username", &self.username)
            .field("display_name", &self.display_name)
            .field("password_hash", &"[REDACTED]")
            .field("stamp", &"[REDACTED]")
            .field("disabled", &self.disabled)
            .field("must_change_password", &self.must_change_password)
            .field("challenge_failures", &self.challenge_failures)
            .field("challenge_window", &self.challenge_window)
            .field(
                "totp_secret",
                &self.totp_secret.as_ref().map(|_| "[REDACTED]"),
            )
            .field(
                "totp_pending",
                &self.totp_pending.as_ref().map(|_| "[REDACTED]"),
            )
            .field("totp_pending_expires", &self.totp_pending_expires)
            .field("totp_last_step", &self.totp_last_step)
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, FromQueryResult)]
pub struct TenantRow {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, FromQueryResult)]
pub struct MembershipRow {
    pub user_id: i64,
    pub tenant_id: String,
    pub role: String,
}

#[derive(Clone, Debug, PartialEq, Eq, FromQueryResult)]
pub struct LoginLimitRow {
    pub bucket: String,
    pub failures: i64,
    pub window_start: i64,
}

#[derive(Clone, PartialEq, Eq, FromQueryResult)]
pub struct RecoveryCodeRow {
    pub id: i64,
    pub user_id: i64,
    pub salt: String,
    pub code_hash: String,
    pub pending: bool,
}

impl fmt::Debug for RecoveryCodeRow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RecoveryCodeRow")
            .field("id", &self.id)
            .field("user_id", &self.user_id)
            .field("salt", &"[REDACTED]")
            .field("code_hash", &"[REDACTED]")
            .field("pending", &self.pending)
            .finish()
    }
}

pub(crate) fn decode_row<T: FromQueryResult>(row: QueryResult) -> Result<T, sea_orm::DbErr> {
    T::from_query_result(&row, "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_tables_validates_identifiers_and_uniqueness() {
        let prefixed = AccountTables::with_prefix("app").unwrap();
        assert_eq!(prefixed.users, "app_users");
        assert_eq!(prefixed.tenants, "app_tenants");
        assert_eq!(prefixed.memberships, "app_memberships");
        assert_eq!(prefixed.login_limits, "app_login_limits");
        assert_eq!(prefixed.recovery_codes, "app_recovery_codes");

        let trailing = AccountTables::with_prefix("app_").unwrap();
        assert_eq!(trailing, prefixed);

        assert!(matches!(
            AccountTables::with_prefix(""),
            Err(AccountTablesError::EmptyPrefix)
        ));
        assert!(matches!(
            AccountTables::with_prefix("1bad"),
            Err(AccountTablesError::InvalidIdentifier { field: "users", .. })
        ));
        assert!(matches!(
            AccountTables::with_prefix("bad-name"),
            Err(AccountTablesError::InvalidIdentifier { field: "users", .. })
        ));
        assert!(matches!(
            AccountTables::new("a", "b", "c", "d", "a"),
            Err(AccountTablesError::DuplicateTableName { name }) if name == "a"
        ));
        let long = "a".repeat(64);
        assert!(matches!(
            AccountTables::new(long, "b", "c", "d", "e"),
            Err(AccountTablesError::InvalidIdentifier { field: "users", .. })
        ));
    }

    #[test]
    fn bounded_index_names_stay_within_63_bytes() {
        let long_table = "a".repeat(63);
        let idx = bounded_index_name(&long_table, "username_bytes");
        assert!(idx.len() <= MAX_SQL_IDENTIFIER_LEN, "{idx}");
        assert!(is_valid_sql_identifier(&idx), "{idx}");
    }

    #[test]
    fn account_models_redact_sensitive_fields_in_debug() {
        let u = UserRow {
            id: 1,
            username: "admin".to_owned(),
            display_name: "Admin".to_owned(),
            password_hash: "argon2id-secret-hash".to_owned(),
            stamp: "security-stamp-secret".to_owned(),
            disabled: false,
            must_change_password: false,
            challenge_failures: 0,
            challenge_window: 0,
            totp_secret: Some("totp-secret-value".to_owned()),
            totp_pending: Some("totp-pending-value".to_owned()),
            totp_pending_expires: 0,
            totp_last_step: 0,
        };
        let rendered = format!("{u:?}");
        assert!(rendered.contains("admin"), "{rendered}");
        assert!(!rendered.contains("argon2id-secret-hash"), "{rendered}");
        assert!(!rendered.contains("security-stamp-secret"), "{rendered}");
        assert!(!rendered.contains("totp-secret-value"), "{rendered}");
        assert!(!rendered.contains("totp-pending-value"), "{rendered}");

        let rc = RecoveryCodeRow {
            id: 1,
            user_id: 1,
            salt: "salt-secret".to_owned(),
            code_hash: "code-hash-secret".to_owned(),
            pending: false,
        };
        let rc_rendered = format!("{rc:?}");
        assert!(!rc_rendered.contains("salt-secret"), "{rc_rendered}");
        assert!(!rc_rendered.contains("code-hash-secret"), "{rc_rendered}");
    }
}
