use super::UserPushError;
use crate::fabric::handle::FabricHandle;
use crate::fabric::types::{
    AckError, AskError, Dest, Envelope, Reject, ReplyParts, TopicId, Uid, TRACE_LEN,
};
use bytes::Bytes;
use std::future::Future;
use std::time::Duration;

/// 带 trace context 的发送入口：与 `FabricHandle` 上同名方法的路由、背压与结局完全一致，只多在 wire 上携带 `TRACE_LEN` 字节，对端从 `Envelope::trace` 原样读出。
#[derive(Clone, Copy)]
pub struct Traced<'a> {
    handle: &'a FabricHandle,
    trace: [u8; TRACE_LEN],
}

impl FabricHandle {
    pub fn traced(&self, trace: [u8; TRACE_LEN]) -> Traced<'_> {
        Traced {
            handle: self,
            trace,
        }
    }

    pub(in crate::fabric::handle) fn new_envelope(
        &self,
        dest: Dest,
        kind: u16,
        corr: u128,
        payload: Bytes,
        trace: Option<[u8; TRACE_LEN]>,
    ) -> Envelope {
        Envelope {
            id: self.next_id(),
            corr,
            kind,
            dest,
            payload,
            want_ack: false,
            trace,
            source: None,
            source_generation: None,
            route_applied: false,
        }
    }
}

impl Traced<'_> {
    fn envelope(&self, dest: Dest, kind: u16, payload: Bytes) -> Envelope {
        self.handle
            .new_envelope(dest, kind, 0, payload, Some(self.trace))
    }

    pub fn tell(&self, dest: Dest, kind: u16, payload: Bytes) -> Result<(), Reject> {
        self.handle.tell_env(self.envelope(dest, kind, payload))
    }

    #[doc(hidden)]
    pub fn tell_tagged(
        &self,
        dest: Dest,
        kind: u16,
        tag: [u8; 16],
        payload: Bytes,
    ) -> Result<(), Reject> {
        self.handle
            .tell_tagged_traced(dest, kind, tag, payload, Some(self.trace))
    }

    #[doc(hidden)]
    pub fn tell_segmented(
        &self,
        dest: Dest,
        kind: u16,
        metadata: Bytes,
        payload: Bytes,
    ) -> Result<(), Reject> {
        self.handle
            .tell_segmented_env(self.envelope(dest, kind, payload), metadata)
    }

    #[doc(hidden)]
    pub fn tell_topic_with(
        &self,
        topic: TopicId,
        kind: u16,
        payload_len: usize,
        build: impl FnOnce() -> Result<Bytes, Reject>,
    ) -> Result<(), Reject> {
        self.handle
            .tell_topic_with_traced(topic, kind, payload_len, build, Some(self.trace))
    }

    pub async fn tell_acked(
        &self,
        dest: Dest,
        kind: u16,
        payload: Bytes,
        deadline: Duration,
    ) -> Result<(), AckError> {
        let envelope = self.envelope(dest, kind, payload);
        self.handle.tell_env_acked(envelope, deadline).await
    }

    pub fn ask(
        &self,
        dest: Dest,
        kind: u16,
        payload: Bytes,
        deadline: Duration,
    ) -> impl Future<Output = Result<Bytes, AskError>> + use<> {
        let (handle, trace) = (self.handle.clone(), self.trace);
        async move {
            handle
                .ask_inner(dest, kind, payload, deadline, Some(trace))
                .await
        }
    }

    #[doc(hidden)]
    pub fn ask_segmented(
        &self,
        dest: Dest,
        kind: u16,
        metadata: Bytes,
        payload: Bytes,
        deadline: Duration,
    ) -> impl Future<Output = Result<ReplyParts, AskError>> + use<> {
        let (handle, trace) = (self.handle.clone(), self.trace);
        async move {
            handle
                .ask_parts_inner(dest, kind, metadata, payload, deadline, Some(trace))
                .await
        }
    }

    pub async fn push_user(
        &self,
        uid: Uid,
        kind: u16,
        tag: [u8; 16],
        payload: Bytes,
    ) -> Result<(), UserPushError> {
        self.handle
            .push_user_traced(uid, kind, tag, payload, Some(self.trace))
            .await
    }
}
