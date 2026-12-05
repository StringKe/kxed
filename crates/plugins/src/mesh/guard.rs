use crate::mesh::config::MeshConfig;
use crate::mesh::registry::MeshRegistry;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use ipnet::{IpNet, Ipv4Net};
use kxed_core::plugin::{HttpStage, PluginError, PluginResult, PluginRun};
use kxed_core::{ClientIp, RequestScheme};
use std::net::IpAddr;
use std::sync::Arc;

/// 解析后的来源 IP / CIDR 白名单。
#[derive(Clone, Debug, Default)]
pub(crate) struct IpAllowlist {
    nets: Vec<IpNet>,
}

impl IpAllowlist {
    /// 解析 IP 与 IPv4/IPv6 CIDR 字符串列表。
    pub(crate) fn parse(entries: &[String]) -> Result<Self, String> {
        let mut nets = Vec::with_capacity(entries.len());
        for (idx, raw) in entries.iter().enumerate() {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(format!("allow_ips[{idx}] must not be empty"));
            }
            if let Ok(ip) = trimmed.parse::<IpAddr>() {
                nets.push(IpNet::from(ip.to_canonical()));
            } else if let Ok(net) = trimmed.parse::<IpNet>() {
                nets.push(canonicalize_net(net));
            } else {
                return Err(format!(
                    "allow_ips[{idx}] (`{trimmed}`) is not a valid IP or CIDR"
                ));
            }
        }
        Ok(Self { nets })
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.nets.is_empty()
    }

    pub(crate) fn allows(&self, ip: IpAddr) -> bool {
        let ip = ip.to_canonical();
        self.nets.is_empty() || self.nets.iter().any(|net| net.contains(&ip))
    }
}

fn canonicalize_net(net: IpNet) -> IpNet {
    match net {
        IpNet::V6(v6) if v6.prefix_len() >= 96 => v6
            .addr()
            .to_ipv4_mapped()
            .and_then(|v4| Ipv4Net::new(v4, v6.prefix_len() - 96).ok())
            .map_or(IpNet::V6(v6), IpNet::V4),
        other => other,
    }
}

/// 判定入站请求是否经真实 TLS 或经 `SecurityPlugin` 信任代理校验后的 HTTPS 接入（未校验转发头一律 fail-closed）。
pub(crate) fn is_https_request(request: &Request) -> bool {
    RequestScheme::from_extensions(request.extensions()).is_https()
}

/// 入站安全守卫配置，挂在 HTTP/WebSocket 管线中于升级前拦截不合规请求。
#[derive(Clone)]
pub(crate) struct InboundGuardState {
    pub(crate) path: String,
    pub(crate) require_tls: bool,
    pub(crate) allow_ips: IpAllowlist,
    pub(crate) max_connections: usize,
    pub(crate) registry: Arc<MeshRegistry>,
}

pub(crate) async fn enforce_inbound_guard(
    state: Arc<InboundGuardState>,
    request: Request,
    next: Next,
) -> Response {
    if request.uri().path() != state.path {
        return next.run(request).await;
    }
    if state.require_tls && !is_https_request(&request) {
        return (
            StatusCode::UPGRADE_REQUIRED,
            "kxed mesh endpoint requires TLS/HTTPS",
        )
            .into_response();
    }
    if !state.allow_ips.is_empty() {
        let client_ip = ClientIp::from_extensions(request.extensions()).map(|ClientIp(ip)| ip);
        if !client_ip.is_some_and(|ip| state.allow_ips.allows(ip)) {
            return (
                StatusCode::FORBIDDEN,
                "client IP is not allowed by mesh.allow_ips",
            )
                .into_response();
        }
    }
    if state.registry.inbound_connections() >= state.max_connections {
        return (
            StatusCode::SERVICE_UNAVAILABLE,
            "mesh max_connections limit reached",
        )
            .into_response();
    }
    next.run(request).await
}

/// 将入站安全守卫注册到 HTTP/WebSocket 管线，在 WebSocket 升级前执行 TLS、IP 白名单与连接上限校验。
pub(crate) fn mount_inbound_guard(
    ctx: &PluginRun,
    config: &MeshConfig,
    registry: &Arc<MeshRegistry>,
) -> PluginResult {
    let allow_ips = IpAllowlist::parse(&config.allow_ips).map_err(PluginError::config)?;
    let state = Arc::new(InboundGuardState {
        path: config.path.clone(),
        require_tls: config.require_tls,
        allow_ips,
        max_connections: config.max_connections,
        registry: Arc::clone(registry),
    });
    ctx.http_transform(HttpStage::ApplicationHooks, move |graphs| {
        graphs.layer_all(middleware::from_fn(move |request, next| {
            let guard = Arc::clone(&state);
            enforce_inbound_guard(guard, request, next)
        }))
    })
}
