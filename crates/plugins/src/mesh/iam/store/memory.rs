use crate::mesh::iam::error::IamError;
use crate::mesh::iam::store::{
    compute_resolved_access, next_version, validate_grant, validate_manifest, validate_non_empty,
    GrantFilter, GrantPage, IamStore,
};
use crate::mesh::iam::types::{AppGrant, AppManifest, ResolvedAccess};
use futures_util::future::BoxFuture;
use parking_lot::RwLock;
use std::collections::BTreeMap;

type GrantKey = (String, String, String);

#[derive(Default)]
struct MemoryIamState {
    apps: BTreeMap<String, AppManifest>,
    grants: BTreeMap<GrantKey, AppGrant>,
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
    fn upsert_grant(&self, mut grant: AppGrant) -> BoxFuture<'_, Result<AppGrant, IamError>> {
        Box::pin(async move {
            validate_grant(&grant)?;
            let mut state = self.state.write();
            let key = (
                grant.user_id.clone(),
                grant.tenant_id.clone(),
                grant.app_slug.clone(),
            );
            let existing = state.grants.get(&key).map(|entry| entry.version);
            grant.version = next_version(existing, grant.version);
            state.grants.insert(key, grant.clone());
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
            let mut state = self.state.write();
            Ok(state
                .grants
                .remove(&(user_id, tenant_id, app_slug))
                .is_some())
        })
    }

    fn revoke_user_all(&self, user_id: &str) -> BoxFuture<'_, Result<u64, IamError>> {
        let user_id = user_id.to_owned();
        Box::pin(async move {
            validate_non_empty("user_id", &user_id)?;
            let mut state = self.state.write();
            let before = state.grants.len();
            state.grants.retain(|(uid, _, _), _| uid != &user_id);
            let removed = before.saturating_sub(state.grants.len());
            Ok(u64::try_from(removed).unwrap_or(u64::MAX))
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
            let state = self.state.read();
            let grants = state
                .grants
                .iter()
                .filter(|((uid, tid, _), _)| uid == &user_id && tid == &tenant_id)
                .map(|(_, grant)| grant.clone())
                .collect();
            Ok(grants)
        })
    }

    fn list_grants(
        &self,
        filter: GrantFilter,
        offset: u64,
        limit: u64,
    ) -> BoxFuture<'_, Result<GrantPage, IamError>> {
        Box::pin(async move {
            let state = self.state.read();
            let matched: Vec<AppGrant> = state
                .grants
                .values()
                .filter(|grant| filter.matches(grant))
                .cloned()
                .collect();
            let total = u64::try_from(matched.len()).unwrap_or(u64::MAX);
            let start = usize::try_from(offset).unwrap_or(usize::MAX);
            let take = usize::try_from(limit).unwrap_or(usize::MAX);
            let items = matched.into_iter().skip(start).take(take).collect();
            Ok(GrantPage { items, total })
        })
    }

    fn get_grant(
        &self,
        user_id: &str,
        tenant_id: &str,
        app_slug: &str,
    ) -> BoxFuture<'_, Result<Option<AppGrant>, IamError>> {
        let user_id = user_id.to_owned();
        let tenant_id = tenant_id.to_owned();
        let app_slug = app_slug.to_owned();
        Box::pin(async move {
            validate_non_empty("user_id", &user_id)?;
            validate_non_empty("tenant_id", &tenant_id)?;
            validate_non_empty("app_slug", &app_slug)?;
            let state = self.state.read();
            Ok(state.grants.get(&(user_id, tenant_id, app_slug)).cloned())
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
            let state = self.state.read();
            let grants: Vec<AppGrant> = state
                .grants
                .iter()
                .filter(|((uid, tid, _), _)| uid == &user_id && tid == &tenant_id)
                .map(|(_, grant)| grant.clone())
                .collect();
            let apps: Vec<AppManifest> = state.apps.values().cloned().collect();
            Ok(compute_resolved_access(
                &user_id, &tenant_id, &app_slug, &grants, &apps,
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
