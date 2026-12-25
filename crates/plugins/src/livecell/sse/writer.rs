//! 轻量通用 SSE 响应辅助：统一设置防缓冲响应头与 15s `: ping` 心跳，供 Livecell 推送与业务流式接口（如 AI token streaming）复用。

use bytes::Bytes;
use futures_util::stream;
use kxed_core::HttpDrainSignal;
use kxed_core::http::body::Body;
use kxed_core::http::response::Response;
use kxed_core::http::{HeaderName, HeaderValue, StatusCode, header};
use std::convert::Infallible;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;

/// 默认心跳间隔：短于 CloudFront / nginx 常见 60s 空闲超时。
pub const DEFAULT_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(15);

const CONTENT_TYPE_SSE: &str = "text/event-stream; charset=utf-8";
const CACHE_CONTROL_SSE: &str = "no-cache, no-transform";
const HEADER_ACCEL_BUFFERING: HeaderName = HeaderName::from_static("x-accel-buffering");
const PING_FRAME: &[u8] = b": ping\n\n";
const DRAIN_FRAME: &[u8] = b"event: kxed.drain\nretry: 1000\ndata: draining\n\n";
const CHANNEL_CAPACITY: usize = 64;

/// 写入端感知到客户端断开连接或编码失败。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SseWriteError;

impl std::fmt::Display for SseWriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("sse stream closed")
    }
}

impl std::error::Error for SseWriteError {}

/// 异步 SSE 事件写入器，适用于 `POST -> text/event-stream` 与长驻推送流。
#[derive(Clone, Debug)]
pub struct SseWriter {
    tx: mpsc::Sender<Bytes>,
}

impl SseWriter {
    pub(crate) fn new(tx: mpsc::Sender<Bytes>) -> Self {
        Self { tx }
    }

    pub async fn send_data(&self, data: impl AsRef<str>) -> Result<(), SseWriteError> {
        self.send_raw(format_sse_frame(None, None, data.as_ref()))
            .await
    }

    pub async fn send_event(
        &self,
        event: &str,
        data: impl AsRef<str>,
    ) -> Result<(), SseWriteError> {
        self.send_raw(format_sse_frame(None, Some(event), data.as_ref()))
            .await
    }

    pub async fn send_event_with_id(
        &self,
        id: &str,
        event: Option<&str>,
        data: impl AsRef<str>,
    ) -> Result<(), SseWriteError> {
        self.send_raw(format_sse_frame(Some(id), event, data.as_ref()))
            .await
    }

    pub async fn send_json<T: serde::Serialize>(
        &self,
        event: Option<&str>,
        value: &T,
    ) -> Result<(), SseWriteError> {
        let payload = serde_json::to_string(value).map_err(|_| SseWriteError)?;
        self.send_raw(format_sse_frame(None, event, &payload)).await
    }

    pub async fn send_comment(&self, comment: &str) -> Result<(), SseWriteError> {
        let mut buf = String::with_capacity(comment.len() + 4);
        for line in comment.split('\n') {
            buf.push_str(": ");
            buf.push_str(line.trim_end_matches('\r'));
            buf.push('\n');
        }
        buf.push('\n');
        self.send_raw(Bytes::from(buf)).await
    }

    pub fn is_closed(&self) -> bool {
        self.tx.is_closed()
    }

    pub(crate) async fn send_raw(&self, frame: Bytes) -> Result<(), SseWriteError> {
        self.tx.send(frame).await.map_err(|_| SseWriteError)
    }
}

/// 按 RFC 8895 编码单条 SSE 帧；多行 data 逐行加 `data: ` 前缀。
pub(crate) fn format_sse_frame(id: Option<&str>, event: Option<&str>, data: &str) -> Bytes {
    let mut out = String::with_capacity(data.len() + 32);
    if let Some(id) = id.filter(|id| !id.is_empty()) {
        out.push_str("id: ");
        out.push_str(id);
        out.push('\n');
    }
    if let Some(event) = event.filter(|event| !event.is_empty()) {
        out.push_str("event: ");
        out.push_str(event);
        out.push('\n');
    }
    if data.is_empty() {
        out.push_str("data:\n");
    } else {
        for line in data.split('\n') {
            out.push_str("data: ");
            out.push_str(line.trim_end_matches('\r'));
            out.push('\n');
        }
    }
    out.push('\n');
    Bytes::from(out)
}

/// 构造带标准防缓冲响应头与 15s `: ping` 心跳的 `text/event-stream` 响应。
pub fn sse_response<F, Fut>(producer: F) -> Response
where
    F: FnOnce(SseWriter) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    sse_response_with_options(DEFAULT_HEARTBEAT_INTERVAL, &[], producer)
}

