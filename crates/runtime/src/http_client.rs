//! 统一的出站 HTTP 客户端构造器：收口连接超时、整体超时、User-Agent 与默认禁止重定向策略，
//! 避免各模块散落裸 `reqwest::Client::builder()` 导致安全与超时语义漂移。

use reqwest::redirect::Policy;
use std::time::Duration;

/// 默认连接超时（10 秒）。
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// 底层 HTTP 传输层（`reqwest`）协议级重试策略。
/// `reqwest` 默认会对 HTTP/2 `REFUSED_STREAM` 等协议 NACK 自动重发可克隆请求；
/// 对严格单次发送语义的直连请求可用 [`Self::Never`] 显式关闭。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ProtocolRetryPolicy {
    /// 沿用 `reqwest` 默认协议级重试策略（仅重发安全协议 NACK，默认最多 2 次）。
    #[default]
    Default,
    /// 通过 `reqwest::retry::never()` 彻底关闭底层协议级自动重发。
    Never,
}

/// 出站 HTTP 客户端基础选项。
#[derive(Clone, Debug)]
pub struct OutboundHttpOptions {
    /// TCP + TLS 建连超时（默认 10 秒）。
    pub connect_timeout: Duration,
    /// 单次请求总超时（`None` 时由外层取消或单次请求控制）。
    pub timeout: Option<Duration>,
    /// 自定义 `User-Agent`；为 `None` 时不强制覆盖。
    pub user_agent: Option<String>,
    /// 重定向策略；默认禁止重定向（`Policy::none()`）。
    pub allow_redirects: bool,
    /// 底层传输协议级重试策略；默认沿用 `reqwest` 既有行为。
    pub protocol_retry: ProtocolRetryPolicy,
}

impl Default for OutboundHttpOptions {
    fn default() -> Self {
        Self {
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            timeout: None,
            user_agent: None,
            allow_redirects: false,
            protocol_retry: ProtocolRetryPolicy::Default,
        }
    }
}

impl OutboundHttpOptions {
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    pub fn with_connect_timeout(mut self, connect_timeout: Duration) -> Self {
        self.connect_timeout = connect_timeout;
        self
    }

    pub fn with_user_agent(mut self, user_agent: impl Into<String>) -> Self {
        self.user_agent = Some(user_agent.into());
        self
    }

    pub fn with_protocol_retry(mut self, protocol_retry: ProtocolRetryPolicy) -> Self {
        self.protocol_retry = protocol_retry;
        self
    }
}

/// 按统一基线返回可进一步定制（如 `dns_resolver`、自定义 `redirect`）的 `reqwest::ClientBuilder`。
pub fn client_builder(options: &OutboundHttpOptions) -> reqwest::ClientBuilder {
    let mut builder = reqwest::Client::builder().connect_timeout(options.connect_timeout);
    if let Some(timeout) = options.timeout {
        builder = builder.timeout(timeout);
    }
    if let Some(user_agent) = &options.user_agent {
        builder = builder.user_agent(user_agent.as_str());
    }
    if !options.allow_redirects {
        builder = builder.redirect(Policy::none());
    }
    if options.protocol_retry == ProtocolRetryPolicy::Never {
        builder = builder.retry(reqwest::retry::never());
    }
    builder
}

