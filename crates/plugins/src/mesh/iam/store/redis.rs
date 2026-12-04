use crate::mesh::iam::error::IamError;
use crate::mesh::iam::store::{
    compute_resolved_access, next_version, validate_grant, validate_manifest, validate_non_empty,
    IamStore,
};
use crate::mesh::iam::types::{AppGrant, AppManifest, ResolvedAccess};
use crate::redis::fred::prelude::{HashesInterface, KeysInterface, SetsInterface};
use crate::redis::RedisPool;
use futures_util::future::BoxFuture;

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

    /// 返回主体在指定租户下的授权 Hash 键名：`<prefix>:grants:{user_id}:{tenant_id}`。
    pub fn grants_key(&self, user_id: &str, tenant_id: &str) -> String {
        grants_key(&self.prefix, user_id, tenant_id)
    }

    /// 返回用户已授权租户索引 Set 键名：`<prefix>:user_tenants:{user_id}`。
    pub fn user_tenants_key(&self, user_id: &str) -> String {
        user_tenants_key(&self.prefix, user_id)
    }

    async fn load_grants(&self, user_id: &str, tenant_id: &str) -> Result<Vec<AppGrant>, IamError> {
        let key = self.grants_key(user_id, tenant_id);
        let raw_values: Vec<String> = self
            .pool
            .hvals(&key)
            .await
            .map_err(redis_err("hvals grants"))?;
        let mut grants = Vec::with_capacity(raw_values.len());
        for raw in raw_values {
            grants.push(decode_grant(&raw)?);
        }
        grants.sort_by(|a, b| a.app_slug.cmp(&b.app_slug));
        Ok(grants)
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
        apps.sort_by(|a, b| a.app_slug.cmp(&b.app_slug));
        Ok(apps)
    }
}

impl IamStore for RedisIamStore {
    fn upsert_grant(&self, mut grant: AppGrant) -> BoxFuture<'_, Result<AppGrant, IamError>> {
        Box::pin(async move {
            validate_grant(&grant)?;
            let grants_key = self.grants_key(&grant.user_id, &grant.tenant_id);
            let existing_raw: Option<String> = self
                .pool
                .hget(&grants_key, &grant.app_slug)
                .await
                .map_err(redis_err("hget grant"))?;
            let existing_ver = match existing_raw {
                Some(raw) => Some(decode_grant(&raw)?.version),
                None => None,
            };
            grant.version = next_version(existing_ver, grant.version);

            let encoded = encode_grant(&grant)?;
            let _: i64 = self
                .pool
                .hset(&grants_key, (grant.app_slug.as_str(), encoded.as_str()))
                .await
                .map_err(redis_err("hset grant"))?;
            let tenants_key = self.user_tenants_key(&grant.user_id);
            let _: i64 = self
                .pool
                .sadd(&tenants_key, grant.tenant_id.as_str())
                .await
                .map_err(redis_err("sadd user_tenants"))?;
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
            let deleted: i64 = self
                .pool
                .hdel(&grants_key, app_slug.as_str())
                .await
                .map_err(redis_err("hdel grant"))?;
            if deleted > 0 {
                let remaining: i64 = self
                    .pool
                    .hlen(&grants_key)
                    .await
                    .map_err(redis_err("hlen grants"))?;
                if remaining == 0 {
                    let tenants_key = self.user_tenants_key(&user_id);
                    let _: i64 = self
                        .pool
                        .srem(&tenants_key, tenant_id.as_str())
                        .await
                        .map_err(redis_err("srem user_tenants"))?;
                }
            }
            Ok(deleted > 0)
        })
    }

    fn revoke_user_all(&self, user_id: &str) -> BoxFuture<'_, Result<u64, IamError>> {
        let user_id = user_id.to_owned();
        Box::pin(async move {
            validate_non_empty("user_id", &user_id)?;
            let tenants_key = self.user_tenants_key(&user_id);
            let tenants: Vec<String> = self
                .pool
                .smembers(&tenants_key)
                .await
                .map_err(redis_err("smembers user_tenants"))?;
            let mut total_removed = 0_u64;
            for tenant_id in &tenants {
                let grants_key = self.grants_key(&user_id, tenant_id);
                let count: i64 = self
                    .pool
                    .hlen(&grants_key)
                    .await
                    .map_err(redis_err("hlen grants"))?;
                total_removed = total_removed.saturating_add(u64::try_from(count).unwrap_or(0));
                let _: i64 = self
                    .pool
                    .del(&grants_key)
                    .await
                    .map_err(redis_err("del grants"))?;
            }
            if !tenants.is_empty() {
                let _: i64 = self
                    .pool
                    .del(&tenants_key)
                    .await
                    .map_err(redis_err("del user_tenants"))?;
            }
            Ok(total_removed)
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

    fn list_apps(&self) -> BoxFuture<'_, Result<Vec<AppManifest>, IamError>> {
        Box::pin(async move { self.load_apps().await })
    }
}

