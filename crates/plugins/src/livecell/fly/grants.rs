//! Fly 账户的 `GuardAccess` 实现：合并本地租户成员角色、无状态 SSO 声明角色与 `MeshIamSpoke` 跨应用角色和权限（超管授予 `*`）。
//! `FlyAccountPlugin::seaorm`、`database` 与 `stateless_spoke` 缺省将其挂到账户 guard；需要自定义来源时用 `with_access` 覆盖。

use super::FlyAccounts;
use kxed_core::access::{AccessError, Grants, GuardAccess, MAX_GRANT_BYTES};
use kxed_core::Identity;
use std::collections::BTreeSet;

/// 没选租户、不是成员或 service 没有管理面时按无状态 SSO 声明与 `MeshIamSpoke` 补齐角色与权限。
impl GuardAccess for FlyAccounts {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        let mut roles = BTreeSet::new();
        #[allow(unused_mut)]
        let mut permissions: BTreeSet<String> = BTreeSet::new();

        if let Some(role) = self
            .role_of_subject(Some(identity.subject()), identity.tenant())
            .await
            .map_err(|_| AccessError::Unavailable)?
        {
            roles.insert(role);
        }

        if let Ok(installed) = self.installed() {
            if let Some(rt) = installed.stateless_sso.as_ref() {
                if let Some(claims) = rt.cached_claims(identity.subject(), identity.tenant()) {
                    for role in claims.roles {
                        if valid_role_name(&role) {
                            roles.insert(role);
                        }
                    }
                }
            }

            #[cfg(feature = "mesh-iam")]
            if let (Some((spoke, mesh)), Some(tenant)) =
                (installed.mesh_iam.spoke.as_ref(), identity.tenant())
            {
                match spoke
                    .resolve_in_tenant(mesh, identity.subject(), tenant)
                    .await
                {
                    Ok(resolved) => {
                        for role in resolved.roles {
                            if valid_role_name(&role) {
                                roles.insert(role);
                            }
                        }
                        if resolved.is_super_admin {
                            permissions.insert("*".to_owned());
                        }
                        collect_mesh_permissions(
                            &resolved.permissions,
                            spoke.manifest(),
                            &mut permissions,
                        );
                    }
                    Err(error) => {
                        tracing::warn!(
                            target: "kxed::livecell",
                            subject = identity.subject(),
                            tenant,
                            %error,
                            "mesh iam spoke resolve failed while building GuardAccess grants"
                        );
                    }
                }
            }
        }

        Ok(Grants::new(roles, permissions)?)
    }
}

fn valid_grant_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_GRANT_BYTES
        && !value
            .bytes()
            .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
}

fn valid_role_name(value: &str) -> bool {
    valid_grant_name(value) && !value.contains('*')
}

#[cfg(feature = "mesh-iam")]
fn valid_grant_permission(value: &str) -> bool {
    if !valid_grant_name(value) {
        return false;
    }
    match value.find('*') {
        None => true,
        Some(index) => index + 1 == value.len() && (value == "*" || value.ends_with(".*")),
    }
}

#[cfg(feature = "mesh-iam")]
fn collect_mesh_permissions(
    raw: &[String],
    manifest: &crate::mesh::iam::AppManifest,
    out: &mut BTreeSet<String>,
) {
    for perm in raw {
        if valid_grant_permission(perm) {
            out.insert(perm.clone());
        } else if perm.ends_with(":*") {
            for spec in &manifest.permissions {
                if crate::mesh::iam::matches_permission(perm, &spec.key)
                    && valid_grant_permission(&spec.key)
                {
                    out.insert(spec.key.clone());
                }
            }
        }
    }
}
