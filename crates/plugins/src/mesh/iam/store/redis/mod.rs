mod index;
mod legacy;
#[cfg(test)]
mod legacy_tests;
mod scripts;
#[cfg(test)]
mod tests;

use crate::mesh::iam::error::IamError;
use crate::mesh::iam::store::{
    compute_resolved_access, validate_grant, validate_manifest, validate_non_empty, GrantFilter,
    GrantPage, IamStore,
};
use crate::mesh::iam::types::{AppGrant, AppManifest, ResolvedAccess};
use crate::redis::fred::prelude::{HashesInterface, LuaInterface, SetsInterface};
use crate::redis::RedisPool;
use futures_util::future::BoxFuture;
use scripts::{
    apps_key, decode_grant, decode_manifest, encode_grant_template, encode_manifest,
    format_app_prefix, grant_users_key, grants_key, merge_grants, normalize_prefix,
    user_tenants_key, MAX_REVOKE_ALL_ROUNDS, REVOKE_ALL_CHUNK_SIZE, REVOKE_GRANT_LUA,
    REVOKE_USER_ALL_LUA, UPSERT_GRANT_LUA,
};

/// `RedisIamStore` 默认键前缀。
pub const DEFAULT_REDIS_PREFIX: &str = "kxed:mesh_iam";

/// 基于 [`RedisPool`] 的持久化 [`IamStore`]，原生兼容 Redis 与 Valkey（RESP2/RESP3）。
#[derive(Clone, Debug)]
pub struct RedisIamStore {
    pool: RedisPool,
    prefix: String,
}

impl RedisIamStore {
    /// 使用给定 [`RedisPool`] 与默认键前缀构造存储实例。
    pub fn new(pool: RedisPool) -> Self {
        Self {
            pool,
            prefix: DEFAULT_REDIS_PREFIX.to_owned(),
        }
    }

    /// 结合 `app.slug` 构造按应用命名空间隔离的存储实例（前缀为 `kxed:mesh_iam:<app_slug>`）。
    pub fn for_app(pool: RedisPool, app_slug: &str) -> Self {
        Self {
            pool,
            prefix: format_app_prefix(app_slug),
        }
    }

    /// 显式覆盖键前缀（自动去除尾部多余冒号）。
    #[must_use]
    pub fn with_prefix(mut self, prefix: impl Into<String>) -> Self {
        let cleaned = normalize_prefix(&prefix.into());
        if !cleaned.is_empty() {
            self.prefix = cleaned;
        }
        self
    }

    /// 返回当前生效的键前缀。
    pub fn prefix(&self) -> &str {
        &self.prefix
    }

    /// 返回应用清单 Hash 键名：`<prefix>:apps`。
    pub fn apps_key(&self) -> String {
        apps_key(&self.prefix)
    }

    /// 返回有授权用户的全局索引 Set 键名：`<prefix>:grant_users`。
    pub fn grant_users_key(&self) -> String {
        grant_users_key(&self.prefix)
    }

    /// 返回主体在指定租户下的授权 Hash 键名：`<prefix>:{user:<escaped>}:grants:<tenant_id>`。
    pub fn grants_key(&self, user_id: &str, tenant_id: &str) -> String {
        grants_key(&self.prefix, user_id, tenant_id)
    }

    /// 返回用户已授权租户索引 Set 键名：`<prefix>:{user:<escaped>}:user_tenants`。
    pub fn user_tenants_key(&self, user_id: &str) -> String {
        user_tenants_key(&self.prefix, user_id)
    }

    async fn read_grants_hash(&self, key: &str) -> Result<Vec<AppGrant>, IamError> {
        let raw_values: Vec<String> = self
            .pool
            .hvals(key)
            .await
            .map_err(redis_err("hvals grants"))?;
        let mut grants = Vec::with_capacity(raw_values.len());
        for raw in raw_values {
            grants.push(decode_grant(&raw)?);
        }
        Ok(grants)
    }

    async fn load_grants(&self, user_id: &str, tenant_id: &str) -> Result<Vec<AppGrant>, IamError> {
        let key = self.grants_key(user_id, tenant_id);
        let current = self.read_grants_hash(&key).await?;
        let legacy_key = self.legacy_grants_key(user_id, tenant_id);
        if legacy_key == key {
            return Ok(merge_grants(current, Vec::new()));
        }
        let legacy = self.read_grants_hash(&legacy_key).await?;
        Ok(merge_grants(current, legacy))
    }

