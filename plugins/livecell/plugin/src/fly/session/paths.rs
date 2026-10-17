//! 账户路由与落点的地址：账户路由前缀下的路径、按租户展开的 home、路径里写的租户与站内返回地址的校验。

use super::FlyAccounts;
use kxed_livecell::Viewer;
use percent_encoding::{percent_decode_str, utf8_percent_encode, NON_ALPHANUMERIC};

/// 返回地址的长度上限，与浏览器和代理普遍接受的请求行长度同一量级。
const MAX_RETURN_PATH: usize = 2048;

impl FlyAccounts {
    pub fn path(&self, action: &str) -> String {
        format!("{}/{action}", self.base)
    }

    pub(in crate::fly) fn route_paths(&self) -> impl Iterator<Item = String> + '_ {
        crate::fly::http::routes().map(|action| self.path(action))
    }

    pub(crate) fn home(&self, tenant: Option<&str>) -> String {
        match tenant {
            Some(tenant) => {
                let encoded = utf8_percent_encode(tenant, NON_ALPHANUMERIC);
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

    /// 登录页地址，带上登录后要回到的本页地址。
    pub(crate) fn sign_in_url(&self, path: &str, query: Option<&str>) -> String {
        let target = match query {
            Some(query) if !query.is_empty() => format!("{path}?{query}"),
            _ => path.to_string(),
        };
        let target = utf8_percent_encode(&target, NON_ALPHANUMERIC);
        format!("{}?return_to={target}", self.path("login"))
    }

    /// 查询参数 `return_to` 的取值：只接受本站的绝对路径（可带查询串），协议相对地址、反斜杠、控制字符与账户路由本身
    /// 都不接受，不合格时为 `None`，调用方回落到 home。
    pub(crate) fn return_path(&self, raw: &str) -> Option<String> {
        let accepted = raw.len() <= MAX_RETURN_PATH
            && raw.starts_with('/')
            && !raw.starts_with("//")
            && !raw.contains(['\\', '#'])
            && !raw
                .bytes()
                .any(|byte| byte.is_ascii_control() || byte == b' ');
        let route = raw.split('?').next().unwrap_or(raw);
        let account_route = route == self.base.as_ref()
            || route
                .strip_prefix(self.base.as_ref())
                .is_some_and(|rest| rest.starts_with('/'));
        (accepted && !account_route).then(|| raw.to_string())
    }
}

pub(super) fn safe_path(path: &str) -> bool {
    path.len() <= 1024
        && path.starts_with('/')
        && !path.starts_with("//")
        && !path.contains(['?', '#', '\\', '%'])
        && !path
            .bytes()
            .any(|byte| byte.is_ascii_control() || byte == b' ')
        && !path.split('/').any(|segment| matches!(segment, "." | ".."))
}
