use super::*;
use std::sync::{Arc, Mutex};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

#[derive(Clone, Default)]
struct Warnings(Arc<Mutex<Vec<String>>>);

impl Visit for Warnings {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let entry = format!("{}={value:?}", field.name());
        self.0.lock().unwrap().push(entry);
    }
}

impl Subscriber for Warnings {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        *metadata.level() == tracing::Level::WARN
    }
    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }
    fn record(&self, _: &Id, _: &Record<'_>) {}
    fn record_follows_from(&self, _: &Id, _: &Id) {}
    fn event(&self, event: &Event<'_>) {
        event.record(&mut self.clone());
    }
    fn enter(&self, _: &Id) {}
    fn exit(&self, _: &Id) {}
}

#[test]
fn only_undelivered_ask_failures_are_reported_as_retryable_addressing() {
    for unknown in [MeshAskError::Timeout, MeshAskError::Interrupted] {
        assert_eq!(
            ForwardFailure::Ask(unknown).runtime_error(),
            RuntimeError::OutcomeUnknown
        );
    }
    for undelivered in [
        MeshAskError::NoRoute,
        MeshAskError::PeerDead,
        MeshAskError::Busy,
        MeshAskError::Closed,
    ] {
        assert_eq!(
            ForwardFailure::Ask(undelivered).runtime_error(),
            RuntimeError::Addressing
        );
    }
}

fn message(kind: &str) -> Vec<u8> {
    format!(r#"{{"session":null,"body":{{"kind":"{kind}","page":"p"}}}}"#).into_bytes()
}

#[test]
fn a_write_that_may_have_executed_answers_409_and_retry_safe_failures_stay_503() {
    let event = message("event");
    let query = message("query");
    for unknown in [MeshAskError::Timeout, MeshAskError::Interrupted] {
        for (op, payload) in [
            (LcOp::Message, event.as_slice()),
            (LcOp::Message, b"not json".as_slice()),
            (LcOp::UploadCommit, b"{}".as_slice()),
        ] {
            let failure = ForwardFailure::Ask(unknown).settle(op, payload);
            assert_eq!(failure.http_status(), 409, "{op:?} {unknown:?}");
            assert_eq!(failure.runtime_error(), RuntimeError::OutcomeUnknown);
            assert_eq!(failure.outcome(), ForwardFailure::Ask(unknown).outcome());
        }
        for (op, payload) in [
            (LcOp::Message, query.as_slice()),
            (LcOp::Render, b"{}".as_slice()),
            (LcOp::UploadAuth, b"{}".as_slice()),
        ] {
            let failure = ForwardFailure::Ask(unknown).settle(op, payload);
            assert_eq!(failure.http_status(), 503, "{op:?} {unknown:?}");
        }
    }
    for undelivered in [
        MeshAskError::NoRoute,
        MeshAskError::PeerDead,
        MeshAskError::Busy,
        MeshAskError::Closed,
    ] {
        let failure = ForwardFailure::Ask(undelivered).settle(LcOp::Message, &event);
        assert_eq!(failure.http_status(), 503, "{undelivered:?}");
        assert_eq!(failure.runtime_error(), RuntimeError::Addressing);
    }
}

#[test]
fn a_reply_pull_failure_after_a_write_is_outcome_unknown() {
    for error in [
        MeshAskError::Timeout,
        MeshAskError::Busy,
        MeshAskError::PeerDead,
    ] {
        let write = ForwardFailure::Ask(error).after_reply(true);
        assert_eq!(write.http_status(), 409, "{error:?}");
        assert_eq!(write.runtime_error(), RuntimeError::OutcomeUnknown);
        assert_eq!(
            ForwardFailure::Ask(error).after_reply(false).http_status(),
            503
        );
    }
}

#[test]
fn an_owner_side_document_failure_logs_its_cause_but_answers_with_the_fixed_text() {
    let warnings = Warnings::default();
    let window = kxed_livecell::WarnWindow::default();
    let body = tracing::subscriber::with_default(warnings.clone(), || {
        kxed_core::testing::pin_callsite_interest();
        error_body_in(
            &window,
            &InboundFailure::Document(DocumentError::InvalidTag("bad tag".to_string())),
        )
    });
    let body = String::from_utf8(body.to_vec()).unwrap();
    assert_eq!(body, r#"{"error":"livecell document render failed"}"#);
    let logged = warnings.0.lock().unwrap().join(" ");
    assert!(logged.contains("bad tag"), "{logged}");
}