/// 同 [`sse_response`]，允许自定义心跳周期。
pub fn sse_response_with_heartbeat<F, Fut>(heartbeat: Duration, producer: F) -> Response
where
    F: FnOnce(SseWriter) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    sse_response_with_options(heartbeat, &[], producer)
}

pub(crate) fn sse_response_with_options<F, Fut>(
    heartbeat: Duration,
    extra_headers: &[(HeaderName, HeaderValue)],
    producer: F,
) -> Response
where
    F: FnOnce(SseWriter) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    sse_response_with_drain(heartbeat, extra_headers, None, producer)
}

pub(crate) fn sse_response_with_drain<F, Fut>(
    heartbeat: Duration,
    extra_headers: &[(HeaderName, HeaderValue)],
    drain: Option<Arc<HttpDrainSignal>>,
    producer: F,
) -> Response
where
    F: FnOnce(SseWriter) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let (tx, rx) = mpsc::channel::<Bytes>(CHANNEL_CAPACITY);
    let writer = SseWriter::new(tx);
    let producer_drain = drain.clone();
    tokio::spawn(async move {
        if let Some(signal) = producer_drain {
            tokio::select! {
                biased;
                () = signal.draining() => {}
                () = producer(writer) => {}
            }
        } else {
            producer(writer).await;
        }
    });
    build_sse_response(rx, heartbeat, extra_headers, drain)
}

fn build_sse_response(
    rx: mpsc::Receiver<Bytes>,
    heartbeat: Duration,
    extra_headers: &[(HeaderName, HeaderValue)],
    drain: Option<Arc<HttpDrainSignal>>,
) -> Response {
    let mut ticker = tokio::time::interval(heartbeat.max(Duration::from_millis(10)));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // 跳过立即触发的首拍，等满一个周期再发 `: ping`；收到 HTTP drain 信号后发一帧 `kxed.drain` 并正常结束。
    let stream = stream::unfold(
        (rx, ticker, true, drain, false),
        |(mut rx, mut ticker, first, drain, drained)| async move {
            if drained {
                return None;
            }
            if first {
                ticker.tick().await;
            }
            if drain.as_deref().is_some_and(HttpDrainSignal::is_draining) {
                return Some((
                    Ok::<Bytes, Infallible>(Bytes::from_static(DRAIN_FRAME)),
                    (rx, ticker, false, drain, true),
                ));
            }
            tokio::select! {
                biased;
                () = async {
                    match &drain {
                        Some(signal) => signal.draining().await,
                        None => std::future::pending().await,
                    }
                } => Some((
                    Ok::<Bytes, Infallible>(Bytes::from_static(DRAIN_FRAME)),
                    (rx, ticker, false, drain, true),
                )),
                item = rx.recv() => {
                    let frame = item?;
                    Some((Ok::<Bytes, Infallible>(frame), (rx, ticker, false, drain, false)))
                }
                _ = ticker.tick() => {
                    Some((
                        Ok::<Bytes, Infallible>(Bytes::from_static(PING_FRAME)),
                        (rx, ticker, false, drain, false),
                    ))
                }
            }
        },
    );
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, CONTENT_TYPE_SSE)
        .header(header::CACHE_CONTROL, CACHE_CONTROL_SSE)
        .header(HEADER_ACCEL_BUFFERING, "no");
    for (name, value) in extra_headers {
        builder = builder.header(name, value);
    }
    builder
        .body(Body::from_stream(stream))
        .expect("static SSE response headers are valid")
}

#[cfg(test)]
mod tests {
    use super::*;
    use http_body_util::BodyExt;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct DropFlag(Arc<AtomicBool>);

    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Release);
        }
    }

    #[tokio::test]
    async fn sse_response_emits_drain_frame_and_closes_promptly_on_drain_signal() {
        let drain = Arc::new(HttpDrainSignal(Default::default()));
        let dropped = Arc::new(AtomicBool::new(false));
        let flag = DropFlag(dropped.clone());
        let response = sse_response_with_drain(
            Duration::from_secs(60),
            &[],
            Some(drain.clone()),
            move |_writer| async move {
                let _flag = flag;
                std::future::pending::<()>().await;
            },
        );
        drain.0.cancel();
        let collected = tokio::time::timeout(
            kxed_core::testing::EVENT_LIMIT,
            response.into_body().collect(),
        )
        .await
        .expect("SSE body must close promptly on drain")
        .expect("body bytes")
        .to_bytes();
        assert_eq!(collected.as_ref(), DRAIN_FRAME);
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
            while !dropped.load(Ordering::Acquire) {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("SSE producer must be dropped on drain");
    }
}
