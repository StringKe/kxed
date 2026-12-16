use super::{FlyAccounts, PasskeyRuntime};
use crate::auth::{PasskeyConfig, PasskeyConfigError, PasskeyStore, SharedPasskeyStore};
use crate::livecell::error_response::BrandView;
use crate::livecell::fly::http::status::RenderedFragment;
use kxed_livecell::fly::account::{AccountError, AccountLifecycleSink, AccountProfile};
use kxed_livecell::fly::{AppLink, PanelShellHandle};
use kxed_livecell::sdui::{Brand, SchemaRender};
use kxed_livecell::{Language, RenderCtx, Viewer};
use std::sync::Arc;

impl FlyAccounts {
    /// 启用 Passkey（WebAuthn / FIDO2）登录与账户中心通行密钥管理，使用指定的 [`PasskeyStore`]。
    pub fn with_passkeys(
        mut self,
        config: PasskeyConfig,
        store: impl PasskeyStore,
    ) -> Result<Self, PasskeyConfigError> {
        let webauthn = config.build_webauthn()?;
        let runtime = Arc::new(PasskeyRuntime {
            webauthn,
            store: SharedPasskeyStore::new(store),
        });
        if let Ok(mut guard) = self.passkeys.write() {
            *guard = Some(runtime);
        }
        self.passkeys_configured = true;
        Ok(self)
    }

    /// 在 `start()` 之前预先声明已启用 Passkey（供数据库入口在启动前即暴露完整路由清单）。
    #[cfg(feature = "livecell-fly-seaorm")]
    pub(in crate::livecell::fly) fn mark_passkeys_enabled(mut self) -> Self {
        self.passkeys_configured = true;
        self
    }

    /// 在 `start()` 时装配 Passkey 运行期上下文（如 `SqlPasskeyStore` 建表完成后注入）。
    #[cfg(feature = "livecell-fly-seaorm")]
    pub(in crate::livecell::fly) fn install_passkeys(
        &self,
        config: PasskeyConfig,
        store: SharedPasskeyStore,
    ) -> Result<(), PasskeyConfigError> {
        let webauthn = config.build_webauthn()?;
        let runtime = Arc::new(PasskeyRuntime { webauthn, store });
        if let Ok(mut guard) = self.passkeys.write() {
            *guard = Some(runtime);
        }
        Ok(())
    }

    /// 当前是否已启用 Passkey。
    pub fn is_passkeys_enabled(&self) -> bool {
        self.passkeys_configured
            || self
                .passkeys
                .read()
                .ok()
                .is_some_and(|guard| guard.is_some())
    }

    pub(in crate::livecell::fly) fn passkey_runtime(&self) -> Option<Arc<PasskeyRuntime>> {
        self.passkeys.read().ok().and_then(|guard| guard.clone())
    }

    /// 无状态 Spoke 场景下按当前请求头动态解析 `sso.login_url` 中的 `{host}` / `{scheme}`，
    /// 推导 Hub 账户中心目标地址（`{hub_base}/{action}`），并将相对 `return_to` 展开为完整子站地址（经 `allowed_redirect_hosts` 校验），
    /// 供 Hub 账户中心「返回后台」直接回到原业务子站。
    pub(in crate::livecell::fly) fn hub_account_redirect(
        &self,
        headers: &axum::http::HeaderMap,
        action: &str,
        return_to: Option<&str>,
    ) -> Option<String> {
        if !self.stateless_spoke {
            return None;
        }
        let installed = self.installed().ok()?;
        let resolved_login = installed.sso.resolve_login_url(headers, None)?;
        let hub_base = derive_hub_account_base(&resolved_login)?;
        let mut target = format!("{hub_base}/{action}");
        if let Some(back) = return_to.and_then(|raw| self.return_path(raw)) {
            let expanded = installed.sso.expand_next(&back, headers, None);
            let encoded = kxed_utils::codec::encode_url_component(&expanded);
            target.push_str(&format!("?return_to={encoded}"));
        }
        Some(target)
    }

    /// 账户工作区页面统一解析当前用户资料：无状态 SSO 场景优先使用 SSO 载荷里的 `display_name` / `email`，
    /// 避免在头像旁退化成裸雪花 ID。
    pub(in crate::livecell::fly) async fn resolve_account_profile(
        &self,
        viewer: &Viewer,
    ) -> Result<AccountProfile, AccountError> {
        if self.stateless_spoke || viewer.auth_session().is_none() {
            if let Some(claims) = self.stateless_claims(viewer) {
                return Ok(AccountProfile::with_identifier(
                    claims.display_name(),
                    claims.email.as_deref().unwrap_or(claims.user_id.as_str()),
                    false,
                ));
            }
        }
        match self.service()?.profile(viewer).await {
            Ok(profile) => Ok(profile),
            Err(AccountError::SignedOut | AccountError::NotFound) => {
                if let Some(claims) = self.stateless_claims(viewer) {
                    Ok(AccountProfile::with_identifier(
                        claims.display_name(),
                        claims.email.as_deref().unwrap_or(claims.user_id.as_str()),
                        false,
                    ))
                } else {
                    Err(AccountError::SignedOut)
                }
            }
            Err(error) => Err(error),
        }
    }

    pub(in crate::livecell::fly) fn register_panel_shells(&self, shells: Vec<PanelShellHandle>) {
        if shells.is_empty() {
            return;
        }
        if let Ok(mut guard) = self.panel_shells.write() {
            for shell in shells {
                if let Some(existing) = guard.iter_mut().find(|item| item.id == shell.id) {
                    *existing = shell;
                } else {
                    guard.push(shell);
                }
            }
        }
    }

