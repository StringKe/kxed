//! Redis Streams 载荷信封与 RESP2/RESP3 响应解析（兼容 `XREADGROUP` 与 Redis 6.2/7+ `XAUTOCLAIM`）。

use crate::redis::escape_hash_tag;
use crate::redis::fred::types::Value as RedisValue;
use std::collections::BTreeMap;

pub(crate) const ENVELOPE_VERSION: &str = "1";
pub(crate) const FIELD_VERSION: &str = "v";
pub(crate) const FIELD_PAYLOAD: &str = "payload";
pub(crate) const FIELD_BYTES: &str = "bytes";

/// Redis Stream 单条已编码消息。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RedisStreamEntry {
    pub id: String,
    pub fields: BTreeMap<String, String>,
}

/// `XAUTOCLAIM` 命令解析结果，兼容 Redis 6.2（2 元数组）与 Redis 7+/Valkey（3 元数组）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RedisAutoClaimReply {
    pub next_cursor: String,
    pub entries: Vec<RedisStreamEntry>,
    pub deleted_ids: Vec<String>,
}

/// 编码后写入 Redis Stream 的载荷信封。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RedisStreamEnvelope {
    pub payload: String,
    pub estimated_bytes: usize,
}

impl RedisStreamEnvelope {
    pub fn to_fields(&self) -> Vec<(String, String)> {
        vec![
            (FIELD_VERSION.to_owned(), ENVELOPE_VERSION.to_owned()),
            (FIELD_PAYLOAD.to_owned(), self.payload.clone()),
            (FIELD_BYTES.to_owned(), self.estimated_bytes.to_string()),
        ]
    }

    pub fn from_fields(fields: &BTreeMap<String, String>) -> Result<Self, String> {
        let version = fields
            .get(FIELD_VERSION)
            .map(String::as_str)
            .unwrap_or(ENVELOPE_VERSION);
        if version != ENVELOPE_VERSION {
            return Err(format!("unsupported stream envelope version `{version}`"));
        }
        let payload = fields
            .get(FIELD_PAYLOAD)
            .ok_or_else(|| "missing stream field `payload`".to_owned())?
            .clone();
        let estimated_bytes = fields
            .get(FIELD_BYTES)
            .and_then(|raw| raw.parse::<usize>().ok())
            .filter(|bytes| *bytes > 0)
            .unwrap_or_else(|| payload.len().max(1));
        Ok(Self {
            payload,
            estimated_bytes,
        })
    }
}

/// 判定 `XGROUP CREATE` 返回的报错是否为幂等可忽略的 `BUSYGROUP`。
pub fn is_busygroup_error(message: &str) -> bool {
    message.contains("BUSYGROUP")
}

/// 生成单条管道对应的 Redis Stream 键名：转义前缀与管道名中的 `{`/`}`/`%` 并以 `{pipeline:<name>}` 规范绑定 Cluster 槽位。
pub fn stream_key_for_pipeline(prefix: &str, pipeline: &str) -> String {
    format!(
        "{}{{pipeline:{}}}",
        escape_hash_tag(prefix),
        escape_hash_tag(pipeline)
    )
}

/// 兼容 RESP2 与 RESP3 解析 `XREADGROUP` 返回值。
pub fn parse_xreadgroup_value(value: RedisValue) -> Result<Vec<RedisStreamEntry>, String> {
    let mut out = Vec::new();
    match value {
        RedisValue::Null => Ok(out),
        RedisValue::Array(streams) => {
            for stream in streams {
                let RedisValue::Array(mut pair) = stream else {
                    return Err("expected [stream, entries] array in XREADGROUP reply".to_owned());
                };
                if pair.len() != 2 {
                    return Err("invalid stream tuple length in XREADGROUP reply".to_owned());
                }
                let entries = pair
                    .pop()
                    .ok_or_else(|| "missing stream entries".to_owned())?;
                let (parsed, _) = parse_entry_list(entries)?;
                out.extend(parsed);
            }
            Ok(out)
        }
        RedisValue::Map(map) => {
            for (_, entries) in map.inner() {
                let (parsed, _) = parse_entry_list(entries)?;
                out.extend(parsed);
            }
            Ok(out)
        }
        other => Err(format!("unexpected XREADGROUP reply type: {other:?}")),
    }
}

