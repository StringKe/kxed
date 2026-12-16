use crate::auth::config::is_valid_redis_key_prefix;
use crate::auth::stateful::store::redis_ops::{
    self, absolute_ttl_secs, del_key, del_keys, encode_record, get_raw, is_valid_namespace,
    mget_raw, sadd_id, smembers, srem_ids, unavailable, DEFAULT_KEY_PREFIX,
    MAX_SESSIONS_PER_SUBJECT,
};
use crate::auth::stateful::store::{evict_oldest_ids, replaced, should_touch};
use crate::auth::{
    AuthAudit, AuthError, AuthStore, LoginPolicy, RevokeScope, StoredAuthSession, UnavailableCause,
};
use crate::redis::fred::prelude::ClientLike;
use crate::redis::RedisPool;
use std::fmt;

const CAS_ATTEMPTS: usize = 4;

/// 基于 [`RedisPool`] 的集群共享认证记录存储（兼容 Redis 与 Valkey）；按 `key_prefix` 隔离应用、按 `namespace` 隔离守卫，不依赖 `KEYS *`。
#[derive(Clone)]
pub struct RedisAuthStore {
    pool: RedisPool,
    key_prefix: String,
    namespace: String,
}

impl fmt::Debug for RedisAuthStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RedisAuthStore")
            .field("key_prefix", &self.key_prefix)
            .field("namespace", &self.namespace)
            .finish()
    }
}

impl RedisAuthStore {
    /// 使用给定连接池与守卫命名空间构造存储（默认键前缀 `"kxed"`）；非法 `namespace` 返回 [`AuthError::Invalid`]。
    pub fn new(pool: RedisPool, namespace: impl Into<String>) -> Result<Self, AuthError> {
        let namespace = namespace.into();
        if !is_valid_namespace(&namespace) {
            return Err(AuthError::Invalid);
        }
        Ok(Self {
            pool,
            key_prefix: DEFAULT_KEY_PREFIX.to_owned(),
            namespace,
        })
    }

    /// 设置应用级键名前缀（如 `app.slug`）以隔离共享 Redis / Valkey 实例中的不同应用。
    pub fn with_key_prefix(mut self, prefix: impl Into<String>) -> Result<Self, AuthError> {
        let prefix = prefix.into();
        if !is_valid_redis_key_prefix(&prefix) {
            return Err(AuthError::Invalid);
        }
        self.key_prefix = prefix;
        Ok(self)
    }

    /// 返回当前生效的应用级键前缀。
    pub fn key_prefix(&self) -> &str {
        &self.key_prefix
    }

    /// 返回当前生效的守卫命名空间。
    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    pub(crate) fn record_key(&self, id: &str) -> String {
        redis_ops::record_key(&self.key_prefix, &self.namespace, id)
    }

    pub(crate) fn subject_key(&self, subject: &str) -> String {
        redis_ops::subject_key(&self.key_prefix, &self.namespace, subject)
    }

    pub(crate) fn lock_key(&self, subject: &str) -> String {
        redis_ops::lock_key(&self.key_prefix, &self.namespace, subject)
    }

    async fn issue_locked(
        &self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        now: i64,
        body: String,
        ttl_secs: i64,
    ) -> Result<(), AuthError> {
        let sub_key = self.subject_key(&session.principal.subject);
        let members = smembers(&self.pool, &sub_key).await?;
        let keys: Vec<String> = members.iter().map(|id| self.record_key(id)).collect();
        let raws = mget_raw(&self.pool, &keys).await?;
        let (mut stale, mut expired_keys, mut superseded) = (Vec::new(), Vec::new(), Vec::new());
        let mut active: Vec<(i64, String, Option<i64>)> = Vec::new();
        let mut max_index_ttl = absolute_ttl_secs(&session.info, now).unwrap_or(ttl_secs);
        for ((id, rec_key), raw_opt) in members.into_iter().zip(keys).zip(raws) {
            let Some(raw) = raw_opt else {
                stale.push(id);
                continue;
            };
            let existing = StoredAuthSession::decode_body(&raw, &id)?;
            if !existing.is_active(now) {
                expired_keys.push(rec_key);
                stale.push(id);
            } else if replaced(policy, &existing, &session) {
                superseded.push(id);
            } else {
                active.push((
                    existing.info.effective_created_at_ms(),
                    id,
                    absolute_ttl_secs(&existing.info, now),
                ));
            }
        }
        del_keys(&self.pool, &expired_keys).await?;
        srem_ids(&self.pool, &sub_key, &stale).await?;
        if active.len() >= limit {
            if !policy.is_evict_oldest() {
                return Err(AuthError::Capacity);
            }
            let evicted = evict_oldest_ids(
                active.iter().map(|(ts, id, _)| (*ts, id.clone())).collect(),
                limit,
            );
            active.retain(|(_, id, _)| !evicted.contains(id));
            superseded.extend(evicted);
        }
        for (_, _, rem) in active {
            if let Some(rem) = rem {
                max_index_ttl = max_index_ttl.max(rem);
            }
        }
        let rec_key = self.record_key(&session.info.id);
        if !redis_ops::set_nx(&self.pool, rec_key, body, ttl_secs).await? {
            return Err(AuthError::Capacity);
        }
        let superseded_keys: Vec<String> =
            superseded.iter().map(|id| self.record_key(id)).collect();
        del_keys(&self.pool, &superseded_keys).await?;
        srem_ids(&self.pool, &sub_key, &superseded).await?;
        sadd_id(&self.pool, &sub_key, &session.info.id).await?;
        redis_ops::refresh_subject_ttl(&self.pool, &sub_key, max_index_ttl).await
    }

