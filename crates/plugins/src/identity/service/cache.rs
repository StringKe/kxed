//! 可选短 TTL `SessionReadCache`：鉴权读路径加速 + 停用/改密/强退毫秒级主动失效。

use crate::identity::model::SessionWithUser;
use parking_lot::RwLock;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone)]
struct CachedEntry {
    value: SessionWithUser,
    expires_at: Instant,
}

/// 进程内短 TTL 会话读缓存（默认关闭，开启后订阅 `IdentityEventBus` 撤销事件即时失效）。
#[derive(Clone)]
pub struct SessionReadCache {
    ttl: Duration,
    entries: Arc<RwLock<HashMap<String, CachedEntry>>>,
}

impl SessionReadCache {
    pub fn new(ttl: Duration) -> Self {
        Self {
            ttl,
            entries: Arc::new(RwLock::new(HashMap::new())),
        }
    }

    pub fn get(&self, token_hash: &str) -> Option<SessionWithUser> {
        let now = kxed_core::clock::instant();
        let guard = self.entries.read();
        let entry = guard.get(token_hash)?;
        (now < entry.expires_at).then(|| entry.value.clone())
    }

    pub fn insert(&self, token_hash: String, value: SessionWithUser) {
        let now = kxed_core::clock::instant();
        let mut guard = self.entries.write();
        if guard.len() > 16_384 {
            guard.retain(|_, v| now < v.expires_at);
        }
        guard.insert(
            token_hash,
            CachedEntry {
                value,
                expires_at: now + self.ttl,
            },
        );
    }

    pub fn invalidate_session(&self, session_id: i64) {
        self.entries
            .write()
            .retain(|_, v| v.value.session.id != session_id);
    }

    pub fn invalidate_user(&self, user_id: i64) {
        self.entries.write().retain(|_, v| {
            v.value.user.id != user_id && v.value.session.impersonator_user_id != Some(user_id)
        });
    }

    pub fn invalidate_realm(&self, realm_id: &str) {
        self.entries
            .write()
            .retain(|_, v| v.value.session.realm_id != realm_id);
    }

    pub fn invalidate_tenant(&self, tenant_id: &str) {
        self.entries
            .write()
            .retain(|_, v| v.value.session.tenant_id.as_deref() != Some(tenant_id));
    }

    pub fn clear(&self) {
        self.entries.write().clear();
    }
}
