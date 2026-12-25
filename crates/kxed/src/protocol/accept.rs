use super::write_timeout::record_write_timeout;
use crate::server::wait_for_watch;
use socket2::{SockRef, TcpKeepalive};
use std::fmt::Write as _;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::watch;

/// 断电或断网的客户端不发 FIN，只收不发的 handler 也没有写失败可观察，连接槽只能靠内核探活回收：
/// 空闲 30s 后开始探测，连续 3 次间隔 10s 无应答即断开，`recv` 随之结束。
const KEEPALIVE: TcpKeepalive = TcpKeepalive::new()
    .with_time(Duration::from_secs(30))
    .with_interval(Duration::from_secs(10))
    .with_retries(3);

/// keepalive 只在发送队列为空时探测；有未确认出站数据时要靠这个上限，与 keepalive 总时长一致。
pub(crate) const PEER_UNRESPONSIVE_TIMEOUT: Duration = Duration::from_secs(60);

/// 只推送不读取的 handler 看不到对端离开，探活失败只记在 socket 上；writer 空闲这么久就主动检查一次。
pub(crate) const IDLE_LIVENESS_CHECK: Duration = Duration::from_secs(15);

/// keepalive 超时或收到 RST 后 socket 带着待取错误；只收到 FIN 时没有待取错误。
/// FIN 被 `Tcp::recv` 读到即结束连接，只有从不调用 `recv` 的只推送 handler 才会继续向半关闭的对端输出。
pub(crate) fn peer_failed(stream: &TcpStream) -> bool {
    !matches!(SockRef::from(stream).take_error(), Ok(None))
}

pub(crate) fn enable_liveness_bounds(stream: &TcpStream, protocol: &'static str) {
    if let Err(error) = stream.set_nodelay(true) {
        tracing::warn!(
            category = "io",
            protocol,
            error = %error,
            "TCP_NODELAY could not be enabled; small frames may suffer Nagle latency"
        );
    }
    let socket = SockRef::from(stream);
    #[cfg(any(target_os = "linux", target_os = "android"))]
    if let Err(error) = socket.set_tcp_user_timeout(Some(PEER_UNRESPONSIVE_TIMEOUT)) {
        tracing::warn!(
            category = "io",
            protocol,
            error = %error,
            "TCP_USER_TIMEOUT could not be set; unacknowledged output is bounded only by the writer deadline"
        );
    }
    if let Err(error) = socket.set_tcp_keepalive(&KEEPALIVE) {
        tracing::warn!(
            category = "io",
            protocol,
            error = %error,
            "TCP keepalive could not be enabled; a silently vanished client keeps its connection slot"
        );
    }
}

/// 对端停止读取或静默消失时，没有 TCP_USER_TIMEOUT 的平台上单次写会一直挂起并占住连接槽。
/// 返回 None 表示写在上限内没有完成，调用方应当关闭连接。
pub(crate) async fn write_before_deadline<F: Future>(
    write: F,
    protocol: &'static str,
) -> Option<F::Output> {
    let result = tokio::time::timeout(PEER_UNRESPONSIVE_TIMEOUT, write)
        .await
        .ok();
    if result.is_none() {
        record_write_timeout(protocol, "write");
        tracing::warn!(
            category = "io",
            status = "timeout",
            handler = "writer",
            protocol,
            lifecycle = "write",
            "peer did not accept output before the write deadline; closing the connection"
        );
    }
    result
}

/// listener 拿到非连接类错误（典型是 EMFILE、ENOBUFS）时退避重试：立刻重试会把 CPU 打满，直接退出又会让进程失去 listener 却仍然对外声明可用。
const LISTENER_ERROR_BACKOFF: Duration = Duration::from_secs(1);

const LISTENER_PROTOCOLS: [&str; 3] = ["http", "tcp", "udp"];

static LISTENER_ERRORS: [AtomicU64; 3] = [AtomicU64::new(0), AtomicU64::new(0), AtomicU64::new(0)];

fn listener_errors(protocol: &str) -> &'static AtomicU64 {
    let index = LISTENER_PROTOCOLS
        .iter()
        .position(|label| *label == protocol)
        .expect("listener protocol is registered");
    &LISTENER_ERRORS[index]
}