    async fn replace_locked(
        &self,
        current: &str,
        session: StoredAuthSession,
        now: i64,
        body: String,
        ttl_secs: i64,
    ) -> Result<bool, AuthError> {
        let cur_key = self.record_key(current);
        let Some(raw) = get_raw(&self.pool, &cur_key).await? else {
            return Ok(false);
        };
        let existing = StoredAuthSession::decode_body(&raw, current)?;
        if !existing.is_active(now) || existing.principal.subject != session.principal.subject {
            return Ok(false);
        }
        let rec_key = self.record_key(&session.info.id);
        if !redis_ops::set_nx(&self.pool, rec_key, body, ttl_secs).await? {
            return Err(AuthError::Capacity);
        }
        del_key(&self.pool, &cur_key).await?;
        let sub_key = self.subject_key(&session.principal.subject);
        srem_ids(&self.pool, &sub_key, &[current.to_owned()]).await?;
        sadd_id(&self.pool, &sub_key, &session.info.id).await?;
        let index_ttl = absolute_ttl_secs(&session.info, now).unwrap_or(ttl_secs);
        redis_ops::refresh_subject_ttl(&self.pool, &sub_key, index_ttl).await?;
        Ok(true)
    }

    async fn revoke_locked(
        &self,
        subject: &str,
        scope: &RevokeScope,
        now: i64,
    ) -> Result<u64, AuthError> {
        let sub_key = self.subject_key(subject);
        let members = smembers(&self.pool, &sub_key).await?;
        if members.is_empty() {
            return Ok(0);
        }
        let keys: Vec<String> = members.iter().map(|id| self.record_key(id)).collect();
        let raws = mget_raw(&self.pool, &keys).await?;
        let (mut drop_ids, mut del_rec_keys, mut revoked) = (Vec::new(), Vec::new(), 0_u64);
        for ((id, rec_key), raw_opt) in members.into_iter().zip(keys).zip(raws) {
            let Some(raw) = raw_opt else {
                drop_ids.push(id);
                continue;
            };
            let record = StoredAuthSession::decode_body(&raw, &id)?;
            if !record.is_active(now) {
                del_rec_keys.push(rec_key);
                drop_ids.push(id);
            } else if scope.matches(&record.info) {
                del_rec_keys.push(rec_key);
                drop_ids.push(id);
                revoked += 1;
            }
        }
        del_keys(&self.pool, &del_rec_keys).await?;
        srem_ids(&self.pool, &sub_key, &drop_ids).await?;
        Ok(revoked)
    }
}

impl AuthStore for RedisAuthStore {
    async fn health(&self) -> Result<(), AuthError> {
        let _: String = self.pool.next().ping(None).await.map_err(unavailable)?;
        Ok(())
    }

    async fn issue(
        &self,
        session: StoredAuthSession,
        policy: LoginPolicy,
        limit: usize,
        audit: &AuthAudit,
    ) -> Result<(), AuthError> {
        if !(1..=MAX_SESSIONS_PER_SUBJECT).contains(&limit) {
            return Err(AuthError::Invalid);
        }
        let (body, ttl_secs) = encode_record(&session, audit.now)?;
        let lock_key = self.lock_key(&session.principal.subject);
        let owner = redis_ops::acquire_lock(&self.pool, &lock_key).await?;
        let result = self
            .issue_locked(session, policy, limit, audit.now, body, ttl_secs)
            .await;
        redis_ops::release_lock(&self.pool, lock_key, &owner).await;
        result
    }

