mod memory;
#[cfg(any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm")))]
mod sql;
mod tables;

use super::{OAuthError, OAuthIdentityLink};
use kxed_core::auth::BoxFuture;
use std::sync::Arc;

pub use memory::MemoryOAuthIdentityStore;
#[cfg(any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm")))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm"))))
)]
pub use sql::SqlOAuthIdentityStore;
#[cfg(all(
    test,
    any(feature = "auth-sql", all(feature = "auth-oauth", feature = "seaorm"))
))]
pub(crate) use sql::sql_create_statements;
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
pub use tables::{OAUTH_IDENTITIES_TABLE, OAuthTables};

pub(super) const MAX_SCOPE_BYTES: usize = 128;
pub(super) const MAX_SUBJECT_BYTES: usize = 128;
pub(super) const MAX_PROVIDER_BYTES: usize = 64;
pub(super) const MAX_EXTERNAL_SUB_BYTES: usize = 255;
pub(super) const MAX_EMAIL_BYTES: usize = 320;
pub(super) const MAX_PROFILE_JSON_BYTES: usize = 32_768;

/// 外部身份绑定存储契约：支持单个本地 `subject` 关联多个 `(scope, provider, external_sub)`，并强制执行冲突保护与防自锁守卫。
pub trait OAuthIdentityStore: Send + Sync + 'static {
    /// 按默认域 `(provider, external_sub)` 唯一键查找外部身份绑定记录。
    fn find_by_external<'a>(
        &'a self,
        provider: &'a str,
        external_sub: &'a str,
    ) -> BoxFuture<'a, Result<Option<OAuthIdentityLink>, OAuthError>>;

    /// 列出指定本地 `subject` 在默认域已关联的全部外部身份记录。
    fn list_by_subject<'a>(
        &'a self,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<Vec<OAuthIdentityLink>, OAuthError>>;

    /// 绑定外部身份到 `link.subject`：若已被其他主体占用则返回 [`OAuthError::AlreadyLinked`]；已归属同一主体时幂等刷新资料。
    fn link(&self, link: OAuthIdentityLink) -> BoxFuture<'_, Result<(), OAuthError>>;

    /// 解绑指定外部身份；当 `has_other_login_factor == false` 且目标记录是该主体最后一条外部身份时拒绝解绑并返回 [`OAuthError::LastLoginFactor`]。
    fn unlink<'a>(
        &'a self,
        subject: &'a str,
        provider: &'a str,
        external_sub: &'a str,
        has_other_login_factor: bool,
    ) -> BoxFuture<'a, Result<(), OAuthError>>;

    /// 在指定多域 `scope`（默认空串 `""`）下按 `(scope, provider, external_sub)` 查找外部身份绑定。
    fn find_by_external_in_scope<'a>(
        &'a self,
        scope: &'a str,
        provider: &'a str,
        external_sub: &'a str,
    ) -> BoxFuture<'a, Result<Option<OAuthIdentityLink>, OAuthError>> {
        Box::pin(async move {
            validate_scope(scope)?;
            if !scope.is_empty() {
                return Err(OAuthError::invalid_config(
                    "OAuthIdentityStore implementation does not support non-empty scope",
                ));
            }
            self.find_by_external(provider, external_sub).await
        })
    }

    /// 列出指定多域 `scope` 下该本地 `subject` 关联的全部外部身份记录。
    fn list_by_subject_in_scope<'a>(
        &'a self,
        scope: &'a str,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<Vec<OAuthIdentityLink>, OAuthError>> {
        Box::pin(async move {
            validate_scope(scope)?;
            if !scope.is_empty() {
                return Err(OAuthError::invalid_config(
                    "OAuthIdentityStore implementation does not support non-empty scope",
                ));
            }
            self.list_by_subject(subject).await
        })
    }

    /// 在指定多域 `scope` 下绑定外部身份，冲突判定按 `(scope, provider, external_sub)` 唯一键执行。
    fn link_in_scope<'a>(
        &'a self,
        scope: &'a str,
        link: OAuthIdentityLink,
    ) -> BoxFuture<'a, Result<(), OAuthError>> {
        Box::pin(async move {
            validate_scope(scope)?;
            if !scope.is_empty() {
                return Err(OAuthError::invalid_config(
                    "OAuthIdentityStore implementation does not support non-empty scope",
                ));
            }
            self.link(link).await
        })
    }

    /// 在指定多域 `scope` 下解绑外部身份，防自锁检查按 `(scope, subject)` 维度统计。
    fn unlink_in_scope<'a>(
        &'a self,
        scope: &'a str,
        subject: &'a str,
        provider: &'a str,
        external_sub: &'a str,
        has_other_login_factor: bool,
    ) -> BoxFuture<'a, Result<(), OAuthError>> {
        Box::pin(async move {
            validate_scope(scope)?;
            if !scope.is_empty() {
                return Err(OAuthError::invalid_config(
                    "OAuthIdentityStore implementation does not support non-empty scope",
                ));
            }
            self.unlink(subject, provider, external_sub, has_other_login_factor)
                .await
        })
    }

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

    fn find_by_external_in_scope<'a>(
        &'a self,
        scope: &'a str,
        provider: &'a str,
        external_sub: &'a str,
    ) -> BoxFuture<'a, Result<Option<OAuthIdentityLink>, OAuthError>> {
        (**self).find_by_external_in_scope(scope, provider, external_sub)
    }

    fn list_by_subject_in_scope<'a>(
        &'a self,
        scope: &'a str,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<Vec<OAuthIdentityLink>, OAuthError>> {
        (**self).list_by_subject_in_scope(scope, subject)
    }

    fn link_in_scope<'a>(
        &'a self,
        scope: &'a str,
        link: OAuthIdentityLink,
    ) -> BoxFuture<'a, Result<(), OAuthError>> {
        (**self).link_in_scope(scope, link)
    }

    fn unlink_in_scope<'a>(
        &'a self,
        scope: &'a str,
        subject: &'a str,
        provider: &'a str,
        external_sub: &'a str,
        has_other_login_factor: bool,
    ) -> BoxFuture<'a, Result<(), OAuthError>> {
        (**self).unlink_in_scope(
            scope,
            subject,
            provider,
            external_sub,
            has_other_login_factor,
        )
    }

    fn is_process_local(&self) -> bool {
        (**self).is_process_local()
    }
}

pub(super) fn validate_scope(scope: &str) -> Result<(), OAuthError> {
    if scope.len() > MAX_SCOPE_BYTES || scope.trim() != scope {
        return Err(OAuthError::invalid_input(
            "scope must be 0..=128 bytes without leading or trailing whitespace",
        ));
    }
    Ok(())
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
