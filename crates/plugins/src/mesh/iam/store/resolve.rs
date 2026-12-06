use crate::mesh::iam::types::{
    is_app_permission, AccessibleApp, AppManifest, IamRole, ResolvedAccess, UserRoleAssignment,
};
use std::collections::{BTreeMap, BTreeSet};

/// 根据主体在目标租户下绑定的全部角色实体与已注册应用清单，自动推导最终 [`ResolvedAccess`]。
pub(crate) fn compute_resolved_access(
    user_id: &str,
    tenant_id: &str,
    app_slug: &str,
    roles: &[IamRole],
    apps: &[AppManifest],
) -> ResolvedAccess {
    let app_map: BTreeMap<&str, &AppManifest> = apps
        .iter()
        .map(|app| (app.app_slug.as_str(), app))
        .collect();
    let target_manifest = app_map.get(app_slug).copied();

    let mut is_super_admin = false;
    let mut effective_roles = BTreeSet::new();
    let mut perm_set = BTreeSet::new();
    let mut version = 0_u64;

    for role in roles {
        if role.is_super_admin {
            is_super_admin = true;
            effective_roles.insert(role.slug.clone());
            perm_set.extend(role.permissions.iter().cloned());
            version = version.saturating_add(role.version);
            continue;
        }
        let matched: Vec<_> = role
            .permissions
            .iter()
            .filter(|perm| is_app_permission(perm, app_slug, target_manifest))
            .cloned()
            .collect();
        if !matched.is_empty() {
            effective_roles.insert(role.slug.clone());
            perm_set.extend(matched);
            version = version.saturating_add(role.version);
        }
    }

    let mut accessible_apps: Vec<AccessibleApp> = app_map
        .into_values()
        .filter(|app| {
            is_super_admin
                || roles.iter().any(|r| {
                    r.permissions
                        .iter()
                        .any(|p| is_app_permission(p, &app.app_slug, Some(app)))
                })
        })
        .map(AppManifest::to_accessible_app)
        .collect();
    accessible_apps.sort_by(|a, b| (a.sort_order, &a.app_slug).cmp(&(b.sort_order, &b.app_slug)));

    ResolvedAccess {
        user_id: user_id.to_owned(),
        tenant_id: tenant_id.to_owned(),
        app_slug: app_slug.to_owned(),
        roles: effective_roles.into_iter().collect(),
        permissions: perm_set.into_iter().collect(),
        is_super_admin,
        version,
        accessible_apps,
    }
}

pub(crate) fn build_assignment(
    user_id: String,
    tenant_id: String,
    mut roles: Vec<IamRole>,
) -> UserRoleAssignment {
    roles.sort_by(|a, b| a.slug.cmp(&b.slug).then_with(|| a.id.cmp(&b.id)));
    UserRoleAssignment {
        user_id,
        tenant_id,
        role_ids: roles.iter().map(|r| r.id.clone()).collect(),
        role_slugs: roles.iter().map(|r| r.slug.clone()).collect(),
        role_names: roles.iter().map(|r| r.name.clone()).collect(),
    }
}
