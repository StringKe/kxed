use super::DEFAULT_REDIS_PREFIX;
use crate::mesh::iam::error::IamError;
use crate::mesh::iam::types::{AppManifest, IamRole};
use kxed_utils::codec::{decode_base64_url, encode_base64_url};
use serde::Serialize;

pub(super) const REVOKE_ALL_CHUNK_SIZE: usize = 512;
pub(super) const MAX_REVOKE_ALL_ROUNDS: usize = 16;

/// 单键 Lua（仅操作 `<prefix>:roles` Hash）：校验 `slug` 唯一性、计算单调递增 `version` 并写入角色 JSON。
pub(super) const UPSERT_ROLE_LUA: &str = r#"
local role_id = ARGV[1]
local slug = ARGV[2]
local requested = tonumber(ARGV[3]) or 0
local json_prefix = ARGV[4]
local json_suffix = ARGV[5]

local entries = redis.call('HGETALL', KEYS[1])
local existing_ver = nil
for i = 1, #entries, 2 do
    local k = entries[i]
    local raw = entries[i + 1]
    local ok, decoded = pcall(cjson.decode, raw)
    if not ok or type(decoded) ~= 'table' then
        return redis.error_reply('ERR corrupted role record')
    end
    if k == role_id then
        existing_ver = tonumber(decoded.version) or 0
    elseif decoded.slug == slug then
        return redis.error_reply('ERR_SLUG_CONFLICT')
    end
end

local next_ver
if existing_ver ~= nil then
    next_ver = math.max(existing_ver + 1, requested)
else
    next_ver = math.max(1, requested)
end
local ver_str = string.format('%.0f', next_ver)
redis.call('HSET', KEYS[1], role_id, json_prefix .. ver_str .. json_suffix)
return ver_str
"#;

/// 单用户同槽位 Lua（`{user:<escaped>}`）：写入用户租户角色并登记 `user_tenants`。
pub(super) const ASSIGN_ROLE_LUA: &str = r#"
local added = redis.call('SADD', KEYS[1], ARGV[1])
redis.call('SADD', KEYS[2], ARGV[2])
return added
"#;

/// 单用户同槽位 Lua（`{user:<escaped>}`）：移除单个角色，并在租户角色集为空时清理 `user_tenants`。
pub(super) const UNASSIGN_ROLE_LUA: &str = r#"
local removed = redis.call('SREM', KEYS[1], ARGV[1])
if removed > 0 and redis.call('SCARD', KEYS[1]) == 0 then
    redis.call('SREM', KEYS[2], ARGV[2])
end
local remaining = redis.call('SCARD', KEYS[2])
if remaining == 0 then
    redis.call('DEL', KEYS[2])
end
return {removed, remaining}
"#;

/// 单用户同槽位 Lua（`{user:<escaped>}`）：原子替换用户在指定租户下的角色集合，返回替换前的旧角色列表。
pub(super) const SET_USER_ROLES_LUA: &str = r#"
local tenant_id = ARGV[1]
local old_roles = redis.call('SMEMBERS', KEYS[1])
redis.call('DEL', KEYS[1])
if #ARGV > 1 then
    for i = 2, #ARGV do
        redis.call('SADD', KEYS[1], ARGV[i])
    end
    redis.call('SADD', KEYS[2], tenant_id)
else
    redis.call('SREM', KEYS[2], tenant_id)
    if redis.call('SCARD', KEYS[2]) == 0 then
        redis.call('DEL', KEYS[2])
    end
end
return old_roles
"#;

/// 单用户同槽位 Lua（`{user:<escaped>}`）：原子删除一批租户的角色集并更新 `user_tenants`。
pub(super) const REVOKE_USER_ALL_LUA: &str = r#"
local total = 0
for i = 2, #KEYS do
    local count = redis.call('SCARD', KEYS[i])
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

pub(super) use crate::redis::escape_hash_tag;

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

pub(super) fn apps_key(prefix: &str) -> String {
    format!("{prefix}:apps")
}

pub(super) fn roles_key(prefix: &str) -> String {
    format!("{prefix}:roles")
}

pub(super) fn role_assignees_key(prefix: &str, role_id: &str) -> String {
    format!("{prefix}:role_assignees:{role_id}")
}

/// 独立于单用户槽位的全局有绑定用户集合键：`<prefix>:bound_users`，所有命令单独执行，绝不并入单用户多键 Lua。
pub(super) fn bound_users_key(prefix: &str) -> String {
    format!("{prefix}:bound_users")
}

pub(super) fn user_roles_key(prefix: &str, user_id: &str, tenant_id: &str) -> String {
    format!(
        "{prefix}:{{user:{}}}:roles:{tenant_id}",
        escape_hash_tag(user_id)
    )
}

pub(super) fn user_tenants_key(prefix: &str, user_id: &str) -> String {
    format!(
        "{prefix}:{{user:{}}}:user_tenants",
        escape_hash_tag(user_id)
    )
}

pub(super) fn encode_assignee(user_id: &str, tenant_id: &str) -> String {
    format!(
        "{}.{}",
        encode_base64_url(user_id.as_bytes()),
        encode_base64_url(tenant_id.as_bytes())
    )
}

pub(super) fn decode_assignee(raw: &str) -> Option<(String, String)> {
    let (u, t) = raw.split_once('.')?;
    if t.contains('.') {
        return None;
    }
    let user_id = String::from_utf8(decode_base64_url(u).ok()?).ok()?;
    let tenant_id = String::from_utf8(decode_base64_url(t).ok()?).ok()?;
    if user_id.is_empty() || tenant_id.is_empty() {
        return None;
    }
    Some((user_id, tenant_id))
}

pub(super) fn encode_role_template(role: &IamRole) -> Result<(String, String), IamError> {
    #[derive(Serialize)]
    struct RoleWithoutVersion<'a> {
        id: &'a str,
        slug: &'a str,
        name: &'a str,
        description: Option<&'a str>,
        is_super_admin: bool,
        permissions: &'a [String],
    }

    let body = serde_json::to_string(&RoleWithoutVersion {
        id: &role.id,
        slug: &role.slug,
        name: &role.name,
        description: role.description.as_deref(),
        is_super_admin: role.is_super_admin,
        permissions: &role.permissions,
    })
    .map_err(|err| IamError::storage(format!("encode role: {err}")))?;
    let Some(trimmed) = body.strip_suffix('}') else {
        return Err(IamError::storage("encode role: unexpected json layout"));
    };
    Ok((format!("{trimmed},\"version\":"), "}".to_owned()))
}

pub(super) fn decode_role(raw: &str) -> Result<IamRole, IamError> {
    serde_json::from_str(raw).map_err(|err| IamError::storage(format!("decode role: {err}")))
}

pub(super) fn encode_manifest(manifest: &AppManifest) -> Result<String, IamError> {
    serde_json::to_string(manifest)
        .map_err(|err| IamError::storage(format!("encode manifest: {err}")))
}

pub(super) fn decode_manifest(raw: &str) -> Result<AppManifest, IamError> {
    serde_json::from_str(raw).map_err(|err| IamError::storage(format!("decode manifest: {err}")))
}
