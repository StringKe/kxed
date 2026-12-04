use super::scripts::{
    decode_grant, legacy_grants_key, legacy_user_tenants_key, MAX_REVOKE_ALL_ROUNDS,
};
use super::{redis_err, RedisIamStore};
use crate::mesh::iam::error::IamError;
use crate::redis::fred::prelude::{HashesInterface, KeysInterface, SetsInterface};

impl RedisIamStore {
    /// 返回 `v0.0.14-alpha` 遗留授权 Hash 键名：`<prefix>:grants:<user_id>:<tenant_id>`。
    pub fn legacy_grants_key(&self, user_id: &str, tenant_id: &str) -> String {
        legacy_grants_key(&self.prefix, user_id, tenant_id)
    }

    /// 返回 `v0.0.14-alpha` 遗留用户已授权租户索引 Set 键名：`<prefix>:user_tenants:<user_id>`。
    pub fn legacy_user_tenants_key(&self, user_id: &str) -> String {
        legacy_user_tenants_key(&self.prefix, user_id)
    }

    /// 查询遗留旧键中是否已有该 `app_slug`，若存在则返回 `(true, Some(旧版本))` 供迁移递增版本号。
    pub(super) async fn probe_legacy_grant_version(
        &self,
        user_id: &str,
        tenant_id: &str,
        app_slug: &str,
    ) -> Result<(bool, Option<u64>), IamError> {
        let grants_key = self.grants_key(user_id, tenant_id);
        let legacy_key = self.legacy_grants_key(user_id, tenant_id);
        if legacy_key == grants_key {
            return Ok((false, None));
        }
        let legacy_raw: Option<String> = self
            .pool
            .hget(&legacy_key, app_slug)
            .await
            .map_err(redis_err("hget legacy grant"))?;
        let Some(raw) = legacy_raw else {
            return Ok((false, None));
        };
        let version = decode_grant(&raw).ok().map(|grant| grant.version);
        Ok((true, version))
    }

    /// 以单键命令清理遗留旧键中的单条授权（旧键无 Cluster hash tag，不跨槽位放进同一 Lua）。
    pub(super) async fn remove_legacy_grant_field(
        &self,
        user_id: &str,
        tenant_id: &str,
        app_slug: &str,
    ) -> Result<i64, IamError> {
        let legacy_key = self.legacy_grants_key(user_id, tenant_id);
        let deleted: i64 = self
            .pool
            .hdel(&legacy_key, app_slug)
            .await
            .map_err(redis_err("hdel legacy grants"))?;
        if deleted > 0 {
            let remaining: i64 = self
                .pool
                .hlen(&legacy_key)
                .await
                .map_err(redis_err("hlen legacy grants"))?;
            if remaining == 0 {
                let legacy_tenants = self.legacy_user_tenants_key(user_id);
                let _: i64 = self
                    .pool
                    .srem(&legacy_tenants, tenant_id)
                    .await
                    .map_err(redis_err("srem legacy user_tenants"))?;
            }
        }
        Ok(deleted)
    }

    pub(super) async fn revoke_user_all_legacy(&self, user_id: &str) -> Result<u64, IamError> {
        let legacy_tenants_key = self.legacy_user_tenants_key(user_id);
        let mut total_removed = 0_u64;
        let mut completed = false;
        let mut last_remaining = 0_i64;
        for _ in 0..MAX_REVOKE_ALL_ROUNDS {
            let tenants: Vec<String> = self
                .pool
                .smembers(&legacy_tenants_key)
                .await
                .map_err(redis_err("smembers legacy user_tenants"))?;
            if tenants.is_empty() {
                completed = true;
                break;
            }
            for tenant_id in tenants {
                let legacy_key = self.legacy_grants_key(user_id, &tenant_id);
                let count: i64 = self
                    .pool
                    .hlen(&legacy_key)
                    .await
                    .map_err(redis_err("hlen legacy grants"))?;
                let _: i64 = self
                    .pool
                    .del(&legacy_key)
                    .await
                    .map_err(redis_err("del legacy grants"))?;
                let _: i64 = self
                    .pool
                    .srem(&legacy_tenants_key, &tenant_id)
                    .await
                    .map_err(redis_err("srem legacy user_tenants"))?;
                total_removed = total_removed.saturating_add(u64::try_from(count).unwrap_or(0));
            }
            let remaining: i64 = self
                .pool
                .scard(&legacy_tenants_key)
                .await
                .map_err(redis_err("scard legacy user_tenants"))?;
            last_remaining = remaining;
            if remaining == 0 {
                let _: i64 = self
                    .pool
                    .del(&legacy_tenants_key)
                    .await
                    .map_err(redis_err("del legacy user_tenants"))?;
                completed = true;
                break;
            }
        }
        if !completed {
            return Err(IamError::Unavailable {
                message: format!(
                    "redis revoke_user_all: legacy cleanup exceeded {MAX_REVOKE_ALL_ROUNDS} rounds with {last_remaining} tenant(s) remaining"
                ),
            });
        }
        Ok(total_removed)
    }
}
