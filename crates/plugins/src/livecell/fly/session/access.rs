use super::FlyAccounts;
use kxed_core::auth::{
    ActionMeta, ActionSchema, AuthContext, AuthzRequest, EntityUid, PrincipalUid, SchemaFragment,
};
use kxed_livecell::fly::{
    account::SharedApiTokenService, authorize_bounded, panel::MENU_TENANT_LIMIT, AccountLinks,
    AppLink, PanelAccess,
};
use kxed_livecell::{Viewer, ViewerProfile, ViewerTenant};
use std::collections::BTreeMap;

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
            return Ok(false);
        }
        if self.allows_sso_without_local_db(viewer) {
            return self.allows_mesh_iam_spoke(panel, viewer, path).await;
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
            return authorize_bounded(
                paths
                    .iter()
                    .map(|path| self.allows_mesh_iam_spoke(panel, viewer, path)),
            )
            .await;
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
        self.api_tokens_enabled().then(|| self.path("tokens"))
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
    async fn allows_mesh_iam_spoke(
        &self,
        panel: &str,
        viewer: &Viewer,
        path: &str,
    ) -> Result<bool, String> {
        let Ok(installed) = self.installed() else {
            return Ok(false);
        };
        let Some(authorizer) = installed.authorizer.as_ref() else {
            return Ok(false);
        };
        let Some(principal) = resolve_viewer_principal(viewer, installed.auth.guard().as_str())
        else {
            return Ok(false);
        };
        let Ok(resource) = EntityUid::new("Resource", format!("{panel}:{path}")) else {
            return Ok(false);
        };
        let auth_ctx = resolve_viewer_auth_context(viewer);
        let request = AuthzRequest::new(principal, FLY_PANEL_ACCESS_ACTION)
            .with_resource(resource, BTreeMap::new())
            .with_context(auth_ctx);
        match authorizer.inspect(&request).await {
            Ok(decision) => Ok(decision.enforce_fail_closed().is_allowed()),
            Err(error) => {
                tracing::debug!(
                    target: "kxed::livecell",
                    panel,
                    path,
                    %error,
                    "Fly spoke Cedar authorization failed; denying access (fail-closed)"
                );
                Ok(false)
            }
        }
    }

    async fn mesh_accessible_apps(&self, viewer: &Viewer) -> Vec<AppLink> {
        let registered = self.registered_apps();
        if registered.is_empty() {
            return Vec::new();
        }
        let Ok(installed) = self.installed() else {
            return Vec::new();
        };
        let Some(authorizer) = installed.authorizer.as_ref() else {
            return Vec::new();
        };
        if !matches!(self.session_matches(viewer).await, Ok(true)) {
            return Vec::new();
        }
        let Some(principal) = resolve_viewer_principal(viewer, installed.auth.guard().as_str())
        else {
            return Vec::new();
        };
        let auth_ctx = resolve_viewer_auth_context(viewer);
        let current_slug = installed.app_slug.as_deref();
        let mut allowed_apps = Vec::new();
        for app in registered {
            let Some(expanded_url) = expand_admin_url(app.url(), viewer) else {
                continue;
            };
            if !kxed_livecell::url::is_safe_href(&expanded_url) {
                continue;
            }
            let slug = app.slug_text().unwrap_or(app.name());
            let Ok(resource) = EntityUid::new("Resource", format!("app:{slug}")) else {
                continue;
            };
            let request = AuthzRequest::new(principal.clone(), FLY_APP_ACCESS_ACTION)
                .with_resource(resource, BTreeMap::new())
                .with_context(auth_ctx.clone());
            let permitted = match authorizer.inspect(&request).await {
                Ok(decision) => decision.enforce_fail_closed().is_allowed(),
                Err(error) => {
                    tracing::debug!(
                        target: "kxed::livecell",
                        app = slug,
                        %error,
                        "Fly app visibility Cedar authorization failed; hiding app (fail-closed)"
                    );
                    false
                }
            };
            if !permitted {
                continue;
            }
            let mut link = AppLink::new(app.name(), expanded_url).order(app.sort_order());
            if let Some(app_slug) = app.slug_text() {
                link = link.slug(app_slug);
            }
            if let Some(desc) = app.description_text() {
                link = link.description(desc);
            }
            if let Some(icon) = app.icon_html() {
                link = link.icon(icon.clone());
            }
            if let Some(cat) = app.category_text() {
                link = link.category(cat);
            }
            if let Some(parent) = app.parent_text() {
                link = link.parent(parent);
            }
            if app.is_active() || current_slug == Some(slug) {
                link = link.active();
            }
            allowed_apps.push(link);
        }
        allowed_apps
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

fn resolve_viewer_principal(viewer: &Viewer, default_guard: &str) -> Option<PrincipalUid> {
    if let Some(principal) = viewer.principal() {
        return Some(principal.clone());
    }
    let subject = viewer.subject()?;
    let guard = viewer.guard().unwrap_or(default_guard);
    PrincipalUid::new(guard, subject).ok()
}

fn resolve_viewer_auth_context(viewer: &Viewer) -> AuthContext {
    let mut ctx = viewer.auth_context().clone();
    if ctx.tenant.is_none() {
        if let Some(tenant) = viewer.tenant() {
            ctx = ctx.with_tenant(tenant);
        }
    }
    ctx
}

pub(in crate::livecell::fly) fn expand_admin_url(raw: &str, viewer: &Viewer) -> Option<String> {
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
