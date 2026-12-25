use crate::redis::RedisPool;
use crate::redis::escape_hash_tag;
use crate::redis::fred::prelude::{ClientLike, Expiration, KeysInterface, SetOptions};
use crate::redis::fred::types::config::Options;
use crate::redis::fred::types::scan::Scanner;
#[cfg(test)]
use crate::redis::script::RELEASE_LOCK_LUA;
use crate::redis::script::RELEASE_LOCK_SCRIPT;
use crate::session::{LoadedRecord, SessionBackend, SessionKey, StoredRecord};
use futures_util::stream::{BoxStream, StreamExt};
use std::time::Duration;
use tower_sessions_core::session_store::{self, Error};

const DEFAULT_NAMESPACE: &str = "kxed";
const SCAN_PAGE: u32 = 1_000;
#[cfg(test)]
pub(crate) const RELEASE: &str = RELEASE_LOCK_LUA;
/// `RELEASE` 脚本的预计算 SHA-1，由 Redis 集成测试核对。
pub(crate) const RELEASE_SHA1: &str = "bb69021340f0876bd55888dfc77dd19b7caf5a78";

/// 基于 [`RedisPool`] 的集群共享会话存储后端。
/// 读取通过 `GETRANGE` 最多拉取 `max_bytes + 1` 字节以拦截超限记录，过期由服务端 `EXAT` 自动回收。
#[derive(Clone, Debug)]
pub struct RedisSessionStore {
    pool: RedisPool,
    key_prefix: String,
    scan_pattern: String,
    lease_prefix: String,
}

impl RedisSessionStore {
    /// 使用给定的 Redis 连接池构造存储后端（默认命名空间 `kxed`）。
    pub fn new(pool: RedisPool) -> Self {
        Self::with_namespace(pool, DEFAULT_NAMESPACE)
    }

    /// 使用指定的命名空间前缀构造存储后端（会话键 `<ns>:session:{<key>}`、租约键 `<ns>:session_lease:{<key>}`）。
    /// 同一会话的数据键与租约键通过 `{<key>}` 绑定同一 Cluster 槽位，同时各会话仍按独立哈希均匀分片。
    pub fn with_namespace(pool: RedisPool, namespace: impl Into<String>) -> Self {
        let (key_prefix, scan_pattern, lease_prefix) = build_prefixes(&namespace.into());
        Self {
            pool,
            key_prefix,
            scan_pattern,
            lease_prefix,
        }
    }

    /// 返回当前生效的会话键前缀（如 `kxed:session:` 或 `<slug>:session:`）。
    pub fn key_prefix(&self) -> &str {
        &self.key_prefix
    }

    /// 返回指定会话的记录键名（`<ns>:session:{<session>}`）。
    pub fn record_key(&self, session: SessionKey) -> String {
        format!("{}{{{session}}}", self.key_prefix)
    }

    /// 返回指定会话的租约键名（`<ns>:session_lease:{<session>}`），与 [`Self::record_key`] 位于同一 Cluster 槽位。
    pub fn lease_key(&self, session: SessionKey) -> String {
        format!("{}{{{session}}}", self.lease_prefix)
    }

    fn key(&self, session: SessionKey) -> String {
        self.record_key(session)
    }
}

fn build_prefixes(namespace: &str) -> (String, String, String) {
    let ns = if namespace.is_empty() {
        DEFAULT_NAMESPACE.to_owned()
    } else {
        escape_hash_tag(namespace)
    };
    (
        format!("{ns}:session:"),
        format!("{ns}:session:*"),
        // 独立于 scan_pattern 前缀，避免 session stat 将并发租约计入会话数。
        format!("{ns}:session_lease:"),
    )
}

async fn set(
    client: &(impl KeysInterface + Sync),
    key: String,
    record: &StoredRecord,
    options: SetOptions,
) -> session_store::Result<bool> {
    let expire = Expiration::EXAT(record.expiry.unix_timestamp());
    let reply = client
        .set::<Option<String>, _, _>(
            key,
            record.bytes.as_slice(),
            Some(expire),
            Some(options),
            false,
        )
        .await
        .map_err(backend_error)?;
    Ok(reply.is_some())
}

fn backend_error(error: impl std::fmt::Display) -> Error {
    Error::Backend(error.to_string())
}

impl SessionBackend for RedisSessionStore {
    /// `SET NX` 限制最多发送一次：若网络断连后自动重发会误判自己刚写入的键为冲突，因此断连直接按后端不可用返回。
    async fn create(
        &self,
        session: SessionKey,
        record: &StoredRecord,
    ) -> session_store::Result<bool> {
        let once = Options {
            max_attempts: Some(1),
            ..Options::default()
        };
        set(
            &self.pool.with_options(&once),
            self.key(session),
            record,
            SetOptions::NX,
        )
        .await
    }

    /// 使用 `SET XX` 仅覆盖仍存在的键，防止登出删除后并发请求的晚到写入恢复会话。
    async fn save(&self, session: SessionKey, record: &StoredRecord) -> session_store::Result<()> {
        set(&self.pool, self.key(session), record, SetOptions::XX)
            .await
            .map(|_| ())
    }

