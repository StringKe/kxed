use super::scripts::{
    decode_assignee, decode_role, encode_role_template, UNASSIGN_ROLE_LUA, UPSERT_ROLE_LUA,
};
use super::{redis_err, RedisIamStore};
use crate::mesh::iam::error::IamError;
use crate::mesh::iam::store::{
    validate_and_normalize_role, validate_non_empty, RoleFilter, RolePage,
};
use crate::mesh::iam::types::{DeletedRole, IamRole};
use crate::redis::fred::prelude::{HashesInterface, KeysInterface, LuaInterface, SetsInterface};
use std::collections::{BTreeMap, BTreeSet};

impl RedisIamStore {
    pub(super) async fn load_all_roles(&self) -> Result<BTreeMap<String, IamRole>, IamError> {
        let key = self.roles_key();
        let raw_values: Vec<String> = self
            .pool
            .hvals(&key)
            .await
            .map_err(redis_err("hvals roles"))?;
        let mut map = BTreeMap::new();
        for raw in raw_values {
            let role = decode_role(&raw)?;
            map.insert(role.id.clone(), role);
        }
        Ok(map)
    }

    pub(super) async fn upsert_role_impl(&self, role: IamRole) -> Result<IamRole, IamError> {
        let mut role = validate_and_normalize_role(role)?;
        let (prefix, suffix) = encode_role_template(&role)?;
        let key = self.roles_key();
        let reply: Result<String, _> = self
            .pool
            .eval(
                UPSERT_ROLE_LUA,
                vec![key],
                vec![
                    role.id.clone(),
                    role.slug.clone(),
                    role.version.to_string(),
                    prefix,
                    suffix,
                ],
            )
            .await;
        let version_raw = match reply {
            Ok(v) => v,
            Err(err) if err.to_string().contains("ERR_SLUG_CONFLICT") => {
                return Err(IamError::invalid(format!(
                    "role slug `{}` already exists",
                    role.slug
                )));
            }
            Err(err) => return Err(redis_err("eval upsert_role")(err)),
        };
        role.version = version_raw.parse::<u64>().map_err(|err| {
            IamError::storage(format!("invalid version from upsert_role script: {err}"))
        })?;
        Ok(role)
    }

    pub(super) async fn get_role_impl(&self, role_id: &str) -> Result<Option<IamRole>, IamError> {
        validate_non_empty("role_id", role_id)?;
        let key = self.roles_key();
        let raw: Option<String> = self
            .pool
            .hget(&key, role_id)
            .await
            .map_err(redis_err("hget role"))?;
        raw.as_deref().map(decode_role).transpose()
    }

    pub(super) async fn get_role_by_slug_impl(
        &self,
        slug: &str,
    ) -> Result<Option<IamRole>, IamError> {
        validate_non_empty("slug", slug)?;
        let roles = self.load_all_roles().await?;
        Ok(roles.into_values().find(|r| r.slug == slug))
    }

    pub(super) async fn list_roles_impl(
        &self,
        filter: RoleFilter,
        offset: u64,
        limit: u64,
    ) -> Result<RolePage, IamError> {
        let mut matched: Vec<IamRole> = self
            .load_all_roles()
            .await?
            .into_values()
            .filter(|role| filter.matches(role))
            .collect();
        matched.sort_by(|a, b| a.slug.cmp(&b.slug).then_with(|| a.id.cmp(&b.id)));
        let total = u64::try_from(matched.len()).unwrap_or(u64::MAX);
        let start = usize::try_from(offset).unwrap_or(usize::MAX);
        let take = usize::try_from(limit).unwrap_or(usize::MAX);
        let items = matched.into_iter().skip(start).take(take).collect();
        Ok(RolePage { items, total })
    }

    pub(super) async fn list_role_assignees_impl(
        &self,
        role_id: &str,
    ) -> Result<Vec<(String, String)>, IamError> {
        validate_non_empty("role_id", role_id)?;
        let key = self.role_assignees_key(role_id);
        let members: Vec<String> = self
            .pool
            .smembers(&key)
            .await
            .map_err(redis_err("smembers role_assignees"))?;
        let assignees: BTreeSet<(String, String)> = members
            .iter()
            .filter_map(|raw| decode_assignee(raw))
            .collect();
        Ok(assignees.into_iter().collect())
    }

    pub(super) async fn delete_role_impl(&self, role_id: &str) -> Result<DeletedRole, IamError> {
        validate_non_empty("role_id", role_id)?;
        let assignees = self.list_role_assignees_impl(role_id).await?;
        for (uid, tid) in &assignees {
            let roles_key = self.user_roles_key(uid, tid);
            let tenants_key = self.user_tenants_key(uid);
            let reply: Vec<i64> = self
                .pool
                .eval(
                    UNASSIGN_ROLE_LUA,
                    vec![roles_key, tenants_key],
                    vec![role_id.to_owned(), tid.clone()],
                )
                .await
                .map_err(redis_err("eval delete_role unassign"))?;
            if reply.get(1).copied().unwrap_or(0) == 0 {
                self.unindex_bound_user(uid).await?;
            }
        }
        let assignees_key = self.role_assignees_key(role_id);
        let _: i64 = self
            .pool
            .del(&assignees_key)
            .await
            .map_err(redis_err("del role_assignees"))?;
        let roles_key = self.roles_key();
        let removed: i64 = self
            .pool
            .hdel(&roles_key, role_id)
            .await
            .map_err(redis_err("hdel role"))?;
        Ok(DeletedRole {
            existed: removed > 0,
            affected_users: assignees,
        })
    }
}
