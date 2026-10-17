use crate::account::AccountError;
use crate::{ResourceError, ResourceErrorKind};
use kxed_livecell_sdui::LiveError;

/// 账户操作的失败按页面反应归类，文案取 Fly 内置目录，不把服务内部原因带进通知。
#[test]
fn account_errors_become_builtin_resource_failures() {
    for (error, kind) in [
        (AccountError::InvalidCredentials, ResourceErrorKind::Denied),
        (AccountError::SignedOut, ResourceErrorKind::Denied),
        (AccountError::ChallengeInvalid, ResourceErrorKind::Denied),
        (AccountError::Denied, ResourceErrorKind::Denied),
        (AccountError::CsrfRejected, ResourceErrorKind::Denied),
        (AccountError::NotFound, ResourceErrorKind::NotFound),
        (AccountError::NotMember, ResourceErrorKind::NotFound),
        (AccountError::Conflict, ResourceErrorKind::Conflict),
        (AccountError::UsernameTaken, ResourceErrorKind::Conflict),
        (AccountError::PasswordRejected, ResourceErrorKind::Invalid),
        (AccountError::InvalidName, ResourceErrorKind::Invalid),
        (AccountError::RateLimited, ResourceErrorKind::Failed),
        (AccountError::Unavailable, ResourceErrorKind::Failed),
        (AccountError::Referenced, ResourceErrorKind::Conflict),
        (AccountError::WrongDatabase, ResourceErrorKind::Failed),
    ] {
        let converted = ResourceError::from(error);
        assert_eq!(converted.kind(), kind, "{error:?}");
        assert!(converted.builtin_message().is_some(), "{error:?}");
    }
    for error in [AccountError::NotFound, AccountError::NotMember] {
        let converted = ResourceError::from(error);
        assert_eq!(
            converted.builtin_message().map(|message| message.key()),
            Some(error.message_key())
        );
        assert_eq!(converted.message(), error.to_string());
    }
}

/// 公开类别保留组件文案与字段；依赖故障的原因只进日志，页面显示内置的操作失败。
#[test]
fn live_errors_keep_public_messages_and_hide_private_causes() {
    let invalid = ResourceError::from(LiveError::invalid("Amount is required").on_field("amount"));
    assert_eq!(invalid.kind(), ResourceErrorKind::Invalid);
    assert_eq!(invalid.message(), "Amount is required");
    assert_eq!(invalid.field(), Some("amount"));
    assert_eq!(
        ResourceError::from(LiveError::forbidden("no")).kind(),
        ResourceErrorKind::Denied
    );
    let unavailable = ResourceError::from(LiveError::unavailable("postgres://secret@db"));
    assert_eq!(unavailable.kind(), ResourceErrorKind::Failed);
    assert_eq!(
        unavailable.builtin_message().map(|message| message.key()),
        Some("fly-error-operation-failed")
    );
    assert!(!unavailable.message().contains("secret"));
}
