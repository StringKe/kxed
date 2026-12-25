use std::time::Duration;
use tokio::net::TcpStream;

const H2_PREFACE: &[u8; 24] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";
/// 前言被拆成多个 TCP 段时 peek 会反复看到同一段前缀；间隔重试，不空转。
const PREFACE_RETRY: Duration = Duration::from_millis(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Protocol {
    Http1,
    Http2,
}

/// 明文连接只支持 prior knowledge 的 h2c（hyper 不支持 `Upgrade: h2c`）：看到完整前言走 HTTP/2，任何不同的字节都走 HTTP/1。等待受 `header_read_timeout` 约束，超时或对端关闭时返回 None。
pub(super) async fn sniff_h2c(stream: &TcpStream, timeout: Duration) -> Option<Protocol> {
    tokio::time::timeout(timeout, async {
        let mut buf = [0_u8; H2_PREFACE.len()];
        loop {
            let read = stream.peek(&mut buf).await.ok()?;
            if read == 0 {
                return None;
            }
            if buf[..read] != H2_PREFACE[..read] {
                return Some(Protocol::Http1);
            }
            if read == H2_PREFACE.len() {
                return Some(Protocol::Http2);
            }
            tokio::time::sleep(PREFACE_RETRY).await;
        }
    })
    .await
    .ok()
    .flatten()
}

#[cfg(feature = "http2")]
pub(super) fn http2_builder(
    executor: super::executor::TrackedExecutor,
    settings: &crate::server::H2Settings,
) -> hyper::server::conn::http2::Builder<super::executor::TrackedExecutor> {
    // Rapid Reset（CVE-2023-44487）与 MadeYouReset（CVE-2025-8671）靠这两个上限截断。
    const MAX_PENDING_ACCEPT_RESETS: usize = 20;
    const MAX_LOCAL_ERROR_RESETS: usize = 64;
    const MAX_FRAME_SIZE: u32 = 16 * 1024;
    const MAX_CONN_WINDOW: u32 = 16 * 1024 * 1024;
    let conn_window = settings
        .initial_stream_window_size
        .saturating_mul(2)
        .min(MAX_CONN_WINDOW);
    let mut builder = hyper::server::conn::http2::Builder::new(executor);
    builder
        .timer(hyper_util::rt::TokioTimer::new())
        .max_concurrent_streams(settings.max_concurrent_streams)
        .max_header_list_size(settings.max_header_list_size)
        .max_frame_size(MAX_FRAME_SIZE)
        .initial_stream_window_size(settings.initial_stream_window_size)
        .initial_connection_window_size(conn_window)
        .max_send_buf_size(settings.max_send_buffer_bytes)
        .keep_alive_interval(settings.keep_alive_interval)
        .keep_alive_timeout(settings.keep_alive_timeout)
        .max_pending_accept_reset_streams(MAX_PENDING_ACCEPT_RESETS)
        .max_local_error_reset_streams(MAX_LOCAL_ERROR_RESETS);
    builder
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::AsyncWriteExt;

    async fn sniffed(sent: &[u8], close: bool) -> Option<Protocol> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mut client = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let (served, _) = listener.accept().await.unwrap();
        client.write_all(sent).await.unwrap();
        if close {
            drop(client);
            return sniff_h2c(&served, Duration::from_millis(200)).await;
        }
        let protocol = sniff_h2c(&served, Duration::from_millis(200)).await;
        drop(client);
        protocol
    }

    #[tokio::test]
    async fn the_full_preface_selects_http2_and_anything_else_http1() {
        assert_eq!(sniffed(H2_PREFACE, false).await, Some(Protocol::Http2));
        assert_eq!(
            sniffed(b"GET / HTTP/1.1\r\n", false).await,
            Some(Protocol::Http1)
        );
        assert_eq!(sniffed(b"POST", false).await, Some(Protocol::Http1));
    }

    #[tokio::test]
    async fn a_partial_preface_times_out_and_a_closed_peer_is_dropped() {
        assert_eq!(sniffed(&H2_PREFACE[..1], false).await, None);
        assert_eq!(sniffed(b"", true).await, None);
    }
}
