use super::super::http_connections::HttpTimeouts;
use std::time::Duration;

/// 业务 HTTP request 并发配置的公开上限。
pub const MAX_HTTP_IN_FLIGHT_LIMIT: usize = 65_536;
/// UDP Presence 空闲 binding 的公开最长保留时间。
pub const MAX_UDP_IDLE_TIMEOUT_LIMIT: Duration = Duration::from_secs(60 * 60);
/// `server.connections.max` 的公开上限，WebSocket 与业务 TCP 共用。
pub const MAX_CONNECTION_LIMIT: usize = 262_144;
/// `server.udp.max_bindings` 的公开上限。
pub const MAX_UDP_BINDING_LIMIT: usize = 262_144;
/// `server.http.max_body_bytes` 的公开上限。
pub const MAX_HTTP_BODY_LIMIT: usize = 1_073_741_824;
pub(crate) const DEFAULT_HTTP_MAX_IN_FLIGHT: usize = 4_096;
pub(super) const DEFAULT_HTTP_MAX_BODY_BYTES: usize = 2_097_152;
/// 未配置时的下限，与进程 outbound 预算相同；`max_body_bytes` 或 gRPC 单消息上限更大时取更大者。
pub(super) const DEFAULT_HTTP_IN_FLIGHT_BODY_BYTES: usize = 64 * 1024 * 1024;
pub(super) const MAX_HTTP_IN_FLIGHT_BODY_LIMIT: usize = 64 * 1024 * 1024 * 1024;
/// 在途请求体预算的计量粒度：按 KiB 计数，不逐字节更新共享计数。
pub(crate) const HTTP_BODY_BUDGET_UNIT: usize = 1024;
pub(crate) const MAX_HTTP_TIMEOUT_LIMIT: Duration = Duration::from_secs(60 * 60);
pub(super) const DEFAULT_CONNECTIONS: usize = 4_096;
pub(super) const DEFAULT_CONNECTIONS_PER_SOURCE: usize = 256;
pub(super) const DEFAULT_UDP_BINDINGS: usize = 4_096;
pub(super) const DEFAULT_DISPATCH_TIMEOUT: Duration = Duration::from_secs(5);
pub(super) const DEFAULT_WEBSOCKET_READ_IDLE: Duration = Duration::from_secs(60);

/// 写进 Runtime 的传输面上限与期限，来自 `server` 与 `dispatch` 两段配置。
#[derive(Clone, Debug)]
pub(crate) struct TransportLimits {
    pub(crate) http_max_in_flight: usize,
    pub(crate) http_timeouts: HttpTimeouts,
    pub(crate) http_max_body_bytes: usize,
    /// `server.http.max_in_flight_body_bytes`：已读入、尚未随请求结束释放的请求体字节合计。
    pub(crate) http_max_in_flight_body_bytes: usize,
    pub(crate) connections_max: usize,
    pub(crate) connections_per_source: usize,
    pub(crate) exempt_sources: Vec<ipnet::IpNet>,
    pub(crate) tcp_first_frame_timeout: Duration,
    pub(crate) tcp_read_idle_timeout: Duration,
    pub(crate) websocket_read_idle_timeout: Duration,
    pub(crate) udp_idle_timeout: Duration,
    pub(crate) udp_max_bindings: usize,
    pub(crate) dispatch_timeout: Duration,
    /// `fabric.placement.expected_nodes`；membership 未达这个规模时 dispatch 以 503 拒绝，0 表示不检查。
    pub(crate) dispatch_expected_nodes: usize,
    pub(crate) grpc: super::server::GrpcLimits,
    /// `server.slow_poll_threshold`；零表示不统计。
    pub(crate) slow_poll_threshold: Duration,
    /// `server.http.slow_request_threshold`；零表示不记录慢请求。
    pub(crate) http_slow_request_threshold: Duration,
    /// `server.http.access_log.enabled`：业务请求逐条写 `kxed::access` 的 info 事件。
    pub(crate) http_access_log: bool,
    pub(crate) shutdown: super::server::ShutdownBudget,
}

impl Default for TransportLimits {
    fn default() -> Self {
        Self {
            http_max_in_flight: DEFAULT_HTTP_MAX_IN_FLIGHT,
            http_timeouts: HttpTimeouts::DEFAULT,
            http_max_body_bytes: DEFAULT_HTTP_MAX_BODY_BYTES,
            http_max_in_flight_body_bytes: DEFAULT_HTTP_IN_FLIGHT_BODY_BYTES,
            connections_max: DEFAULT_CONNECTIONS,
            connections_per_source: DEFAULT_CONNECTIONS_PER_SOURCE,
            exempt_sources: ["127.0.0.0/8", "::1/128"]
                .iter()
                .map(|net| net.parse().expect("loopback networks parse"))
                .collect(),
            tcp_first_frame_timeout: Duration::from_secs(10),
            tcp_read_idle_timeout: Duration::from_secs(5 * 60),
            websocket_read_idle_timeout: DEFAULT_WEBSOCKET_READ_IDLE,
            udp_idle_timeout: Duration::from_secs(30),
            udp_max_bindings: DEFAULT_UDP_BINDINGS,
            dispatch_timeout: DEFAULT_DISPATCH_TIMEOUT,
            dispatch_expected_nodes: 0,
            grpc: super::server::GrpcLimits::default(),
            slow_poll_threshold: kxed_core::DEFAULT_SLOW_POLL_THRESHOLD,
            http_slow_request_threshold: Duration::ZERO,
            http_access_log: true,
            shutdown: super::server::ShutdownBudget::DEFAULT,
        }
    }
}
