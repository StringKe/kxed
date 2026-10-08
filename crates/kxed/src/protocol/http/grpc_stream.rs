//! 流式 gRPC（`server.http.grpc.streaming`）：请求体不计总时长与累计字节，只按 5 字节帧头检查单条消息；
//! 停机时连接先发 GOAWAY，drain 切片快到期仍未结束的流以 `grpc-status: 1` 收尾并计数，不算退出错误。

use super::deadline::{BodyFault, BodyFaultCell};
use crate::runtime::{ConnectionAdmission, ConnectionReject};
use axum::body::{Body, HttpBody};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::Response;
use bytes::Bytes;
use http_body::{Frame, SizeHint};
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio_util::sync::{CancellationToken, WaitForCancellationFutureOwned};

pub(crate) const DRAIN_CANCEL_METRIC: &str = "kxed_http_grpc_stream_drain_cancel_total";
const CANCELLED: &str = "1";
const RESOURCE_EXHAUSTED: &str = "8";
const UNAVAILABLE: &str = "14";
const HEADER_LEN: usize = 5;

/// Transport 在 drain 切片快到期时取消；仍在进行的流式 gRPC 以 CANCELLED 结束。
#[derive(Clone, Default)]
pub(crate) struct GrpcDrain(CancellationToken);

impl GrpcDrain {
    pub(crate) fn cancel(&self) {
        self.0.cancel();
    }

    pub(super) fn stream(
        &self,
        fault: Option<Arc<BodyFaultCell>>,
        admission: ConnectionAdmission,
    ) -> GrpcStream {
        GrpcStream {
            cancelled: Box::pin(self.0.clone().cancelled_owned()),
            fault,
            _admission: admission,
        }
    }
}

/// 计数在第一次取消之前就出现在 /metrics。
pub(crate) fn register_metrics() {
    metrics::counter!(DRAIN_CANCEL_METRIC).increment(0);
}

/// 一次流式 gRPC 请求的停机截止、请求体故障与按来源取得的连接名额；名额随响应流一起释放。
pub(super) struct GrpcStream {
    cancelled: Pin<Box<WaitForCancellationFutureOwned>>,
    fault: Option<Arc<BodyFaultCell>>,
    _admission: ConnectionAdmission,
}

impl GrpcStream {
    /// 截止已到时计数一次并返回真；调用方随即结束这次请求。
    pub(super) fn cancelled(&mut self, context: &mut Context<'_>) -> bool {
        if self.cancelled.as_mut().poll(context).is_pending() {
            return false;
        }
        metrics::counter!(DRAIN_CANCEL_METRIC).increment(1);
        true
    }

    fn message_too_large(&self) -> bool {
        self.fault
            .as_ref()
            .is_some_and(|fault| fault.get() == Some(BodyFault::MessageTooLarge))
    }

    pub(super) fn wrap(self, response: Response) -> Response {
        response.map(|body| {
            Body::new(StreamBody {
                inner: body,
                stream: self,
                done: false,
            })
        })
    }
}

/// handler 还没给出响应时的 trailers-only 响应：状态放在响应头里，没有消息体。
pub(super) fn cancelled_response() -> Response {
    status_response(CANCELLED, "server is shutting down")
}

pub(super) fn resource_exhausted_response() -> Response {
    status_response(RESOURCE_EXHAUSTED, MESSAGE_TOO_LARGE)
}

/// 来源超额是这个客户端自己的上限，回 RESOURCE_EXHAUSTED；全局满载与停止接纳回 UNAVAILABLE，客户端可以换实例重试。
pub(super) fn admission_rejected_response(reject: ConnectionReject) -> Response {
    match reject {
        ConnectionReject::SourceBusy => status_response(
            RESOURCE_EXHAUSTED,
            "gRPC streams from this source exceed server.connections.max_per_source",
        ),
        ConnectionReject::Busy => status_response(
            UNAVAILABLE,
            "gRPC stream capacity server.connections.max is exhausted",
        ),
        ConnectionReject::Closed => status_response(UNAVAILABLE, "server is not accepting traffic"),
    }
}

const MESSAGE_TOO_LARGE: &str = "gRPC message exceeds server.http.grpc.max_message_bytes";

fn status_response(code: &'static str, message: &'static str) -> Response {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = StatusCode::OK;
    let headers = response.headers_mut();
    headers.insert(
        axum::http::header::CONTENT_TYPE,
        HeaderValue::from_static("application/grpc"),
    );
    headers.extend(status_trailers(code, message));
    response
}

fn status_trailers(code: &'static str, message: &'static str) -> HeaderMap {
    let mut trailers = HeaderMap::new();
    trailers.insert("grpc-status", HeaderValue::from_static(code));
    trailers.insert("grpc-message", HeaderValue::from_static(message));
    trailers
}

