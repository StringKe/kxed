//! 转发准入的 key 推导与拒绝响应：只有不可伪造的来源才参与分桶。

use super::super::forward::{Admission, AdmissionGate, AdmissionRejected, LivecellForward};
use super::retry_after;
use crate::livecell::ForwardConfig;
use kxed_core::http::extract::ConnectInfo;
use kxed_core::http::{Extensions, StatusCode};
use kxed_core::{ClientIp, source_prefix};
use kxed_livecell::Viewer;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

/// 一次请求里可参与分桶的事实；请求自带的 page/session token 由客户端决定，轮换 header 即可换桶，不纳入分桶。
pub(crate) struct Caller<'a> {
    /// SecurityPlugin 按 `security.trusted_proxy` 还原后写进请求扩展的 `ClientIp`，见 [`proxied_client`]。
    pub client: Option<IpAddr>,
    pub viewer: &'a Viewer,
    pub peer: Option<SocketAddr>,
}

/// 限流 key 的来源顺序：Security 按可信代理还原的客户端地址，其次是已认证身份的 guard 与 subject，最后是连接对端地址；三者都没有时退回单一桶。
pub(crate) async fn admit(
    forward: &Arc<LivecellForward>,
    caller: Caller<'_>,
) -> Result<Admission, AdmissionRejected> {
    let source = admission_source(&caller);
    forward.admit(source.as_deref()).await
}

/// 命令入口的准入：forward 开启时全部命令经转发闸；forward 关闭时由调用方决定是否给出本机闸，recovery 开启的 POST 可能是不带 cookie 的重挂，同样会在本机铸造 page。
pub(crate) async fn admit_command(
    forward: Option<&Arc<LivecellForward>>,
    local_gate: Option<&LocalGate>,
    caller: Caller<'_>,
) -> Result<Option<Admission>, AdmissionRejected> {
    match (forward, local_gate) {
        (Some(forward), _) => admit(forward, caller).await.map(Some),
        (None, Some(gate)) => gate.admit(caller).await.map(Some),
        (None, None) => Ok(None),
    }
}

/// forward 关闭时首屏 mount 与重挂的来源准入：参数沿用 `forward.max_in_flight` 与 `forward.source_requests_per_second`。
/// 没有它，不带 cookie 的 GET 与重挂 POST 不限速地各占一个 page 名额。
pub(crate) struct LocalGate {
    gate: Arc<AdmissionGate>,
}

impl LocalGate {
    pub(crate) fn new(settings: &ForwardConfig) -> Self {
        Self {
            gate: Arc::new(AdmissionGate::new(
                settings.max_in_flight,
                settings.source_requests_per_second,
            )),
        }
    }

    pub(crate) async fn admit(&self, caller: Caller<'_>) -> Result<Admission, AdmissionRejected> {
        let source = admission_source(&caller);
        self.gate.admit(source.as_deref()).await
    }
}

/// 同名 subject 在不同 guard 下是不同身份，key 带 guard；地址与身份分属不同前缀，subject 不能冒用某个 IP 的桶。
/// 没有 Security 还原的地址时，身份比对端更可靠：未声明的反向代理之后对端是代理自己。
fn admission_source(caller: &Caller<'_>) -> Option<String> {
    if let Some(client) = caller.client {
        return Some(address_key(client));
    }
    if let Some(subject) = caller.viewer.subject().filter(|value| !value.is_empty()) {
        let guard = caller.viewer.guard().unwrap_or_default();
        return Some(format!("identity:{guard}:{subject}"));
    }
    caller.peer.map(|peer| address_key(peer.ip()))
}

fn address_key(address: IpAddr) -> String {
    match source_prefix(address) {
        IpAddr::V6(prefix) => format!("ip:{prefix}/64"),
        v4 => format!("ip:{v4}"),
    }
}