/// 兼容 Redis 6.2 与 Redis 7+/Valkey 解析 `XAUTOCLAIM` 返回值。
pub fn parse_xautoclaim_value(value: RedisValue) -> Result<RedisAutoClaimReply, String> {
    let RedisValue::Array(mut parts) = value else {
        return Err("expected array reply from XAUTOCLAIM".to_owned());
    };
    if parts.len() < 2 {
        return Err(format!("XAUTOCLAIM reply too short: {}", parts.len()));
    }
    let mut deleted_ids = Vec::new();
    if parts.len() >= 3 {
        if let Some(RedisValue::Array(raw_deleted)) = parts.pop() {
            for id_val in raw_deleted {
                if let Some(id) = value_to_string(id_val) {
                    deleted_ids.push(id);
                }
            }
        }
    }
    let raw_entries = parts
        .pop()
        .ok_or_else(|| "missing XAUTOCLAIM entries".to_owned())?;
    let raw_cursor = parts
        .pop()
        .ok_or_else(|| "missing XAUTOCLAIM cursor".to_owned())?;
    let next_cursor =
        value_to_string(raw_cursor).ok_or_else(|| "invalid XAUTOCLAIM cursor".to_owned())?;
    let (entries, tombstones) = parse_entry_list(raw_entries)?;
    deleted_ids.extend(tombstones);
    Ok(RedisAutoClaimReply {
        next_cursor,
        entries,
        deleted_ids,
    })
}

fn parse_entry_list(value: RedisValue) -> Result<(Vec<RedisStreamEntry>, Vec<String>), String> {
    let RedisValue::Array(items) = value else {
        return Err("expected entry array in Redis stream reply".to_owned());
    };
    let mut entries = Vec::with_capacity(items.len());
    let mut tombstones = Vec::new();
    for item in items {
        let RedisValue::Array(mut tuple) = item else {
            return Err("expected [id, fields] entry in Redis stream reply".to_owned());
        };
        if tuple.len() != 2 {
            return Err("invalid stream entry tuple length".to_owned());
        }
        let raw_fields = tuple
            .pop()
            .ok_or_else(|| "missing stream entry fields".to_owned())?;
        let raw_id = tuple
            .pop()
            .ok_or_else(|| "missing stream entry id".to_owned())?;
        let id = value_to_string(raw_id).ok_or_else(|| "invalid stream entry id".to_owned())?;
        if matches!(raw_fields, RedisValue::Null) {
            tombstones.push(id);
            continue;
        }
        let fields = parse_fields(raw_fields)?;
        entries.push(RedisStreamEntry { id, fields });
    }
    Ok((entries, tombstones))
}

fn parse_fields(value: RedisValue) -> Result<BTreeMap<String, String>, String> {
    let mut map = BTreeMap::new();
    match value {
        RedisValue::Array(flat) => {
            if flat.len() % 2 != 0 {
                return Err("odd number of field-value items in stream entry".to_owned());
            }
            let mut iter = flat.into_iter();
            while let (Some(k), Some(v)) = (iter.next(), iter.next()) {
                let key =
                    value_to_string(k).ok_or_else(|| "invalid stream field key".to_owned())?;
                let val =
                    value_to_string(v).ok_or_else(|| "invalid stream field value".to_owned())?;
                map.insert(key, val);
            }
        }
        RedisValue::Map(raw) => {
            for (k, v) in raw.inner() {
                let key =
                    String::from_utf8(k.as_bytes().to_vec()).map_err(|error| error.to_string())?;
                let val =
                    value_to_string(v).ok_or_else(|| "invalid stream field value".to_owned())?;
                map.insert(key, val);
            }
        }
        other => return Err(format!("unexpected stream entry fields type: {other:?}")),
    }
    Ok(map)
}

pub(super) fn value_to_string(value: RedisValue) -> Option<String> {
    match value {
        RedisValue::String(text) => Some(text.to_string()),
        RedisValue::Bytes(bytes) => String::from_utf8(bytes.to_vec()).ok(),
        RedisValue::Integer(num) => Some(num.to_string()),
        _ => None,
    }
}