    async fn replace(
        &self,
        current: &str,
        session: StoredAuthSession,
        audit: &AuthAudit,
    ) -> Result<bool, AuthError> {
        let (body, ttl_secs) = encode_record(&session, audit.now)?;
        let lock_key = self.lock_key(&session.principal.subject);
        let owner = redis_ops::acquire_lock(&self.pool, &lock_key).await?;
        let result = self
            .replace_locked(current, session, audit.now, body, ttl_secs)
            .await;
        redis_ops::release_lock(&self.pool, lock_key, &owner).await;
        result
    }

    async fn rebind(&self, id: &str, from: &str, to: &str, now: i64) -> Result<bool, AuthError> {
        let rec_key = self.record_key(id);
        for _ in 0..CAS_ATTEMPTS {
            let Some(raw) = get_raw(&self.pool, &rec_key).await? else {
                return Ok(false);
            };
            let mut record = StoredAuthSession::decode_body(&raw, id)?;
            if !record.is_active(now) || record.cookie_id.as_deref() != Some(from) {
                return Ok(false);
            }
            record.cookie_id = Some(to.to_owned());
            let (updated, ttl_secs) = encode_record(&record, now)?;
            if redis_ops::cas_record(&self.pool, rec_key.clone(), &raw, &updated, ttl_secs).await? {
                return Ok(true);
            }
        }
        Err(AuthError::unavailable_detailed(
            UnavailableCause::StoreQuery,
            "rebind cas exhausted",
        ))
    }

    async fn load(
        &self,
        id: &str,
        now: i64,
        touch: bool,
    ) -> Result<Option<StoredAuthSession>, AuthError> {
        let rec_key = self.record_key(id);
        let Some(raw) = get_raw(&self.pool, &rec_key).await? else {
            return Ok(None);
        };
        let mut record = StoredAuthSession::decode_body(&raw, id)?;
        if !record.is_active(now) {
            return Ok(None);
        }
        if touch && should_touch(&record.info, now) {
            let mut touched = record.clone();
            touched.info.last_seen_at = now;
            if let Ok((updated, ttl_secs)) = encode_record(&touched, now) {
                match redis_ops::cas_record(&self.pool, rec_key.clone(), &raw, &updated, ttl_secs)
                    .await
                {
                    Ok(true) => record.info.last_seen_at = now,
                    Ok(false) => {
                        let Some(fresh) = get_raw(&self.pool, &rec_key).await? else {
                            return Ok(None);
                        };
                        let fresh = StoredAuthSession::decode_body(&fresh, id)?;
                        return Ok(fresh.is_active(now).then_some(fresh));
                    }
                    Err(_) => crate::auth::stateful::store::renew::failed("redis touch cas failed"),
                }
            }
        }
        Ok(Some(record))
    }

    async fn list(&self, subject: &str, now: i64) -> Result<Vec<StoredAuthSession>, AuthError> {
        let sub_key = self.subject_key(subject);
        let members = smembers(&self.pool, &sub_key).await?;
        if members.is_empty() {
            return Ok(Vec::new());
        }
        let keys: Vec<String> = members.iter().map(|id| self.record_key(id)).collect();
        let raws = mget_raw(&self.pool, &keys).await?;
        let (mut active, mut stale) = (Vec::new(), Vec::new());
        for (id, raw_opt) in members.into_iter().zip(raws) {
            let Some(raw) = raw_opt else {
                stale.push(id);
                continue;
            };
            let record = StoredAuthSession::decode_body(&raw, &id)?;
            if record.is_active(now) {
                active.push(record);
                if active.len() > MAX_SESSIONS_PER_SUBJECT {
                    return Err(AuthError::Capacity);
                }
            } else {
                stale.push(id);
            }
        }
        let _ = srem_ids(&self.pool, &sub_key, &stale).await;
        Ok(active)
    }

    async fn revoke(
        &self,
        subject: &str,
        scope: RevokeScope,
        audit: &AuthAudit,
    ) -> Result<u64, AuthError> {
        let lock_key = self.lock_key(subject);
        let owner = redis_ops::acquire_lock(&self.pool, &lock_key).await?;
        let result = self.revoke_locked(subject, &scope, audit.now).await;
        redis_ops::release_lock(&self.pool, lock_key, &owner).await;
        result
    }

    async fn prune(&self, _now: i64, _limit: usize) -> Result<u64, AuthError> {
        Ok(0)
    }
}