/// 已开始的响应流：到了截止时刻补 CANCELLED trailers；单条请求消息超限时把 handler 的状态改写为 RESOURCE_EXHAUSTED。
struct StreamBody {
    inner: Body,
    stream: GrpcStream,
    done: bool,
}

impl HttpBody for StreamBody {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        let this = self.get_mut();
        if this.done {
            return Poll::Ready(None);
        }
        if this.stream.cancelled(context) {
            this.done = true;
            let trailers = status_trailers(CANCELLED, "server is shutting down");
            return Poll::Ready(Some(Ok(Frame::trailers(trailers))));
        }
        let exhausted = || Frame::trailers(status_trailers(RESOURCE_EXHAUSTED, MESSAGE_TOO_LARGE));
        match Pin::new(&mut this.inner).poll_frame(context) {
            Poll::Ready(Some(Ok(frame)))
                if frame.is_trailers() && this.stream.message_too_large() =>
            {
                this.done = true;
                Poll::Ready(Some(Ok(exhausted())))
            }
            Poll::Ready(None) if this.stream.message_too_large() => {
                this.done = true;
                Poll::Ready(Some(Ok(exhausted())))
            }
            Poll::Ready(None) => {
                this.done = true;
                Poll::Ready(None)
            }
            other => other,
        }
    }

    fn is_end_stream(&self) -> bool {
        self.done
    }

    fn size_hint(&self) -> SizeHint {
        SizeHint::default()
    }
}

/// 请求方向逐条检查 `compressed(1) + length(4, big-endian)` 帧头声明的消息长度；帧头可能跨数据块。
pub(super) struct MessageLimit {
    inner: Body,
    limit: u64,
    header: [u8; HEADER_LEN],
    filled: usize,
    remaining: u64,
    fault: Arc<BodyFaultCell>,
}

impl MessageLimit {
    pub(super) fn new(inner: Body, limit: usize, fault: Arc<BodyFaultCell>) -> Self {
        Self {
            inner,
            limit: limit as u64,
            header: [0; HEADER_LEN],
            filled: 0,
            remaining: 0,
            fault,
        }
    }

    fn admits(&mut self, mut data: &[u8]) -> bool {
        while !data.is_empty() {
            if self.remaining > 0 {
                let take = data
                    .len()
                    .min(usize::try_from(self.remaining).unwrap_or(usize::MAX));
                self.remaining -= take as u64;
                data = &data[take..];
                continue;
            }
            let take = data.len().min(HEADER_LEN - self.filled);
            self.header[self.filled..self.filled + take].copy_from_slice(&data[..take]);
            self.filled += take;
            data = &data[take..];
            if self.filled == HEADER_LEN {
                self.filled = 0;
                let declared = u32::from_be_bytes([
                    self.header[1],
                    self.header[2],
                    self.header[3],
                    self.header[4],
                ]);
                if u64::from(declared) > self.limit {
                    return false;
                }
                self.remaining = u64::from(declared);
            }
        }
        true
    }
}

/// fuzz 入口：用生产状态机按 `chunks` 依次检查，第一次拒绝即停，与 `poll_frame` 的错误时机一致。
#[cfg(feature = "fuzz")]
pub(crate) fn admits_chunks<'a>(limit: usize, chunks: impl IntoIterator<Item = &'a [u8]>) -> bool {
    let mut state = MessageLimit::new(Body::empty(), limit, Arc::default());
    chunks.into_iter().all(|chunk| state.admits(chunk))
}

impl HttpBody for MessageLimit {
    type Data = Bytes;
    type Error = axum::Error;

    fn poll_frame(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, axum::Error>>> {
        let this = self.get_mut();
        let polled = Pin::new(&mut this.inner).poll_frame(context);
        if let Poll::Ready(Some(Ok(frame))) = &polled {
            let admitted = frame.data_ref().is_none_or(|data| this.admits(data));
            if !admitted {
                this.fault.record(BodyFault::MessageTooLarge);
                let error = io::Error::new(io::ErrorKind::InvalidData, MESSAGE_TOO_LARGE);
                return Poll::Ready(Some(Err(axum::Error::new(error))));
            }
        }
        polled
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> SizeHint {
        self.inner.size_hint()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(length: u32) -> Vec<u8> {
        let mut bytes = vec![0];
        bytes.extend_from_slice(&length.to_be_bytes());
        bytes.extend(std::iter::repeat_n(7, length as usize));
        bytes
    }

    #[test]
    fn headers_split_across_chunks_are_checked_per_message() {
        let fault = Arc::new(BodyFaultCell::default());
        let mut limit = MessageLimit::new(Body::empty(), 8, fault);
        let mut stream = frame(8);
        stream.extend(frame(3));
        for chunk in stream.chunks(2) {
            assert!(limit.admits(chunk));
        }
        assert!(limit.admits(&[0, 0, 0]));
        assert!(!limit.admits(&[0, 9]));
    }
}
