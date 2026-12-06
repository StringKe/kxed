use crate::mesh::iam::error::IamError;
use crate::mesh::iam::store::{
    build_assignment, compute_resolved_access, next_version, normalize_role_ids,
    validate_and_normalize_role, validate_manifest, validate_non_empty, IamStore, RoleFilter,
    RolePage, UserRoleFilter, UserRolePage,
};
use crate::mesh::iam::types::{AppManifest, DeletedRole, IamRole, ResolvedAccess};
use futures_util::future::BoxFuture;
use parking_lot::RwLock;
use std::collections::{BTreeMap, BTreeSet};

type BindingKey = (String, String, String);

#[derive(Default)]
struct MemoryIamState {
    apps: BTreeMap<String, AppManifest>,
    roles: BTreeMap<String, IamRole>,
    bindings: BTreeSet<BindingKey>,
}

/// 进程内内存版 [`IamStore`]，无外部数据库依赖，适用于单机总台与测试环境。
#[derive(Default)]
pub struct MemoryIamStore {
    state: RwLock<MemoryIamState>,
}

impl MemoryIamStore {
    /// 构造空的内存权限存储。
    pub fn new() -> Self {
        Self::default()
    }
}

impl IamStore for MemoryIamStore {
    fn upsert_role(&self, role: IamRole) -> BoxFuture<'_, Result<IamRole, IamError>> {
        Box::pin(async move {
            let mut role = validate_and_normalize_role(role)?;
            let mut state = self.state.write();
            if state
                .roles
                .values()
                .any(|existing| existing.slug == role.slug && existing.id != role.id)
            {
                return Err(IamError::invalid(format!(
                    "role slug `{}` already exists",
                    role.slug
                )));
            }
            let existing_ver = state.roles.get(&role.id).map(|r| r.version);
            role.version = next_version(existing_ver, role.version);
            state.roles.insert(role.id.clone(), role.clone());
            Ok(role)
        })
    }

    fn get_role(&self, role_id: &str) -> BoxFuture<'_, Result<Option<IamRole>, IamError>> {
        let role_id = role_id.to_owned();
        Box::pin(async move {
            validate_non_empty("role_id", &role_id)?;
            let state = self.state.read();
            Ok(state.roles.get(&role_id).cloned())
        })
    }

    fn get_role_by_slug(&self, slug: &str) -> BoxFuture<'_, Result<Option<IamRole>, IamError>> {
        let slug = slug.to_owned();
        Box::pin(async move {
            validate_non_empty("slug", &slug)?;
            let state = self.state.read();
            Ok(state.roles.values().find(|r| r.slug == slug).cloned())
        })
    }

    fn list_roles(
        &self,
        filter: RoleFilter,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'_, Result<RolePage, IamError>> {
        Box::pin(async move {
            let state = self.state.read();
            let mut matched: Vec<IamRole> = state
                .roles
                .values()
                .filter(|role| filter.matches(role))
                .cloned()
                .collect();
            matched.sort_by(|a, b| a.slug.cmp(&b.slug).then_with(|| a.id.cmp(&b.id)));
            let total = u64::try_from(matched.len()).unwrap_or(u64::MAX);
            let start = usize::try_from(offset).unwrap_or(usize::MAX);
            let take = usize::try_from(limit).unwrap_or(usize::MAX);
            let items = matched.into_iter().skip(start).take(take).collect();
            Ok(RolePage { items, total })
        })
    }

    fn delete_role(&self, role_id: &str) -> BoxFuture<'_, Result<DeletedRole, IamError>> {
        let role_id = role_id.to_owned();
        Box::pin(async move {
            validate_non_empty("role_id", &role_id)?;
            let mut state = self.state.write();
            let existed = state.roles.remove(&role_id).is_some();
            let mut affected = BTreeSet::new();
            state.bindings.retain(|(uid, tid, rid)| {
                if rid == &role_id {
                    affected.insert((uid.clone(), tid.clone()));
                    false
                } else {
                    true
                }
            });
            Ok(DeletedRole {
                existed,
                affected_users: affected.into_iter().collect(),
            })
        })
    }

    fn assign_role(
        &self,
        user_id: &str,
        tenant_id: &str,
        role_id: &str,
    ) -> BoxFuture<'_, Result<bool, IamError>> {
        let (user_id, tenant_id, role_id) =
            (user_id.to_owned(), tenant_id.to_owned(), role_id.to_owned());
        Box::pin(async move {
            validate_non_empty("user_id", &user_id)?;
            validate_non_empty("tenant_id", &tenant_id)?;
            validate_non_empty("role_id", &role_id)?;
            let mut state = self.state.write();
            if !state.roles.contains_key(&role_id) {
                return Err(IamError::invalid(format!(
                    "role `{role_id}` does not exist"
                )));
            }
            Ok(state.bindings.insert((user_id, tenant_id, role_id)))
        })
    }

    fn unassign_role(
        &self,
        user_id: &str,
        tenant_id: &str,
        role_id: &str,
    ) -> BoxFuture<'_, Result<bool, IamError>> {
        let (user_id, tenant_id, role_id) =
            (user_id.to_owned(), tenant_id.to_owned(), role_id.to_owned());
        Box::pin(async move {
            validate_non_empty("user_id", &user_id)?;
            validate_non_empty("tenant_id", &tenant_id)?;
            validate_non_empty("role_id", &role_id)?;
            let mut state = self.state.write();
            Ok(state.bindings.remove(&(user_id, tenant_id, role_id)))
        })
    }

    fn set_user_roles(
        &self,
        user_id: &str,
        tenant_id: &str,
        role_ids: &[String],
    ) -> BoxFuture<'_, Result<Vec<String>, IamError>> {
        let user_id = user_id.to_owned();
        let tenant_id = tenant_id.to_owned();
        let role_ids = role_ids.to_vec();
        Box::pin(async move {
            validate_non_empty("user_id", &user_id)?;
            validate_non_empty("tenant_id", &tenant_id)?;
            let normalized = normalize_role_ids(&role_ids)?;
            let mut state = self.state.write();
            for rid in &normalized {
                if !state.roles.contains_key(rid) {
                    return Err(IamError::invalid(format!("role `{rid}` does not exist")));
                }
            }
            state
                .bindings
                .retain(|(uid, tid, _)| !(uid == &user_id && tid == &tenant_id));
            for rid in &normalized {
                state
                    .bindings
                    .insert((user_id.clone(), tenant_id.clone(), rid.clone()));
            }
            Ok(normalized)
        })
    }

    fn list_user_roles(
        &self,
        user_id: &str,
        tenant_id: &str,
    ) -> BoxFuture<'_, Result<Vec<IamRole>, IamError>> {
        let user_id = user_id.to_owned();
        let tenant_id = tenant_id.to_owned();
        Box::pin(async move {
            validate_non_empty("user_id", &user_id)?;
            validate_non_empty("tenant_id", &tenant_id)?;
            let state = self.state.read();
            let mut roles: Vec<IamRole> = state
                .bindings
                .iter()
                .filter(|(uid, tid, _)| uid == &user_id && tid == &tenant_id)
                .filter_map(|(_, _, rid)| state.roles.get(rid).cloned())
                .collect();
            roles.sort_by(|a, b| a.slug.cmp(&b.slug).then_with(|| a.id.cmp(&b.id)));
            Ok(roles)
        })
    }

    fn list_user_role_bindings(
        &self,
        filter: UserRoleFilter,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'_, Result<UserRolePage, IamError>> {
        Box::pin(async move {
            let state = self.state.read();
            let mut grouped: BTreeMap<(String, String), Vec<IamRole>> = BTreeMap::new();
            for (uid, tid, rid) in &state.bindings {
                if let Some(role) = state.roles.get(rid) {
                    grouped
                        .entry((uid.clone(), tid.clone()))
                        .or_default()
                        .push(role.clone());
                }
            }
            let matched: Vec<_> = grouped
                .into_iter()
                .map(|((uid, tid), roles)| build_assignment(uid, tid, roles))
                .filter(|item| filter.matches(item))
                .collect();
            let total = u64::try_from(matched.len()).unwrap_or(u64::MAX);
            let start = usize::try_from(offset).unwrap_or(usize::MAX);
            let take = usize::try_from(limit).unwrap_or(usize::MAX);
            let items = matched.into_iter().skip(start).take(take).collect();
            Ok(UserRolePage { items, total })
        })
    }

    fn list_role_assignees(
        &self,
        role_id: &str,
    ) -> BoxFuture<'_, Result<Vec<(String, String)>, IamError>> {
        let role_id = role_id.to_owned();
        Box::pin(async move {
            validate_non_empty("role_id", &role_id)?;
            let state = self.state.read();
            let assignees: BTreeSet<(String, String)> = state
                .bindings
                .iter()
                .filter(|(_, _, rid)| rid == &role_id)
                .map(|(uid, tid, _)| (uid.clone(), tid.clone()))
                .collect();
            Ok(assignees.into_iter().collect())
        })
    }

    fn revoke_user_all(&self, user_id: &str) -> BoxFuture<'_, Result<u64, IamError>> {
        let user_id = user_id.to_owned();
        Box::pin(async move {
            validate_non_empty("user_id", &user_id)?;
            let mut state = self.state.write();
            let before = state.bindings.len();
            state.bindings.retain(|(uid, _, _)| uid != &user_id);
            let removed = before.saturating_sub(state.bindings.len());
            Ok(u64::try_from(removed).unwrap_or(u64::MAX))
        })
    }

    fn resolve_access(
        &self,
        user_id: &str,
        tenant_id: &str,
        app_slug: &str,
    ) -> BoxFuture<'_, Result<ResolvedAccess, IamError>> {
        let (user_id, tenant_id, app_slug) = (
            user_id.to_owned(),
            tenant_id.to_owned(),
            app_slug.to_owned(),
        );
        Box::pin(async move {
            validate_non_empty("user_id", &user_id)?;
            validate_non_empty("tenant_id", &tenant_id)?;
            validate_non_empty("app_slug", &app_slug)?;
            let state = self.state.read();
            let roles: Vec<IamRole> = state
                .bindings
                .iter()
                .filter(|(uid, tid, _)| uid == &user_id && tid == &tenant_id)
                .filter_map(|(_, _, rid)| state.roles.get(rid).cloned())
                .collect();
            let apps: Vec<AppManifest> = state.apps.values().cloned().collect();
            Ok(compute_resolved_access(
                &user_id, &tenant_id, &app_slug, &roles, &apps,
            ))
        })
    }

    fn register_app(&self, manifest: AppManifest) -> BoxFuture<'_, Result<(), IamError>> {
        Box::pin(async move {
            validate_manifest(&manifest)?;
            let mut state = self.state.write();
            state.apps.insert(manifest.app_slug.clone(), manifest);
            Ok(())
        })
    }

    fn remove_app(&self, app_slug: &str) -> BoxFuture<'_, Result<bool, IamError>> {
        let app_slug = app_slug.to_owned();
        Box::pin(async move {
            validate_non_empty("app_slug", &app_slug)?;
            let mut state = self.state.write();
            Ok(state.apps.remove(&app_slug).is_some())
        })
    }

    fn list_apps(&self) -> BoxFuture<'_, Result<Vec<AppManifest>, IamError>> {
        Box::pin(async move {
            let state = self.state.read();
            let mut apps: Vec<AppManifest> = state.apps.values().cloned().collect();
            apps.sort_by(|a, b| {
                a.sort_order
                    .cmp(&b.sort_order)
                    .then_with(|| a.app_slug.cmp(&b.app_slug))
            });
            Ok(apps)
        })
    }
}
