use crate::auth::stateful::token::digest;
use crate::auth::{AuthError, AuthSessionInfo, StoredAuthSession, UnavailableCause};
use crate::redis::fred::error::Error as FredError;
use crate::redis::fred::prelude::{
    ClientLike, Expiration, KeysInterface, SetOptions, SetsInterface,
};
use crate::redis::fred::types::config::Options;
use crate::redis::fred::types::{ClusterHash, CustomCommand};
use crate::redis::RedisPool;
use std::time::{Duration, Instant};

pub(crate) const DEFAULT_KEY_PREFIX: &str = "kxed";
pub(crate) const MAX_BODY_BYTES: usize = 32_768;
pub(crate) const MAX_SESSIONS_PER_SUBJECT: usize = 1_024;
pub(crate) const INDEX_TTL_SLACK_SECS: i64 = 60;
const LOCK_TTL_MS: i64 = 5_000;
const LOCK_WAIT_LIMIT: Duration = Duration::from_secs(4);
const LOCK_RETRY_BASE_MS: u64 = 8;
const LOCK_RETRY_CAP_MS: u64 = 64;

const RELEASE_LOCK_SCRIPT: &str = r#"if redis.call("GET", KEYS[1]) == ARGV[1] then return redis.call("DEL", KEYS[1]) end return 0"#;
const CAS_RECORD_SCRIPT: &str = r#"if redis.call("GET", KEYS[1]) == ARGV[1] then redis.call("SET", KEYS[1], ARGV[2], "EX", tonumber(ARGV[3])) return 1 end return 0"#;

