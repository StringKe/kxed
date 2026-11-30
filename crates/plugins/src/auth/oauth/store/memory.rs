use super::{validate_external_key, validate_link, validate_subject, OAuthIdentityStore};
use crate::auth::oauth::{OAuthError, OAuthIdentityLink};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

type ExternalKey = (String, String);

/// 进程内存外部身份绑定存储，适用于单元测试与单实例轻量部署。
#[derive(Default)]
pub struct MemoryOAuthIdentityStore {
    entries: Mutex<MemoryEntries>,
}

#[derive(Default)]
struct MemoryEntries {
    by_external: HashMap<ExternalKey, OAuthIdentityLink>,
    by_subject: HashMap<String, HashSet<ExternalKey>>,
}

impl MemoryOAuthIdentityStore {
    pub fn new() -> Self {
        Self::default()
    }
}

fn poisoned<T>(_: T) -> OAuthError {
    OAuthError::storage_unavailable("memory OAuth identity store lock is poisoned")
}

impl OAuthIdentityStore for MemoryOAuthIdentityStore {
    async fn find_by_external(
        &self,
        provider: &str,
        external_sub: &str,
    ) -> Result<Option<OAuthIdentityLink>, OAuthError> {
        validate_external_key(provider, external_sub)?;
        let entries = self.entries.lock().map_err(poisoned)?;
        let key = (provider.to_owned(), external_sub.to_owned());
        Ok(entries.by_external.get(&key).cloned())
    }

    async fn list_by_subject(&self, subject: &str) -> Result<Vec<OAuthIdentityLink>, OAuthError> {
        validate_subject(subject)?;
        let entries = self.entries.lock().map_err(poisoned)?;
        let mut links: Vec<OAuthIdentityLink> = entries
            .by_subject
            .get(subject)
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

    async fn link(&self, link: OAuthIdentityLink) -> Result<(), OAuthError> {
        let _ = validate_link(&link)?;
        let mut entries = self.entries.lock().map_err(poisoned)?;
        let key = (link.provider.clone(), link.external_sub.clone());
        if let Some(existing) = entries.by_external.get(&key) {
            if existing.subject != link.subject {
                return Err(OAuthError::AlreadyLinked);
            }
            entries.by_external.insert(key, link);
            return Ok(());
        }
        entries
            .by_subject
            .entry(link.subject.clone())
            .or_default()
            .insert(key.clone());
        entries.by_external.insert(key, link);
        Ok(())
    }

    async fn unlink(
        &self,
        subject: &str,
        provider: &str,
        external_sub: &str,
        has_other_login_factor: bool,
    ) -> Result<(), OAuthError> {
        validate_subject(subject)?;
        validate_external_key(provider, external_sub)?;
        let mut entries = self.entries.lock().map_err(poisoned)?;
        let key = (provider.to_owned(), external_sub.to_owned());
        let count = {
            let Some(keys) = entries.by_subject.get(subject) else {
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
        if let Some(keys) = entries.by_subject.get_mut(subject) {
            keys.remove(&key);
            if keys.is_empty() {
                entries.by_subject.remove(subject);
            }
        }
        Ok(())
    }

    fn is_process_local(&self) -> bool {
        true
    }
}
