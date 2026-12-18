//! 非 URL 筛选值（如大批量账号/ID 文本框）的短句柄快照仓：
//! URL 只携带 32 字符句柄 `<表>_fref=<token>`，使翻页、排序、浏览器回退与导出均能无缝携带同一批超大条件，同时避免 414 URI Too Long。
//! 每条快照绑定 `(viewer_scope, table)`，跨用户或跨租户不可读取；过期或缺失时由调用方（如导出）执行 fail-closed 拒绝。

use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// URL 查询参数中筛选快照短句柄键（`<表>_fref`）。
pub const KEY_FILTER_REF: &str = "fref";

/// 单个筛选值直接编码进 URL 的字节上限；超过时自动改走筛选快照句柄。
pub const MAX_URL_FILTER_VALUE_BYTES: usize = 2048;

const SNAPSHOT_TTL: Duration = Duration::from_secs(30 * 60);
const MAX_SNAPSHOTS: usize = 4096;

#[derive(Clone)]
struct SnapshotEntry {
    scope: String,
    table: String,
    filters: BTreeMap<String, Value>,
    expires_at: Instant,
}

struct Store {
    key: [u8; 32],
    entries: BTreeMap<String, SnapshotEntry>,
}

impl Store {
    fn new() -> Self {
        let mut key = [0u8; 32];
        let _ = getrandom::fill(&mut key);
        Self {
            key,
            entries: BTreeMap::new(),
        }
    }

    fn sweep(&mut self, now: Instant) {
        self.entries.retain(|_, entry| entry.expires_at > now);
    }

    fn token(&self, scope: &str, table: &str, filters: &BTreeMap<String, Value>) -> String {
        let mut hasher = blake3::Hasher::new_keyed(&self.key);
        hasher.update(scope.as_bytes());
        hasher.update(b"\0");
        hasher.update(table.as_bytes());
        hasher.update(b"\0");
        if let Ok(bytes) = serde_json::to_vec(filters) {
            hasher.update(&bytes);
        }
        let hash = hasher.finalize();
        let bytes = hash.as_bytes();
        let mut hex = String::with_capacity(32);
        for b in &bytes[..16] {
            use std::fmt::Write as _;
            let _ = write!(&mut hex, "{b:02x}");
        }
        hex
    }

    fn put(&mut self, scope: &str, table: &str, filters: BTreeMap<String, Value>) -> String {
        let now = Instant::now();
        let token = self.token(scope, table, &filters);
        let expires_at = now + SNAPSHOT_TTL;
        if let Some(existing) = self.entries.get_mut(&token) {
            existing.expires_at = expires_at;
            return token;
        }
        if self.entries.len() >= MAX_SNAPSHOTS {
            self.sweep(now);
            if self.entries.len() >= MAX_SNAPSHOTS {
                if let Some(oldest) = self
                    .entries
                    .iter()
                    .min_by_key(|(_, entry)| entry.expires_at)
                    .map(|(k, _)| k.clone())
                {
                    self.entries.remove(&oldest);
                }
            }
        }
        self.entries.insert(
            token.clone(),
            SnapshotEntry {
                scope: scope.to_owned(),
                table: table.to_owned(),
                filters,
                expires_at,
            },
        );
        token
    }

    fn get(&mut self, scope: &str, table: &str, token: &str) -> Option<BTreeMap<String, Value>> {
        let now = Instant::now();
        let expired = self
            .entries
            .get(token)
            .is_some_and(|entry| entry.expires_at <= now);
        if expired {
            self.entries.remove(token);
            return None;
        }
        let entry = self.entries.get_mut(token)?;
        if entry.scope != scope || entry.table != table {
            return None;
        }
        entry.expires_at = now + SNAPSHOT_TTL;
        Some(entry.filters.clone())
    }

    #[cfg(all(test, feature = "fly"))]
    fn remove(&mut self, token: &str) {
        self.entries.remove(token);
    }
}

fn global_store() -> &'static Mutex<Store> {
    static STORE: OnceLock<Mutex<Store>> = OnceLock::new();
    STORE.get_or_init(|| Mutex::new(Store::new()))
}

/// 将登录者身份归一为筛选快照的隔离作用域（租户 + 主体），防止跨用户或跨租户复用句柄。
pub fn viewer_scope(viewer: &crate::sdui::Viewer) -> String {
    let tenant = viewer.tenant().unwrap_or("");
    let subject = viewer.subject().unwrap_or("anonymous");
    format!("{tenant}\u{1f}{subject}")
}

pub(super) fn put_snapshot(scope: &str, table: &str, filters: BTreeMap<String, Value>) -> String {
    global_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .put(scope, table, filters)
}

pub(super) fn get_snapshot(
    scope: &str,
    table: &str,
    token: &str,
) -> Option<BTreeMap<String, Value>> {
    global_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .get(scope, table, token)
}

#[cfg(all(test, feature = "fly"))]
pub(crate) fn expire_snapshot_for_test(token: &str) {
    global_store()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .remove(token);
}
