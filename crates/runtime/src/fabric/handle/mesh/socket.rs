use socket2::{SockRef, TcpKeepalive};
use std::time::Duration;
use tokio::net::TcpStream;

/// 对端断电或断网不发 FIN，没有流量时内核探活约 25 秒后断开，session reader 随之结束。
const KEEPALIVE: TcpKeepalive = TcpKeepalive::new()
    .with_time(Duration::from_secs(10))
    .with_interval(Duration::from_secs(5))
    .with_retries(3);

/// 探针每 tick 都在写，有未确认出站数据时 keepalive 不探测，靠这个上限让写失败而不是无限重传。
#[cfg(any(target_os = "linux", target_os = "android"))]
const UNACKED_TIMEOUT: Duration = Duration::from_secs(30);

pub(in crate::fabric::handle) fn enable_liveness_bounds(stream: &TcpStream) {
    let socket = SockRef::from(stream);
    #[cfg(any(target_os = "linux", target_os = "android"))]
    if let Err(error) = socket.set_tcp_user_timeout(Some(UNACKED_TIMEOUT)) {
        tracing::warn!(%error, "Fabric TCP_USER_TIMEOUT could not be set");
    }
    if let Err(error) = socket.set_tcp_keepalive(&KEEPALIVE) {
        tracing::warn!(%error, "Fabric TCP keepalive could not be enabled");
    }
}
