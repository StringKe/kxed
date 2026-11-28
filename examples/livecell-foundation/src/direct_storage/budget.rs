//! 直传演示存储的容量与待消费签名预算：总字节与对象数超出上限时按 FIFO 淘汰最早条目。

use std::collections::{BTreeMap, HashMap};
use std::time::Instant;

pub(super) const MAX_STORED_BYTES: usize = 64 * 1024 * 1024;
pub(super) const MAX_STORED_OBJECTS: usize = 512;
const MAX_PENDING_GRANTS: usize = 512;

pub(super) struct Grant {
    sequence: u64,
    pub(super) content_type: String,
    pub(super) expires: Instant,
}

#[derive(Default)]
pub(super) struct Grants {
    by_key: HashMap<String, Grant>,
    order: BTreeMap<u64, String>,
    next: u64,
}

impl Grants {
    pub(super) fn issue(&mut self, key: String, content_type: String, expires: Instant) {
        let now = Instant::now();
        self.by_key.retain(|_, grant| {
            let alive = grant.expires > now;
            if !alive {
                self.order.remove(&grant.sequence);
            }
            alive
        });
        if let Some(prev) = self.by_key.remove(&key) {
            self.order.remove(&prev.sequence);
        }
        while self.by_key.len() >= MAX_PENDING_GRANTS {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            self.by_key.remove(&oldest);
        }
        let sequence = self.next;
        self.next += 1;
        self.order.insert(sequence, key.clone());
        self.by_key.insert(
            key,
            Grant {
                sequence,
                content_type,
                expires,
            },
        );
    }

    pub(super) fn take(&mut self, key: &str) -> Option<Grant> {
        let grant = self.by_key.remove(key)?;
        self.order.remove(&grant.sequence);
        Some(grant)
    }
}

struct StoredMeta {
    sequence: u64,
    size: usize,
}

pub(super) struct Budget {
    max_bytes: usize,
    max_objects: usize,
    objects: HashMap<String, StoredMeta>,
    order: BTreeMap<u64, String>,
    next: u64,
    bytes: usize,
}

impl Default for Budget {
    fn default() -> Self {
        Self::with_limits(MAX_STORED_BYTES, MAX_STORED_OBJECTS)
    }
}

impl Budget {
    pub(super) fn with_limits(max_bytes: usize, max_objects: usize) -> Self {
        Self {
            max_bytes,
            max_objects,
            objects: HashMap::new(),
            order: BTreeMap::new(),
            next: 0,
            bytes: 0,
        }
    }

    pub(super) fn reserve(&mut self, key: &str, size: usize) -> Vec<String> {
        if let Some(prev) = self.objects.remove(key) {
            self.bytes -= prev.size;
            self.order.remove(&prev.sequence);
        }
        let mut evicted = Vec::new();
        while self.objects.len() >= self.max_objects || self.bytes + size > self.max_bytes {
            let Some((_, oldest)) = self.order.pop_first() else {
                break;
            };
            if let Some(meta) = self.objects.remove(&oldest) {
                self.bytes -= meta.size;
                evicted.push(oldest);
            }
        }
        let sequence = self.next;
        self.next += 1;
        self.bytes += size;
        self.order.insert(sequence, key.to_owned());
        self.objects
            .insert(key.to_owned(), StoredMeta { sequence, size });
        evicted
    }

    pub(super) fn rollback(&mut self, key: &str) {
        if let Some(meta) = self.objects.remove(key) {
            self.bytes -= meta.size;
            self.order.remove(&meta.sequence);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Budget;
    use crate::direct_storage::{DemoStorage, MAX_OBJECT_BYTES};
    use kxed::axum::body::Bytes;
    use kxed::axum::http::header::CONTENT_TYPE;
    use kxed::axum::http::{HeaderMap, HeaderValue, StatusCode};
    use kxed::plugins::object_store::object_store::path::Path;
    use kxed::plugins::object_store::object_store::signer::{Method, SignedUrlOptions, Url};
    use kxed::plugins::object_store::object_store::ObjectStoreExt;
    use std::sync::{Arc, Mutex};

    fn storage_with(max_bytes: usize, max_objects: usize) -> DemoStorage {
        let storage = DemoStorage {
            budget: Arc::new(Mutex::new(Budget::with_limits(max_bytes, max_objects))),
            ..DemoStorage::default()
        };
        let _ = storage
            .origin
            .set(Url::parse("http://127.0.0.1:8080").unwrap());
        storage
    }

    fn sign_plain(storage: &DemoStorage, key: &str) {
        let mut opts = SignedUrlOptions::default();
        opts.signed_headers
            .insert(CONTENT_TYPE, HeaderValue::from_static("text/plain"));
        storage
            .sign(
                Method::PUT,
                &Path::from(key),
                kxed::testing::EVENT_LIMIT,
                &opts,
            )
            .unwrap();
    }

    fn headers() -> HeaderMap {
        let mut map = HeaderMap::new();
        map.insert(CONTENT_TYPE, HeaderValue::from_static("text/plain"));
        map
    }

    #[kxed::tokio::test]
    async fn oversized_puts_are_rejected_and_fifo_evicts_oldest_objects() {
        let storage = storage_with(12, 3);
        sign_plain(&storage, "big");
        let status = storage
            .put(
                "big".to_owned(),
                headers(),
                Bytes::from(vec![0u8; MAX_OBJECT_BYTES + 1]),
            )
            .await;
        assert_eq!(status, StatusCode::PAYLOAD_TOO_LARGE);

        for key in ["k1", "k2", "k3", "k4"] {
            sign_plain(&storage, key);
            let status = storage
                .put(key.to_owned(), headers(), Bytes::from_static(b"ab"))
                .await;
            assert_eq!(status, StatusCode::OK);
        }
        assert!(storage.store.head(&Path::from("k1")).await.is_err());
        assert!(storage.store.head(&Path::from("k2")).await.is_ok());

        sign_plain(&storage, "heavy");
        let status = storage
            .put(
                "heavy".to_owned(),
                headers(),
                Bytes::from_static(b"0123456789"),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        assert!(storage.store.head(&Path::from("k2")).await.is_err());
        assert!(storage.store.head(&Path::from("k3")).await.is_err());
        assert!(storage.store.head(&Path::from("k4")).await.is_ok());
        assert!(storage.store.head(&Path::from("heavy")).await.is_ok());
    }
}
