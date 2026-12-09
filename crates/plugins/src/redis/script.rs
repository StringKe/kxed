//! 统一 Redis Lua 脚本定义与执行器（`EVALSHA` 优先，遇 `NOSCRIPT` 自动回退 `EVAL`）。

#[cfg(feature = "batch-ingest-redis")]
use crate::redis::RedisPool;
#[cfg(feature = "batch-ingest-redis")]
use fred::prelude::Error;
#[cfg(feature = "batch-ingest-redis")]
use fred::types::{FromValue, MultipleKeys, MultipleValues};
#[allow(unused_imports)]
pub(crate) use kxed_core::redis_script::LuaScript;

#[cfg(any(feature = "session-redis", feature = "cache-redis"))]
pub(crate) const RELEASE_LOCK_LUA: &str =
    r#"if redis.call("GET", KEYS[1]) == ARGV[1] then return redis.call("DEL", KEYS[1]) end return 0"#;

/// 锁 key 值与持有者令牌一致时才删除，防止误删已过期的锁被他人接管后的新租约。
#[cfg(any(feature = "session-redis", feature = "cache-redis"))]
pub(crate) static RELEASE_LOCK_SCRIPT: LuaScript =
    LuaScript::new(RELEASE_LOCK_LUA, "bb69021340f0876bd55888dfc77dd19b7caf5a78");

/// 锁 key 值与持有者令牌一致时才刷新毫秒 TTL，防止锁过期后误续他人租约。
#[cfg(feature = "cache-redis")]
pub(crate) static EXTEND_LOCK_SCRIPT: LuaScript = LuaScript::new(
    r#"if redis.call("GET", KEYS[1]) == ARGV[1] then return redis.call("PEXPIRE", KEYS[1], ARGV[2]) end return 0"#,
    "6d27bc457c9df84bca8d716661c4a679a1c7ae35",
);

/// 优先执行 `EVALSHA`，服务端未缓存脚本返回 `NOSCRIPT` 时自动回退 `EVAL` 并重新缓存。
#[cfg(feature = "batch-ingest-redis")]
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
    script.eval(pool, keys, args).await
}
