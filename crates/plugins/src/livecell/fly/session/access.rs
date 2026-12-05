use super::FlyAccounts;
use kxed_livecell::fly::{
    account::SharedApiTokenService, authorize_bounded, panel::MENU_TENANT_LIMIT, AccountLinks,
    PanelAccess,
};
use kxed_livecell::{Viewer, ViewerProfile, ViewerTenant};

impl PanelAccess for FlyAccounts {
    async fn allows(&self, panel: &str, viewer: &Viewer, path: &str) -> Result<bool, String> {
        if !self
            .session_matches(viewer)
            .await
            .map_err(|error| error.to_string())?
        {
            return Ok(false);
        }
        if self.allows_sso_without_local_db(viewer) {
            return Ok(true);
        }
        if self
            .pending_compliance_redirect(viewer)
            .await
            .map_err(|error| error.to_string())?
            .is_some()
        {
            return Ok(false);
        }
        self.service()
            .map_err(|error| error.to_string())?
            .allows(panel, viewer, path)
            .await
            .map_err(|error| error.to_string())
    }

    async fn allows_paths(
        &self,
        panel: &str,
        viewer: &Viewer,
        paths: &[String],
    ) -> Result<Vec<bool>, String> {
        if !self
            .session_matches(viewer)
            .await
            .map_err(|error| error.to_string())?
        {
            return Ok(vec![false; paths.len()]);
        }
        if self.allows_sso_without_local_db(viewer) {
            return Ok(vec![true; paths.len()]);
        }
        if self
            .pending_compliance_redirect(viewer)
            .await
            .map_err(|error| error.to_string())?
            .is_some()
        {
            return Ok(vec![false; paths.len()]);
        }
        let service = self.service().map_err(|error| error.to_string())?;
        authorize_bounded(paths.iter().map(|path| service.allows(panel, viewer, path)))
            .await
            .map_err(|error| error.to_string())
    }

    /// 显示名（没填时用主登录标识）与租户名取自账户 service，角色是当前租户里的成员角色；无状态或共享会话子站不依赖本地账户表。
    async fn profile(&self, viewer: &Viewer) -> Result<ViewerProfile, String> {
        if viewer.auth_session().is_none() {
            if let Some(claims) = self.stateless_claims(viewer) {
                return Ok(claims.to_viewer_profile());
            }
        }
        let service = self.service().map_err(|error| error.to_string())?;
        let user = self.account_of(viewer).map_err(|error| error.to_string())?;
        let joined = futures_util::try_join!(
            service.profile(viewer),
            service.tenants_capped(viewer, None, MENU_TENANT_LIMIT + 1),
            self.role_in(user, viewer.tenant()),
        );
        let (profile, mut tenants, role) = match joined {
            Ok(values) => values,
            Err(_) if self.is_spoke_shared_store() => {
                return Ok(spoke_fallback_profile(viewer));
            }
            Err(error) => return Err(error.to_string()),
        };
        if let Some(current) = viewer.tenant() {
            if !tenants.iter().any(|tenant| tenant.id == current) {
                let found = service.find_member_tenant(viewer, current).await;
                let found = found.map_err(|error| error.to_string())?;
                tenants.extend(found);
            }
        }
        let tenants = tenants
            .into_iter()
            .map(|tenant| {
                let current = viewer.tenant() == Some(tenant.id.as_str());
                ViewerTenant::new(tenant.id, tenant.name).with_current(current)
            })
            .collect();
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

    /// Panel 顶栏的缺省账户菜单指向这套账户路由：账户页、退出确认页与租户切换确认页。
    fn account_links(&self) -> Option<AccountLinks> {
        Some(AccountLinks {
            profile: self.path("profile"),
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
}

impl FlyAccounts {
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

fn spoke_fallback_profile(viewer: &Viewer) -> ViewerProfile {
    let menu_tenants = viewer
        .tenant()
        .map(|id| vec![ViewerTenant::new(id, id).with_current(true)])
        .unwrap_or_default();
    ViewerProfile {
        display_name: viewer.subject().map(str::to_owned),
        avatar_url: None,
        roles: Vec::new(),
        menu_tenants,
    }
}