    async fn load_apps(&self) -> Result<Vec<AppManifest>, IamError> {
        let key = self.apps_key();
        let raw_values: Vec<String> = self
            .pool
            .hvals(&key)
            .await
            .map_err(redis_err("hvals apps"))?;
        let mut apps = Vec::with_capacity(raw_values.len());
        for raw in raw_values {
            apps.push(decode_manifest(&raw)?);
        }
        apps.sort_by(|a, b| {
            a.sort_order
                .cmp(&b.sort_order)
                .then_with(|| a.app_slug.cmp(&b.app_slug))
        });
        Ok(apps)
    }
}

impl IamStore for RedisIamStore {
    fn upsert_grant(&self, mut grant: AppGrant) -> BoxFuture<'_, Result<AppGrant, IamError>> {
        Box::pin(async move {
            validate_grant(&grant)?;
            let grants_key = self.grants_key(&grant.user_id, &grant.tenant_id);
            let tenants_key = self.user_tenants_key(&grant.user_id);
            let (has_legacy_field, legacy_version) = self
                .probe_legacy_grant_version(&grant.user_id, &grant.tenant_id, &grant.app_slug)
                .await?;
            let requested_version = legacy_version.map_or(grant.version, |version| {
                grant.version.max(version.saturating_add(1))
            });
            let (json_prefix, json_suffix) = encode_grant_template(&grant)?;
            let version_raw: String = self
                .pool
                .eval(
                    UPSERT_GRANT_LUA,
                    vec![grants_key, tenants_key],
                    vec![
                        grant.app_slug.clone(),
                        grant.tenant_id.clone(),
                        requested_version.to_string(),
                        json_prefix,
                        json_suffix,
                    ],
                )
                .await
                .map_err(redis_err("eval upsert_grant"))?;
            grant.version = version_raw.parse::<u64>().map_err(|err| {
                IamError::storage(format!("invalid version from upsert_grant script: {err}"))
            })?;
            if has_legacy_field {
                let _ = self
                    .remove_legacy_grant_field(&grant.user_id, &grant.tenant_id, &grant.app_slug)
                    .await?;
            }
            self.index_grant_user(&grant.user_id).await?;
            Ok(grant)
        })
    }

    fn revoke_grant(
        &self,
        user_id: &str,
        tenant_id: &str,
        app_slug: &str,
    ) -> BoxFuture<'_, Result<bool, IamError>> {
        let user_id = user_id.to_owned();
        let tenant_id = tenant_id.to_owned();
        let app_slug = app_slug.to_owned();
        Box::pin(async move {
            validate_non_empty("user_id", &user_id)?;
            validate_non_empty("tenant_id", &tenant_id)?;
            validate_non_empty("app_slug", &app_slug)?;
            let grants_key = self.grants_key(&user_id, &tenant_id);
            let tenants_key = self.user_tenants_key(&user_id);
            let deleted: i64 = self
                .pool
                .eval(
                    REVOKE_GRANT_LUA,
                    vec![grants_key.clone(), tenants_key],
                    vec![app_slug.clone(), tenant_id.clone()],
                )
                .await
                .map_err(redis_err("eval revoke_grant"))?;
            let deleted_legacy = if self.legacy_grants_key(&user_id, &tenant_id) != grants_key {
                self.remove_legacy_grant_field(&user_id, &tenant_id, &app_slug)
                    .await?
            } else {
                0
            };
            let removed = deleted > 0 || deleted_legacy > 0;
            if removed {
                self.prune_grant_user_if_empty(&user_id).await?;
            }
            Ok(removed)
        })
    }

    fn revoke_user_all(&self, user_id: &str) -> BoxFuture<'_, Result<u64, IamError>> {
        let user_id = user_id.to_owned();
        Box::pin(async move {
            validate_non_empty("user_id", &user_id)?;
            let tenants_key = self.user_tenants_key(&user_id);
            let mut total_removed = 0_u64;
            let mut completed = false;
            let mut last_remaining = 0_i64;
            for _ in 0..MAX_REVOKE_ALL_ROUNDS {
                let tenants: Vec<String> = self
                    .pool
                    .smembers(&tenants_key)
                    .await
                    .map_err(redis_err("smembers user_tenants"))?;
                if tenants.is_empty() {
                    completed = true;
                    break;
                }
                let mut remaining_after_round = 0_i64;
                for chunk in tenants.chunks(REVOKE_ALL_CHUNK_SIZE) {
                    let mut keys = Vec::with_capacity(1 + chunk.len());
                    keys.push(tenants_key.clone());
                    let mut args = Vec::with_capacity(chunk.len());
                    for tenant_id in chunk {
                        keys.push(self.grants_key(&user_id, tenant_id));
                        args.push(tenant_id.clone());
                    }
                    let reply: Vec<i64> = self
                        .pool
                        .eval(REVOKE_USER_ALL_LUA, keys, args)
                        .await
                        .map_err(redis_err("eval revoke_user_all"))?;
                    let removed = reply.first().copied().unwrap_or(0);
                    remaining_after_round = reply.get(1).copied().unwrap_or(0);
                    total_removed =
                        total_removed.saturating_add(u64::try_from(removed).unwrap_or(0));
                }
                last_remaining = remaining_after_round;
                if remaining_after_round == 0 {
                    completed = true;
                    break;
                }
            }
            if !completed {
                return Err(IamError::Unavailable {
                    message: format!(
                        "redis revoke_user_all: exceeded {MAX_REVOKE_ALL_ROUNDS} rounds with {last_remaining} tenant(s) remaining"
                    ),
                });
            }
            let legacy_removed = self.revoke_user_all_legacy(&user_id).await?;
            self.unindex_grant_user(&user_id).await?;
            Ok(total_removed.saturating_add(legacy_removed))
        })
    }

    fn list_user_grants(
        &self,
        user_id: &str,
        tenant_id: &str,
    ) -> BoxFuture<'_, Result<Vec<AppGrant>, IamError>> {
        let user_id = user_id.to_owned();
        let tenant_id = tenant_id.to_owned();
        Box::pin(async move {
            validate_non_empty("user_id", &user_id)?;
            validate_non_empty("tenant_id", &tenant_id)?;
            self.load_grants(&user_id, &tenant_id).await
        })
    }

    fn list_grants(
        &self,
        filter: GrantFilter,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'_, Result<GrantPage, IamError>> {
        Box::pin(async move { self.query_grants(filter, offset, limit).await })
    }

    fn get_grant(
        &self,
        user_id: &str,
        tenant_id: &str,
        app_slug: &str,
    ) -> BoxFuture<'_, Result<Option<AppGrant>, IamError>> {
        let (u, t, a) = (user_id.to_owned(), tenant_id.to_owned(), app_slug.to_owned());
        Box::pin(async move { self.query_single_grant(&u, &t, &a).await })
    }

    fn resolve_access(
        &self,
        user_id: &str,
        tenant_id: &str,
        app_slug: &str,
    ) -> BoxFuture<'_, Result<ResolvedAccess, IamError>> {
        let user_id = user_id.to_owned();
        let tenant_id = tenant_id.to_owned();
        let app_slug = app_slug.to_owned();
        Box::pin(async move {
            validate_non_empty("user_id", &user_id)?;
            validate_non_empty("tenant_id", &tenant_id)?;
            validate_non_empty("app_slug", &app_slug)?;
            let grants = self.load_grants(&user_id, &tenant_id).await?;
            let apps = self.load_apps().await?;
            Ok(compute_resolved_access(
                &user_id, &tenant_id, &app_slug, &grants, &apps,
            ))
        })
    }

    fn register_app(&self, manifest: AppManifest) -> BoxFuture<'_, Result<(), IamError>> {
        Box::pin(async move {
            validate_manifest(&manifest)?;
            let encoded = encode_manifest(&manifest)?;
            let key = self.apps_key();
            let _: i64 = self
                .pool
                .hset(&key, (manifest.app_slug.as_str(), encoded.as_str()))
                .await
                .map_err(redis_err("hset app"))?;
            Ok(())
        })
    }

    fn remove_app(&self, app_slug: &str) -> BoxFuture<'_, Result<bool, IamError>> {
        let app_slug = app_slug.to_owned();
        Box::pin(async move { self.delete_app(&app_slug).await })
    }

    fn list_apps(&self) -> BoxFuture<'_, Result<Vec<AppManifest>, IamError>> {
        Box::pin(async move { self.load_apps().await })
    }
}

fn redis_err(operation: &'static str) -> impl Fn(crate::redis::fred::error::Error) -> IamError {
    move |error| IamError::Unavailable {
        message: format!("redis {operation}: {error}"),
    }
}
