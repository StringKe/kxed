use super::{
    validate_external_key, validate_link, validate_scope, validate_subject, OAuthIdentityStore,
};
use crate::auth::oauth::{OAuthError, OAuthIdentityLink};
use kxed_core::auth::BoxFuture;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

type ExternalKey = (String, String, String);
type SubjectKey = (String, String);

/// 进程内存外部身份绑定存储，适用于单元测试与单实例轻量部署，支持按 `scope` 多域隔离。
#[derive(Clone, Default)]
pub struct MemoryOAuthIdentityStore {
    entries: Arc<Mutex<MemoryEntries>>,
    scope: String,
}

#[derive(Default)]
struct MemoryEntries {
    by_external: HashMap<ExternalKey, OAuthIdentityLink>,
    by_subject: HashMap<SubjectKey, HashSet<ExternalKey>>,
}

impl MemoryOAuthIdentityStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// 绑定默认操作域 `scope`（空串代表默认域），与共享底层内存表的其他域互不干扰。
    pub fn with_scope(mut self, scope: impl Into<String>) -> Result<Self, OAuthError> {
        let scope = scope.into();
        validate_scope(&scope)?;
        self.scope = scope;
        Ok(self)
    }

    /// 派生共享同一内存表、但绑定到指定 `scope` 的视图句柄。
    pub fn scoped(&self, scope: impl Into<String>) -> Result<Self, OAuthError> {
        self.clone().with_scope(scope)
    }

    /// 返回当前句柄绑定的默认 `scope`。
    pub fn scope(&self) -> &str {
        &self.scope
    }

    fn find_scoped(
        &self,
        scope: &str,
        provider: &str,
        external_sub: &str,
    ) -> Result<Option<OAuthIdentityLink>, OAuthError> {
        validate_scope(scope)?;
        validate_external_key(provider, external_sub)?;
        let entries = self.entries.lock().map_err(poisoned)?;
        let key = (
            scope.to_owned(),
            provider.to_owned(),
            external_sub.to_owned(),
        );
        Ok(entries.by_external.get(&key).cloned())
    }

    fn list_scoped(
        &self,
        scope: &str,
        subject: &str,
    ) -> Result<Vec<OAuthIdentityLink>, OAuthError> {
        validate_scope(scope)?;
        validate_subject(subject)?;
        let entries = self.entries.lock().map_err(poisoned)?;
        let subject_key = (scope.to_owned(), subject.to_owned());
        let mut links: Vec<OAuthIdentityLink> = entries
            .by_subject
            .get(&subject_key)
            .into_iter()
            .flatten()
            .filter_map(|key| entries.by_external.get(key).cloned())
            .collect();
        links.sort_by(|left, right| {
            left.linked_at
                .cmp(&right.linked_at)
                .then_with(|| left.provider.cmp(&right.provider))
                .then_with(|| left.external_sub.cmp(&right.external_sub))
        });
        Ok(links)
    }

    fn link_scoped(&self, scope: &str, link: OAuthIdentityLink) -> Result<(), OAuthError> {
        validate_scope(scope)?;
        let _ = validate_link(&link)?;
        let mut entries = self.entries.lock().map_err(poisoned)?;
        let key = (
            scope.to_owned(),
            link.provider.clone(),
            link.external_sub.clone(),
        );
        if let Some(existing) = entries.by_external.get(&key) {
            if existing.subject != link.subject {
                return Err(OAuthError::AlreadyLinked);
            }
            entries.by_external.insert(key, link);
            return Ok(());
        }
        let subject_key = (scope.to_owned(), link.subject.clone());
        entries
            .by_subject
            .entry(subject_key)
            .or_default()
            .insert(key.clone());
        entries.by_external.insert(key, link);
        Ok(())
    }

    fn unlink_scoped(
        &self,
        scope: &str,
        subject: &str,
        provider: &str,
        external_sub: &str,
        has_other_login_factor: bool,
    ) -> Result<(), OAuthError> {
        validate_scope(scope)?;
        validate_subject(subject)?;
        validate_external_key(provider, external_sub)?;
        let mut entries = self.entries.lock().map_err(poisoned)?;
        let key = (
            scope.to_owned(),
            provider.to_owned(),
            external_sub.to_owned(),
        );
        let subject_key = (scope.to_owned(), subject.to_owned());
        let count = {
            let Some(keys) = entries.by_subject.get(&subject_key) else {
                return Err(OAuthError::NotFound);
            };
            if !keys.contains(&key) {
                return Err(OAuthError::NotFound);
            }
            keys.len()
        };
        if !has_other_login_factor && count <= 1 {
            return Err(OAuthError::LastLoginFactor);
        }
        entries.by_external.remove(&key);
        if let Some(keys) = entries.by_subject.get_mut(&subject_key) {
            keys.remove(&key);
            if keys.is_empty() {
                entries.by_subject.remove(&subject_key);
            }
        }
        Ok(())
    }
}

fn poisoned<T>(_: T) -> OAuthError {
    OAuthError::storage_unavailable("memory OAuth identity store lock is poisoned")
}

impl OAuthIdentityStore for MemoryOAuthIdentityStore {
    fn find_by_external<'a>(
        &'a self,
        provider: &'a str,
        external_sub: &'a str,
    ) -> BoxFuture<'a, Result<Option<OAuthIdentityLink>, OAuthError>> {
        Box::pin(async move { self.find_scoped(&self.scope, provider, external_sub) })
    }

    fn list_by_subject<'a>(
        &'a self,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<Vec<OAuthIdentityLink>, OAuthError>> {
        Box::pin(async move { self.list_scoped(&self.scope, subject) })
    }

    fn link(&self, link: OAuthIdentityLink) -> BoxFuture<'_, Result<(), OAuthError>> {
        Box::pin(async move { self.link_scoped(&self.scope, link) })
    }

    fn unlink<'a>(
        &'a self,
        subject: &'a str,
        provider: &'a str,
        external_sub: &'a str,
        has_other_login_factor: bool,
    ) -> BoxFuture<'a, Result<(), OAuthError>> {
        Box::pin(async move {
            self.unlink_scoped(
                &self.scope,
                subject,
                provider,
                external_sub,
                has_other_login_factor,
            )
        })
    }

    fn find_by_external_in_scope<'a>(
        &'a self,
        scope: &'a str,
        provider: &'a str,
        external_sub: &'a str,
    ) -> BoxFuture<'a, Result<Option<OAuthIdentityLink>, OAuthError>> {
        Box::pin(async move { self.find_scoped(scope, provider, external_sub) })
    }

    fn list_by_subject_in_scope<'a>(
        &'a self,
        scope: &'a str,
        subject: &'a str,
    ) -> BoxFuture<'a, Result<Vec<OAuthIdentityLink>, OAuthError>> {
        Box::pin(async move { self.list_scoped(scope, subject) })
    }

    fn link_in_scope<'a>(
        &'a self,
        scope: &'a str,
        link: OAuthIdentityLink,
    ) -> BoxFuture<'a, Result<(), OAuthError>> {
        Box::pin(async move { self.link_scoped(scope, link) })
    }

    fn unlink_in_scope<'a>(
        &'a self,
        scope: &'a str,
        subject: &'a str,
        provider: &'a str,
        external_sub: &'a str,
        has_other_login_factor: bool,
    ) -> BoxFuture<'a, Result<(), OAuthError>> {
        Box::pin(async move {
            self.unlink_scoped(
                scope,
                subject,
                provider,
                external_sub,
                has_other_login_factor,
            )
        })
    }

    fn is_process_local(&self) -> bool {
        true
    }
}