/// 按统一基线直接构造 `reqwest::Client`。
pub fn build_client(options: &OutboundHttpOptions) -> Result<reqwest::Client, reqwest::Error> {
    client_builder(options).build()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    const H2_PREFACE: &[u8] = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n";

    async fn spawn_h2_refused_first_stream_server() -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_clone = Arc::clone(&hits);
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let hits = Arc::clone(&hits_clone);
                tokio::spawn(async move {
                    let mut preface = [0u8; 24];
                    if stream.read_exact(&mut preface).await.is_err() || preface != H2_PREFACE {
                        return;
                    }
                    // 发送空 SERVER SETTINGS 帧
                    let _ = stream.write_all(&[0, 0, 0, 0x04, 0x00, 0, 0, 0, 0]).await;
                    let mut header = [0u8; 9];
                    while stream.read_exact(&mut header).await.is_ok() {
                        let len = ((header[0] as usize) << 16)
                            | ((header[1] as usize) << 8)
                            | (header[2] as usize);
                        let frame_type = header[3];
                        let flags = header[4];
                        let stream_id =
                            u32::from_be_bytes([header[5] & 0x7f, header[6], header[7], header[8]]);
                        let mut payload = vec![0u8; len];
                        if len > 0 && stream.read_exact(&mut payload).await.is_err() {
                            break;
                        }
                        match frame_type {
                            0x04 if (flags & 0x01) == 0 => {
                                let _ = stream.write_all(&[0, 0, 0, 0x04, 0x01, 0, 0, 0, 0]).await;
                            }
                            0x06 if (flags & 0x01) == 0 && payload.len() == 8 => {
                                let mut ack = Vec::with_capacity(17);
                                ack.extend_from_slice(&[0, 0, 8, 0x06, 0x01, 0, 0, 0, 0]);
                                ack.extend_from_slice(&payload);
                                let _ = stream.write_all(&ack).await;
                            }
                            0x01 => {
                                let count = hits.fetch_add(1, Ordering::SeqCst) + 1;
                                if count == 1 {
                                    // 对首个流回 RST_STREAM(REFUSED_STREAM = 0x7)
                                    let mut rst = [0u8; 13];
                                    rst[2] = 4;
                                    rst[3] = 0x03;
                                    rst[5..9].copy_from_slice(&stream_id.to_be_bytes());
                                    rst[9..13].copy_from_slice(&7u32.to_be_bytes());
                                    let _ = stream.write_all(&rst).await;
                                } else {
                                    // 后续流回 200 OK（HPACK 静态索引 8 = 0x88）+ "ok"
                                    let mut resp_headers = [0u8; 10];
                                    resp_headers[2] = 1;
                                    resp_headers[3] = 0x01;
                                    resp_headers[4] = 0x04;
                                    resp_headers[5..9].copy_from_slice(&stream_id.to_be_bytes());
                                    resp_headers[9] = 0x88;
                                    let body = b"ok";
                                    let mut data = Vec::with_capacity(9 + body.len());
                                    data.extend_from_slice(&[
                                        0,
                                        0,
                                        body.len() as u8,
                                        0x00,
                                        0x01,
                                        (stream_id >> 24) as u8,
                                        (stream_id >> 16) as u8,
                                        (stream_id >> 8) as u8,
                                        stream_id as u8,
                                    ]);
                                    data.extend_from_slice(body);
                                    let _ = stream.write_all(&resp_headers).await;
                                    let _ = stream.write_all(&data).await;
                                }
                            }
                            _ => {}
                        }
                    }
                });
            }
        });
        (format!("http://{addr}"), hits)
    }

    #[tokio::test]
    async fn protocol_retry_never_blocks_h2_refused_stream_resend_while_default_retries() {
        let (url_never, hits_never) = spawn_h2_refused_first_stream_server().await;
        let never_client = client_builder(
            &OutboundHttpOptions::default().with_protocol_retry(ProtocolRetryPolicy::Never),
        )
        .http2_prior_knowledge()
        .build()
        .unwrap();
        let never_res = never_client
            .post(format!("{url_never}/rpc"))
            .body(r#"{"op":"debit"}"#)
            .send()
            .await;
        assert!(
            never_res.is_err(),
            "never policy must not retry REFUSED_STREAM"
        );
        assert_eq!(hits_never.load(Ordering::SeqCst), 1);

        let (url_default, hits_default) = spawn_h2_refused_first_stream_server().await;
        let default_client = client_builder(&OutboundHttpOptions::default())
            .http2_prior_knowledge()
            .build()
            .unwrap();
        let default_res = default_client
            .post(format!("{url_default}/rpc"))
            .body(r#"{"op":"debit"}"#)
            .send()
            .await
            .expect("default policy retries HTTP/2 REFUSED_STREAM");
        assert_eq!(default_res.status(), reqwest::StatusCode::OK);
        assert_eq!(default_res.text().await.unwrap(), "ok");
        assert_eq!(hits_default.load(Ordering::SeqCst), 2);
    }
}
