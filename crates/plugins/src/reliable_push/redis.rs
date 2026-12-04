//! Redis 后端：序号用 `INCR`，日志项以 `<seq>:<json>` 经 `RPUSH` + `LTRIM` + `EXPIRE` 在单个 Lua 脚本内原子写入，因此跨进程、进程重启后仍按真实单调序号补发，无活跃写入的孤儿 topic 到期自动回收。

use crate::redis::fred::prelude::LuaInterface;
use crate::redis::{redis_error_of, RedisPool};
use futures_util::future::BoxFuture;
use kxed_core::{AppCtx, AppErr};
use kxed_runtime::procedure::{ReliablePush, Replay, TopicEvent};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// 每次写入刷新的键存活秒数（24 小时），防动态 topic 键永久残留。
const TOPIC_TTL_SECS: u64 = 86_400;

const APPEND: &str = r#"
local seq = redis.call('INCR', KEYS[1])
redis.call('RPUSH', KEYS[2], tostring(seq) .. ':' .. ARGV[1])
redis.call('LTRIM', KEYS[2], -tonumber(ARGV[2]), -1)
redis.call('EXPIRE', KEYS[1], tonumber(ARGV[3]))
redis.call('EXPIRE', KEYS[2], tonumber(ARGV[3]))
return seq
"#;

const REPLAY: &str = r#"
local out = { redis.call('GET', KEYS[1]) or '0' }
local items = redis.call('LRANGE', KEYS[2], 0, -1)
for i = 1, #items do
    out[i + 1] = items[i]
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
    prefix: String,
}

impl RedisPush {
    pub(crate) fn new(pool: RedisPool, retention: usize, prefix: String) -> Self {
        Self {
            pool,
            retention,
            prefix,
        }
    }

    fn seq_key(&self, topic: &str) -> String {
        seq_key_for(&self.prefix, topic)
    }

    fn log_key(&self, topic: &str) -> String {
        log_key_for(&self.prefix, topic)
    }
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

fn encode_payload(name: String, payload: Value) -> Result<String, AppErr> {
    serde_json::to_string(&StoredPayload { name, payload }).map_err(AppErr::internal)
}

fn decode_entry(raw: &str) -> Option<TopicEvent> {
    let (seq_raw, json_raw) = raw.split_once(':')?;
    let seq = seq_raw.parse::<u64>().ok().filter(|&seq| seq > 0)?;
    let stored = serde_json::from_str::<StoredPayload>(json_raw).ok()?;
    Some(TopicEvent {
        seq,
        name: stored.name,
        payload: stored.payload,
    })
}

fn replay_from_snapshot(current_seq: u64, entries: &[String], after: u64, limit: usize) -> Replay {
    let mut events = Vec::new();
    let mut first = None;
    let mut last = None;
    for entry in entries {
        let Some(event) = decode_entry(entry) else {
            continue;
        };
        first.get_or_insert(event.seq);
        last = Some(event.seq);
        if event.seq > after && events.len() < limit {
            events.push(event);
        }
    }
    let highest = last.map_or(current_seq, |last| last.max(current_seq));
    let truncated = match first {
        Some(first) => first > 1 && after < first - 1,
        None => highest > 0 && after < highest,
    };
    let more = if limit == 0 {
        highest > after
    } else {
        events.len() == limit && events.last().is_some_and(|event| event.seq < highest)
    };
    Replay {
        events,
        lagged: truncated || more,
    }
}

impl ReliablePush for RedisPush {
    fn append(
        &self,
        _ctx: AppCtx,
        topic: String,
        name: String,
        payload: Value,
    ) -> BoxFuture<'static, Result<u64, AppErr>> {
        let pool = self.pool.clone();
        let (seq_key, log_key) = (self.seq_key(&topic), self.log_key(&topic));
        let retention = self.retention;
        Box::pin(async move {
            let entry = encode_payload(name, payload)?;
            let seq: u64 = pool
                .eval(
                    APPEND,
                    vec![seq_key, log_key],
                    vec![entry, retention.to_string(), TOPIC_TTL_SECS.to_string()],
                )
                .await
                .map_err(redis_error_of)?;
            Ok(seq)
        })
    }