pub(crate) fn normalize_prefix(raw: &str) -> String {
    raw.trim().trim_end_matches(':').to_owned()
}

pub(crate) fn format_app_prefix(app_slug: &str) -> String {
    let slug = app_slug.trim().trim_matches(':');
    if slug.is_empty() {
        DEFAULT_REDIS_PREFIX.to_owned()
    } else {
        format!("{DEFAULT_REDIS_PREFIX}:{slug}")
    }
}

pub(crate) fn apps_key(prefix: &str) -> String {
    format!("{prefix}:apps")
}

pub(crate) fn grants_key(prefix: &str, user_id: &str, tenant_id: &str) -> String {
    format!("{prefix}:grants:{user_id}:{tenant_id}")
}

pub(crate) fn user_tenants_key(prefix: &str, user_id: &str) -> String {
    format!("{prefix}:user_tenants:{user_id}")
}

pub(crate) fn encode_grant(grant: &AppGrant) -> Result<String, IamError> {
    serde_json::to_string(grant).map_err(|err| IamError::storage(format!("encode grant: {err}")))
}

pub(crate) fn decode_grant(raw: &str) -> Result<AppGrant, IamError> {
    serde_json::from_str(raw).map_err(|err| IamError::storage(format!("decode grant: {err}")))
}

pub(crate) fn encode_manifest(manifest: &AppManifest) -> Result<String, IamError> {
    serde_json::to_string(manifest)
        .map_err(|err| IamError::storage(format!("encode manifest: {err}")))
}

pub(crate) fn decode_manifest(raw: &str) -> Result<AppManifest, IamError> {
    serde_json::from_str(raw).map_err(|err| IamError::storage(format!("decode manifest: {err}")))
}

fn redis_err(operation: &'static str) -> impl Fn(crate::redis::fred::error::Error) -> IamError {
    move |error| IamError::Unavailable {
        message: format!("redis {operation}: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::iam::types::PermissionSpec;

    #[test]
    fn key_builders_and_prefix_isolation() {
        assert_eq!(format_app_prefix("hub_prod"), "kxed:mesh_iam:hub_prod");
        assert_eq!(format_app_prefix("  "), DEFAULT_REDIS_PREFIX);
        assert_eq!(normalize_prefix("custom:ns:::"), "custom:ns");

        let prefix = format_app_prefix("hub_a");
        assert_eq!(apps_key(&prefix), "kxed:mesh_iam:hub_a:apps");
        assert_eq!(
            grants_key(&prefix, "u42", "tenant_x"),
            "kxed:mesh_iam:hub_a:grants:u42:tenant_x"
        );
        assert_eq!(
            user_tenants_key(&prefix, "u42"),
            "kxed:mesh_iam:hub_a:user_tenants:u42"
        );
    }

    #[test]
    fn grant_and_manifest_json_round_trip() {
        let grant =
            AppGrant::new("u1", "t1", "billing", "editor").with_permissions(["billing.read"]);
        let raw = encode_grant(&grant).expect("encode grant");
        assert_eq!(decode_grant(&raw).expect("decode grant"), grant);

        let manifest = AppManifest::new("billing", "Billing", "https://billing.local")
            .with_role("editor")
            .with_permission(PermissionSpec::new("billing.read", "Read"));
        let raw = encode_manifest(&manifest).expect("encode manifest");
        assert_eq!(decode_manifest(&raw).expect("decode manifest"), manifest);
    }
}
