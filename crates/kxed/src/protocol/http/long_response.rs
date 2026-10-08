//! SSE 与流式 gRPC 的 request permit 一直占到流结束，`server.http.max_in_flight` 又是全站共享，
//! 所以它们另按来源取 `server.connections.*` 的名额，单个来源占不满全站的请求容量。

use crate::runtime::{ConnectionAdmission, ConnectionProtocol, ConnectionReject, Runtime};
use crate::AppErr;
use axum::body::{Body, HttpBody};
use axum::extract::{ConnectInfo, Request};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use bytes::Bytes;
use http_body::{Frame, SizeHint};
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

const EVENT_STREAM: &str = "text/event-stream";

pub(super) fn source_of(request: &Request) -> Option<IpAddr> {
    request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map(|ConnectInfo(peer)| peer.ip())
}

/// handler 返回之后才知道响应是不是事件流，准入所需的 runtime 与来源先留在这里。
pub(super) struct EventStreamGate {
    runtime: Arc<Runtime>,
    source: Option<IpAddr>,
}

impl EventStreamGate {
    pub(super) fn new(runtime: Arc<Runtime>, source: Option<IpAddr>) -> Self {
        Self { runtime, source }
    }

    /// 不是事件流时原样返回。名额不足时返回 handler 的响应与拒绝响应，前者由调用方在 handler 作用域内析构。
    pub(super) fn admit(self, response: Response) -> Result<Response, Box<(Response, Response)>> {
        if !is_event_stream(&response) {
            return Ok(response);
        }
        match self
            .runtime
            .try_admit_connection(ConnectionProtocol::Sse, self.source)
        {
            Ok(admission) => Ok(response.map(|inner| {
                Body::new(Held {
                    inner,
                    _admission: admission,
                })
            })),
            Err(reject) => Err(Box::new((response, event_stream_rejection(reject)))),
        }
    }
}

fn is_event_stream(response: &Response) -> bool {
    response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.get(..EVENT_STREAM.len()))
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(EVENT_STREAM))
}

#[cold]
#[inline(never)]
fn event_stream_rejection(reject: ConnectionReject) -> Response {
    let error = match reject {
        ConnectionReject::SourceBusy => AppErr::new(
            StatusCode::TOO_MANY_REQUESTS,
            "long-lived responses from this source exceed server.connections.max_per_source",
        )
        .with_code("source_busy")
        .with_retry_after(Duration::from_secs(1)),
        ConnectionReject::Busy => AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "long-lived response capacity server.connections.max is exhausted",
        )
        .with_code("busy"),
        ConnectionReject::Closed => AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "application is not accepting traffic",
        )
        .with_code("closed"),
    };
    error.into_response()
}

/// 连接名额随响应体一起释放：流正常结束、客户端断开或停机取消都会 drop 它。
struct Held {
    inner: Body,
    _admission: ConnectionAdmission,
}

impl HttpBody for Held {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        Pin::new(&mut self.get_mut().inner).poll_frame(context)
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}