pub(crate) fn is_valid_namespace(namespace: &str) -> bool {
    !namespace.is_empty()
        && namespace.len() <= 64
        && namespace
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub(crate) fn record_key(prefix: &str, namespace: &str, id: &str) -> String {
    format!("{prefix}:auth:{namespace}:rec:{id}")
}

pub(crate) fn subject_key(prefix: &str, namespace: &str, subject: &str) -> String {
    format!("{prefix}:auth:{namespace}:sub:{}", digest(subject))
}

pub(crate) fn lock_key(prefix: &str, namespace: &str, subject: &str) -> String {
    format!("{prefix}:auth:{namespace}:lock:{}", digest(subject))
}

pub(crate) fn record_ttl_secs(info: &AuthSessionInfo, now: i64) -> Option<i64> {
    let deadline = if info.idle_secs == 0 {
        info.expires_at
    } else {
        Ord::min(
            info.expires_at,
            info.last_seen_at.saturating_add(info.idle_secs as i64),
        )
    };
    let remaining = deadline.saturating_sub(now);
    (remaining > 0).then_some(remaining)
}

/// 返回记录的绝对剩余有效期，用于设置主体辅助 Set 索引的 TTL 以覆盖滑动续期全生命周期。
pub(crate) fn absolute_ttl_secs(info: &AuthSessionInfo, now: i64) -> Option<i64> {
    let remaining = info.expires_at.saturating_sub(now);
    (remaining > 0).then_some(remaining)
}

pub(crate) fn index_ttl_secs(current_ttl: i64, record_ttl: i64) -> i64 {
    let target = record_ttl.max(1).saturating_add(INDEX_TTL_SLACK_SECS);
    if current_ttl > target {
        current_ttl
    } else {
        target
    }
}

pub(crate) fn encode_record(
    session: &StoredAuthSession,
    now: i64,
) -> Result<(String, i64), AuthError> {
    let ttl_secs = record_ttl_secs(&session.info, now).ok_or(AuthError::Invalid)?;
    let body = serde_json::to_string(session).map_err(|_| AuthError::Invalid)?;
    if body.len() > MAX_BODY_BYTES {
        return Err(AuthError::Invalid);
    }
    Ok((body, ttl_secs))
}

pub(crate) async fn acquire_lock(pool: &RedisPool, key: &str) -> Result<String, AuthError> {
    let owner = random_lock_owner()?;
    let once = Options {
        max_attempts: Some(1),
        ..Options::default()
    };
    let deadline = Instant::now() + LOCK_WAIT_LIMIT;
    let mut backoff_ms = LOCK_RETRY_BASE_MS;
    loop {
        let reply: Option<String> = pool
            .with_options(&once)
            .set(
                key,
                owner.as_str(),
                Some(Expiration::PX(LOCK_TTL_MS)),
                Some(SetOptions::NX),
                false,
            )
            .await
            .map_err(unavailable)?;
        if reply.is_some() {
            return Ok(owner);
        }
        if Instant::now() >= deadline {
            return Err(AuthError::unavailable_detailed(
                UnavailableCause::StoreTimeout,
                "subject lock timed out",
            ));
        }
        tokio::time::sleep(Duration::from_millis(backoff_ms)).await;
        backoff_ms = (backoff_ms * 2).min(LOCK_RETRY_CAP_MS);
    }
}

pub(crate) async fn release_lock(pool: &RedisPool, key: String, owner: &str) {
    let command = CustomCommand::new_static("EVAL", ClusterHash::Offset(2), false);
    let args = vec![
        RELEASE_LOCK_SCRIPT.to_owned(),
        "1".to_owned(),
        key,
        owner.to_owned(),
    ];
    let _ = pool.custom::<i64, _>(command, args).await;
}

pub(crate) async fn with_lock<T, Fut>(
    pool: &RedisPool,
    lock_key: String,
    op: Fut,
) -> Result<T, AuthError>
where
    Fut: std::future::Future<Output = Result<T, AuthError>>,
{
    let owner = acquire_lock(pool, &lock_key).await?;
    let result = op.await;
    release_lock(pool, lock_key, &owner).await;
    result
}

pub(crate) async fn touch_record(
    pool: &RedisPool,
    rec_key: &str,
    id: &str,
    raw: &str,
    mut record: StoredAuthSession,
    now: i64,
) -> Result<Option<StoredAuthSession>, AuthError> {
    let mut touched = record.clone();
    touched.info.last_seen_at = now;
    if let Ok((updated, ttl_secs)) = encode_record(&touched, now) {
        match cas_record(pool, rec_key.to_owned(), raw, &updated, ttl_secs).await {
            Ok(true) => record.info.last_seen_at = now,
            Ok(false) => {
                let Some(fresh) = get_raw(pool, rec_key).await? else {
                    return Ok(None);
                };
                let fresh = StoredAuthSession::decode_body(&fresh, id)?;
                return Ok(fresh.is_active(now).then_some(fresh));
            }
            Err(_) => crate::auth::stateful::store::renew::failed("redis touch cas failed"),
        }
    }
    Ok(Some(record))
}

pub(crate) async fn cas_record(
    pool: &RedisPool,
    key: String,
    expected: &str,
    replacement: &str,
    ttl_secs: i64,
) -> Result<bool, AuthError> {
    let command = CustomCommand::new_static("EVAL", ClusterHash::Offset(2), false);
    let args = vec![
        CAS_RECORD_SCRIPT.to_owned(),
        "1".to_owned(),
        key,
        expected.to_owned(),
        replacement.to_owned(),
        ttl_secs.max(1).to_string(),
    ];
    let updated: i64 = pool.custom(command, args).await.map_err(unavailable)?;
    Ok(updated == 1)
}

pub(crate) async fn set_nx(
    pool: &RedisPool,
    key: String,
    body: String,
    ttl_secs: i64,
) -> Result<bool, AuthError> {
    let once = Options {
        max_attempts: Some(1),
        ..Options::default()
    };
    let created: Option<String> = pool
        .with_options(&once)
        .set(
            key,
            body,
            Some(Expiration::EX(ttl_secs)),
            Some(SetOptions::NX),
            false,
        )
        .await
        .map_err(unavailable)?;
    Ok(created.is_some())
}

pub(crate) async fn refresh_subject_ttl(
    pool: &RedisPool,
    sub_key: &str,
    record_ttl: i64,
) -> Result<(), AuthError> {
    let current: i64 = pool.ttl(sub_key).await.map_err(unavailable)?;
    let target = index_ttl_secs(current, record_ttl);
    if current < target {
        let _: bool = pool
            .expire(sub_key, target, None)
            .await
            .map_err(unavailable)?;
    }
    Ok(())
}

pub(crate) async fn get_raw(pool: &RedisPool, key: &str) -> Result<Option<String>, AuthError> {
    pool.get(key).await.map_err(unavailable)
}

pub(crate) async fn mget_raw(
    pool: &RedisPool,
    keys: &[String],
) -> Result<Vec<Option<String>>, AuthError> {
    if keys.is_empty() {
        return Ok(Vec::new());
    }
    pool.mget(keys.to_vec()).await.map_err(unavailable)
}

pub(crate) async fn del_key(pool: &RedisPool, key: &str) -> Result<(), AuthError> {
    let _: i64 = pool.del(key).await.map_err(unavailable)?;
    Ok(())
}

pub(crate) async fn del_keys(pool: &RedisPool, keys: &[String]) -> Result<(), AuthError> {
    if keys.is_empty() {
        return Ok(());
    }
    let _: i64 = pool.del(keys.to_vec()).await.map_err(unavailable)?;
    Ok(())
}

pub(crate) async fn smembers(pool: &RedisPool, sub_key: &str) -> Result<Vec<String>, AuthError> {
    pool.smembers(sub_key).await.map_err(unavailable)
}

pub(crate) async fn sadd_id(pool: &RedisPool, sub_key: &str, id: &str) -> Result<(), AuthError> {
    let _: i64 = pool.sadd(sub_key, id).await.map_err(unavailable)?;
    Ok(())
}

pub(crate) async fn srem_ids(
    pool: &RedisPool,
    sub_key: &str,
    ids: &[String],
) -> Result<(), AuthError> {
    if ids.is_empty() {
        return Ok(());
    }
    let _: i64 = pool
        .srem(sub_key, ids.to_vec())
        .await
        .map_err(unavailable)?;
    Ok(())
}

pub(crate) fn unavailable(error: FredError) -> AuthError {
    AuthError::unavailable_detailed(UnavailableCause::StoreQuery, format!("{:?}", error.kind()))
}

fn random_lock_owner() -> Result<String, AuthError> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|error| AuthError::unavailable_detailed(UnavailableCause::Entropy, error))?;
    Ok(const_hex::encode(bytes))
}