    /// 按 `return_to` 前缀 -> `home` 路径 -> 首个已注册 Panel 的顺序解析宿主 Panel 壳层句柄。
    pub(in crate::livecell::fly) fn resolve_panel_shell(
        &self,
        return_to: Option<&str>,
    ) -> Option<PanelShellHandle> {
        let guard = self.panel_shells.read().ok()?;
        if guard.is_empty() {
            return None;
        }
        if let Some(target) = return_to.and_then(|raw| self.return_path(raw)) {
            if let Some(matched) = guard
                .iter()
                .filter(|shell| shell.matches_path(&target))
                .max_by_key(|shell| shell.base_depth())
            {
                return Some(matched.clone());
            }
        }
        if let Some(matched) = guard
            .iter()
            .filter(|shell| shell.matches_path(&self.home))
            .max_by_key(|shell| shell.base_depth())
        {
            return Some(matched.clone());
        }
        guard.first().cloned()
    }

    /// 账户页/认证页/错误页最终生效的品牌：显式调用 `with_account_brand` 时优先用覆盖值，
    /// 否则自动继承宿主 `Panel::brand(...)`。预渲染时连同登记的样式一起保留，页面渲染它时才带得上 `panel-brand.css`。
    pub(crate) fn effective_brand(
        &self,
        return_to: Option<&str>,
        language: &Language,
    ) -> Option<BrandView> {
        if let Some(explicit) = self.account_brand.as_ref() {
            return Some(explicit.clone());
        }
        let shell = self.resolve_panel_shell(return_to)?;
        let ctx = RenderCtx::new("kxed-account-brand", 0)
            .with_locale(language.locale(), language.catalog());
        Some(Arc::new(RenderedFragment::render(ctx.render(shell.brand))))
    }

    /// 降级 `PanelLayout` 用的 `Brand`：未显式覆盖时直接继承宿主 Panel 的 `Brand`。
    pub(in crate::livecell::fly) fn effective_panel_brand(
        &self,
        return_to: Option<&str>,
    ) -> Option<Brand> {
        if self.account_brand.is_some() {
            return None;
        }
        self.resolve_panel_shell(return_to).map(|shell| shell.brand)
    }

    /// 登记跨应用切换器候选应用清单（运行期按真实 `Authorizer` 对 `Fly::App.Access` 过滤后返回）。
    #[must_use]
    pub fn with_accessible_apps(self, apps: impl IntoIterator<Item = AppLink>) -> Self {
        self.set_registered_apps(apps);
        self
    }

    /// 配置完整应用启动器（App Launcher）跳转地址；为空或仅空白时清除。
    #[must_use]
    pub fn with_app_launcher(mut self, url: impl Into<String>) -> Self {
        let url = url.into();
        let trimmed = url.trim();
        self.app_launcher_url = (!trimmed.is_empty()).then(|| Arc::from(trimmed));
        self
    }

    /// 当前生效的应用启动器地址：启动后读取 `Installed.app_launcher_url`（跨克隆共享），启动前读当前句柄配置。
    pub fn app_launcher_url(&self) -> Option<String> {
        if let Ok(state) = self.installed() {
            if let Some(url) = state.app_launcher_url.as_ref() {
                return Some(url.to_string());
            }
        }
        self.app_launcher_url.as_deref().map(str::to_owned)
    }

    /// 替换当前已登记的跨应用切换器候选清单（供 Hub / Spoke 清单同步后热更新）。
    pub fn set_registered_apps(&self, apps: impl IntoIterator<Item = AppLink>) {
        if let Ok(mut guard) = self.registered_apps.write() {
            *guard = apps.into_iter().collect();
        }
    }

    /// 追加单个候选应用入口到跨应用切换器清单。
    pub fn register_app(&self, app: AppLink) {
        if let Ok(mut guard) = self.registered_apps.write() {
            guard.push(app);
        }
    }

    /// 构造基于当前 `FlyAccounts` 的无侧栏独立应用启动器路由。
    pub fn app_launcher_router(
        &self,
        config: crate::livecell::fly::AppLauncherConfig,
    ) -> axum::Router {
        crate::livecell::fly::http::launcher::app_launcher_router(self.clone(), config)
    }

    pub(in crate::livecell::fly) fn registered_apps(&self) -> Vec<AppLink> {
        self.registered_apps
            .read()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }

    pub(in crate::livecell::fly) fn push_lifecycle_sink(&self, sink: AccountLifecycleSink) {
        if let Ok(mut guard) = self.lifecycle.write() {
            guard.push(sink);
        }
    }

    pub(in crate::livecell::fly) fn lifecycle_sinks(&self) -> Vec<AccountLifecycleSink> {
        self.lifecycle
            .read()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }
}

pub(super) fn derive_hub_account_base(login_url: &str) -> Option<String> {
    let trimmed = login_url
        .trim()
        .split(['?', '#'])
        .next()?
        .trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    let stripped = trimmed.strip_suffix("/login").unwrap_or(trimmed);
    if let Some(scheme_pos) = stripped.find("://") {
        let rest = &stripped[scheme_pos + 3..];
        if !rest.contains('/') {
            return Some(format!("{stripped}/account"));
        }
    } else if stripped.is_empty() {
        return Some("/account".to_owned());
    }
    Some(stripped.to_owned())
}
