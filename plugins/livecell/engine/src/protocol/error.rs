use serde::Serialize;

/// 已被服务端终结的命令错误。传输层仍发送完整 `ServerMessage`，让客户端先同步 revision 和 DOM，再拒绝调用。
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct CommandError {
    pub code: String,
    pub message: String,
    pub operation_index: usize,
    pub target: String,
    /// 组件、上传 handler 返回的原始错误串可能带连接串或内部路径，只留给宿主写日志，不上 wire。
    #[serde(skip)]
    pub detail: Option<String>,
}

const COMPONENT_FAILED: &str = "livecell component failed";
const DEPENDENCY_UNAVAILABLE: &str = "livecell page dependency unavailable";

impl CommandError {
    pub(crate) fn component(message: String, operation_index: usize, target: String) -> Self {
        Self {
            code: "component_error".to_string(),
            message: COMPONENT_FAILED.to_string(),
            operation_index,
            target,
            detail: Some(bounded_message(message)),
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
            RuntimeError::Component(_) | RuntimeError::Navigation(MountError::Component(_)) => {
                COMPONENT_FAILED.to_string()
            }
            RuntimeError::Navigation(MountError::Unavailable(_)) => {
                DEPENDENCY_UNAVAILABLE.to_string()
            }
            RuntimeError::Upload(_) => "livecell upload handler failed".to_string(),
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
        let error = CommandError::component(multibyte, 0, "$runtime".to_string());
        let detail = error.detail.expect("component detail");
        assert_eq!(detail.len(), 1_023);
        assert_eq!(detail.chars().count(), 341);
    }

    #[test]
    fn component_and_upload_failures_reach_the_wire_as_fixed_text() {
        let secret = "postgres://app:hunter2@db.internal:5432/app refused";
        let errors = [
            CommandError::component(secret.to_string(), 0, "save".to_string()),
            CommandError::finalization_error(
                &crate::RuntimeError::Navigation(crate::MountError::Component(secret.to_string())),
                1,
                None,
            ),
            CommandError::finalization_error(
                &crate::RuntimeError::Upload(secret.to_string()),
                1,
                Some(CommandError::component(
                    secret.to_string(),
                    0,
                    "save".to_string(),
                )),
            ),
        ];
        for error in errors {
            let wire = serde_json::to_string(&error).expect("serialize command error");
            assert!(!wire.contains("hunter2"), "{wire}");
            assert!(error
                .detail
                .expect("detail kept for logs")
                .contains("hunter2"));
        }
    }
}
