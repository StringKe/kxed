use super::DEFAULT_REDIS_PREFIX;
use crate::mesh::iam::error::IamError;
use crate::mesh::iam::types::{AppGrant, AppManifest};
use serde::Serialize;
use std::collections::BTreeMap;

pub(super) const REVOKE_ALL_CHUNK_SIZE: usize = 512;
pub(super) const MAX_REVOKE_ALL_ROUNDS: usize = 16;

/// 原子读取当前版本、计算单调递增 `next_version`、写入 `grants` Hash 并登记 `user_tenants` Set。
pub(super) const UPSERT_GRANT_LUA: &str = r#"
local existing = redis.call('HGET', KEYS[1], ARGV[1])
local requested = tonumber(ARGV[3]) or 0
local next_ver
if existing then
    local ok, decoded = pcall(cjson.decode, existing)
    if not ok or type(decoded) ~= 'table' or type(decoded.version) ~= 'number' then
        return redis.error_reply('ERR corrupted grant record')
    end
    next_ver = math.max(decoded.version + 1, requested)
else
    next_ver = math.max(1, requested)
end
local ver_str = string.format('%.0f', next_ver)
redis.call('HSET', KEYS[1], ARGV[1], ARGV[4] .. ver_str .. ARGV[5])
redis.call('SADD', KEYS[2], ARGV[2])
return ver_str
"#;

/// 原子删除单条授权，并在该租户 `grants` Hash 为空时同步清理 `user_tenants` Set 成员。
pub(super) const REVOKE_GRANT_LUA: &str = r#"
local deleted = redis.call('HDEL', KEYS[1], ARGV[1])
if deleted > 0 and redis.call('HLEN', KEYS[1]) == 0 then
    redis.call('SREM', KEYS[2], ARGV[2])
end
return deleted
"#;

/// 在单用户同槽位内原子删除一批租户的 `grants` Hash 并从 `user_tenants` Set 移除对应租户，集合为空时删除索引键。
pub(super) const REVOKE_USER_ALL_LUA: &str = r#"
local total = 0
for i = 2, #KEYS do
    local count = redis.call('HLEN', KEYS[i])
    total = total + count
    redis.call('DEL', KEYS[i])
    redis.call('SREM', KEYS[1], ARGV[i - 1])
end
local remaining = redis.call('SCARD', KEYS[1])
if remaining == 0 then
    redis.call('DEL', KEYS[1])
end
return {total, remaining}
"#;

pub(super) fn normalize_prefix(raw: &str) -> String {
    raw.trim().trim_end_matches(':').to_owned()
}

pub(super) fn format_app_prefix(app_slug: &str) -> String {
    let slug = app_slug.trim().trim_matches(':');
    if slug.is_empty() {
        DEFAULT_REDIS_PREFIX.to_owned()
    } else {
        format!("{DEFAULT_REDIS_PREFIX}:{slug}")
    }
}

/// 转义 Cluster hash tag 保留字符，保证任意 `user_id`（含 `{` / `}` / `%`）都能落入唯一且非空的同槽位标签。
pub(super) fn escape_hash_tag(raw: &str) -> String {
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

pub(super) fn apps_key(prefix: &str) -> String {
    format!("{prefix}:apps")
}

pub(super) fn grants_key(prefix: &str, user_id: &str, tenant_id: &str) -> String {
    format!(
        "{prefix}:{{user:{}}}:grants:{tenant_id}",
        escape_hash_tag(user_id)
    )
}

pub(super) fn user_tenants_key(prefix: &str, user_id: &str) -> String {
    format!(
        "{prefix}:{{user:{}}}:user_tenants",
        escape_hash_tag(user_id)
    )
}

/// `v0.0.14-alpha` 遗留授权 Hash 键名：`<prefix>:grants:<user_id>:<tenant_id>`。
pub(super) fn legacy_grants_key(prefix: &str, user_id: &str, tenant_id: &str) -> String {
    format!("{prefix}:grants:{user_id}:{tenant_id}")
}

/// `v0.0.14-alpha` 遗留用户已授权租户索引 Set 键名：`<prefix>:user_tenants:<user_id>`。
pub(super) fn legacy_user_tenants_key(prefix: &str, user_id: &str) -> String {
    format!("{prefix}:user_tenants:{user_id}")
}

/// 合并新键与遗留旧键的授权记录：同 `app_slug` 以新键为准，输出按 `app_slug` 字典序排列。
pub(super) fn merge_grants(current: Vec<AppGrant>, legacy: Vec<AppGrant>) -> Vec<AppGrant> {
    let mut merged = BTreeMap::new();
    for grant in legacy {
        merged.insert(grant.app_slug.clone(), grant);
    }
    for grant in current {
        merged.insert(grant.app_slug.clone(), grant);
    }
    merged.into_values().collect()
}

pub(super) fn encode_grant_template(grant: &AppGrant) -> Result<(String, String), IamError> {
    #[derive(Serialize)]
    struct GrantWithoutVersion<'a> {
        user_id: &'a str,
        tenant_id: &'a str,
        app_slug: &'a str,
        role: &'a str,
        permissions: &'a [String],
    }

    let body = serde_json::to_string(&GrantWithoutVersion {
        user_id: &grant.user_id,
        tenant_id: &grant.tenant_id,
        app_slug: &grant.app_slug,
        role: &grant.role,
        permissions: &grant.permissions,
    })
    .map_err(|err| IamError::storage(format!("encode grant: {err}")))?;
    let Some(trimmed) = body.strip_suffix('}') else {
        return Err(IamError::storage("encode grant: unexpected json layout"));
    };
    Ok((format!("{trimmed},\"version\":"), "}".to_owned()))
}

#[cfg(test)]
pub(super) fn encode_grant(grant: &AppGrant) -> Result<String, IamError> {
    serde_json::to_string(grant).map_err(|err| IamError::storage(format!("encode grant: {err}")))
}

pub(super) fn decode_grant(raw: &str) -> Result<AppGrant, IamError> {
    serde_json::from_str(raw).map_err(|err| IamError::storage(format!("decode grant: {err}")))
}

pub(super) fn encode_manifest(manifest: &AppManifest) -> Result<String, IamError> {
    serde_json::to_string(manifest)
        .map_err(|err| IamError::storage(format!("encode manifest: {err}")))
}

pub(super) fn decode_manifest(raw: &str) -> Result<AppManifest, IamError> {
    serde_json::from_str(raw).map_err(|err| IamError::storage(format!("decode manifest: {err}")))
}
