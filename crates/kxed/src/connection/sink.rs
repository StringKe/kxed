use super::{ConnInner, ConnectionWire};
use axum::extract::ws::Utf8Bytes;
use bytes::Bytes;
use futures_util::future::BoxFuture;
use kxed_core::{ConnectionSink, RequestContext, WsFrame};
use std::sync::Arc;
use kxed_fabric::{Reject, Uid};
use kxed_presence::ClientFrame;

/// kernel 只认识 `ConnectionSink`：facade 在真实连接上实现它，只依赖 kxed-core 的
/// plugin 因此能在 `Ws` 上完成写入、绑定与关闭，而不必认识 facade 的连接类型。
impl ConnectionSink for ConnInner {
    fn request_context(&self) -> Option<&RequestContext> {
        self.request.as_ref()
    }

    fn send_bytes(&self, bytes: Bytes) -> std::result::Result<(), Reject> {
        ConnInner::send_frame(self, ClientFrame::Bytes(bytes))
    }

    fn send_text(&self, text: Utf8Bytes) -> std::result::Result<(), Reject> {
        ConnInner::send_text(self, text)
    }

    fn send_text_wait(&self, text: Utf8Bytes) -> BoxFuture<'_, std::result::Result<(), Reject>> {
        Box::pin(ConnInner::send_text_wait(self, text))
    }

    fn bind(&self, uid: Uid) -> std::result::Result<(), Reject> {
        ConnInner::bind(self, uid)
    }

    fn unbind(&self) -> std::result::Result<(), Reject> {
        ConnInner::unbind(self)
    }

    fn join(&self, topic: &str) -> std::result::Result<(), Reject> {
        ConnInner::join(self, topic)
    }

    fn join_with(&self, topic: &str, meta: Bytes) -> std::result::Result<(), Reject> {
        ConnInner::join_with(self, topic, meta)
    }

    fn leave(&self, topic: &str) -> std::result::Result<(), Reject> {
        ConnInner::leave(self, topic);
        Ok(())
    }

    fn close(&self) -> std::result::Result<(), Reject> {
        ConnInner::close(self)
    }

    /// 只有 WebSocket 连接的 topic 帧有 JSON 信封可交给回调。
    fn set_outbound_filter(
        &self,
        filter: Arc<dyn Fn(&str, WsFrame) -> Option<WsFrame> + Send + Sync>,
    ) -> std::result::Result<(), Reject> {
        if !matches!(self.wire, ConnectionWire::WebSocket) {
            return Err(Reject::NoRoute);
        }
        self.filter.install(filter);
        Ok(())
    }

    fn terminate(&self) {
        ConnInner::terminate(self);
    }

    fn is_terminated(&self) -> bool {
        self.termination.is_requested()
    }
}
