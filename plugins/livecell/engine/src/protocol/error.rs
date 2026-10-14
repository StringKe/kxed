use crate::LiveError;
use serde::Serialize;

/// 已被服务端终结的命令错误。传输层仍发送完整 `ServerMessage`，让客户端先同步 revision 和 DOM，再拒绝调用。
#[non_exhaustive]
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct CommandError {
    pub code: String,
    pub message: String,
    pub operation_index: usize,
    pub target: String,
    /// 组件错误挂在的表单字段，浏览器据此把文案显示在字段旁。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    /// `Unavailable`、`Internal` 组件错误与上传、序列化失败的原因可能带连接串或内部路径，只留给宿主写日志，不上 wire。
    #[serde(skip)]
    pub detail: Option<String>,
}

impl CommandError {
    pub(crate) fn component(error: &LiveError, operation_index: usize, target: String) -> Self {
        Self {
            code: error.code().to_string(),
            message: bounded_message(error.message().to_string()),
            operation_index,
            target,
            field: error.field().map(str::to_string),
            detail: (!error.kind().is_public()).then(|| bounded_message(error.detail())),
        }
    }

    pub(crate) fn finalization(
        message: String,
        operation_index: usize,
        prior: Option<Self>,
    ) -> Self {
        Self::finalization_with_detail(message, None, operation_index, prior)
    }

    /// 由 `RuntimeError` 终结命令：携带第三方原始错误串的变体对浏览器只给固定文案。
    pub(crate) fn finalization_error(
        error: &crate::RuntimeError,
        operation_index: usize,
        prior: Option<Self>,
    ) -> Self {
        use crate::{MountError, RuntimeError};
        let public = match error {
            RuntimeError::Component(error)
            | RuntimeError::Navigation(MountError::Component(error))
            | RuntimeError::Upload(error) => error.message().to_string(),
            RuntimeError::Serialization(_) => "livecell internal serialization error".to_string(),
            error => return Self::finalization(error.to_string(), operation_index, prior),
        };
        Self::finalization_with_detail(public, Some(error.to_string()), operation_index, prior)
    }

    fn finalization_with_detail(
        message: String,
        detail: Option<String>,
        operation_index: usize,
        prior: Option<Self>,
    ) -> Self {
        let (message, detail) = match prior {
            Some(prior) => {
                let detail = match (prior.detail, detail) {
                    (None, None) => None,
                    (prior_detail, detail) => Some(format!(
                        "{}; finalization failed: {}",
                        prior_detail.unwrap_or_else(|| prior.message.clone()),
                        detail.unwrap_or_else(|| message.clone())
                    )),
                };
                (
                    format!("{}; finalization failed: {message}", prior.message),
                    detail,
                )
            }
            None => (message, detail),
        };
        Self {
            code: "finalization_error".to_string(),
            message: bounded_message(message),
            operation_index,
            target: "$runtime".to_string(),
            field: None,
            detail: detail.map(bounded_message),
        }
    }

    pub(crate) fn resource_limit(
        resource: &'static str,
        limit: usize,
        operation_index: usize,
    ) -> Self {
        Self {
            code: "resource_limit".to_string(),
            message: format!("Livecell {resource} exceeds {limit}"),
            operation_index,
            target: "$runtime".to_string(),
            field: None,
            detail: None,
        }
    }
}

fn bounded_message(mut message: String) -> String {
    const MAX_BYTES: usize = 1024;
    if message.len() <= MAX_BYTES {
        return message;
    }
    message.truncate(message.floor_char_boundary(MAX_BYTES));
    message
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1024 字节上限落在多字节字符中间时必须回退到字符起点，否则 message 不再是合法 UTF-8。
    #[test]
    fn oversized_messages_truncate_on_a_character_boundary() {
        for filler in [1_022, 1_023] {
            let message = format!("{}好", "x".repeat(filler));
            let error = CommandError::finalization(message, 0, None);
            assert_eq!(error.message.len(), filler);
            assert!(error.message.chars().all(|character| character == 'x'));
        }

        let exact = "y".repeat(1_024);
        let error = CommandError::finalization(exact.clone(), 0, None);
        assert_eq!(error.message, exact);

        let multibyte = "好".repeat(400);
        let error =
            CommandError::component(&LiveError::invalid(multibyte), 0, "$runtime".to_string());
        assert_eq!(error.message.len(), 1_023);
        assert_eq!(error.message.chars().count(), 341);
    }

    const SECRET: &str = "postgres://app:hunter2@db.internal:5432/app refused";

    #[test]
    fn private_component_and_upload_failures_reach_the_wire_as_fixed_text() {
        use crate::{MountError, RuntimeError};
        let errors = [
            CommandError::component(&LiveError::internal(SECRET), 0, "save".to_string()),
            CommandError::component(&LiveError::unavailable(SECRET), 0, "save".to_string()),
            CommandError::finalization_error(
                &RuntimeError::Navigation(MountError::Component(LiveError::internal(SECRET))),
                1,
                None,
            ),
            CommandError::finalization_error(
                &RuntimeError::Navigation(MountError::Component(LiveError::unavailable(SECRET))),
                1,
                None,
            ),
            CommandError::finalization_error(
                &RuntimeError::Upload(LiveError::internal(SECRET)),
                1,
                Some(CommandError::component(
                    &LiveError::internal(SECRET),
                    0,
                    "save".to_string(),
                )),
            ),
            CommandError::finalization_error(&RuntimeError::Serialization(SECRET.into()), 1, None),
        ];
        for error in errors {
            let wire = serde_json::to_string(&error).expect("serialize command error");
            assert!(!wire.contains("hunter2"), "{wire}");
            assert!(!wire.contains("\"field\""), "{wire}");
            assert!(error
                .detail
                .expect("detail kept for logs")
                .contains("hunter2"));
        }
    }

    #[test]
    fn public_component_failures_carry_code_message_and_field() {
        let error = LiveError::invalid("标题不能为空")
            .on_field("title")
            .with_source(SECRET);
        let command = CommandError::component(&error, 2, "save".to_string());
        assert_eq!(command.code, "component_invalid");
        assert_eq!(command.message, "标题不能为空");
        assert_eq!(command.field.as_deref(), Some("title"));
        assert_eq!(command.detail, None);
        let wire = serde_json::to_value(&command).expect("serialize command error");
        assert_eq!(wire["field"], "title");
        assert!(!wire.to_string().contains("hunter2"));
        for (error, code) in [
            (LiveError::forbidden("无权编辑"), "component_forbidden"),
            (LiveError::not_found("记录不存在"), "component_not_found"),
            (LiveError::conflict("记录已被修改"), "component_conflict"),
            (
                LiveError::unconfirmed("结果未确认"),
                "component_unconfirmed",
            ),
        ] {
            let command = CommandError::component(&error, 0, "save".to_string());
            assert_eq!(command.code, code);
            assert_eq!(command.message, error.message());
        }
        let navigation = CommandError::finalization_error(
            &crate::RuntimeError::Navigation(crate::MountError::Component(LiveError::not_found(
                "记录不存在",
            ))),
            1,
            None,
        );
        assert_eq!(navigation.message, "记录不存在");
    }
}
