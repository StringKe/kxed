//! 原子容量校验与批量 `XADD` 的 Redis Lua 脚本：单次 RTT 写入整批记录，超限时拒绝整批且不裁掉未消费消息。

use super::codec::value_to_string;
use super::RedisBatchAddOutcome;
use crate::redis::fred::prelude::ClientLike;
use crate::redis::fred::types::{ClusterHash, CustomCommand, Value as RedisValue};
use crate::redis::RedisPool;

// 在单次原子 Lua 执行中校验 `XLEN + count <= max_len`，避免并发超限时 `MAXLEN ~` 静默裁掉头部未消费记录。
const BATCH_XADD_LUA: &str = "local len = redis.call('XLEN', KEYS[1]); local max_len = tonumber(ARGV[1]); local count = tonumber(ARGV[2]); if len + count > max_len then return {0, len} end; local out = {1}; local idx = 3; for i = 1, count do local n = tonumber(ARGV[idx]); idx = idx + 1; local last = idx + (n * 2) - 1; out[i + 1] = redis.call('XADD', KEYS[1], '*', unpack(ARGV, idx, last)); idx = last + 1 end; return out";
const BATCH_XADD_SHA1: &str = "1b79997c78bd26e75f0861334cd8336baaf23fb2";

pub(super) async fn eval_batch_xadd(
    pool: &RedisPool,
    stream_key: &str,
    max_len: usize,
    entries: &[Vec<(String, String)>],
) -> Result<RedisBatchAddOutcome, String> {
    if entries.is_empty() {
        return Ok(RedisBatchAddOutcome::Added(Vec::new()));
    }
    let sha_args = build_batch_xadd_args(BATCH_XADD_SHA1, stream_key, max_len, entries)?;
    let hash = ClusterHash::from(stream_key);
    let evalsha_cmd = CustomCommand::new_static("EVALSHA", hash.clone(), false);
    let reply: RedisValue = match pool
        .custom::<RedisValue, String>(evalsha_cmd, sha_args)
        .await
    {
        Ok(value) => value,
        Err(error) if error.details().starts_with("NOSCRIPT") => {
            let eval_args = build_batch_xadd_args(BATCH_XADD_LUA, stream_key, max_len, entries)?;
            let eval_cmd = CustomCommand::new_static("EVAL", hash, false);
            pool.custom::<RedisValue, String>(eval_cmd, eval_args)
                .await
                .map_err(|err| err.to_string())?
        }
        Err(error) => return Err(error.to_string()),
    };
    parse_batch_add_reply(reply, entries.len())
}

pub(super) fn build_batch_xadd_args(
    script_or_sha: &str,
    stream_key: &str,
    max_len: usize,
    entries: &[Vec<(String, String)>],
) -> Result<Vec<String>, String> {
    let field_args: usize = entries.iter().map(|fields| fields.len() * 2 + 1).sum();
    let mut args = Vec::with_capacity(5 + field_args);
    args.push(script_or_sha.to_owned());
    args.push("1".to_owned());
    args.push(stream_key.to_owned());
    args.push(max_len.to_string());
    args.push(entries.len().to_string());
    for fields in entries {
        if fields.is_empty() {
            return Err("redis stream entry fields cannot be empty".to_owned());
        }
        args.push(fields.len().to_string());
        for (key, value) in fields {
            args.push(key.clone());
            args.push(value.clone());
        }
    }
    Ok(args)
}

pub(super) fn parse_batch_add_reply(
    value: RedisValue,
    expected_count: usize,
) -> Result<RedisBatchAddOutcome, String> {
    let RedisValue::Array(mut parts) = value else {
        return Err(format!(
            "expected array reply from batch XADD script, got {value:?}"
        ));
    };
    if parts.is_empty() {
        return Err("empty reply from batch XADD script".to_owned());
    }
    let status = match parts.remove(0) {
        RedisValue::Integer(code) => code,
        other => return Err(format!("invalid batch XADD status code: {other:?}")),
    };
    match status {
        0 => {
            let current_len = match parts.into_iter().next() {
                Some(RedisValue::Integer(len)) if len >= 0 => {
                    usize::try_from(len).unwrap_or(usize::MAX)
                }
                other => return Err(format!("invalid batch XADD stream length: {other:?}")),
            };
            Ok(RedisBatchAddOutcome::Full { current_len })
        }
        1 => {
            if parts.len() != expected_count {
                return Err(format!(
                    "batch XADD returned {} ids, expected {expected_count}",
                    parts.len()
                ));
            }
            let mut ids = Vec::with_capacity(parts.len());
            for raw in parts {
                let id = value_to_string(raw)
                    .ok_or_else(|| "invalid stream entry id in batch XADD reply".to_owned())?;
                ids.push(id);
            }
            Ok(RedisBatchAddOutcome::Added(ids))
        }
        other => Err(format!("unexpected batch XADD status code: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_batch_xadd_args_encodes_entries_and_rejects_empty_fields() {
        let entries = vec![
            vec![
                ("v".to_owned(), "1".to_owned()),
                ("payload".to_owned(), r#"{"id":1}"#.to_owned()),
            ],
            vec![("v".to_owned(), "1".to_owned())],
        ];
        let args =
            build_batch_xadd_args(BATCH_XADD_SHA1, "kxed:batch_ingest:orders", 100, &entries)
                .unwrap();
        assert_eq!(
            args,
            vec![
                BATCH_XADD_SHA1,
                "1",
                "kxed:batch_ingest:orders",
                "100",
                "2",
                "2",
                "v",
                "1",
                "payload",
                r#"{"id":1}"#,
                "1",
                "v",
                "1",
            ]
        );
        assert!(build_batch_xadd_args(BATCH_XADD_SHA1, "k", 10, &[Vec::new()]).is_err());
    }

    #[test]
    fn parse_batch_add_reply_decodes_added_full_and_errors() {
        let added = RedisValue::Array(vec![
            RedisValue::Integer(1),
            RedisValue::String("1700000000000-0".into()),
            RedisValue::Bytes(crate::redis::fred::bytes::Bytes::from_static(
                b"1700000000000-1",
            )),
        ]);
        assert_eq!(
            parse_batch_add_reply(added, 2).unwrap(),
            RedisBatchAddOutcome::Added(vec![
                "1700000000000-0".to_owned(),
                "1700000000000-1".to_owned(),
            ])
        );

        let full = RedisValue::Array(vec![RedisValue::Integer(0), RedisValue::Integer(500)]);
        assert_eq!(
            parse_batch_add_reply(full, 3).unwrap(),
            RedisBatchAddOutcome::Full { current_len: 500 }
        );

        let count_mismatch = RedisValue::Array(vec![
            RedisValue::Integer(1),
            RedisValue::String("1700000000000-0".into()),
        ]);
        assert!(parse_batch_add_reply(count_mismatch, 2).is_err());
        assert!(parse_batch_add_reply(RedisValue::Null, 1).is_err());
    }
}
