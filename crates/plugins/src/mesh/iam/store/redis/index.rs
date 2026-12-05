use super::{redis_err, RedisIamStore};
use crate::mesh::iam::error::IamError;
use crate::mesh::iam::store::{validate_non_empty, GrantFilter, GrantPage};
use crate::mesh::iam::types::AppGrant;
use crate::redis::fred::prelude::{HashesInterface, SetsInterface};
use crate::redis::fred::types::scan::Scanner;
use futures_util::TryStreamExt;
use std::collections::{BTreeMap, BTreeSet};

const SSCAN_PAGE_SIZE: u32 = 256;

impl RedisIamStore {
    /// 独立命令维护 `<prefix>:grant_users` 索引，严禁并入单用户多键 Lua 脚本（防 Redis Cluster `CROSSSLOT`）。
    pub(super) async fn index_grant_user(&self, user_id: &str) -> Result<(), IamError> {
        let key = self.grant_users_key();
        let _: i64 = self
            .pool
            .sadd(&key, user_id)
            .await
            .map_err(redis_err("sadd grant_users"))?;
        Ok(())
    }

    pub(super) async fn unindex_grant_user(&self, user_id: &str) -> Result<(), IamError> {
        let key = self.grant_users_key();
        let _: i64 = self
            .pool
            .srem(&key, user_id)
            .await
            .map_err(redis_err("srem grant_users"))?;
        Ok(())
    }

    /// 检查用户在全部租户下是否已无任何授权，若是则从 `<prefix>:grant_users` 移除。
    pub(super) async fn prune_grant_user_if_empty(&self, user_id: &str) -> Result<(), IamError> {
        let tenants_key = self.user_tenants_key(user_id);
        let remaining: i64 = self
            .pool
            .scard(&tenants_key)
            .await
            .map_err(redis_err("scard user_tenants"))?;
        if remaining > 0 {
            return Ok(());
        }
        let legacy_key = super::scripts::legacy_user_tenants_key(&self.prefix, user_id);
        if legacy_key != tenants_key {
            let legacy_remaining: i64 = self
                .pool
                .scard(&legacy_key)
                .await
                .map_err(redis_err("scard legacy user_tenants"))?;
            if legacy_remaining > 0 {
                return Ok(());
            }
        }
        self.unindex_grant_user(user_id).await
    }

    async fn scan_grant_users(&self) -> Result<Vec<String>, IamError> {
        let key = self.grant_users_key();
        let mut users = BTreeSet::new();
        let mut stream = std::pin::pin!(self.pool.next().sscan(key, "*", Some(SSCAN_PAGE_SIZE)));
        while let Some(mut page) = stream
            .try_next()
            .await
            .map_err(redis_err("sscan grant_users"))?
        {
            if let Some(entries) = page.take_results() {
                for value in entries {
                    if let Some(uid) = value.as_string() {
                        users.insert(uid);
                    }
                }
            }
            page.next();
        }
        Ok(users.into_iter().collect())
    }

    async fn load_user_all_tenants(&self, user_id: &str) -> Result<Vec<String>, IamError> {
        let key = self.user_tenants_key(user_id);
        let mut tenants: BTreeSet<String> = self
            .pool
            .smembers::<Vec<String>, _>(&key)
            .await
            .map_err(redis_err("smembers user_tenants"))?
            .into_iter()
            .collect();
        let legacy_key = super::scripts::legacy_user_tenants_key(&self.prefix, user_id);
        if legacy_key != key {
            let legacy: Vec<String> = self
                .pool
                .smembers(&legacy_key)
                .await
                .map_err(redis_err("smembers legacy user_tenants"))?;
            tenants.extend(legacy);
        }
        Ok(tenants.into_iter().collect())
    }

    pub(super) async fn query_grants(
        &self,
        filter: GrantFilter,
        offset: u64,
        limit: u64,
    ) -> Result<GrantPage, IamError> {
        let users = match filter.user_id.as_deref().filter(|s| !s.is_empty()) {
            Some(uid) => vec![uid.to_owned()],
            None => self.scan_grant_users().await?,
        };
        let mut ordered: BTreeMap<(String, String, String), AppGrant> = BTreeMap::new();
        for user_id in users {
            let tenants = match filter.tenant_id.as_deref().filter(|s| !s.is_empty()) {
                Some(tid) => vec![tid.to_owned()],
                None => self.load_user_all_tenants(&user_id).await?,
            };
            for tenant_id in tenants {
                let grants = self.load_grants(&user_id, &tenant_id).await?;
                for grant in grants {
                    if filter.matches(&grant) {
                        ordered.insert(
                            (
                                grant.user_id.clone(),
                                grant.tenant_id.clone(),
                                grant.app_slug.clone(),
                            ),
                            grant,
                        );
                    }
                }
            }
        }
        let total = u64::try_from(ordered.len()).unwrap_or(u64::MAX);
        let start = usize::try_from(offset).unwrap_or(usize::MAX);
        let take = usize::try_from(limit).unwrap_or(usize::MAX);
        let items = ordered.into_values().skip(start).take(take).collect();
        Ok(GrantPage { items, total })
    }

    pub(super) async fn query_single_grant(
        &self,
        user_id: &str,
        tenant_id: &str,
        app_slug: &str,
    ) -> Result<Option<AppGrant>, IamError> {
        validate_non_empty("user_id", user_id)?;
        validate_non_empty("tenant_id", tenant_id)?;
        validate_non_empty("app_slug", app_slug)?;
        let grants = self.load_grants(user_id, tenant_id).await?;
        Ok(grants.into_iter().find(|g| g.app_slug == app_slug))
    }

    pub(super) async fn delete_app(&self, app_slug: &str) -> Result<bool, IamError> {
        validate_non_empty("app_slug", app_slug)?;
        let key = self.apps_key();
        let removed: i64 = self
            .pool
            .hdel(&key, app_slug)
            .await
            .map_err(redis_err("hdel app"))?;
        Ok(removed > 0)
    }
}
