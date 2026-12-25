use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use kxed_core::{ConfigError, ExposeSecret};

use crate::object_store::S3Config;

use super::ObjectStoreClient;

const DEFAULT_POOL_CAPACITY: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct BucketCacheKey {
    endpoint: String,
    region: String,
    bucket: String,
    virtual_hosted_style: bool,
    allow_http: bool,
    timeout: Duration,
    credential_fingerprint: (u64, u64),
}

impl BucketCacheKey {
    fn from_config(config: &S3Config) -> Self {
        let fp = fingerprint_pair(
            config.access_key_id.expose_secret().as_bytes(),
            config.secret_access_key.expose_secret().as_bytes(),
        );
        Self {
            endpoint: config.endpoint.clone(),
            region: config.region.clone(),
            bucket: config.bucket.clone(),
            virtual_hosted_style: config.virtual_hosted_style,
            allow_http: config.allow_http,
            timeout: config.timeout,
            credential_fingerprint: fp,
        }
    }
}

fn fingerprint_pair(left: &[u8], right: &[u8]) -> (u64, u64) {
    let hash_with = |domain: u8| {
        let mut hasher = DefaultHasher::new();
        domain.hash(&mut hasher);
        left.len().hash(&mut hasher);
        left.hash(&mut hasher);
        right.len().hash(&mut hasher);
        right.hash(&mut hasher);
        hasher.finish()
    };
    (hash_with(1), hash_with(2))
}

struct CachedClient {
    client: ObjectStoreClient,
    last_used_seq: u64,
}

struct PoolState {
    entries: HashMap<BucketCacheKey, CachedClient>,
    clock: u64,
}

/// 运行时动态多桶/多租户 S3 客户端池：按端点、桶名、样式与凭据指纹有界缓存 [`ObjectStoreClient`]。
#[derive(Clone)]
pub struct S3ClientPool {
    max_entries: usize,
    state: Arc<Mutex<PoolState>>,
}

impl Default for S3ClientPool {
    fn default() -> Self {
        Self::new(DEFAULT_POOL_CAPACITY)
    }
}

impl S3ClientPool {
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            state: Arc::new(Mutex::new(PoolState {
                entries: HashMap::new(),
                clock: 0,
            })),
        }
    }

    /// 命中缓存时直接复用，否则按 `config` 构建新 S3 客户端并按 LRU 上限淘汰最久未用条目。
    pub fn get_or_open(&self, config: &S3Config) -> Result<ObjectStoreClient, ConfigError> {
        let key = BucketCacheKey::from_config(config);
        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.entries.contains_key(&key) {
                state.clock = state.clock.saturating_add(1);
                let seq = state.clock;
                if let Some(entry) = state.entries.get_mut(&key) {
                    entry.last_used_seq = seq;
                    return Ok(entry.client.clone());
                }
            }
        }

        let client = ObjectStoreClient::s3(config)?;
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.clock = state.clock.saturating_add(1);
        let seq = state.clock;
        if state.entries.len() >= self.max_entries && !state.entries.contains_key(&key) {
            if let Some(oldest_key) = state
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used_seq)
                .map(|(k, _)| k.clone())
            {
                state.entries.remove(&oldest_key);
            }
        }
        state.entries.insert(
            key,
            CachedClient {
                client: client.clone(),
                last_used_seq: seq,
            },
        );
        Ok(client)
    }

    /// 失效指定桶名的所有缓存客户端（例如租户轮换凭据或切换端点后）。
    pub fn invalidate_bucket(&self, bucket: &str) -> usize {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let before = state.entries.len();
        state.entries.retain(|key, _| key.bucket != bucket);
        before - state.entries.len()
    }

    pub fn clear(&self) {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .clear();
    }

    pub fn len(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entries
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::fingerprint_pair;

    #[test]
    fn credential_fingerprint_is_deterministic_and_length_prefixed() {
        assert_eq!(
            fingerprint_pair(b"ak", b"sk"),
            fingerprint_pair(b"ak", b"sk")
        );
        assert_ne!(
            fingerprint_pair(b"a\xff", b"b"),
            fingerprint_pair(b"a", b"\xffb")
        );
        assert_ne!(
            fingerprint_pair(b"ak1", b"sk"),
            fingerprint_pair(b"ak2", b"sk")
        );
    }
}
