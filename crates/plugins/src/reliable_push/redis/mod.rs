//! Redis 后端：序号用 `INCR`，日志项以 `<seq>:<json>` 经 `RPUSH` + `LTRIM` + `EXPIRE` 在单个 Lua 脚本内原子写入，因此跨进程、进程重启后仍按真实单调序号补发，无活跃写入的孤儿 topic 到期自动回收。

use crate::redis::fred::prelude::LuaInterface;
use crate::redis::{redis_error_of, RedisPool};
use futures_util::future::BoxFuture;
use kxed_core::{AppCtx, AppErr};
use kxed_runtime::procedure::{ReliablePush, Replay, TopicEvent};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::time::Duration;

const APPEND: &str = r#"
local seq = redis.call('INCR', KEYS[1])
local epoch = redis.call('GET', KEYS[3])
if seq == 1 or not epoch or epoch == '' then
    epoch = ARGV[4]
    redis.call('SET', KEYS[3], epoch)
end
redis.call('RPUSH', KEYS[2], tostring(seq) .. ':' .. ARGV[1])
redis.call('LTRIM', KEYS[2], -tonumber(ARGV[2]), -1)
redis.call('EXPIRE', KEYS[1], tonumber(ARGV[3]))
redis.call('EXPIRE', KEYS[2], tonumber(ARGV[3]))
redis.call('EXPIRE', KEYS[3], tonumber(ARGV[3]))
return { tostring(seq), epoch }
"#;

const REPLAY: &str = r#"
local out = { redis.call('GET', KEYS[1]) or '0', redis.call('GET', KEYS[3]) or '' }
local items = redis.call('LRANGE', KEYS[2], 0, -1)
for i = 1, #items do
    out[i + 2] = items[i]
end
return out
"#;

#[derive(Serialize, Deserialize)]
struct StoredPayload {
    name: String,
    payload: Value,
}

pub(crate) struct RedisPush {
    pool: RedisPool,
    retention: usize,
    ttl_secs: u64,
    prefix: String,
}

impl RedisPush {
    pub(crate) fn new(pool: RedisPool, retention: usize, ttl: Duration, prefix: String) -> Self {
        Self {
            pool,
            retention,
            ttl_secs: ttl_to_redis_secs(ttl),
            prefix,
        }
    }

    fn seq_key(&self, topic: &str) -> String {
        seq_key_for(&self.prefix, topic)
    }

    fn log_key(&self, topic: &str) -> String {
        log_key_for(&self.prefix, topic)
    }

    fn epoch_key(&self, topic: &str) -> String {
        epoch_key_for(&self.prefix, topic)
    }
}

fn ttl_to_redis_secs(ttl: Duration) -> u64 {
    ttl.as_secs().max(1)
}