    fn replay(
        &self,
        _ctx: AppCtx,
        topic: String,
        after: u64,
        limit: usize,
    ) -> BoxFuture<'static, Result<Replay, AppErr>> {
        let pool = self.pool.clone();
        let (seq_key, log_key) = (self.seq_key(&topic), self.log_key(&topic));
        Box::pin(async move {
            let raw: Vec<String> = pool
                .eval(REPLAY, vec![seq_key, log_key], Vec::<String>::new())
                .await
                .map_err(redis_error_of)?;
            let current_seq = raw
                .first()
                .and_then(|head| head.parse::<u64>().ok())
                .unwrap_or(0);
            let entries = raw.get(1..).unwrap_or_default();
            Ok(replay_from_snapshot(current_seq, entries, after, limit))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn item(seq: u64, n: u64) -> String {
        let body = encode_payload("Msg".to_owned(), json!({ "n": n })).unwrap();
        format!("{seq}:{body}")
    }

    #[test]
    fn encoded_entries_preserve_real_seq_and_legacy_entries_are_skipped() {
        let legacy = r#"{"seq":0,"name":"Old","payload":{"n":1}}"#.to_owned();
        let entries = vec![legacy, item(3, 30), item(4, 40), item(5, 50)];

        let from_zero = replay_from_snapshot(5, &entries, 0, 10);
        assert!(from_zero.lagged, "seq 1 and 2 were trimmed");
        assert_eq!(
            from_zero.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
            vec![3, 4, 5]
        );

        let caught_up = replay_from_snapshot(5, &entries, 2, 10);
        assert!(!caught_up.lagged);
        assert_eq!(
            caught_up.events.iter().map(|e| e.seq).collect::<Vec<_>>(),
            vec![3, 4, 5]
        );

        let partial = replay_from_snapshot(5, &entries, 3, 1);
        assert!(partial.lagged, "cut by limit");
        assert_eq!(partial.events.len(), 1);
        assert_eq!(partial.events[0].seq, 4);
    }

    #[test]
    fn max_u64_resume_from_and_empty_trimmed_lists_do_not_overflow() {
        let entries = vec![item(3, 30), item(4, 40)];
        let at_max = replay_from_snapshot(4, &entries, u64::MAX, 10);
        assert!(!at_max.lagged);
        assert!(at_max.events.is_empty());

        let only_legacy = vec![r#"{"seq":0,"name":"Old","payload":null}"#.to_owned()];
        let gap = replay_from_snapshot(2, &only_legacy, 0, 10);
        assert!(
            gap.lagged,
            "seq_key advanced while valid log items are gone"
        );
        assert!(gap.events.is_empty());

        let fresh = replay_from_snapshot(0, &[], 0, 10);
        assert!(!fresh.lagged);
        assert!(fresh.events.is_empty());
    }

    /// 按 Redis Cluster 规范提取首个非空 `{...}` hash tag。
    fn cluster_hash_tag(key: &str) -> Option<&str> {
        let start = key.find('{')? + 1;
        let end = key[start..].find('}')?;
        (end > 0).then_some(&key[start..start + end])
    }

    #[test]
    fn seq_and_log_keys_share_identical_cluster_hash_tag_for_any_topic() {
        let topics = [
            "orders",
            "room:42",
            "",
            "a{b}c",
            "}leading{trailing}",
            "percent%7Bescaped%7D",
        ];
        let mut seen_seq = std::collections::BTreeSet::new();
        for topic in topics {
            let seq = seq_key_for("kxed:push:", topic);
            let log = log_key_for("kxed:push:", topic);
            assert_ne!(seq, log);
            let seq_tag = cluster_hash_tag(&seq).expect("seq_key must have non-empty hash tag");
            let log_tag = cluster_hash_tag(&log).expect("log_key must have non-empty hash tag");
            assert_eq!(seq_tag, log_tag, "topic `{topic}` must map to same slot");
            assert!(
                seen_seq.insert(seq),
                "distinct topic `{topic}` must not collide"
            );
        }
    }
}
