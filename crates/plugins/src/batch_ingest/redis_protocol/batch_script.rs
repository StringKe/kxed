//! 原子容量校验与批量 `XADD` 的 Redis Lua 脚本：单次 RTT 写入整批记录，超限时拒绝整批且不裁掉未消费消息。

use super::RedisBatchAddOutcome;
use super::codec::value_to_string;
use crate::redis::RedisPool;
use crate::redis::fred::types::Value as RedisValue;
use crate::redis::script::{LuaScript, eval_script};

// 在单次原子 Lua 执行中校验 `XLEN + count <= max_len`，避免并发超限时 `MAXLEN ~` 静默裁掉头部未消费记录。
static BATCH_XADD_SCRIPT: LuaScript = LuaScript::new(
    "local len = redis.call('XLEN', KEYS[1]); local max_len = tonumber(ARGV[1]); local count = tonumber(ARGV[2]); if len + count > max_len then return {0, len} end; local out = {1}; local idx = 3; for i = 1, count do local n = tonumber(ARGV[idx]); idx = idx + 1; local last = idx + (n * 2) - 1; out[i + 1] = redis.call('XADD', KEYS[1], '*', unpack(ARGV, idx, last)); idx = last + 1 end; return out",
    "1b79997c78bd26e75f0861334cd8336baaf23fb2",
);

// 单键原子执行 XACK + XDEL（XDEL 异常经 pcall 捕获回传，不掩盖 XACK 结果），避免 Cluster pipeline 在 MOVED/ASK 重定向下的部分失败。
static XACK_AND_DEL_SCRIPT: LuaScript = LuaScript::from_source(
    "local acked = redis.call('XACK', KEYS[1], ARGV[1], unpack(ARGV, 2)); local del = redis.pcall('XDEL', KEYS[1], unpack(ARGV, 2)); if type(del) == 'table' and del.err then return {acked, del.err} end; return {acked, ''}",
);

/// 单次 Lua `unpack` 的安全分批上限，避免超大确认批次触碰 Lua 5.1 栈上限。
const XACK_CHUNK_SIZE: usize = 512;

pub(super) async fn eval_xack_and_del(
    pool: &RedisPool,
    stream_key: &str,
    group: &str,
    ids: &[String],
) -> Result<u64, String> {
    if ids.is_empty() {
        return Ok(0);
    }
    let mut total_acked = 0_u64;
    for chunk in ids.chunks(XACK_CHUNK_SIZE) {
        let mut args = Vec::with_capacity(1 + chunk.len());
        args.push(group.to_owned());
        args.extend(chunk.iter().cloned());
        let reply: RedisValue = eval_script(
            pool,
            &XACK_AND_DEL_SCRIPT,
            vec![stream_key.to_owned()],
            args,
        )
        .await
        .map_err(|err| err.to_string())?;
        let (acked, del_err) = parse_xack_del_reply(reply)?;
        if let Some(error) = del_err {
            tracing::debug!(
                stream_key = %stream_key,
                count = chunk.len(),
                error = %error,
                "redis XDEL after XACK failed"
            );
        }
        total_acked = total_acked.saturating_add(acked);
    }
    Ok(total_acked)
}

pub(super) fn parse_xack_del_reply(value: RedisValue) -> Result<(u64, Option<String>), String> {
    let RedisValue::Array(mut parts) = value else {
        return Err(format!(
            "expected array reply from XACK+XDEL script, got {value:?}"
        ));
    };
    if parts.len() != 2 {
        return Err(format!(
            "unexpected XACK+XDEL reply length: {}",
            parts.len()
        ));
    }
    let raw_del_err = parts.pop().unwrap();
    let raw_acked = parts.pop().unwrap();
    let acked = match raw_acked {
        RedisValue::Integer(n) if n >= 0 => u64::try_from(n).unwrap_or(u64::MAX),
        other => return Err(format!("invalid XACK count in script reply: {other:?}")),
    };
    let del_err = value_to_string(raw_del_err).filter(|msg| !msg.is_empty());
    Ok((acked, del_err))
}

pub(super) async fn eval_batch_xadd(
    pool: &RedisPool,
    stream_key: &str,
    max_len: usize,
    entries: &[Vec<(String, String)>],
) -> Result<RedisBatchAddOutcome, String> {
    if entries.is_empty() {
        return Ok(RedisBatchAddOutcome::Added(Vec::new()));
    }
    let args = build_batch_xadd_args(max_len, entries)?;
    let reply: RedisValue =
        eval_script(pool, &BATCH_XADD_SCRIPT, vec![stream_key.to_owned()], args)
            .await
            .map_err(|err| err.to_string())?;
    parse_batch_add_reply(reply, entries.len())
}

pub(super) fn build_batch_xadd_args(
    max_len: usize,
    entries: &[Vec<(String, String)>],
) -> Result<Vec<String>, String> {
    let field_args: usize = entries.iter().map(|fields| fields.len() * 2 + 1).sum();
    let mut args = Vec::with_capacity(2 + field_args);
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
        let args = build_batch_xadd_args(100, &entries).unwrap();
        assert_eq!(
            args,
            vec![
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
        assert!(build_batch_xadd_args(10, &[Vec::new()]).is_err());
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

    #[test]
    fn parse_xack_del_reply_decodes_ok_partial_error_and_malformed_values() {
        let ok = RedisValue::Array(vec![RedisValue::Integer(3), RedisValue::String("".into())]);
        assert_eq!(parse_xack_del_reply(ok).unwrap(), (3, None));

        let with_del_err = RedisValue::Array(vec![
            RedisValue::Integer(2),
            RedisValue::String("ERR mock xdel failure".into()),
        ]);
        assert_eq!(
            parse_xack_del_reply(with_del_err).unwrap(),
            (2, Some("ERR mock xdel failure".to_owned()))
        );

        assert!(parse_xack_del_reply(RedisValue::Null).is_err());
        assert!(parse_xack_del_reply(RedisValue::Array(vec![RedisValue::Integer(1)])).is_err());
        assert!(
            parse_xack_del_reply(RedisValue::Array(vec![
                RedisValue::Integer(-1),
                RedisValue::String("".into()),
            ]))
            .is_err()
        );
    }
}
