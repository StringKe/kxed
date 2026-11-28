//! 登录失败按来源计数，来源是 Security 写入的 `ClientIp`。部署者没有声明代理策略时只剩连接对端，同机反向代理会让全站共用一个计数。

use kxed_core::plugin::AppState;

pub(super) fn warn_if_login_source_is_undeclared(state: &AppState) {
    if !crate::livecell::hardening::proxy_undeclared(state) {
        return;
    }
    tracing::warn!(
        target: "kxed::runtime",
        category = "security",
        "Fly login failures are counted per source, and the source is the connection peer because SecurityPlugin is not registered or security.trusted_proxy.policy is unset: behind a reverse proxy on this host every client shares the proxy IP, so a few failed logins from anyone lock sign-in for all users; register SecurityPlugin and set security.trusted_proxy.policy to \"forwarded_headers\" (with security.trusted_proxy.cidrs for multi-hop proxies) or to \"peer\" when clients connect directly"
    );
}
