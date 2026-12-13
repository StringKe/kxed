use super::FlyAccounts;
use crate::livecell::fly::sso_stateless::StatelessSsoClaims;
use tower_cookies::cookie::Cookie;

impl FlyAccounts {
    /// 测试用：用本应用的 stateless SSO 配置封出 `claims`，返回请求头 `Cookie` 的 `name=value`。
    /// 应用没有安装 stateless SSO，或票据超过浏览器 Cookie 上限时返回错误。
    pub fn stateless_sso_cookie(&self, claims: &StatelessSsoClaims) -> Result<String, String> {
        let installed = self
            .installed()
            .map_err(|_| "FlyAccounts is not installed; start the App first".to_owned())?;
        let runtime = installed
            .stateless_sso
            .as_ref()
            .ok_or("the App does not use stateless SSO (sso.stateless = true)")?;
        let header = runtime
            .set_cookie_header(claims)
            .ok_or("the stateless SSO claims do not fit in a browser cookie")?;
        let header = header.to_str().map_err(|error| error.to_string())?;
        let cookie = Cookie::parse(header).map_err(|error| error.to_string())?;
        Ok(format!("{}={}", cookie.name(), cookie.value()))
    }
}
