use crate::fly::account::AccountError;
use crate::fly::{
    ActionTarget, ResourceAccess, ResourceContract, ResourceError, ResourceErrorKind,
};
use crate::sdui::{FieldHookError, LiveError, Schema, Viewer};
use serde_json::{Value, json};

/// 放行了全部操作却只实现读取的 Resource。
struct ReadOnly;

impl ResourceContract for ReadOnly {
    type Record = Value;
    type Id = i64;

    fn label() -> String {
        "Note".to_owned()
    }

    fn form() -> Schema {
        Schema::new()
    }

    async fn access(&self, _: &Viewer, _: Option<&i64>) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::all())
    }

    async fn find(&self, _: &Viewer, id: &i64) -> Result<Value, ResourceError> {
        Ok(json!({ "id": id }))
    }
}

/// 没实现的写操作与动作是「还没有开放」的失败，不显示成无权：开发者不会去查 `access` 与 Policy。
#[tokio::test]
async fn unimplemented_writes_are_not_reported_as_denied() {
    let viewer = Viewer::authenticated("1");
    let target = ActionTarget::Record(1);
    let outcomes = [
        ReadOnly.create(&viewer, &json!({})).await.map(drop),
        ReadOnly.update(&viewer, &1, &json!({})).await,
        ReadOnly.delete(&viewer, &1).await,
        ReadOnly
            .run_action(&viewer, "archive", &target, &json!({}))
            .await,
    ];
    for outcome in outcomes {
        let error = outcome.unwrap_err();
        assert_eq!(error.kind(), ResourceErrorKind::Failed);
        let key = error.builtin_message().map(|message| message.key());
        assert_eq!(key, Some("fly-operation-not-implemented"));
    }
}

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
        (AccountError::LastManager, ResourceErrorKind::Conflict),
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
    for error in [
        AccountError::NotFound,
        AccountError::NotMember,
        AccountError::LastManager,
    ] {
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
    // 字段钩子与按过程名取选项经 `FieldHookError` 中转，种类与脱敏不能丢。
    let through_hook = |error| ResourceError::from(FieldHookError::from(error));
    assert_eq!(
        through_hook(LiveError::forbidden("no")).kind(),
        ResourceErrorKind::Denied
    );
    let internal = through_hook(LiveError::internal("postgres://secret@db"));
    assert_eq!(internal.kind(), ResourceErrorKind::Failed);
    assert!(!internal.message().contains("secret"));
}
