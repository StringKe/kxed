use std::sync::Arc;
use std::time::Duration;

use fred::interfaces::{KeysInterface, SetsInterface};
use fred::types::{Expiration, SetOptions};

use crate::redis::script::{LuaScript, EXTEND_LOCK_SCRIPT, RELEASE_LOCK_SCRIPT};
use crate::redis::{escape_hash_tag, tagged_key, RedisError, RedisPool};

use super::types::{SlotLeaseError, SlotLeaseFuture, SlotLeaseStore};

/// 同槽原子刷新节点登记与心跳 TTL，避免先 `SADD` 后 `SET` 失败产生误判死节点。
static HEARTBEAT_NODE_SCRIPT: LuaScript = LuaScript::from_source(
    r#"redis.call("SADD", KEYS[1], ARGV[1])
redis.call("SET", KEYS[2], "1", "PX", ARGV[2])
return 1"#,
);

/// 同槽原子注销节点并清理其心跳键。
static FORGET_NODE_SCRIPT: LuaScript = LuaScript::from_source(
    r#"redis.call("SREM", KEYS[1], ARGV[1])
redis.call("DEL", KEYS[2])
return 1"#,
);

/// 单键原子抢占或同持有者续约死节点接管租约，消除 `SET NX` 与续约间的竞态窗口。
static HOLD_TAKEOVER_SCRIPT: LuaScript = LuaScript::from_source(
    r#"local cur = redis.call("GET", KEYS[1])
if (not cur) or cur == ARGV[1] then
    redis.call("SET", KEYS[1], ARGV[1], "PX", ARGV[2])
    return 1
end
return 0"#,
);

/// 基于 Redis/Valkey 与原子 Lua 脚本的分布式 [`SlotLeaseStore`]。
#[derive(Clone)]
pub struct RedisSlotLeaseStore {
    pool: Arc<RedisPool>,
    key_prefix: String,
}

impl RedisSlotLeaseStore {
    pub fn new(pool: Arc<RedisPool>, key_prefix: impl Into<String>) -> Self {
        Self {
            pool,
            key_prefix: key_prefix.into(),
        }
    }

    pub(super) fn epoch_key(&self, pool: &str, slot: u16) -> String {
        tagged_key(&self.key_prefix, pool, &format!("epoch:{slot}"))
    }

    pub(super) fn slot_key(&self, pool: &str, slot: u16) -> String {
        tagged_key(&self.key_prefix, pool, &format!("slot:{slot}"))
    }

    pub(super) fn nodes_key(&self, pool: &str) -> String {
        tagged_key(&self.key_prefix, pool, "nodes")
    }

    pub(super) fn node_key(&self, pool: &str, node_id: &str) -> String {
        tagged_key(
            &self.key_prefix,
            pool,
            &format!("node:{}", escape_hash_tag(node_id)),
        )
    }

    pub(super) fn takeover_key(&self, pool: &str, dead_node: &str) -> String {
        tagged_key(
            &self.key_prefix,
            pool,
            &format!("takeover:{}", escape_hash_tag(dead_node)),
        )
    }
}

fn ttl_ms(ttl: Duration) -> i64 {
    i64::try_from(ttl.as_millis().max(1)).unwrap_or(i64::MAX)
}

fn map_err(error: fred::error::Error) -> SlotLeaseError {
    SlotLeaseError::Redis(RedisError::from(error))
}

impl SlotLeaseStore for RedisSlotLeaseStore {
    fn next_epoch<'a>(&'a self, pool: &'a str, slot: u16) -> SlotLeaseFuture<'a, u64> {
        let key = self.epoch_key(pool, slot);
        Box::pin(async move {
            let value: i64 = self.pool.incr(&key).await.map_err(map_err)?;
            Ok(u64::try_from(value).unwrap_or(1))
        })
    }

