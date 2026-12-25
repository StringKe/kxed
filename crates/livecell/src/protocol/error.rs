use crate::{FieldErrors, LiveError};
use serde::Serialize;

/// 已被服务端终结的命令错误。传输层仍发送完整 `ServerMessage`，让客户端先同步 revision 和 DOM，再拒绝调用。
#[non_exhaustive]
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct CommandError {
    pub code: String,
    pub message: String,
    pub operation_index: usize,
    pub target: String,
    /// 组件错误挂在的表单字段与各自的文案，浏览器据此把文案显示在字段旁；至多 64 个字段、每字段 8 条、合计 16KiB，超出部分截掉。
    #[serde(skip_serializing_if = "FieldErrors::is_empty")]
    pub fields: FieldErrors,
    /// `Unavailable`、`Internal` 组件错误与上传、序列化失败的原因可能带连接串或内部路径，只留给宿主写日志，不上 wire。
    #[serde(skip)]
    pub detail: Option<String>,
}

impl CommandError {
    /// 页面推送通道落后：这一页错过了事件，客户端重新拉取整页而不是按 revision 增量重放。
    pub(crate) fn lagged(target: String) -> Self {
        Self {
            code: "topic_lagged".to_string(),
            message: "this page fell behind and its data is stale".to_string(),
            operation_index: 0,
            target,
            fields: FieldErrors::default(),
            detail: None,
        }
    }

    pub(crate) fn component(error: &LiveError, operation_index: usize, target: String) -> Self {
        Self {
            code: error.code().to_string(),
            message: bounded_message(error.message().to_string()),
            operation_index,
            target,
            fields: bounded_fields(error.fields()),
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
            fields: FieldErrors::new(),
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
            fields: FieldErrors::new(),
            detail: None,
        }
    }
}

const MAX_FIELDS: usize = 64;
const MAX_FIELD_MESSAGES: usize = 8;
const MAX_FIELD_BYTES: usize = 16 * 1024;

/// 至多 64 个字段、每字段 8 条、合计 16 KiB；超出的部分按字段名顺序丢弃，第一条文案仍在 `message` 里。
fn bounded_fields(fields: &FieldErrors) -> FieldErrors {
    let mut bounded = FieldErrors::new();
    let mut bytes = 0;
    for (field, messages) in fields.iter().take(MAX_FIELDS) {
        for message in messages.iter().take(MAX_FIELD_MESSAGES) {
            let message = bounded_message(message.clone());
            bytes += field.len() + message.len();
            if bytes > MAX_FIELD_BYTES {
                return bounded;
            }
            bounded.entry(field.clone()).or_default().push(message);
        }
    }
    bounded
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
            assert!(!wire.contains("\"fields\""), "{wire}");
            assert!(
                error
                    .detail
                    .expect("detail kept for logs")
                    .contains("hunter2")
            );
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
        assert_eq!(command.fields["title"], ["标题不能为空"]);
        assert_eq!(command.detail, None);
        let wire = serde_json::to_value(&command).expect("serialize command error");
        assert_eq!(wire["fields"]["title"][0], "标题不能为空");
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

    #[test]
    fn field_errors_on_the_wire_stop_at_64_fields_and_8_messages_each() {
        let mut fields = FieldErrors::new();
        for index in 0..70 {
            fields.insert(
                format!("f{index:02}"),
                (0..10).map(|n| format!("m{n}")).collect(),
            );
        }
        let error = LiveError::invalid("表单有误").with_fields(fields);
        let command = CommandError::component(&error, 0, "save".to_string());
        assert_eq!(command.fields.len(), 64);
        assert!(command.fields.values().all(|messages| messages.len() == 8));
        let mut large = FieldErrors::new();
        for index in 0..64 {
            large.insert(format!("f{index:02}"), vec!["好".repeat(300)]);
        }
        let command = CommandError::component(
            &LiveError::invalid("x").with_fields(large),
            0,
            "save".to_string(),
        );
        let bytes: usize = command
            .fields
            .iter()
            .map(|(field, messages)| field.len() + messages.iter().map(String::len).sum::<usize>())
            .sum();
        assert!(bytes <= 16 * 1024, "{bytes}");
        assert!(command.fields.len() < 64);
    }
}
