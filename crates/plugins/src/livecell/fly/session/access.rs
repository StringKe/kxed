use super::FlyAccounts;
use kxed_livecell::fly::{
    account::SharedApiTokenService, authorize_bounded, panel::MENU_TENANT_LIMIT, AccountLinks,
    AppLink, PanelAccess,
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
            return self.allows_mesh_iam_spoke(viewer).await;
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
            let allowed = self.allows_mesh_iam_spoke(viewer).await?;
            return Ok(vec![allowed; paths.len()]);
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
        let single_tenant = self.tenancy().is_single();
        if viewer.auth_session().is_none() {
            if let Some(claims) = self.stateless_claims(viewer) {
                let mut profile = claims.to_viewer_profile();
                if single_tenant {
                    profile.menu_tenants.clear();
                }
                return Ok(profile);
            }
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
        if !single_tenant {
            if let Some(current) = viewer.tenant() {
                if !tenants.iter().any(|tenant| tenant.id == current) {
                    let found = service.find_member_tenant(viewer, current).await;
                    let found = found.map_err(|error| error.to_string())?;
                    tenants.extend(found);
                }
            }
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

    /// Panel 顶栏的缺省账户菜单指向这套账户路由：账户页、退出确认页与租户切换确认页。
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

    async fn accessible_apps(&self, viewer: &Viewer) -> Vec<AppLink> {
        self.mesh_accessible_apps(viewer).await
    }

    fn timezone_switcher(&self) -> Option<kxed_livecell::fly::TimezoneSwitcher> {
        self.configured_timezone_switcher()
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
    async fn allows_mesh_iam_spoke(&self, viewer: &Viewer) -> Result<bool, String> {
        #[cfg(feature = "mesh-iam")]
        {
            let Ok(installed) = self.installed() else {
                return Ok(false);
            };
            if let Some((spoke, mesh)) = &installed.mesh_iam.spoke {
                let (Some(subject), Some(tenant)) = (viewer.subject(), viewer.tenant()) else {
                    return Ok(false);
                };
                let resolved = spoke
                    .resolve_in_tenant(mesh, subject, tenant)
                    .await
                    .map_err(|error| error.to_string())?;
                return Ok(resolved.has_access());
            }
        }
        #[cfg(not(feature = "mesh-iam"))]
        let _ = viewer;
        Ok(true)
    }

    async fn mesh_accessible_apps(&self, viewer: &Viewer) -> Vec<AppLink> {
        #[cfg(feature = "mesh-iam")]
        {
            let Ok(installed) = self.installed() else {
                return Vec::new();
            };
            let (Some(subject), Some(tenant)) = (viewer.subject(), viewer.tenant()) else {
                return Vec::new();
            };
            if let Some((spoke, mesh)) = &installed.mesh_iam.spoke {
                if let Ok(apps) = spoke.accessible_apps_in_tenant(mesh, subject, tenant).await {
                    return to_app_links(apps, spoke.app_slug(), viewer);
                }
            } else if let Some(hub) = &installed.mesh_iam.hub {
                let slug = &installed.mesh_iam.local_slug;
                if let Ok(resolved) = hub.resolve_local_in_tenant(subject, tenant, slug).await {
                    return to_app_links(resolved.accessible_apps, slug, viewer);
                }
            }
        }
        #[cfg(not(feature = "mesh-iam"))]
        let _ = viewer;
        Vec::new()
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

#[cfg(feature = "mesh-iam")]
fn to_app_links(
    apps: Vec<crate::mesh::iam::AccessibleApp>,
    current_slug: &str,
    viewer: &Viewer,
) -> Vec<AppLink> {
    apps.into_iter()
        .filter_map(|app| {
            let url = expand_admin_url(&app.admin_url, viewer)?;
            kxed_livecell::url::is_safe_href(&url).then_some((app, url))
        })
        .map(|(app, url)| {
            let is_current = app.app_slug == current_slug;
            let mut link = AppLink::new(app.display_name, url)
                .slug(app.app_slug)
                .order(app.sort_order);
            if let Some(desc) = app.description {
                link = link.description(desc);
            }
            if let Some(cat) = app.category {
                link = link.category(cat);
            }
            if let Some(parent) = app.parent {
                link = link.parent(parent);
            }
            if let Some(icon_name) = app.icon.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                if let Some(svg) = kxed_livecell::sdui::icons::by_name(icon_name) {
                    link = link.icon(svg);
                }
            }
            if is_current {
                link = link.active();
            }
            link
        })
        .collect()
}

#[cfg(feature = "mesh-iam")]
fn expand_admin_url(raw: &str, viewer: &Viewer) -> Option<String> {
    let needs_host = raw.contains("{host}");
    let needs_scheme = raw.starts_with("{scheme}://");
    if !needs_host && !needs_scheme {
        return Some(raw.to_owned());
    }
    let mut expanded = if let Some(rest) = raw.strip_prefix("{scheme}://") {
        let scheme = viewer.request_scheme().unwrap_or("http");
        format!("{scheme}://{rest}")
    } else {
        raw.to_owned()
    };
    if needs_host {
        let host = viewer.request_host()?;
        let formatted = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]")
        } else {
            host.to_owned()
        };
        expanded = expanded.replacen("{host}", &formatted, 1);
    }
    (!expanded.contains('{') && !expanded.contains('}')).then_some(expanded)
}
