use super::ConnInner;
use crate::AppCtx;
use bytes::Bytes;
use kxed_core::RequestContext;
use kxed_runtime::event::Event;
use kxed_runtime::fabric::{Reject, Uid};
use kxed_runtime::presence::ClientFrame;
use std::sync::Arc;

/// 一条 TCP 或 WebSocket 连接的写入面与上下文，由 transport 持有；应用经 `Tcp` 与 `Ws` 使用它。
#[derive(Clone)]
pub(crate) struct ConnCtx {
    pub(crate) inner: Arc<ConnInner>,
}

impl ConnCtx {
    pub(crate) fn request_context(&self) -> Option<&RequestContext> {
        self.inner.request.as_ref()
    }

    pub(crate) fn app(&self) -> &AppCtx {
        &self.inner.app
    }

    pub(crate) fn bind(&self, uid: Uid) -> Result<(), Reject> {
        self.inner.bind(uid)
    }

    pub(crate) fn unbind(&self) -> Result<(), Reject> {
        self.inner.unbind()
    }

    pub(crate) fn join(&self, topic: &str) -> Result<(), Reject> {
        self.inner.join(topic)
    }

    pub(crate) fn leave(&self, topic: &str) -> Result<(), Reject> {
        self.inner.leave(topic);
        Ok(())
    }

    pub(crate) fn close(&self) -> Result<(), Reject> {
        self.inner.close()
    }

    pub(crate) fn send<E: Event>(&self, event: E) -> Result<(), Reject> {
        self.inner.send_event(&event)
    }

    pub(crate) fn send_bytes(&self, bytes: Bytes) -> Result<(), Reject> {
        self.inner.send_frame(ClientFrame::Bytes(bytes))
    }
}
