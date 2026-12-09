mod memory;
#[cfg(any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm")))]
mod sql;

use super::{OAuthError, OAuthIdentityLink};
use kxed_core::auth::BoxFuture;
use std::sync::Arc;

pub use memory::MemoryOAuthIdentityStore;
#[cfg(all(
    any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm")),
    feature = "seaorm-migration"
))]
#[cfg_attr(
    docsrs,
    doc(cfg(all(
        any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm")),
        feature = "seaorm-migration"
    )))
)]
pub use sql::{oauth_migrations, oauth_migrations_with_tables};
#[cfg(all(
    test,
    any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm"))
))]
pub(crate) use sql::sql_create_statements;
#[cfg(any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm")))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm"))))
)]
pub use sql::SqlOAuthIdentityStore;

/// 外部身份绑定表名常量，跨 SQLite、PostgreSQL 与 MySQL 保持一致。
pub const OAUTH_IDENTITIES_TABLE: &str = "kxed_oauth_identities";

/// SQL 标识符最大长度（PostgreSQL / MySQL 通用安全上限 63 字节）。
const MAX_SQL_IDENTIFIER_LEN: usize = 63;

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

fn is_valid_sql_identifier(name: &str) -> bool {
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

#[cfg(any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm")))]
fn derived_index_name(table: &str, suffix: &str) -> String {
    let full = format!("{table}_{suffix}");
    if full.len() <= MAX_SQL_IDENTIFIER_LEN {
        return full;
    }
    let hash = fnv1a_64(full.as_bytes());
    let tag = format!("{hash:08x}");
    let tag = &tag[..8];
    let overhead = 1 + tag.len() + 1 + suffix.len();
    let keep = MAX_SQL_IDENTIFIER_LEN.saturating_sub(overhead);
    format!("{}_{}_{}", &table[..keep.min(table.len())], tag, suffix)
}

#[cfg(any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm")))]
fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

pub(super) const MAX_SUBJECT_BYTES: usize = 128;
pub(super) const MAX_PROVIDER_BYTES: usize = 64;
pub(super) const MAX_EXTERNAL_SUB_BYTES: usize = 255;
pub(super) const MAX_EMAIL_BYTES: usize = 320;
pub(super) const MAX_PROFILE_JSON_BYTES: usize = 32_768;

/// 外部身份绑定存储契约：支持单个本地 `subject` 关联多个 `(provider, external_sub)`，并强制执行冲突保护与防自锁守卫。
pub trait OAuthIdentityStore: Send + Sync + 'static {
    /// 按 `(provider, external_sub)` 唯一键查找外部身份绑定记录。
    fn find_by_external<'a>(
        &'a self,
        provider: &'a str,
        external_sub: &'a str,
    ) -> BoxFuture<'a, Result<Option<OAuthIdentityLink>, OAuthError>>;

    /// 列出指定本地 `subject` 已关联的全部外部身份记录。
    fn list_by_subject<'a>(
        &'a self,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<Vec<OAuthIdentityLink>, OAuthError>>;

    /// 绑定外部身份到 `link.subject`：若 `(provider, external_sub)` 已被其他主体占用则返回 [`OAuthError::AlreadyLinked`]；已归属同一主体时幂等刷新资料。
    fn link(&self, link: OAuthIdentityLink) -> BoxFuture<'_, Result<(), OAuthError>>;

    /// 解绑指定外部身份；当 `has_other_login_factor == false` 且目标记录是该主体最后一条外部身份时拒绝解绑并返回 [`OAuthError::LastLoginFactor`]。
    fn unlink<'a>(
        &'a self,
        subject: &'a str,
        provider: &'a str,
        external_sub: &'a str,
        has_other_login_factor: bool,
    ) -> BoxFuture<'a, Result<(), OAuthError>>;

    /// 存储数据是否仅驻留在当前进程内存。
    fn is_process_local(&self) -> bool {
        false
    }
}

impl<T: OAuthIdentityStore + ?Sized> OAuthIdentityStore for Arc<T> {
    fn find_by_external<'a>(
        &'a self,
        provider: &'a str,
        external_sub: &'a str,
    ) -> BoxFuture<'a, Result<Option<OAuthIdentityLink>, OAuthError>> {
        (**self).find_by_external(provider, external_sub)
    }

    fn list_by_subject<'a>(
        &'a self,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<Vec<OAuthIdentityLink>, OAuthError>> {
        (**self).list_by_subject(subject)
    }

    fn link(&self, link: OAuthIdentityLink) -> BoxFuture<'_, Result<(), OAuthError>> {
        (**self).link(link)
    }

    fn unlink<'a>(
        &'a self,
        subject: &'a str,
        provider: &'a str,
        external_sub: &'a str,
        has_other_login_factor: bool,
    ) -> BoxFuture<'a, Result<(), OAuthError>> {
        (**self).unlink(subject, provider, external_sub, has_other_login_factor)
    }

    fn is_process_local(&self) -> bool {
        (**self).is_process_local()
    }
}

pub(super) fn validate_subject(subject: &str) -> Result<(), OAuthError> {
    if subject.trim().is_empty() || subject.len() > MAX_SUBJECT_BYTES {
        return Err(OAuthError::invalid_input(
            "subject must be 1..=128 non-empty bytes",
        ));
    }
    Ok(())
}

pub(super) fn validate_external_key(provider: &str, external_sub: &str) -> Result<(), OAuthError> {
    if provider.trim().is_empty() || provider.len() > MAX_PROVIDER_BYTES {
        return Err(OAuthError::invalid_input(
            "provider must be 1..=64 non-empty bytes",
        ));
    }
    if external_sub.trim().is_empty() || external_sub.len() > MAX_EXTERNAL_SUB_BYTES {
        return Err(OAuthError::invalid_input(
            "external_sub must be 1..=255 non-empty bytes",
        ));
    }
    Ok(())
}

pub(super) fn validate_link(link: &OAuthIdentityLink) -> Result<String, OAuthError> {
    validate_subject(&link.subject)?;
    validate_external_key(&link.provider, &link.external_sub)?;
    if link
        .email
        .as_deref()
        .is_some_and(|email| email.len() > MAX_EMAIL_BYTES)
    {
        return Err(OAuthError::invalid_input("email exceeds 320 bytes"));
    }
    let profile_json = serde_json::to_string(&link.profile)
        .map_err(|_| OAuthError::invalid_input("profile cannot be serialized as JSON"))?;
    if profile_json.len() > MAX_PROFILE_JSON_BYTES {
        return Err(OAuthError::invalid_input(
            "serialized profile exceeds 32768 bytes",
        ));
    }
    Ok(profile_json)
}