pub(crate) fn render_listener_error_metrics(output: &mut String) {
    let _ = writeln!(
        output,
        "# HELP kxed_listener_error_total Accept and receive errors on public listeners, by protocol."
    );
    let _ = writeln!(output, "# TYPE kxed_listener_error_total counter");
    for (protocol, value) in LISTENER_PROTOCOLS.iter().zip(&LISTENER_ERRORS) {
        let _ = writeln!(
            output,
            "kxed_listener_error_total{{protocol=\"{protocol}\"}} {}",
            value.load(Ordering::Relaxed)
        );
    }
}

/// 连接类错误只属于那一个对端，返回 None 立即重试；其他错误计数、记日志后返回退避时长。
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
    listener_errors(protocol).fetch_add(1, Ordering::Relaxed);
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
    use crate::protocol::connection::log_connection_drain_timeout;
    use crate::protocol::write_timeout::{render_write_timeout_metrics, write_timeouts};

    #[tokio::test(start_paused = true)]
    async fn write_and_drain_timeouts_are_counted_per_protocol() {
        let writes = write_timeouts("tcp", "write");
        let drains = write_timeouts("websocket", "drain");

        assert!(
            write_before_deadline(std::future::pending::<()>(), "tcp")
                .await
                .is_none()
        );
        log_connection_drain_timeout("websocket");

        assert!(write_timeouts("tcp", "write") > writes);
        assert!(write_timeouts("websocket", "drain") > drains);
        let mut rendered = String::new();
        render_write_timeout_metrics(&mut rendered);
        assert!(
            rendered
                .contains("kxed_connection_write_timeout_total{protocol=\"tcp\",phase=\"write\"}")
        );
    }

    #[test]
    fn local_listener_errors_are_counted_per_protocol_and_peer_errors_are_not() {
        let before = listener_errors("udp").load(Ordering::Relaxed);
        let reset = std::io::Error::from(std::io::ErrorKind::ConnectionReset);
        assert_eq!(backoff(&reset, "udp", "receive"), None);
        let exhausted = std::io::Error::other("too many open files");
        assert_eq!(
            backoff(&exhausted, "udp", "receive"),
            Some(LISTENER_ERROR_BACKOFF)
        );

        let after = listener_errors("udp").load(Ordering::Relaxed);
        assert_eq!(after - before, 1);
        let mut rendered = String::new();
        render_listener_error_metrics(&mut rendered);
        assert!(rendered.contains(&format!(
            "kxed_listener_error_total{{protocol=\"udp\"}} {after}\n"
        )));
        assert!(rendered.contains("kxed_listener_error_total{protocol=\"http\"}"));
        assert!(rendered.contains("kxed_listener_error_total{protocol=\"tcp\"}"));
    }

    #[tokio::test]
    async fn an_accepted_connection_probes_a_silent_peer_within_a_minute() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap());
        let (client, accepted) = tokio::join!(client, listener.accept());
        let (stream, _) = accepted.unwrap();
        enable_liveness_bounds(&stream, "test");
        let socket = SockRef::from(&stream);
        let nodelay = stream.nodelay().unwrap();
        let probes = (
            socket.keepalive().unwrap(),
            socket.tcp_keepalive_time().unwrap(),
            socket.tcp_keepalive_interval().unwrap(),
            socket.tcp_keepalive_retries().unwrap(),
        );
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let user_timeout = socket.tcp_user_timeout().unwrap();
        drop(client);
        assert!(nodelay, "accepted sockets must enable TCP_NODELAY");
        assert_eq!(
            probes,
            (true, Duration::from_secs(30), Duration::from_secs(10), 3)
        );
        #[cfg(any(target_os = "linux", target_os = "android"))]
        assert_eq!(user_timeout, Some(Duration::from_secs(60)));
    }

    #[tokio::test]
    async fn only_a_reset_marks_the_peer_as_failed_not_a_half_close() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (half_closed, accepted) = tokio::join!(TcpStream::connect(address), listener.accept());
        let (served_half, _) = accepted.unwrap();
        let (reset, accepted) = tokio::join!(TcpStream::connect(address), listener.accept());
        let (served_reset, _) = accepted.unwrap();

        let mut half_closed = half_closed.unwrap();
        tokio::io::AsyncWriteExt::shutdown(&mut half_closed)
            .await
            .unwrap();
        let reset = reset.unwrap();
        SockRef::from(&reset)
            .set_linger(Some(Duration::ZERO))
            .unwrap();
        drop(reset);

        let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
        while !peer_failed(&served_reset) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "a reset peer must be reported"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let mut probe = [0_u8; 1];
        assert_eq!(served_half.peek(&mut probe).await.unwrap(), 0);
        assert!(!peer_failed(&served_half));
    }
}
