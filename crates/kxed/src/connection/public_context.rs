use super::ConnInner;
use crate::{AppCtx, Bytes, ClientFrame, Event, Identity, Reject, RequestContext, Uid};
use std::sync::Arc;

#[derive(Clone)]
pub struct ConnCtx {
    pub(crate) inner: Arc<ConnInner>,
}

impl ConnCtx {
    pub fn request_context(&self) -> Option<&RequestContext> {
        self.inner.request.as_ref()
    }

    pub fn identity(&self) -> Option<Arc<Identity>> {
        self.inner.request.as_ref()?.identity()
    }

    pub fn identity_for(&self, guard: &str) -> Option<Arc<Identity>> {
        self.inner.request.as_ref()?.identity_for(guard)
    }

    /// 连接所在进程的应用上下文；WebSocket 连接带升级请求的身份，TCP 连接没有 request scope。
    pub fn app(&self) -> &AppCtx {
        &self.inner.app
    }
}

impl AsRef<AppCtx> for ConnCtx {
    fn as_ref(&self) -> &AppCtx {
        &self.inner.app
    }
}

impl ConnCtx {
    pub fn bind(&self, uid: Uid) -> Result<(), Reject> {
        self.inner.bind(uid)
    }

    pub fn unbind(&self) -> Result<(), Reject> {
        self.inner.unbind()
    }

    pub fn join(&self, topic: &str) -> Result<(), Reject> {
        self.inner.join(topic)
    }

    pub fn leave(&self, topic: &str) -> Result<(), Reject> {
        self.inner.leave(topic);
        Ok(())
    }

    pub fn close(&self) -> Result<(), Reject> {
        self.inner.close()
    }

    pub fn send<E: Event>(&self, event: E) -> Result<(), Reject> {
        self.inner.send_event(&event)
    }

    pub fn send_bytes(&self, bytes: Bytes) -> Result<(), Reject> {
        self.inner.send_frame(ClientFrame::Bytes(bytes))
    }

    pub fn send_text(&self, text: impl Into<axum::extract::ws::Utf8Bytes>) -> Result<(), Reject> {
        self.inner.send_text(text.into())
    }

    pub async fn push<E: Event>(&self, uid: Uid, event: E) -> Result<(), kxed_core::PushError> {
        let runtime = self.inner.runtime.upgrade().ok_or(Reject::Closed);
        crate::push_with_runtime(runtime, uid, &event).await
    }

    pub fn broadcast<E: Event>(&self, topic: &str, event: E) -> Result<(), Reject> {
        let runtime = self.inner.runtime.upgrade().ok_or(Reject::Closed)?;
        crate::broadcast_with_runtime(&runtime, topic, &event)
    }
}
