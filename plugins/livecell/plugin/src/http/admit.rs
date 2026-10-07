//! 转发准入的 key 推导与拒绝响应：只有不可伪造的来源才参与分桶。

use super::super::forward::{Admission, AdmissionGate, AdmissionRejected, LivecellForward};
use super::retry_after;
use crate::ForwardSettings;
use axum::extract::ConnectInfo;
use axum::http::{Extensions, HeaderMap, StatusCode};
use kxed_core::{forwarded_client, source_prefix};
use kxed_livecell::Viewer;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;

/// 一次请求里可以参与分桶的事实。请求自带的 page/session token 不在其中：
/// 它们完全由客户端决定，轮换一个 header 就能换到另一个桶。
pub(crate) struct Caller<'a> {
    pub headers: &'a HeaderMap,
    pub viewer: &'a Viewer,
    pub peer: Option<SocketAddr>,
}

/// 限流 key 的来源顺序：运维显式声明 forwarded 可信时才读 X-Forwarded-For，
/// 其次是已认证身份的 guard 与 subject，最后是连接对端地址。三者都没有时退回单一桶。
pub(crate) async fn admit(
    forward: &Arc<LivecellForward>,
    caller: Caller<'_>,
) -> Result<Admission, AdmissionRejected> {
    let source = admission_source(forward.trusts_forwarded(), &caller);
    forward.admit(source.as_deref()).await
}

/// 命令入口的准入：forward 开启时全部命令经转发闸；forward 关闭时由调用方决定是否给出本机闸，
/// recovery 开启的 POST 可能是不带 cookie 的重挂，同样会在本机铸造 page。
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

/// forward 关闭时首屏 mount 与重挂的来源准入：参数沿用 `forward.max_inflight` 与 `forward.source_rps`。
/// 没有它，不带 cookie 的 GET 与重挂 POST 不限速地各占一个 page 名额。
pub(crate) struct LocalGate {
    gate: Arc<AdmissionGate>,
    trusts_forwarded: bool,
}

impl LocalGate {
    pub(crate) fn new(settings: &ForwardSettings, trusts_forwarded: bool) -> Self {
        Self {
            gate: Arc::new(AdmissionGate::new(
                settings.max_inflight,
                settings.source_rps,
            )),
            trusts_forwarded,
        }
    }

    pub(crate) async fn admit(&self, caller: Caller<'_>) -> Result<Admission, AdmissionRejected> {
        let source = admission_source(self.trusts_forwarded, &caller);
        self.gate.admit(source.as_deref()).await
    }
}

/// 同名 subject 在不同 guard 下是不同身份，key 带 guard；地址与身份分属不同前缀，subject 不能冒用某个 IP 的桶。
/// 转发来源按 `kxed_core::forwarded_client` 只信任单层代理，取不到时落到身份或对端。
fn admission_source(trusts_forwarded: bool, caller: &Caller<'_>) -> Option<String> {
    if trusts_forwarded {
        if let Some(client) = forwarded_client(caller.headers) {
            return Some(address_key(client));
        }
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

/// 对端地址由 HTTP 监听面的 ConnectInfo 注入；没有它（非 TCP 承载）时回落到
/// 更弱的 key，而不是采信客户端 header。
pub(crate) fn peer_addr(extensions: &Extensions) -> Option<SocketAddr> {
    extensions
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(peer)| *peer)
}

pub(crate) fn rejection_response(rejected: &AdmissionRejected) -> axum::response::Response {
    match rejected {
        AdmissionRejected::Inflight => retry_after(StatusCode::SERVICE_UNAVAILABLE),
        AdmissionRejected::Rate => retry_after(StatusCode::TOO_MANY_REQUESTS),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(viewer: &Viewer, peer: Option<&str>) -> Option<String> {
        let headers = HeaderMap::new();
        let caller = Caller {
            headers: &headers,
            viewer,
            peer: peer.map(|peer| peer.parse().unwrap()),
        };
        admission_source(false, &caller)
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
    fn a_trusted_forwarded_for_uses_the_address_the_proxy_appended() {
        let mut headers = HeaderMap::new();
        headers.append("x-forwarded-for", "1.1.1.1".parse().unwrap());
        headers.append("x-forwarded-for", "6.6.6.6, 10.0.0.9".parse().unwrap());
        let viewer = Viewer::anonymous();
        let caller = Caller {
            headers: &headers,
            viewer: &viewer,
            peer: None,
        };
        assert_eq!(
            admission_source(true, &caller).as_deref(),
            Some("ip:10.0.0.9")
        );
        assert_eq!(admission_source(false, &caller), None);
    }

    /// 不能解析为 IP 的转发值不进 key：否则客户端在可信代理前写任意字符串就能换桶。
    #[test]
    fn an_unparsable_forwarded_value_falls_back_to_the_peer() {
        let mut headers = HeaderMap::new();
        headers.append("x-forwarded-for", "10.0.0.9, rotate-me-1".parse().unwrap());
        let viewer = Viewer::anonymous();
        let caller = Caller {
            headers: &headers,
            viewer: &viewer,
            peer: Some("10.0.0.1:80".parse().unwrap()),
        };
        assert_eq!(
            admission_source(true, &caller).as_deref(),
            Some("ip:10.0.0.1")
        );
        headers.clear();
        headers.append("x-real-ip", "198.51.100.5".parse().unwrap());
        let caller = Caller {
            headers: &headers,
            viewer: &viewer,
            peer: None,
        };
        assert_eq!(
            admission_source(true, &caller).as_deref(),
            Some("ip:198.51.100.5")
        );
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
