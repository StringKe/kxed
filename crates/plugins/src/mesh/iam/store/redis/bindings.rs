use super::scripts::{
    encode_assignee, ASSIGN_ROLE_LUA, MAX_REVOKE_ALL_ROUNDS, REVOKE_ALL_CHUNK_SIZE,
    REVOKE_USER_ALL_LUA, SET_USER_ROLES_LUA, UNASSIGN_ROLE_LUA,
};
use super::{redis_err, RedisIamStore};
use crate::mesh::iam::error::IamError;
use crate::mesh::iam::store::{
    build_assignment, normalize_role_ids, validate_non_empty, UserRoleFilter, UserRolePage,
};
use crate::mesh::iam::types::IamRole;
use crate::redis::fred::prelude::{LuaInterface, SetsInterface};
use crate::redis::fred::types::scan::Scanner;
use futures_util::TryStreamExt;
use std::collections::BTreeSet;

const SSCAN_PAGE_SIZE: u32 = 256;

impl RedisIamStore {
    pub(super) async fn index_bound_user(&self, user_id: &str) -> Result<(), IamError> {
        let key = self.bound_users_key();
        let _: i64 = self
            .pool
            .sadd(&key, user_id)
            .await
            .map_err(redis_err("sadd bound_users"))?;
        Ok(())
    }

    pub(super) async fn unindex_bound_user(&self, user_id: &str) -> Result<(), IamError> {
        let key = self.bound_users_key();
        let _: i64 = self
            .pool
            .srem(&key, user_id)
            .await
            .map_err(redis_err("srem bound_users"))?;
        Ok(())
    }

    pub(super) async fn assign_role_impl(
        &self,
        user_id: &str,
        tenant_id: &str,
        role_id: &str,
    ) -> Result<bool, IamError> {
        validate_non_empty("user_id", user_id)?;
        validate_non_empty("tenant_id", tenant_id)?;
        validate_non_empty("role_id", role_id)?;
        if self.get_role_impl(role_id).await?.is_none() {
            return Err(IamError::invalid(format!(
                "role `{role_id}` does not exist"
            )));
        }
        let roles_key = self.user_roles_key(user_id, tenant_id);
        let tenants_key = self.user_tenants_key(user_id);
        let added: i64 = self
            .pool
            .eval(
                ASSIGN_ROLE_LUA,
                vec![roles_key, tenants_key],
                vec![role_id.to_owned(), tenant_id.to_owned()],
            )
            .await
            .map_err(redis_err("eval assign_role"))?;
        let assignee_key = self.role_assignees_key(role_id);
        let _: i64 = self
            .pool
            .sadd(&assignee_key, encode_assignee(user_id, tenant_id))
            .await
            .map_err(redis_err("sadd role_assignees"))?;
        self.index_bound_user(user_id).await?;
        Ok(added > 0)
    }

    pub(super) async fn unassign_role_impl(
        &self,
        user_id: &str,
        tenant_id: &str,
        role_id: &str,
    ) -> Result<bool, IamError> {
        validate_non_empty("user_id", user_id)?;
        validate_non_empty("tenant_id", tenant_id)?;
        validate_non_empty("role_id", role_id)?;
        let roles_key = self.user_roles_key(user_id, tenant_id);
        let tenants_key = self.user_tenants_key(user_id);
        let reply: Vec<i64> = self
            .pool
            .eval(
                UNASSIGN_ROLE_LUA,
                vec![roles_key, tenants_key],
                vec![role_id.to_owned(), tenant_id.to_owned()],
            )
            .await
            .map_err(redis_err("eval unassign_role"))?;
        let removed = reply.first().copied().unwrap_or(0) > 0;
        let remaining_tenants = reply.get(1).copied().unwrap_or(0);
        let assignee_key = self.role_assignees_key(role_id);
        let _: i64 = self
            .pool
            .srem(&assignee_key, encode_assignee(user_id, tenant_id))
            .await
            .map_err(redis_err("srem role_assignees"))?;
        if remaining_tenants == 0 {
            self.unindex_bound_user(user_id).await?;
        }
        Ok(removed)
    }

    pub(super) async fn set_user_roles_impl(
        &self,
        user_id: &str,
        tenant_id: &str,
        role_ids: &[String],
    ) -> Result<Vec<String>, IamError> {
        validate_non_empty("user_id", user_id)?;
        validate_non_empty("tenant_id", tenant_id)?;
        let normalized = normalize_role_ids(role_ids)?;
        for rid in &normalized {
            if self.get_role_impl(rid).await?.is_none() {
                return Err(IamError::invalid(format!("role `{rid}` does not exist")));
            }
        }
        let roles_key = self.user_roles_key(user_id, tenant_id);
        let tenants_key = self.user_tenants_key(user_id);
        let mut args = Vec::with_capacity(1 + normalized.len());
        args.push(tenant_id.to_owned());
        args.extend(normalized.iter().cloned());
        let old_roles: Vec<String> = self
            .pool
            .eval(
                SET_USER_ROLES_LUA,
                vec![roles_key, tenants_key.clone()],
                args,
            )
            .await
            .map_err(redis_err("eval set_user_roles"))?;

        let old_set: BTreeSet<String> = old_roles.into_iter().collect();
        let new_set: BTreeSet<String> = normalized.iter().cloned().collect();
        let member = encode_assignee(user_id, tenant_id);
        for removed_rid in old_set.difference(&new_set) {
            let key = self.role_assignees_key(removed_rid);
            let _: i64 = self
                .pool
                .srem(&key, &member)
                .await
                .map_err(redis_err("srem role_assignees"))?;
        }
        for added_rid in new_set.difference(&old_set) {
            let key = self.role_assignees_key(added_rid);
            let _: i64 = self
                .pool
                .sadd(&key, &member)
                .await
                .map_err(redis_err("sadd role_assignees"))?;
        }
        if new_set.is_empty() {
            let remaining: i64 = self
                .pool
                .scard(&tenants_key)
                .await
                .map_err(redis_err("scard user_tenants"))?;
            if remaining == 0 {
                self.unindex_bound_user(user_id).await?;
            }
        } else {
            self.index_bound_user(user_id).await?;
        }
        Ok(normalized)
    }