/// 对端地址由 HTTP 监听面的 ConnectInfo 注入；非 TCP 承载没有 ConnectInfo 时回落到更弱的 key，不采信客户端 header。
pub(crate) fn peer_addr(extensions: &Extensions) -> Option<SocketAddr> {
    extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(peer)| *peer)
}

/// 只在 `security.trusted_proxy.policy = "forwarded_headers"` 时存在：Security 已按 `cidrs` 跳过可信代理并忽略不可信对端的转发头，这里不自行解析 header。
pub(crate) fn proxied_client(extensions: &Extensions) -> Option<IpAddr> {
    extensions.get::<ClientIp>().map(|ClientIp(client)| *client)
}

pub(crate) fn rejection_response(
    rejected: &AdmissionRejected,
) -> kxed_core::http::response::Response {
    match rejected {
        AdmissionRejected::Inflight => retry_after(StatusCode::SERVICE_UNAVAILABLE),
        AdmissionRejected::Rate => retry_after(StatusCode::TOO_MANY_REQUESTS),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(viewer: &Viewer, peer: Option<&str>) -> Option<String> {
        sourced(None, viewer, peer)
    }

    fn sourced(client: Option<&str>, viewer: &Viewer, peer: Option<&str>) -> Option<String> {
        let caller = Caller {
            client: client.map(|client| client.parse().unwrap()),
            viewer,
            peer: peer.map(|peer| peer.parse().unwrap()),
        };
        admission_source(&caller)
    }

    /// guard 名只含小写字母、数字与下划线，`identity:<guard>:` 前缀让 guard 与 subject 的切分唯一。
    #[test]
    fn identity_buckets_are_scoped_by_guard() {
        let admin = Viewer::authenticated("alice").with_guard("admin");
        let user = Viewer::authenticated("alice").with_guard("user");
        assert_ne!(source(&admin, None), source(&user, None));
        assert_eq!(
            source(&admin, Some("10.0.0.1:80")),
            source(&admin, Some("10.0.0.2:80"))
        );
    }

    #[test]
    fn the_address_security_restored_wins_over_identity_and_peer() {
        let user = Viewer::authenticated("alice").with_guard("user");
        assert_eq!(
            sourced(Some("203.0.113.9"), &user, Some("10.0.0.1:80")).as_deref(),
            Some("ip:203.0.113.9")
        );
        assert_eq!(
            sourced(None, &user, Some("10.0.0.1:80")).as_deref(),
            Some("identity:user:alice")
        );
    }

    #[test]
    fn the_proxied_client_is_read_from_the_security_extension_only() {
        let mut extensions = Extensions::new();
        extensions.insert(ConnectInfo::<SocketAddr>("10.0.0.1:80".parse().unwrap()));
        assert_eq!(proxied_client(&extensions), None);
        extensions.insert(ClientIp("203.0.113.9".parse().unwrap()));
        assert_eq!(proxied_client(&extensions), "203.0.113.9".parse().ok());
    }

    #[test]
    fn ipv6_peers_share_a_bucket_per_64_and_mapped_ipv4_counts_as_ipv4() {
        let viewer = Viewer::anonymous();
        assert_eq!(
            source(&viewer, Some("[2001:db8:1:2::1]:80")),
            source(&viewer, Some("[2001:db8:1:2:abcd:1234:5678:9abc]:80"))
        );
        assert_ne!(
            source(&viewer, Some("[2001:db8:1:2::1]:80")),
            source(&viewer, Some("[2001:db8:1:3::1]:80"))
        );
        assert_eq!(
            source(&viewer, Some("[::ffff:192.0.2.7]:80")).as_deref(),
            Some("ip:192.0.2.7")
        );
    }

    #[test]
    fn a_subject_cannot_share_the_bucket_of_an_address() {
        let viewer = Viewer::authenticated("10.0.0.1").with_guard("user");
        let anonymous = Viewer::anonymous().with_guard("user");
        assert_ne!(
            source(&viewer, None),
            source(&anonymous, Some("10.0.0.1:80"))
        );
    }
}