/// 转义 Cluster hash tag 保留字符，保证任意 topic（含 `{`/`}`/`%` 或空串）都能落入唯一且非空的同槽位标签。
fn escape_hash_tag(topic: &str) -> String {
    let mut escaped = String::with_capacity(topic.len());
    for ch in topic.chars() {
        match ch {
            '%' => escaped.push_str("%25"),
            '{' => escaped.push_str("%7B"),
            '}' => escaped.push_str("%7D"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

fn seq_key_for(prefix: &str, topic: &str) -> String {
    format!("{prefix}{{topic:{}}}:seq", escape_hash_tag(topic))
}

fn log_key_for(prefix: &str, topic: &str) -> String {
    format!("{prefix}{{topic:{}}}:log", escape_hash_tag(topic))
}

fn epoch_key_for(prefix: &str, topic: &str) -> String {
    format!("{prefix}{{topic:{}}}:epoch", escape_hash_tag(topic))
}

fn encode_payload(name: String, payload: Value) -> Result<String, AppErr> {
    serde_json::to_string(&StoredPayload { name, payload }).map_err(AppErr::internal)
}

fn decode_entry(raw: &str, epoch: Option<&str>) -> Option<TopicEvent> {
    let (seq_raw, json_raw) = raw.split_once(':')?;
    let seq = seq_raw.parse::<u64>().ok().filter(|&seq| seq > 0)?;
    let stored = serde_json::from_str::<StoredPayload>(json_raw).ok()?;
    Some(TopicEvent {
        seq,
        epoch: epoch.map(str::to_owned),
        name: stored.name,
        payload: stored.payload,
    })
}

fn replay_from_snapshot(
    current_seq: u64,
    current_epoch: Option<&str>,
    entries: &[String],
    after: u64,
    client_epoch: Option<&str>,
    limit: usize,
) -> Replay {
    let epoch = current_epoch
        .filter(|value| !value.is_empty())
        .map(str::to_owned);
    if client_epoch.is_some() && epoch.as_deref() != client_epoch {
        return Replay {
            events: Vec::new(),
            lagged: true,
            epoch,
        };
    }
    let mut events = Vec::new();
    let mut first = None;
    let mut last = None;
    for entry in entries {
        let Some(event) = decode_entry(entry, epoch.as_deref()) else {
            continue;
        };
        first.get_or_insert(event.seq);
        last = Some(event.seq);
        if event.seq > after && events.len() < limit {
            events.push(event);
        }
    }
    let highest = last.map_or(current_seq, |last| last.max(current_seq));
    if after > highest {
        return Replay {
            events: Vec::new(),
            lagged: true,
            epoch,
        };
    }
    if after == highest {
        return Replay {
            events: Vec::new(),
            lagged: false,
            epoch,
        };
    }
    let truncated = match first {
        Some(first) => first > 1 && after < first - 1,
        None => highest > 0 && after < highest,
    };
    // 同代缺号检测：若窗口首项未紧接 after+1、中间跳号或尾部缺失至 highest，均判 lagged。
    let gap = limit > 0
        && (events.is_empty()
            || events[0].seq != after + 1
            || events.windows(2).any(|w| w[1].seq != w[0].seq + 1)
            || (events.len() < limit && events.last().is_some_and(|e| e.seq < highest)));
    let more = if limit == 0 {
        highest > after
    } else {
        events.len() == limit && events.last().is_some_and(|event| event.seq < highest)
    };
    Replay {
        events,
        lagged: truncated || gap || more,
        epoch,
    }
}

impl ReliablePush for RedisPush {
    fn append(
        &self,
        ctx: AppCtx,
        topic: String,
        name: String,
        payload: Value,
    ) -> BoxFuture<'static, Result<u64, AppErr>> {
        let future = self.append_with_epoch(ctx, topic, name, payload);
        Box::pin(async move { Ok(future.await?.0) })
    }

    fn append_with_epoch(
        &self,
        _ctx: AppCtx,
        topic: String,
        name: String,
        payload: Value,
    ) -> BoxFuture<'static, Result<(u64, Option<String>), AppErr>> {
        let pool = self.pool.clone();
        let (seq_key, log_key, epoch_key) = (
            self.seq_key(&topic),
            self.log_key(&topic),
            self.epoch_key(&topic),
        );
        let retention = self.retention;
        let ttl_secs = self.ttl_secs;
        let candidate_epoch = super::new_epoch();
        Box::pin(async move {
            let entry = encode_payload(name, payload)?;
            let raw: Vec<String> = pool
                .eval(
                    APPEND,
                    vec![seq_key, log_key, epoch_key],
                    vec![
                        entry,
                        retention.to_string(),
                        ttl_secs.to_string(),
                        candidate_epoch,
                    ],
                )
                .await
                .map_err(redis_error_of)?;
            let seq = raw
                .first()
                .and_then(|value| value.parse::<u64>().ok())
                .ok_or_else(|| {
                    AppErr::internal("reliable_push Redis APPEND returned invalid seq")
                })?;
            let epoch = raw.get(1).filter(|value| !value.is_empty()).cloned();
            Ok((seq, epoch))
        })
    }

    fn replay(
        &self,
        ctx: AppCtx,
        topic: String,
        after: u64,
        limit: usize,
    ) -> BoxFuture<'static, Result<Replay, AppErr>> {
        self.replay_with_epoch(ctx, topic, after, None, limit)
    }

    fn replay_with_epoch(
        &self,
        _ctx: AppCtx,
        topic: String,
        after: u64,
        epoch: Option<String>,
        limit: usize,
    ) -> BoxFuture<'static, Result<Replay, AppErr>> {
        let pool = self.pool.clone();
        let (seq_key, log_key, epoch_key) = (
            self.seq_key(&topic),
            self.log_key(&topic),
            self.epoch_key(&topic),
        );
        Box::pin(async move {
            let raw: Vec<String> = pool
                .eval(
                    REPLAY,
                    vec![seq_key, log_key, epoch_key],
                    Vec::<String>::new(),
                )
                .await
                .map_err(redis_error_of)?;
            let current_seq = raw
                .first()
                .and_then(|head| head.parse::<u64>().ok())
                .unwrap_or(0);
            let current_epoch = raw.get(1).map(String::as_str);
            let entries = raw.get(2..).unwrap_or_default();
            Ok(replay_from_snapshot(
                current_seq,
                current_epoch,
                entries,
                after,
                epoch.as_deref(),
                limit,
            ))
        })
    }
}

#[cfg(test)]
mod tests;
