use super::ConnInner;
use crate::{Bytes, ClientFrame, Event, Identity, Reject, RequestContext, Uid};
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

    pub fn state<T>(&self) -> Option<Arc<T>>
    where
        T: Send + Sync + 'static,
    {
        self.inner.request.as_ref()?.state::<T>()
    }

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

    pub fn push<E: Event>(&self, uid: Uid, event: E) -> Result<(), Reject> {
        let runtime = self.inner.runtime.upgrade().ok_or(Reject::Closed)?;
        crate::push_with_runtime(&runtime, &uid, &event)
    }

    pub fn broadcast<E: Event>(&self, topic: &str, event: E) -> Result<(), Reject> {
        let runtime = self.inner.runtime.upgrade().ok_or(Reject::Closed)?;
        crate::broadcast_with_runtime(&runtime, topic, &event)
    }
}
