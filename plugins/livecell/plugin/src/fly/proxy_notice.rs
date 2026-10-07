//! 登录失败按来源计数。来源只能取连接对端而部署者没有声明过时，同机反向代理会让全站共用一个计数。

use crate::TrustedProxyMode;
use kxed_core::plugin::AppState;

pub(super) fn warn_if_login_source_is_undeclared(mode: TrustedProxyMode, state: &AppState) {
    if !mode.undeclared(state) {
        return;
    }
    tracing::warn!(
        target: "kxed::runtime",
        category = "security",
        "Fly login failures are counted per source, and fly.accounts.trusted_proxy = \"inherit\" resolves to the connection peer because SecurityPlugin is not registered or security.trusted_proxy.policy is unset: behind a reverse proxy on this host every client shares the proxy IP, so a few failed logins from anyone lock sign-in for all users; register SecurityPlugin with security.trusted_proxy.policy, or set fly.accounts.trusted_proxy to \"forwarded_headers\" when the proxy sets X-Forwarded-For or \"peer\" when clients connect directly"
    );
}