    fn acquire_slot<'a>(
        &'a self,
        pool: &'a str,
        slot: u16,
        holder: &'a str,
        ttl: Duration,
    ) -> SlotLeaseFuture<'a, bool> {
        let key = self.slot_key(pool, slot);
        let holder = holder.to_owned();
        let ms = ttl_ms(ttl);
        Box::pin(async move {
            let reply: Option<String> = self
                .pool
                .set(
                    &key,
                    holder,
                    Some(Expiration::PX(ms)),
                    Some(SetOptions::NX),
                    false,
                )
                .await
                .map_err(map_err)?;
            Ok(reply.is_some())
        })
    }

    fn renew_slot<'a>(
        &'a self,
        pool: &'a str,
        slot: u16,
        holder: &'a str,
        ttl: Duration,
    ) -> SlotLeaseFuture<'a, bool> {
        let key = self.slot_key(pool, slot);
        let holder = holder.to_owned();
        let ms = ttl_ms(ttl).to_string();
        Box::pin(async move {
            let renewed: i64 = EXTEND_LOCK_SCRIPT
                .eval(self.pool.as_ref(), vec![key], vec![holder, ms])
                .await
                .map_err(map_err)?;
            Ok(renewed == 1)
        })
    }

    fn release_slot<'a>(
        &'a self,
        pool: &'a str,
        slot: u16,
        holder: &'a str,
    ) -> SlotLeaseFuture<'a, bool> {
        let key = self.slot_key(pool, slot);
        let holder = holder.to_owned();
        Box::pin(async move {
            let deleted: i64 = RELEASE_LOCK_SCRIPT
                .eval(self.pool.as_ref(), vec![key], vec![holder])
                .await
                .map_err(map_err)?;
            Ok(deleted == 1)
        })
    }

    fn slot_holder<'a>(&'a self, pool: &'a str, slot: u16) -> SlotLeaseFuture<'a, Option<String>> {
        let key = self.slot_key(pool, slot);
        Box::pin(async move { self.pool.get(&key).await.map_err(map_err) })
    }

    fn register_node<'a>(&'a self, pool: &'a str, node_id: &'a str) -> SlotLeaseFuture<'a, ()> {
        let key = self.nodes_key(pool);
        let node_id = node_id.to_owned();
        Box::pin(async move {
            let _: i64 = self.pool.sadd(&key, node_id).await.map_err(map_err)?;
            Ok(())
        })
    }

    fn heartbeat_node<'a>(
        &'a self,
        pool: &'a str,
        node_id: &'a str,
        ttl: Duration,
    ) -> SlotLeaseFuture<'a, ()> {
        let nodes_key = self.nodes_key(pool);
        let node_key = self.node_key(pool, node_id);
        let node_id = node_id.to_owned();
        let ms = ttl_ms(ttl).to_string();
        Box::pin(async move {
            let _: i64 = HEARTBEAT_NODE_SCRIPT
                .eval(
                    self.pool.as_ref(),
                    vec![nodes_key, node_key],
                    vec![node_id, ms],
                )
                .await
                .map_err(map_err)?;
            Ok(())
        })
    }

    fn list_nodes<'a>(&'a self, pool: &'a str) -> SlotLeaseFuture<'a, Vec<String>> {
        let key = self.nodes_key(pool);
        Box::pin(async move {
            let mut nodes: Vec<String> = self.pool.smembers(&key).await.map_err(map_err)?;
            nodes.sort();
            Ok(nodes)
        })
    }

    fn is_node_alive<'a>(&'a self, pool: &'a str, node_id: &'a str) -> SlotLeaseFuture<'a, bool> {
        let key = self.node_key(pool, node_id);
        Box::pin(async move {
            let exists: i64 = self.pool.exists(&key).await.map_err(map_err)?;
            Ok(exists > 0)
        })
    }

    fn forget_node<'a>(&'a self, pool: &'a str, node_id: &'a str) -> SlotLeaseFuture<'a, ()> {
        let nodes_key = self.nodes_key(pool);
        let node_key = self.node_key(pool, node_id);
        let node_id = node_id.to_owned();
        Box::pin(async move {
            let _: i64 = FORGET_NODE_SCRIPT
                .eval(self.pool.as_ref(), vec![nodes_key, node_key], vec![node_id])
                .await
                .map_err(map_err)?;
            Ok(())
        })
    }

    fn hold_takeover<'a>(
        &'a self,
        pool: &'a str,
        dead_node: &'a str,
        owner: &'a str,
        ttl: Duration,
    ) -> SlotLeaseFuture<'a, bool> {
        let key = self.takeover_key(pool, dead_node);
        let owner = owner.to_owned();
        let ms = ttl_ms(ttl).to_string();
        Box::pin(async move {
            let held: i64 = HOLD_TAKEOVER_SCRIPT
                .eval(self.pool.as_ref(), vec![key], vec![owner, ms])
                .await
                .map_err(map_err)?;
            Ok(held == 1)
        })
    }

    fn release_takeover<'a>(
        &'a self,
        pool: &'a str,
        dead_node: &'a str,
        owner: &'a str,
    ) -> SlotLeaseFuture<'a, ()> {
        let key = self.takeover_key(pool, dead_node);
        let owner = owner.to_owned();
        Box::pin(async move {
            let _: i64 = RELEASE_LOCK_SCRIPT
                .eval(self.pool.as_ref(), vec![key], vec![owner])
                .await
                .map_err(map_err)?;
            Ok(())
        })
    }
}
