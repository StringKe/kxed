//! Redis/Valkey 统一槽位计算、hash tag 安全构造与跨槽批量多键辅助。
//! 兼容单机（Standalone）、主备（Master-Replica）、哨兵（Sentinel）与集群（Cluster）四类拓扑。

mod batch;
#[cfg(test)]
mod tests;

pub use batch::{del_keys, mget_values};
use std::collections::BTreeMap;

/// Redis Cluster 槽位总数（`0..16384`）。
pub const HASH_SLOT_COUNT: u16 = 16_384;

/// 空 hash tag 的无碰撞占位：`escape_hash_tag` 会先将 `%` 转为 `%25`，非空输入不会产生 `%00`。
const EMPTY_TAG_SENTINEL: &str = "%00";

/// 转义 Redis Cluster hash tag 内的 `%`、`{`、`}`，确保动态片段不破坏 `{...}` 槽位绑定且无碰撞。
pub fn escape_hash_tag(raw: &str) -> String {
    let mut escaped = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '%' => escaped.push_str("%25"),
            '{' => escaped.push_str("%7B"),
            '}' => escaped.push_str("%7D"),
            _ => escaped.push(ch),
        }
    }
    escaped
}

/// 转义键前缀中的 `%`、`{`、`}`，防止自定义前缀包含 `{...}` 抢占首个有效 hash tag。
pub fn strip_or_escape_prefix(prefix: &str) -> String {
    escape_hash_tag(prefix)
}

/// 构造非空、已转义的 Redis Cluster hash tag：`{<escaped>}`；空串返回无碰撞占位 `{%00}`。
pub fn hash_tag(tag: &str) -> String {
    if tag.is_empty() {
        return format!("{{{EMPTY_TAG_SENTINEL}}}");
    }
    format!("{{{}}}", escape_hash_tag(tag))
}

/// 安全构造带 `{tag}` 的键：`[prefix:]{tag}[:suffix]`，防前缀 `{}` 抢占并保证同 `tag` 严格同槽。
pub fn tagged_key(prefix: &str, tag: &str, suffix: &str) -> String {
    let escaped_prefix = strip_or_escape_prefix(prefix);
    let clean_prefix = escaped_prefix.trim_end_matches(':');
    let wrapped_tag = hash_tag(tag);
    let clean_suffix = suffix.trim_start_matches(':');

    let cap = clean_prefix.len() + wrapped_tag.len() + clean_suffix.len() + 2;
    let mut key = String::with_capacity(cap);
    if !clean_prefix.is_empty() {
        key.push_str(clean_prefix);
        key.push(':');
    }
    key.push_str(&wrapped_tag);
    if !clean_suffix.is_empty() {
        key.push(':');
        key.push_str(clean_suffix);
    }
    key
}

/// 按标准 Redis Cluster CRC16-CCITT/XMODEM 与首个非空 `{...}` 规则计算键槽位（`0..16384`）。
pub fn key_slot(key: &str) -> u16 {
    key_slot_bytes(key.as_bytes())
}

/// 对任意字节键按标准 Redis Cluster 规则计算槽位（`0..16384`）。
pub fn key_slot_bytes(key: &[u8]) -> u16 {
    crc16_xmodem(hash_tag_slice(key)) % HASH_SLOT_COUNT
}

/// 判断一组键是否全部落在同一个 Redis Cluster 槽位（空切片与单键返回 `true`）。
pub fn is_same_slot<K: AsRef<str>>(keys: &[K]) -> bool {
    let Some((first, rest)) = keys.split_first() else {
        return true;
    };
    let expected = key_slot(first.as_ref());
    rest.iter().all(|key| key_slot(key.as_ref()) == expected)
}

/// 按 Redis Cluster 槽位对输入键下标分组，保持每组内下标按原输入顺序排列。
pub fn group_keys_by_slot<K: AsRef<str>>(keys: &[K]) -> BTreeMap<u16, Vec<usize>> {
    let mut groups: BTreeMap<u16, Vec<usize>> = BTreeMap::new();
    for (index, key) in keys.iter().enumerate() {
        groups
            .entry(key_slot(key.as_ref()))
            .or_default()
            .push(index);
    }
    groups
}

/// 按 Redis `cluster.c:keyHashSlot` 规则提取参与 CRC16 计算的切片。
fn hash_tag_slice(key: &[u8]) -> &[u8] {
    let Some(start) = key.iter().position(|&byte| byte == b'{') else {
        return key;
    };
    let rest = &key[start + 1..];
    let Some(rel_end) = rest.iter().position(|&byte| byte == b'}') else {
        return key;
    };
    if rel_end == 0 {
        return key;
    }
    &rest[..rel_end]
}

/// CRC16-CCITT/XMODEM（poly `0x1021`, init `0x0000`），与 Redis `crc16.c` 完全一致。
fn crc16_xmodem(bytes: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for &byte in bytes {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            if (crc & 0x8000) != 0 {
                crc = (crc << 1) ^ 0x1021;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}
