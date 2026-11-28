//! 账户路由与落点的地址：账户路由前缀下的路径、按租户展开的 home、路径里写的租户与站内返回地址的校验。

use super::FlyAccounts;
use kxed_livecell::Viewer;
use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};

const PATH_SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

impl FlyAccounts {
    pub fn path(&self, action: &str) -> String {
        format!("{}/{action}", self.base)
    }

    pub(in crate::livecell::fly) fn route_paths(&self) -> impl Iterator<Item = String> + '_ {
        crate::livecell::fly::http::routes(self).map(|action| self.path(action))
    }

    /// `with_registration` 打开了 `{base}/register`。
    pub(in crate::livecell::fly) fn signup_open(&self) -> bool {
        self.self_signup
    }

    pub(crate) fn home(&self, tenant: Option<&str>) -> String {
        match tenant {
            Some(tenant) => {
                let encoded = utf8_percent_encode(tenant, PATH_SEGMENT);
                self.home.replace("{tenant}", &encoded.to_string())
            }
            None if self.home.contains("{tenant}") => self.path("profile"),
            None => self.home.to_string(),
        }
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

    /// 登录页地址，带上登录后要回到的站内地址；与认证层的 302 同一个形状。
    pub(crate) fn sign_in_url(&self, target: &str) -> String {
        crate::auth::login_url(&self.path("login"), target)
    }

    /// 账户路由的前缀：登录、退出与账户页都在它之下，不能作回跳目标。
    pub(crate) fn account_routes(&self) -> [&str; 1] {
        [self.base.as_ref()]
    }

    /// 查询参数 `return_to` 的取值，与认证层存原地址同一判定 [`kxed_plugins::auth::return_path`]，不合格时为 `None`，调用方回落到 home。
    pub(crate) fn return_path(&self, raw: &str) -> Option<String> {
        crate::auth::return_path(raw, &self.account_routes()).map(str::to_owned)
    }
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
