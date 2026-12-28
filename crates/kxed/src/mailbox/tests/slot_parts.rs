// slot 是 fabric 内核与 router 之间唯一的一层：它若不转发 parts 方法，router 侧的 parts 测试全过也证明不了真实 wire 路径可达。
use super::super::slot::HandlerSlot;
use bytes::Bytes;
use kxed_runtime::fabric::Reject;
use kxed_runtime::fabric::{
    AskHandlerError, Dest, Envelope, EnvelopeParts, InboundMode, KIND_PLUGIN_SESSION,
    MailboxHandler, ReplyParts,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

type AskFut = Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>>;
type AskPartsFut = Pin<Box<dyn Future<Output = Result<ReplyParts, AskHandlerError>> + Send>>;

#[derive(Default)]
struct Recorder {
    touched: Mutex<Vec<&'static str>>,
}

impl MailboxHandler for Recorder {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, _envelope: Envelope) -> AskFut {
        Box::pin(async { Err(AskHandlerError::from(Bytes::from_static(b"unused"))) })
    }

    fn admit_parts(&self, _mode: InboundMode, _parts: &EnvelopeParts) -> Result<(), Reject> {
        self.touched.lock().unwrap().push("admit_parts");
        Ok(())
    }

    fn admit_envelope_parts(
        &self,
        _mode: InboundMode,
        _parts: &mut EnvelopeParts,
    ) -> Result<(), Reject> {
        self.touched.lock().unwrap().push("admit_envelope_parts");
        Ok(())
    }

    fn route_tell_parts(&self, _parts: EnvelopeParts) -> Result<(), Reject> {
        self.touched.lock().unwrap().push("route_tell_parts");
        Ok(())
    }

    fn on_ask_parts(&self, parts: EnvelopeParts) -> AskPartsFut {
        self.touched.lock().unwrap().push("on_ask_parts");
        let payload = parts.payload.clone();
        Box::pin(async move { ReplyParts::plain(payload) })
    }
}

fn segmented_parts() -> EnvelopeParts {
    EnvelopeParts::segmented(
        Envelope {
            id: 1,
            corr: 0,
            kind: KIND_PLUGIN_SESSION,
            dest: Dest::Local,
            payload: Bytes::from_static(b"body"),
            want_ack: false,
            source: None,
            source_generation: None,
            route_applied: false,
            trace: None,
        },
        Bytes::from_static(b"route-header"),
    )
    .expect("KIND_PLUGIN_SESSION 允许携带 metadata")
}

#[tokio::test]
async fn slot_dispatches_segmented_frames_to_the_installed_handler() {
    let slot = HandlerSlot::new();
    let recorder = Arc::new(Recorder::default());
    slot.install(recorder.clone()).expect("install recorder");
    let parts = segmented_parts();

    slot.admit_parts(InboundMode::LocalTell, &parts)
        .expect("admit_parts 必须穿透 slot");
    let mut commit = parts.clone();
    slot.admit_envelope_parts(InboundMode::LocalTell, &mut commit)
        .expect("admit_envelope_parts 必须穿透 slot");
    slot.route_tell_parts(parts.clone())
        .expect("route_tell_parts 必须穿透 slot");
    let reply = slot
        .on_ask_parts(parts)
        .await
        .expect("on_ask_parts 必须穿透 slot");

    assert_eq!(reply.payload(), &Bytes::from_static(b"body"));
    assert_eq!(
        recorder.touched.lock().unwrap().as_slice(),
        [
            "admit_parts",
            "admit_envelope_parts",
            "route_tell_parts",
            "on_ask_parts",
        ]
    );
}

#[tokio::test]
async fn closed_slot_rejects_parts_frames_with_lifecycle_guards() {
    let slot = HandlerSlot::new();
    slot.install(Arc::new(Recorder::default()))
        .expect("install recorder");
    slot.close();
    let parts = segmented_parts();

    assert_eq!(
        slot.admit_parts(InboundMode::LocalAsk, &parts),
        Err(Reject::Closed)
    );
    let mut commit = parts.clone();
    assert_eq!(
        slot.admit_envelope_parts(InboundMode::LocalAsk, &mut commit),
        Err(Reject::Closed)
    );
    assert_eq!(slot.route_tell_parts(parts), Err(Reject::Closed));
}

#[tokio::test]
async fn slot_without_handler_rejects_parts_admission_until_boot_completes() {
    let slot = HandlerSlot::new();
    let parts = segmented_parts();

    assert_eq!(
        slot.admit_parts(InboundMode::LocalAsk, &parts),
        Err(Reject::Busy)
    );
    assert_eq!(
        slot.on_ask_parts(parts).await,
        Err(AskHandlerError::from(Bytes::from_static(
            b"runtime booting"
        )))
    );
}
