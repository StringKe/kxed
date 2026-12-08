//! 统一 Redis Lua 脚本定义与执行器（`EVALSHA` 优先，遇 `NOSCRIPT` 自动回退 `EVAL`）及原语共用校验工具。

use crate::redis::{RedisError, RedisPool};
use fred::prelude::{Error, Expiration, KeysInterface, LuaInterface, SetOptions};
use fred::types::{FromValue, MultipleKeys, MultipleValues};
use std::time::Duration;
use tokio::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LuaScript {
    pub(crate) lua: &'static str,
    pub(crate) sha1: &'static str,
}

/// 锁 key 值与持有者令牌一致时才删除，防止误删已过期的锁被他人接管后的新租约。
pub(crate) const RELEASE_LOCK_SCRIPT: LuaScript = LuaScript {
    lua: r#"if redis.call("GET", KEYS[1]) == ARGV[1] then return redis.call("DEL", KEYS[1]) end return 0"#,
    sha1: "bb69021340f0876bd55888dfc77dd19b7caf5a78",
};

/// 锁 key 值与持有者令牌一致时才刷新毫秒 TTL，防止锁过期后误续他人租约。
pub(crate) const EXTEND_LOCK_SCRIPT: LuaScript = LuaScript {
    lua: r#"if redis.call("GET", KEYS[1]) == ARGV[1] then return redis.call("PEXPIRE", KEYS[1], ARGV[2]) end return 0"#,
    sha1: "6d27bc457c9df84bca8d716661c4a679a1c7ae35",
};

/// 优先执行 `EVALSHA`，服务端未缓存脚本返回 `NOSCRIPT` 时自动回退 `EVAL` 并重新缓存。
pub(crate) async fn eval_script<R, K, V>(
    pool: &RedisPool,
    script: &LuaScript,
    keys: K,
    args: V,
) -> Result<R, Error>
where
    R: FromValue,
    K: Into<MultipleKeys> + Send,
    V: TryInto<MultipleValues> + Send,
    V::Error: Into<Error> + Send,
{
    let keys: MultipleKeys = keys.into();
    let args: MultipleValues = args.try_into().map_err(Into::into)?;
    match pool.evalsha(script.sha1, keys.clone(), args.clone()).await {
        Err(error) if error.details().starts_with("NOSCRIPT") => {
            pool.eval(script.lua, keys, args).await
        }
        outcome => outcome,
    }
}

impl LuaScript {
    /// 严格单键执行（`KEYS` 长度恒为 1），100% 兼容 Redis Cluster 无 `CROSSSLOT` 风险。
    pub(crate) async fn run(
        &self,
        pool: &RedisPool,
        key: String,
        args: Vec<String>,
    ) -> Result<i64, Error> {
        eval_script(pool, self, vec![key], args).await
    }
}

pub(crate) fn build_key(prefix: &str, key: &str) -> Result<String, RedisError> {
    if key.is_empty() {
        return Err(RedisError::Rejected);
    }
    Ok(format!("{prefix}:{key}"))
}

pub(crate) fn ttl_px(ttl: Duration) -> Result<i64, RedisError> {
    if ttl.is_zero() {
        return Err(RedisError::Rejected);
    }
    let millis = ttl.as_millis();
    if millis > i64::MAX as u128 {
        return Err(RedisError::Rejected);
    }
    Ok((millis as i64).max(1))
}

pub(crate) fn memory_deadline(now: Instant, px: i64) -> Result<Instant, RedisError> {
    let millis = u64::try_from(px).map_err(|_| RedisError::Rejected)?;
    now.checked_add(Duration::from_millis(millis))
        .ok_or(RedisError::Rejected)
}

pub(crate) fn format_namespace_prefix(namespace: &str, segment: &str) -> String {
    let trimmed = namespace.trim().trim_end_matches(':');
    if trimmed.is_empty() {
        format!("kxed:{segment}")
    } else {
        format!("{trimmed}:{segment}")
    }
}

pub(crate) fn normalize_prefix(prefix: &str, default: &str) -> String {
    let trimmed = prefix.trim().trim_end_matches(':');
    if trimmed.is_empty() {
        default.to_owned()
    } else {
        trimmed.to_owned()
    }
}

pub(crate) fn generate_lock_token() -> Result<String, RedisError> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| RedisError::Unavailable)?;
    Ok(const_hex::encode(bytes))
}

pub(crate) async fn acquire_redis_lock(
    pool: &RedisPool,
    full_key: &str,
    token: &str,
    px: i64,
) -> Result<bool, RedisError> {
    let reply: Result<Option<String>, _> = pool
        .set(
            full_key,
            token,
            Some(Expiration::PX(px)),
            Some(SetOptions::NX),
            false,
        )
        .await;
    match reply.map_err(RedisError::from) {
        Ok(written) => Ok(written.is_some()),
        Err(RedisError::Indeterminate) => {
            let stored: Option<String> = pool.get(full_key).await.map_err(RedisError::from)?;
            Ok(stored.as_deref() == Some(token))
        }
        Err(error) => Err(error),
    }
}

pub(crate) async fn release_redis_lock(
    pool: &RedisPool,
    full_key: &str,
    token: &str,
) -> Result<bool, RedisError> {
    RELEASE_LOCK_SCRIPT
        .run(pool, full_key.to_owned(), vec![token.to_owned()])
        .await
        .map(|deleted| deleted == 1)
        .map_err(RedisError::from)
}
