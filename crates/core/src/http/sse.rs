//! WHATWG Server-Sent Events（`Sse<S>` / `Event` / `KeepAlive`），零第三方框架依赖。

use super::body::{Body, BoxError, Response};
use super::response::IntoResponse;
use bytes::{BufMut, Bytes, BytesMut};
use futures_util::Stream;
use http::header::{CACHE_CONTROL, CONTENT_TYPE, HeaderName, HeaderValue};
use http_body::{Body as HttpBody, Frame};
use pin_project_lite::pin_project;
use serde::Serialize;
use std::borrow::Cow;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::time::{Instant, Sleep};

/// 单条 SSE 事件帧。
#[derive(Clone, Debug, Default)]
pub struct Event {
    buf: BytesMut,
}

impl Event {
    pub fn data(mut self, data: impl AsRef<str>) -> Self {
        for_each_sse_line(data.as_ref(), |line| {
            self.buf.put_slice(b"data: ");
            self.buf.put_slice(line.as_bytes());
            self.buf.put_u8(b'\n');
        });
        self
    }

    pub fn json_data(self, value: impl Serialize) -> Result<Self, serde_json::Error> {
        let encoded = serde_json::to_string(&value)?;
        Ok(self.data(encoded))
    }

    pub fn event(mut self, name: impl AsRef<str>) -> Self {
        let name = name.as_ref();
        assert!(
            !name.contains(['\r', '\n']),
            "SSE event name must not contain newlines"
        );
        self.buf.put_slice(b"event: ");
        self.buf.put_slice(name.as_bytes());
        self.buf.put_u8(b'\n');
        self
    }

    pub fn id(mut self, id: impl AsRef<str>) -> Self {
        let id = id.as_ref();
        assert!(
            !id.contains(['\r', '\n', '\0']),
            "SSE event id must not contain newlines or NUL"
        );
        self.buf.put_slice(b"id: ");
        self.buf.put_slice(id.as_bytes());
        self.buf.put_u8(b'\n');
        self
    }

    pub fn comment(mut self, comment: impl AsRef<str>) -> Self {
        for_each_sse_line(comment.as_ref(), |line| {
            self.buf.put_u8(b':');
            self.buf.put_slice(line.as_bytes());
            self.buf.put_u8(b'\n');
        });
        self
    }

    pub fn retry(mut self, duration: Duration) -> Self {
        let ms = duration.as_millis().to_string();
        self.buf.put_slice(b"retry: ");
        self.buf.put_slice(ms.as_bytes());
        self.buf.put_u8(b'\n');
        self
    }

    pub(crate) fn finalize(mut self) -> Bytes {
        self.buf.put_u8(b'\n');
        self.buf.freeze()
    }
}

/// 按 WHATWG SSE 规范切分 `\r\n`、`\r`、`\n` 三种换行，防止裸 `\r` 注入事件字段。
fn for_each_sse_line(input: &str, mut f: impl FnMut(&str)) {
    let bytes = input.as_bytes();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => {
                f(&input[start..i]);
                i += 1;
                start = i;
            }
            b'\r' => {
                f(&input[start..i]);
                i += 1;
                if i < bytes.len() && bytes[i] == b'\n' {
                    i += 1;
                }
                start = i;
            }
            _ => i += 1,
        }
    }
    f(&input[start..]);
}

/// SSE 心跳配置。
#[derive(Clone, Debug)]
pub struct KeepAlive {
    interval: Duration,
    bytes: Bytes,
}

impl Default for KeepAlive {
    fn default() -> Self {
        Self::new()
    }
}

impl KeepAlive {
    pub fn new() -> Self {
        Self {
            interval: Duration::from_secs(15),
            bytes: Bytes::from_static(b":\n\n"),
        }
    }

    pub fn interval(mut self, interval: Duration) -> Self {
        self.interval = interval;
        self
    }

    pub fn text(mut self, text: impl Into<Cow<'static, str>>) -> Self {
        let text = text.into();
        self.bytes = Event::default().comment(text.as_ref()).finalize();
        self
    }

    pub fn event(mut self, event: Event) -> Self {
        self.bytes = event.finalize();
        self
    }
}

/// SSE 响应包装器。
#[derive(Debug)]
pub struct Sse<S> {
    stream: S,
    keep_alive: Option<KeepAlive>,
}

impl<S> Sse<S> {
    pub fn new(stream: S) -> Self {
        Self {
            stream,
            keep_alive: None,
        }
    }

    pub fn keep_alive(mut self, keep_alive: KeepAlive) -> Self {
        self.keep_alive = Some(keep_alive);
        self
    }
}

impl<S, E> IntoResponse for Sse<S>
where
    S: Stream<Item = Result<Event, E>> + Send + 'static,
    E: Into<BoxError> + 'static,
{
    fn into_response(self) -> Response {
        let keep_alive = self.keep_alive.map(|ka| KeepAliveState {
            interval: ka.interval,
            bytes: ka.bytes,
            sleep: tokio::time::sleep(ka.interval),
        });
        let body = Body::new(SseBody {
            stream: self.stream,
            keep_alive,
        });
        let mut res = Response::new(body);
        res.headers_mut()
            .insert(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
        res.headers_mut()
            .insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        res.headers_mut().insert(
            HeaderName::from_static("x-accel-buffering"),
            HeaderValue::from_static("no"),
        );
        res
    }
}

pin_project! {
    struct KeepAliveState {
        interval: Duration,
        bytes: Bytes,
        #[pin]
        sleep: Sleep,
    }
}

pin_project! {
    struct SseBody<S> {
        #[pin]
        stream: S,
        #[pin]
        keep_alive: Option<KeepAliveState>,
    }
}

impl<S, E> HttpBody for SseBody<S>
where
    S: Stream<Item = Result<Event, E>>,
    E: Into<BoxError>,
{
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Self::Data>, Self::Error>>> {
        let mut this = self.project();
        match this.stream.as_mut().poll_next(cx) {
            Poll::Ready(Some(Ok(event))) => {
                if let Some(ka) = this.keep_alive.as_mut().as_pin_mut() {
                    let ka = ka.project();
                    let interval = *ka.interval;
                    ka.sleep.reset(Instant::now() + interval);
                }
                return Poll::Ready(Some(Ok(Frame::data(event.finalize()))));
            }
            Poll::Ready(Some(Err(err))) => {
                return Poll::Ready(Some(Err(err.into())));
            }
            Poll::Ready(None) => return Poll::Ready(None),
            Poll::Pending => {}
        }
        if let Some(ka) = this.keep_alive.as_pin_mut() {
            let mut ka = ka.project();
            if ka.sleep.as_mut().poll(cx).is_ready() {
                let interval = *ka.interval;
                let bytes = ka.bytes.clone();
                ka.sleep.reset(Instant::now() + interval);
                return Poll::Ready(Some(Ok(Frame::data(bytes))));
            }
        }
        Poll::Pending
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sse_data_and_comment_split_cr_crlf_lf_preventing_field_injection() {
        let payload = Event::default()
            .data("ok\revent: evil\r\nline3\nline4")
            .finalize();
        assert!(
            !payload.contains(&b'\r'),
            "raw CR must never be emitted: {payload:?}"
        );
        assert_eq!(
            payload.as_ref(),
            b"data: ok\ndata: event: evil\ndata: line3\ndata: line4\n\n"
        );

        let comment = Event::default()
            .comment("a\revent: evil\r\nb\nc")
            .finalize();
        assert!(!comment.contains(&b'\r'));
        assert_eq!(comment.as_ref(), b":a\n:event: evil\n:b\n:c\n\n");
    }
}
