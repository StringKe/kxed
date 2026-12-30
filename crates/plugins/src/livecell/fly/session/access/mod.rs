mod mesh;
mod policies;

pub(in crate::livecell::fly) use mesh::expand_admin_url;
use mesh::spoke_fallback_profile;
pub use policies::{
    AppAccessPolicyConfig, app_access_policies, assert_no_wildcard_app_access,
    scoped_app_admin_policies,
};

use super::FlyAccounts;
use kxed_core::auth::{ActionMeta, ActionSchema, SchemaFragment};
use kxed_livecell::fly::{
    AccountLinks, AppLink, PanelAccess, account::SharedApiTokenService, authorize_bounded,
    panel::MENU_TENANT_LIMIT,
};
use kxed_livecell::{Viewer, ViewerProfile, ViewerTenant};

/// Spoke 面板路径访问的 Cedar 动作标识（对应 `Fly::Action::"Panel.Access"`）。
pub const FLY_PANEL_ACCESS_ACTION: &str = "Fly::Panel.Access";

/// 跨应用切换器可见性判定的 Cedar 动作标识（对应 `Fly::Action::"App.Access"`）。
pub const FLY_APP_ACCESS_ACTION: &str = "Fly::App.Access";

/// 返回声明 `Fly::Panel.Access` 与 `Fly::App.Access` 动作的 Cedar [`SchemaFragment`]，供应用启动期注册。
pub fn fly_access_schema_fragment() -> SchemaFragment {
    SchemaFragment::new(None)
        .with_action(ActionSchema::from_meta(ActionMeta {
            id: FLY_PANEL_ACCESS_ACTION,
            namespace: "Fly",
            name: "Panel.Access",
            resource_type: Some("Resource"),
            read: true,
            write: false,
            sensitive: false,
        }))
        .with_action(ActionSchema::from_meta(ActionMeta {
            id: FLY_APP_ACCESS_ACTION,
            namespace: "Fly",
            name: "App.Access",
            resource_type: Some("Resource"),
            read: true,
            write: false,
            sensitive: false,
        }))
}

impl PanelAccess for FlyAccounts {
    async fn allows(&self, panel: &str, viewer: &Viewer, path: &str) -> Result<bool, String> {
        if !self
            .session_matches(viewer)
            .await
            .map_err(|error| error.to_string())?
        {
            tracing::warn!(
                target: "kxed::livecell::access",
                guard = viewer.guard().unwrap_or(""),
                reason = "session_mismatch",
                panel,
                path,
                subject = viewer.subject().unwrap_or(""),
                tenant = viewer.tenant().unwrap_or(""),
                "panel access denied"
            );
            return Ok(false);
        }
        if self.allows_sso_without_local_db(viewer) {
            let allowed = self.allows_mesh_iam_spoke(panel, viewer, path).await?;
            if !allowed {
                tracing::warn!(
                    target: "kxed::livecell::access",
                    guard = viewer.guard().unwrap_or(""),
                    reason = "spoke_mesh_iam_denied",
                    panel,
                    path,
                    subject = viewer.subject().unwrap_or(""),
                    tenant = viewer.tenant().unwrap_or(""),
                    "panel access denied"
                );
            }
            return Ok(allowed);
        }
        if let Some(required) = self
            .pending_compliance_redirect(viewer)
            .await
            .map_err(|error| error.to_string())?
        {
            tracing::warn!(
                target: "kxed::livecell::access",
                guard = viewer.guard().unwrap_or(""),
                reason = "pending_compliance_redirect",
                required = %required,
                panel,
                path,
                subject = viewer.subject().unwrap_or(""),
                tenant = viewer.tenant().unwrap_or(""),
                "panel access blocked pending compliance"
            );
            return Ok(false);
        }
        let allowed = self
            .service()
            .map_err(|error| error.to_string())?
            .allows(panel, viewer, path)
            .await
            .map_err(|error| error.to_string())?;
        if !allowed {
            tracing::warn!(
                target: "kxed::livecell::access",
                guard = viewer.guard().unwrap_or(""),
                reason = "service_denied",
                panel,
                path,
                subject = viewer.subject().unwrap_or(""),
                tenant = viewer.tenant().unwrap_or(""),
                "panel access denied"
            );
        }
        Ok(allowed)
    }

    async fn allows_paths(
        &self,
        panel: &str,
        viewer: &Viewer,
        paths: &[String],
    ) -> Result<Vec<bool>, String> {
        crate::identity::turn_cache::ensure_scope(async {
            if !self
                .session_matches(viewer)
                .await
                .map_err(|error| error.to_string())?
            {
                tracing::warn!(
                    target: "kxed::livecell::access",
                    guard = viewer.guard().unwrap_or(""),
                    reason = "session_mismatch",
                    panel,
                    paths = paths.len(),
                    subject = viewer.subject().unwrap_or(""),
                    tenant = viewer.tenant().unwrap_or(""),
                    "panel paths denied"
                );
                return Ok(vec![false; paths.len()]);
            }
            if self.allows_sso_without_local_db(viewer) {
                return authorize_bounded(
                    paths
                        .iter()
                        .map(|path| self.allows_mesh_iam_spoke(panel, viewer, path)),
                )
                .await;
            }
            if let Some(required) = self
                .pending_compliance_redirect(viewer)
                .await
                .map_err(|error| error.to_string())?
            {
                tracing::warn!(
                    target: "kxed::livecell::access",
                    guard = viewer.guard().unwrap_or(""),
                    reason = "pending_compliance_redirect",
                    required = %required,
                    panel,
                    paths = paths.len(),
                    subject = viewer.subject().unwrap_or(""),
                    tenant = viewer.tenant().unwrap_or(""),
                    "panel paths blocked pending compliance"
                );
                return Ok(vec![false; paths.len()]);
            }
            let service = self.service().map_err(|error| error.to_string())?;
            authorize_bounded(paths.iter().map(|path| service.allows(panel, viewer, path)))
                .await
                .map_err(|error| error.to_string())
        })
        .await
    }

