use serde::Serialize;

/// 已被服务端终结的命令错误。传输层仍发送完整 `ServerMessage`，让客户端先同步 revision 和 DOM，再拒绝调用。
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct CommandError {
    pub code: String,
    pub message: String,
    pub operation_index: usize,
    pub target: String,
}

impl CommandError {
    pub(crate) fn component(message: String, operation_index: usize, target: String) -> Self {
        Self {
            code: "component_error".to_string(),
            message: bounded_message(message),
            operation_index,
            target,
        }
    }

    pub(crate) fn finalization(
        message: String,
        operation_index: usize,
        prior: Option<Self>,
    ) -> Self {
        let message = match prior {
            Some(prior) => format!("{}; finalization failed: {message}", prior.message),
            None => message,
        };
        Self {
            code: "finalization_error".to_string(),
            message: bounded_message(message),
            operation_index,
            target: "$runtime".to_string(),
        }
    }

    pub(crate) fn resource_limit(
        resource: &'static str,
        limit: usize,
        operation_index: usize,
    ) -> Self {
        Self {
            code: "resource_limit".to_string(),
            message: format!("Livewire {resource} exceeds {limit}"),
            operation_index,
            target: "$runtime".to_string(),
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
            let error = CommandError::component(message, 0, "$runtime".to_string());
            assert_eq!(error.message.len(), filler);
            assert!(error.message.chars().all(|character| character == 'x'));
        }

        let exact = "y".repeat(1_024);
        let error = CommandError::component(exact.clone(), 0, "$runtime".to_string());
        assert_eq!(error.message, exact);

        let multibyte = "好".repeat(400);
        let error = CommandError::component(multibyte, 0, "$runtime".to_string());
        assert_eq!(error.message.len(), 1_023);
        assert_eq!(error.message.chars().count(), 341);
    }
}