    pub(super) async fn list_user_roles_impl(
        &self,
        user_id: &str,
        tenant_id: &str,
    ) -> Result<Vec<IamRole>, IamError> {
        validate_non_empty("user_id", user_id)?;
        validate_non_empty("tenant_id", tenant_id)?;
        let key = self.user_roles_key(user_id, tenant_id);
        let role_ids: Vec<String> = self
            .pool
            .smembers(&key)
            .await
            .map_err(redis_err("smembers user_roles"))?;
        if role_ids.is_empty() {
            return Ok(Vec::new());
        }
        let all_roles = self.load_all_roles().await?;
        let mut roles: Vec<IamRole> = role_ids
            .iter()
            .filter_map(|rid| all_roles.get(rid).cloned())
            .collect();
        roles.sort_by(|a, b| a.slug.cmp(&b.slug).then_with(|| a.id.cmp(&b.id)));
        Ok(roles)
    }

    pub(super) async fn list_user_role_bindings_impl(
        &self,
        filter: UserRoleFilter,
        offset: u64,
        limit: u64,
    ) -> Result<UserRolePage, IamError> {
        let users = match filter.user_id.as_deref().filter(|s| !s.is_empty()) {
            Some(uid) => vec![uid.to_owned()],
            None => self.scan_bound_users().await?,
        };
        let all_roles = self.load_all_roles().await?;
        let mut matched = Vec::new();
        for user_id in users {
            let mut tenants = match filter.tenant_id.as_deref().filter(|s| !s.is_empty()) {
                Some(tid) => vec![tid.to_owned()],
                None => {
                    let key = self.user_tenants_key(&user_id);
                    let raw: Vec<String> = self
                        .pool
                        .smembers(&key)
                        .await
                        .map_err(redis_err("smembers user_tenants"))?;
                    raw
                }
            };
            tenants.sort();
            for tenant_id in tenants {
                let key = self.user_roles_key(&user_id, &tenant_id);
                let role_ids: Vec<String> = self
                    .pool
                    .smembers(&key)
                    .await
                    .map_err(redis_err("smembers user_roles"))?;
                let roles: Vec<IamRole> = role_ids
                    .iter()
                    .filter_map(|rid| all_roles.get(rid).cloned())
                    .collect();
                if roles.is_empty() {
                    continue;
                }
                let assignment = build_assignment(user_id.clone(), tenant_id, roles);
                if filter.matches(&assignment) {
                    matched.push(assignment);
                }
            }
        }
        let total = u64::try_from(matched.len()).unwrap_or(u64::MAX);
        let start = usize::try_from(offset).unwrap_or(usize::MAX);
        let take = usize::try_from(limit).unwrap_or(usize::MAX);
        let items = matched.into_iter().skip(start).take(take).collect();
        Ok(UserRolePage { items, total })
    }

    pub(super) async fn revoke_user_all_impl(&self, user_id: &str) -> Result<u64, IamError> {
        validate_non_empty("user_id", user_id)?;
        let tenants_key = self.user_tenants_key(user_id);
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
            for tenant_id in &tenants {
                let roles_key = self.user_roles_key(user_id, tenant_id);
                let role_ids: Vec<String> = self
                    .pool
                    .smembers(&roles_key)
                    .await
                    .map_err(redis_err("smembers user_roles before revoke"))?;
                let member = encode_assignee(user_id, tenant_id);
                for rid in role_ids {
                    let akey = self.role_assignees_key(&rid);
                    let _: i64 = self
                        .pool
                        .srem(&akey, &member)
                        .await
                        .map_err(redis_err("srem role_assignees"))?;
                }
            }
            let mut remaining_after_round = 0_i64;
            for chunk in tenants.chunks(REVOKE_ALL_CHUNK_SIZE) {
                let mut keys = Vec::with_capacity(1 + chunk.len());
                keys.push(tenants_key.clone());
                let mut args = Vec::with_capacity(chunk.len());
                for tenant_id in chunk {
                    keys.push(self.user_roles_key(user_id, tenant_id));
                    args.push(tenant_id.clone());
                }
                let reply: Vec<i64> = self
                    .pool
                    .eval(REVOKE_USER_ALL_LUA, keys, args)
                    .await
                    .map_err(redis_err("eval revoke_user_all"))?;
                let removed = reply.first().copied().unwrap_or(0);
                remaining_after_round = reply.get(1).copied().unwrap_or(0);
                total_removed = total_removed.saturating_add(u64::try_from(removed).unwrap_or(0));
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
        self.unindex_bound_user(user_id).await?;
        Ok(total_removed)
    }

    async fn scan_bound_users(&self) -> Result<Vec<String>, IamError> {
        let key = self.bound_users_key();
        let mut users = BTreeSet::new();
        let mut stream = std::pin::pin!(self.pool.next().sscan(key, "*", Some(SSCAN_PAGE_SIZE)));
        while let Some(mut page) = stream
            .try_next()
            .await
            .map_err(redis_err("sscan bound_users"))?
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
}
