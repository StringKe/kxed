use crate::auth::provider::StoredClient;
use parking_lot::RwLock;
use std::collections::HashMap;
use std::time::{Duration, Instant};

const DEFAULT_CLIENT_CACHE_TTL: Duration = Duration::from_secs(2);

struct CachedEntry<T> {
    value: T,
    expires_at: Instant,
}

/// 按 `client_id` 粒度缓存客户端元数据，写操作精确失效以实现无重启热加载。
pub(crate) struct ClientCache {
    ttl: Duration,
    by_id: RwLock<HashMap<String, CachedEntry<Option<StoredClient>>>>,
    active_list: RwLock<Option<CachedEntry<Vec<StoredClient>>>>,
}

impl Default for ClientCache {
    fn default() -> Self {
        Self::new(DEFAULT_CLIENT_CACHE_TTL)
    }
}

impl ClientCache {
    pub(crate) fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            by_id: RwLock::new(HashMap::new()),
            active_list: RwLock::new(None),
        }
    }

    pub(crate) fn get(&self, client_id: &str) -> Option<Option<StoredClient>> {
        let now = Instant::now();
        let guard = self.by_id.read();
        guard
            .get(client_id)
            .filter(|entry| entry.expires_at > now)
            .map(|entry| entry.value.clone())
    }

    pub(crate) fn put(&self, client_id: &str, client: Option<StoredClient>) {
        let expires_at = Instant::now() + self.ttl;
        self.by_id.write().insert(
            client_id.to_owned(),
            CachedEntry {
                value: client,
                expires_at,
            },
        );
        *self.active_list.write() = None;
    }

    pub(crate) fn invalidate(&self, client_id: &str) {
        self.by_id.write().remove(client_id);
        *self.active_list.write() = None;
    }

    pub(crate) fn invalidate_all(&self) {
        self.by_id.write().clear();
        *self.active_list.write() = None;
    }

    pub(crate) fn get_active_list(&self) -> Option<Vec<StoredClient>> {
        let now = Instant::now();
        let guard = self.active_list.read();
        guard
            .as_ref()
            .filter(|entry| entry.expires_at > now)
            .map(|entry| entry.value.clone())
    }

    pub(crate) fn put_active_list(&self, clients: Vec<StoredClient>) {
        let expires_at = Instant::now() + self.ttl;
        *self.active_list.write() = Some(CachedEntry {
            value: clients,
            expires_at,
        });
    }
}
