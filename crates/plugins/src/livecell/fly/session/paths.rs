//! 账户路由与落点的地址：账户路由前缀下的路径、按租户展开的 home、路径里写的租户与站内返回地址的校验。

use super::FlyAccounts;
use kxed_core::plugin::PluginError;
use kxed_livecell::Viewer;
use percent_encoding::percent_decode_str;
use std::sync::Arc;

impl FlyAccounts {
    pub(in crate::livecell::fly) fn base(&self) -> &str {
        &self.base
    }

    pub fn path(&self, action: &str) -> String {
        format!("{}/{action}", self.base)
    }

    pub(in crate::livecell::fly) fn route_paths(&self) -> impl Iterator<Item = String> + '_ {
        std::iter::once(self.base.to_string())
            .chain(crate::livecell::fly::http::routes(self).map(|action| self.path(action)))
    }

    /// `with_registration` 打开了 `{base}/register`。
    pub(in crate::livecell::fly) fn signup_open(&self) -> bool {
        self.self_signup
    }

    pub(crate) fn home(&self, tenant: Option<&str>) -> String {
        match tenant {
            Some(tenant) => {
                let encoded = kxed_utils::codec::encode_url_component(tenant);
                self.home.replace("{tenant}", &encoded.to_string())
            }
            None if self.home.contains("{tenant}") => self.path("profile"),
            None => self.home.to_string(),
        }
    }

    pub(in crate::livecell::fly) fn set_tenant_login_home(
        &mut self,
        tenant: &str,
        path: &str,
    ) -> Result<(), PluginError> {
        checked_account_paths(self.base(), path).map_err(PluginError::config)?;
        if tenant.is_empty()
            || path.contains('{')
            || self.tenant_in_path(path).as_deref() != Some(tenant)
        {
            return Err(PluginError::config(format!(
                "Fly login home {path:?} must be a fixed path for tenant {tenant:?} under {:?}",
                self.home
            )));
        }
        self.tenant_login_homes
            .insert(tenant.to_owned(), path.to_owned());
        Ok(())
    }

    pub(in crate::livecell::fly) fn login_home(&self, tenant: Option<&str>) -> String {
        tenant
            .and_then(|id| self.tenant_login_homes.get(id))
            .cloned()
            .unwrap_or_else(|| self.home(tenant))
    }

    /// home 的 `{tenant}` 段上写的租户（已解码）；home 不带租户段或 `path` 不在 home 之下时为 `None`。
    pub(crate) fn tenant_in_path(&self, path: &str) -> Option<String> {
        let path = path.split(['?', '#']).next().unwrap_or(path);
        let home: Vec<&str> = self.home.split('/').collect();
        let index = home.iter().position(|segment| *segment == "{tenant}")?;
        let segments: Vec<&str> = path.split('/').collect();
        if segments.len() <= index || segments[..index] != home[..index] {
            return None;
        }
        Some(
            percent_decode_str(segments[index])
                .decode_utf8_lossy()
                .into_owned(),
        )
    }

    /// `path` 在 home 的 `{tenant}` 段上写的租户不是 viewer 当前租户时为真：只有这时换租户才可能进得去。
    pub(crate) fn is_other_tenant_path(&self, path: &str, viewer: &Viewer) -> bool {
        self.tenant_in_path(path)
            .is_some_and(|named| viewer.tenant() != Some(named.as_str()))
    }

    /// 启用外部登录模式：不挂载内置用户名+密码表单路由，未登录拦截与登出跳转到 `login_url`。
    pub fn with_external_login(mut self, login_url: impl Into<String>) -> Self {
        self.external_login = Some(Arc::from(login_url.into()));
        self
    }

    pub(in crate::livecell::fly) fn uses_external_login(&self) -> bool {
        self.external_login.is_some()
    }

    /// 实际生效的登录页路径：外部登录模式下返回 `login_url`，否则返回 `{base}/login`。
    pub fn login_path(&self) -> String {
        match &self.external_login {
            Some(url) => url.to_string(),
            None => self.path("login"),
        }
    }

    pub(in crate::livecell::fly) fn check_external_login(&self) -> Result<(), String> {
        let Some(url) = self.external_login.as_deref() else {
            return Ok(());
        };
        checked_external_login_path(url)
    }

    /// 登录页地址，带上登录后要回到的站内地址；与认证层的 302 同一个形状。
    pub(crate) fn sign_in_url(&self, target: &str) -> String {
        crate::auth::login_url(&self.login_path(), target)
    }

    /// 账户路由的前缀与外部登录页：不能作为回跳目标，防止登录后死循环。
    pub(crate) fn account_routes(&self) -> Vec<&str> {
        let mut routes = vec![self.base.as_ref()];
        if let Some(login) = self.external_login.as_deref() {
            routes.push(login);
        }
        routes
    }

    /// 查询参数 `return_to` 的取值：优先走站内路径判定 [`kxed_plugins::auth::return_path`]；
    /// SSO 启用时同时允许经 `allowed_redirect_hosts`（或动态 `strict_origin_check`）校验通过的跨站子应用地址，
    /// 使 Hub 账户中心的「返回后台」可直接回到原业务子站。
    pub(crate) fn return_path(&self, raw: &str) -> Option<String> {
        let excluded = self.account_routes();
        if let Some(local) = crate::auth::return_path(raw, &excluded) {
            return Some(local.to_owned());
        }
        let installed = self.installed().ok()?;
        if !installed.sso.enabled {
            return None;
        }
        installed.sso.validate_next(raw, &excluded)
    }
}

fn checked_external_login_path(url: &str) -> Result<(), String> {
    if !url.is_ascii() {
        return Err(format!(
            "Fly external login path must be ASCII, got {url}: redirects use the path as written, while browsers request its percent-encoded form"
        ));
    }
    if !safe_path(url) || url == "/" || !kxed_core::is_path_rule(url) || url.contains(['{', '}']) {
        return Err(format!(
            "Fly external login path {url:?} must be a local absolute path without query, fragment, trailing slash or placeholders"
        ));
    }
    Ok(())
}

/// 校验账户路由前缀与登录落点，返回去掉末尾 `/` 的前缀。
pub(super) fn checked_account_paths<'a>(base: &'a str, home: &str) -> Result<&'a str, String> {
    if !base.is_ascii() || !home.is_ascii() {
        return Err(format!(
            "Fly account paths must be ASCII, got base {base} and home {home}: account routes and redirects use the path as written, while browsers request its percent-encoded form"
        ));
    }
    if !safe_path(base)
        || base == "/"
        || base.contains(['{', '}'])
        || !safe_path(home)
        || home.replace("{tenant}", "").contains(['{', '}'])
        || home.matches("{tenant}").count() > 1
        || home
            .split('/')
            .any(|segment| segment.contains("{tenant}") && segment != "{tenant}")
    {
        return Err("Fly account paths must be local absolute paths".to_string());
    }
    let base = base.trim_end_matches('/');
    if home == base
        || home
            .strip_prefix(base)
            .is_some_and(|rest| rest.starts_with('/'))
    {
        return Err(format!(
            "Fly account home {home} must not be under the account base {base}: the base is reserved for account routes"
        ));
    }
    Ok(base)
}

fn safe_path(path: &str) -> bool {
    path.len() <= 1024
        && path.starts_with('/')
        && !path.starts_with("//")
        && !path.contains(['?', '#', '\\', '%'])
        && !path
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte == b' ')
        && !path.split('/').any(|segment| matches!(segment, "." | ".."))
}
