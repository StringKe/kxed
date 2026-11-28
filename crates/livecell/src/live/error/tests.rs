use super::*;

const SECRET: &str = "postgres://app:hunter2@db.internal:5432/app refused";

#[test]
fn every_kind_has_a_stable_code_and_publicity() {
    let cases = [
        (LiveError::invalid("bad"), "component_invalid", true),
        (LiveError::forbidden("no"), "component_forbidden", true),
        (LiveError::not_found("gone"), "component_not_found", true),
        (LiveError::conflict("stale"), "component_conflict", true),
        (
            LiveError::unconfirmed("maybe"),
            "component_unconfirmed",
            true,
        ),
        (
            LiveError::unavailable(SECRET),
            "component_unavailable",
            false,
        ),
        (LiveError::internal(SECRET), "component_internal", false),
    ];
    for (error, code, public) in cases {
        assert_eq!(error.code(), code);
        assert_eq!(error.kind().is_public(), public, "{code}");
        assert_eq!(error.kind().is_retryable(), code == "component_unavailable");
    }
}

#[test]
fn a_specific_code_replaces_the_kind_code_on_the_wire_only() {
    let error = LiveError::internal(SECRET).with_code("object_store_mirror_failed");
    assert_eq!(error.code(), "object_store_mirror_failed");
    assert_eq!(error.kind(), LiveErrorKind::Internal);
    assert_eq!(error.message(), "livecell component failed");
    assert_ne!(error, LiveError::internal(SECRET));
    let command = crate::protocol::CommandError::component(&error, 0, "save".to_string());
    assert_eq!(command.code, "object_store_mirror_failed");
    assert!(!serde_json::to_string(&command).unwrap().contains("hunter2"));
}

#[test]
fn private_kinds_keep_the_source_out_of_the_public_message() {
    for error in [LiveError::unavailable(SECRET), LiveError::internal(SECRET)] {
        assert!(!error.message().contains("hunter2"), "{}", error.message());
        assert!(error.detail().contains("hunter2"));
        assert!(error.to_string().contains("hunter2"));
        assert!(std::error::Error::source(&error).is_some());
    }
    assert_eq!(
        LiveError::internal(SECRET).message(),
        "livecell component failed"
    );
    assert_eq!(
        LiveError::unavailable(SECRET).message(),
        "livecell page dependency unavailable"
    );
}

#[test]
fn public_kinds_carry_the_component_message_and_field() {
    let error = LiveError::invalid("标题不能为空")
        .on_field("title")
        .with_source(SECRET);
    assert_eq!(error.message(), "标题不能为空");
    assert_eq!(error.fields()["title"], ["标题不能为空"]);
    assert!(!error.message().contains("hunter2"));
    assert_eq!(error, LiveError::invalid("标题不能为空").on_field("title"));
    assert_ne!(error, LiveError::invalid("标题不能为空"));
}

#[test]
fn kinds_round_trip_through_serde() {
    for kind in [
        LiveErrorKind::Invalid,
        LiveErrorKind::Forbidden,
        LiveErrorKind::NotFound,
        LiveErrorKind::Conflict,
        LiveErrorKind::Unconfirmed,
        LiveErrorKind::Unavailable,
        LiveErrorKind::Internal,
    ] {
        let wire = serde_json::to_string(&kind).expect("serialize kind");
        assert_eq!(
            serde_json::from_str::<LiveErrorKind>(&wire).expect("kind"),
            kind
        );
    }
    assert_eq!(
        serde_json::to_string(&LiveErrorKind::NotFound).expect("serialize"),
        "\"not_found\""
    );
}

#[test]
fn result_extension_classifies_foreign_errors() {
    let io: Result<(), std::io::Error> = Err(std::io::Error::other(SECRET));
    let error = io.or_unavailable().expect_err("unavailable");
    assert_eq!(error.kind(), LiveErrorKind::Unavailable);
    let text: Result<(), String> = Err(SECRET.to_string());
    let error = text.or_internal().expect_err("internal");
    assert_eq!(error.kind(), LiveErrorKind::Internal);
    assert!(!error.message().contains("hunter2"));
}

fn component_call(error: crate::RuntimeError) -> LiveResult {
    Err::<(), _>(error)?;
    Ok(())
}

#[test]
fn runtime_errors_turn_into_live_errors_with_question_mark() {
    use crate::{MountError, RuntimeError};
    let cases = [
        (RuntimeError::OutcomeUnknown, LiveErrorKind::Unconfirmed),
        (RuntimeError::Interrupted, LiveErrorKind::Unconfirmed),
        (RuntimeError::Addressing, LiveErrorKind::Unavailable),
        (
            RuntimeError::Busy { resource: "queue" },
            LiveErrorKind::Unavailable,
        ),
        (
            RuntimeError::Navigation(MountError::Draining),
            LiveErrorKind::Unavailable,
        ),
        (RuntimeError::SessionNotFound, LiveErrorKind::Internal),
        (
            RuntimeError::Serialization(SECRET.to_string()),
            LiveErrorKind::Internal,
        ),
    ];
    for (runtime, kind) in cases {
        let error = component_call(runtime).unwrap_err();
        assert_eq!(error.kind(), kind, "{error}");
        assert!(!error.message().contains("hunter2"), "{}", error.message());
    }
    let error =
        component_call(RuntimeError::Component(LiveError::forbidden("无权查看"))).unwrap_err();
    assert_eq!(error, LiveError::forbidden("无权查看"));
}