    async fn load(
        &self,
        session: SessionKey,
        max_bytes: usize,
    ) -> session_store::Result<LoadedRecord> {
        let bytes = self
            .pool
            .getrange::<Option<Vec<u8>>, _>(self.key(session), 0, max_bytes)
            .await
            .map_err(backend_error)?;
        Ok(match bytes {
            None => LoadedRecord::Missing,
            Some(bytes) if bytes.is_empty() => LoadedRecord::Missing,
            Some(bytes) if bytes.len() > max_bytes => LoadedRecord::Oversized,
            Some(bytes) => LoadedRecord::Encoded(bytes),
        })
    }

    async fn delete(&self, session: SessionKey) -> session_store::Result<()> {
        self.pool
            .del::<(), _>(self.key(session))
            .await
            .map_err(backend_error)
    }

    /// 通过 `SCAN` 遍历全部 `<ns>:session:*` 键（Cluster 模式逐个主节点扫描），耗时与总键数成正比，仅面向低频运维统计。
    async fn count(&self) -> session_store::Result<Option<u64>> {
        let client = self.pool.next_connected();
        let pattern = self.scan_pattern.as_str();
        let mut pages: BoxStream<'_, _> = if client.is_clustered() {
            client.scan_cluster(pattern, Some(SCAN_PAGE), None).boxed()
        } else {
            client.scan(pattern, Some(SCAN_PAGE), None).boxed()
        };
        let mut total = 0_u64;
        while let Some(page) = pages.next().await {
            let mut page = page.map_err(backend_error)?;
            total += page.take_results().map_or(0, |keys| keys.len() as u64);
            Scanner::next(page);
        }
        Ok(Some(total))
    }

    fn supports_lease(&self) -> bool {
        true
    }

    /// `SET NX PX` 限制只发一次，防止回复丢失后自动重发命中自身刚写入的租约而误判忙碌。
    async fn try_lease(
        &self,
        session: SessionKey,
        owner: u128,
        lease_duration: Duration,
    ) -> session_store::Result<bool> {
        let once = Options {
            max_attempts: Some(1),
            ..Options::default()
        };
        let lease_ms = i64::try_from(lease_duration.as_millis())
            .unwrap_or(i64::MAX)
            .max(1);
        let reply = self
            .pool
            .with_options(&once)
            .set::<Option<String>, _, _>(
                self.lease_key(session),
                owner_text(owner),
                Some(Expiration::PX(lease_ms)),
                Some(SetOptions::NX),
                false,
            )
            .await
            .map_err(backend_error)?;
        Ok(reply.is_some())
    }

    /// 优先执行 `EVALSHA` 原子比对 `owner` 后删除，遇 `NOSCRIPT` 时回退 `EVAL` 并在目标槽位节点缓存脚本。
    async fn release_lease(&self, session: SessionKey, owner: u128) -> session_store::Result<()> {
        self.release_by(RELEASE_SHA1, session, owner).await
    }
}

impl RedisSessionStore {
    pub(crate) async fn release_by(
        &self,
        sha1: &str,
        session: SessionKey,
        owner: u128,
    ) -> session_store::Result<()> {
        let (key, owner) = (self.lease_key(session), owner_text(owner));
        RELEASE_LOCK_SCRIPT
            .eval_with_sha::<_, i64, _, _>(&self.pool, sha1, vec![key], vec![owner])
            .await
            .map(|_| ())
            .map_err(backend_error)
    }
}

fn owner_text(owner: u128) -> String {
    format!("{owner:032x}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::redis::fred::util::redis_keyslot;
    use std::collections::BTreeSet;
    use tower_sessions_core::session::Id;

    #[test]
    fn record_and_lease_keys_co_locate_per_session_and_escape_namespace() {
        for ns in ["", "kxed", "{prod}", "a}b{c", "pct%7Bns%7D"] {
            let (key_prefix, scan_pattern, lease_prefix) = build_prefixes(ns);
            assert!(!key_prefix.contains('{') && !key_prefix.contains('}'));
            assert!(!lease_prefix.contains('{') && !lease_prefix.contains('}'));
            let expected_scan_base = scan_pattern.strip_suffix('*').unwrap();

            let mut slots = BTreeSet::new();
            for _ in 0..64 {
                let session = SessionKey::of(&Id::default());
                let record = format!("{key_prefix}{{{session}}}");
                let lease = format!("{lease_prefix}{{{session}}}");
                assert!(record.starts_with(expected_scan_base));
                assert!(!lease.starts_with(expected_scan_base));
                let slot = redis_keyslot(record.as_bytes());
                assert_eq!(slot, redis_keyslot(lease.as_bytes()));
                slots.insert(slot);
            }
            assert!(
                slots.len() > 16,
                "sessions under `{ns}` must shard across cluster slots: {slots:?}"
            );
        }
    }
}
