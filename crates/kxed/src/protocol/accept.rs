use crate::wait_for_watch;
use socket2::{SockRef, TcpKeepalive};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::watch;

/// 断电或断网的客户端不发 FIN，只收不发的 handler 也没有写失败可观察，连接槽只能靠内核探活回收：
/// 空闲 30s 后开始探测，连续 3 次间隔 10s 无应答即断开，`recv` 随之结束。
const KEEPALIVE: TcpKeepalive = TcpKeepalive::new()
    .with_time(Duration::from_secs(30))
    .with_interval(Duration::from_secs(10))
    .with_retries(3);

pub(crate) fn enable_keepalive(stream: &TcpStream, protocol: &'static str) {
    if let Err(error) = SockRef::from(stream).set_tcp_keepalive(&KEEPALIVE) {
        tracing::warn!(
            category = "io",
            protocol,
            error = %error,
            "TCP keepalive could not be enabled; a silently vanished client keeps its connection slot"
        );
    }
}

/// listener 拿到非连接类错误（典型是 EMFILE、ENOBUFS）时退避重试：立刻重试会把 CPU 打满，
/// 直接退出又会让进程失去 listener 却仍然对外声明可用。
const LISTENER_ERROR_BACKOFF: Duration = Duration::from_secs(1);

/// 连接类错误只属于那一个对端，返回 None 立即重试；其他错误记日志后返回退避时长。
pub(crate) fn backoff(
    error: &std::io::Error,
    protocol: &'static str,
    lifecycle: &'static str,
) -> Option<Duration> {
    if matches!(
        error.kind(),
        std::io::ErrorKind::ConnectionRefused
            | std::io::ErrorKind::ConnectionAborted
            | std::io::ErrorKind::ConnectionReset
    ) {
        return None;
    }
    tracing::error!(
        category = "io",
        status = "retrying",
        handler = "listener",
        protocol,
        lifecycle,
        error = %error,
        "listener I/O failed; retrying after backoff"
    );
    Some(LISTENER_ERROR_BACKOFF)
}

/// 返回 false 表示退避期间收到停机，accept 循环应当退出。
pub(crate) async fn retry_after(
    error: &std::io::Error,
    protocol: &'static str,
    shutdown: &mut watch::Receiver<bool>,
) -> bool {
    let Some(delay) = backoff(error, protocol, "accept") else {
        return true;
    };
    tokio::select! {
        biased;
        () = wait_for_watch(shutdown) => false,
        () = tokio::time::sleep(delay) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn an_accepted_connection_probes_a_silent_peer_within_a_minute() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap());
        let (client, accepted) = tokio::join!(client, listener.accept());
        let (stream, _) = accepted.unwrap();
        enable_keepalive(&stream, "test");
        let socket = SockRef::from(&stream);
        let probes = (
            socket.keepalive().unwrap(),
            socket.tcp_keepalive_time().unwrap(),
            socket.tcp_keepalive_interval().unwrap(),
            socket.tcp_keepalive_retries().unwrap(),
        );
        drop(client);
        assert_eq!(
            probes,
            (true, Duration::from_secs(30), Duration::from_secs(10), 3)
        );
    }
}