    /// 显示名（没填时用主登录标识）与租户名取自账户 service，角色是当前租户里的成员角色；无状态或共享会话子站不依赖本地账户表。
    async fn profile(&self, viewer: &Viewer) -> Result<ViewerProfile, String> {
        let single_tenant = self.tenancy().is_single();
        if viewer.auth_session().is_none()
            && let Some(claims) = self.stateless_claims(viewer)
        {
            let mut profile = claims.to_viewer_profile();
            if single_tenant {
                profile.menu_tenants.clear();
            }
            return Ok(profile);
        }
        let service = self.service().map_err(|error| error.to_string())?;
        let user = self.account_of(viewer).map_err(|error| error.to_string())?;
        let joined = futures_util::try_join!(
            service.profile(viewer),
            async {
                if single_tenant {
                    Ok(Vec::new())
                } else {
                    service
                        .tenants_capped(viewer, None, MENU_TENANT_LIMIT + 1)
                        .await
                }
            },
            self.role_in(user, viewer.tenant()),
        );
        let (profile, mut tenants, role) = match joined {
            Ok(values) => values,
            Err(_) if self.is_spoke_shared_store() => {
                let mut profile = spoke_fallback_profile(viewer);
                if single_tenant {
                    profile.menu_tenants.clear();
                }
                return Ok(profile);
            }
            Err(error) => return Err(error.to_string()),
        };
        if !single_tenant
            && let Some(current) = viewer.tenant()
            && !tenants.iter().any(|tenant| tenant.id == current)
        {
            let found = service.find_member_tenant(viewer, current).await;
            let found = found.map_err(|error| error.to_string())?;
            tenants.extend(found);
        }
        let tenants = if single_tenant {
            Vec::new()
        } else {
            tenants
                .into_iter()
                .map(|tenant| {
                    let current = viewer.tenant() == Some(tenant.id.as_str());
                    ViewerTenant::new(tenant.id, tenant.name).with_current(current)
                })
                .collect()
        };
        let name = if profile.display_name.trim().is_empty() {
            profile.identifier().to_owned()
        } else {
            profile.display_name
        };
        Ok(ViewerProfile {
            display_name: Some(name),
            avatar_url: None,
            roles: role.into_iter().collect(),
            menu_tenants: tenants,
        })
    }

    /// Panel 顶栏的缺省账户菜单指向站内账户路由：无状态 Spoke 上由 `/account/profile`、`/account/sessions` 等入口按当前请求 `Host` 动态展开 `{host}` 并附带完整子站 `return_to` 后 303 跳转至 Hub，避免把未替换的 `{host}` 占位符输出到 HTML。
    fn account_links(&self) -> Option<AccountLinks> {
        Some(AccountLinks {
            profile: self.path("profile"),
            sessions: self.path("sessions"),
            logout: self.path("logout"),
            tenant: self.path("tenant"),
            stop_impersonating: self.path("stop-impersonating"),
        })
    }

    fn role_label(&self, role: &str) -> Option<kxed_livecell::Text> {
        self.registered_role_label(role)
    }

    fn api_tokens(&self) -> Option<SharedApiTokenService> {
        Some(SharedApiTokenService::new(self.clone()))
    }

    fn account_tokens_url(&self) -> Option<String> {
        (self.api_tokens_enabled() || self.tokens_forwarded_to_hub()).then(|| self.path("tokens"))
    }

    async fn accessible_apps(&self, viewer: &Viewer) -> Vec<AppLink> {
        self.mesh_accessible_apps(viewer).await
    }

    fn timezone_switcher(&self) -> Option<kxed_livecell::fly::TimezoneSwitcher> {
        self.configured_timezone_switcher()
    }

    fn app_launcher_url(&self) -> Option<String> {
        FlyAccounts::app_launcher_url(self)
    }
}

impl FlyAccounts {
    /// 读取已生效的 `[fly]` 配置段（插件未启动时返回 `None`）。
    pub fn fly_config(&self) -> Option<std::sync::Arc<super::FlyConfig>> {
        self.installed()
            .ok()
            .map(|installed| installed.fly_config.clone())
    }

    /// 按 `[fly]` 配置构造时区切换器；仅在配置了 `default_timezone` 或 `pinned_timezones` 时返回 `Some`。
    pub fn configured_timezone_switcher(&self) -> Option<kxed_livecell::fly::TimezoneSwitcher> {
        let cfg = self.fly_config()?;
        cfg.has_timezone_config()
            .then(|| cfg.timezone_switcher().ok())
            .flatten()
    }

    fn allows_sso_without_local_db(&self, viewer: &Viewer) -> bool {
        let Ok(installed) = self.installed() else {
            return false;
        };
        if viewer.auth_session().is_none() && installed.stateless_sso.is_some() {
            return true;
        }
        installed.spoke_shared_store
    }

    fn is_spoke_shared_store(&self) -> bool {
        self.installed()
            .ok()
            .is_some_and(|installed| installed.spoke_shared_store)
    }
}
