use ring::digest::Context;
use std::collections::HashMap;
use std::sync::{Arc, RwLock};

const MAX_ENTRIES: usize = 1_024;
type Cache<T> = HashMap<String, ([u8; 32], Arc<T>)>;

pub(super) struct CredentialPool<T, R: ?Sized> {
    default: Option<Arc<T>>,
    pub(super) resolver: Option<Arc<R>>,
    cache: RwLock<Cache<T>>,
}

impl<T, R: ?Sized> CredentialPool<T, R> {
    fn new(default: Option<Arc<T>>, resolver: Option<Arc<R>>) -> Self {
        Self {
            default,
            resolver,
            cache: RwLock::default(),
        }
    }

    pub(super) fn from_static(credentials: T) -> Self {
        Self::new(Some(Arc::new(credentials)), None)
    }

    pub(super) fn from_resolver(resolver: Arc<R>) -> Self {
        Self::new(None, Some(resolver))
    }

    pub(super) fn with_resolver(&self, resolver: Arc<R>) -> Self {
        Self::new(self.default.clone(), Some(resolver))
    }

    pub(super) fn default_credentials(&self) -> Option<&Arc<T>> {
        self.default.as_ref()
    }

    pub(super) fn has_resolver(&self) -> bool {
        self.resolver.is_some()
    }

    pub(super) fn invalidate(&self, key: &str) {
        let normalized = key.trim();
        if normalized.is_empty() && !key.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.cache.write() {
            guard.remove(normalized);
        }
    }

    pub(super) fn clear_cache(&self) {
        if let Ok(mut guard) = self.cache.write() {
            guard.clear();
        }
    }

    pub(super) fn cached<E>(
        &self,
        key: Option<&str>,
        fingerprint: [u8; 32],
        build: impl FnOnce() -> Result<T, E>,
    ) -> Result<Arc<T>, E> {
        let key = key.unwrap_or_default();
        let find = |cache: &Cache<T>| {
            cache
                .get(key)
                .filter(|(stored, _)| *stored == fingerprint)
                .map(|(_, credentials)| credentials.clone())
        };
        if let Some(found) = self.cache.read().ok().and_then(|guard| find(&guard)) {
            return Ok(found);
        }
        let built = Arc::new(build()?);
        if let Ok(mut guard) = self.cache.write() {
            if let Some(found) = find(&guard) {
                return Ok(found);
            }
            if guard.len() >= MAX_ENTRIES && !guard.contains_key(key) {
                guard.clear();
            }
            guard.insert(key.to_owned(), (fingerprint, built.clone()));
        }
        Ok(built)
    }
}

pub(super) fn hash_str(hasher: &mut Context, value: &str) {
    hasher.update(&(value.len() as u64).to_le_bytes());
    hasher.update(value.as_bytes());
}
