use crate::task::TaskFailure;
use crate::task::codec::decode_bounded;
use crate::task::entry::{StoredOutcome, StoredResult};
use crate::task::registry::Registry;

/// 死信展示的文本上限：业务错误可能很长，列表一页最多 256 条。
const MESSAGE_BYTES: usize = 1024;

/// 记录进死信前的最后一次失败。`code` 是业务错误的 `CallFailure::code`，没有业务错误时是 Task 结局的 code。
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct DeadLetterFailure {
    pub code: &'static str,
    pub message: String,
}

/// 成功、取消、超期这类不是失败的结局，以及结果读不出来或类型不在本 binary 时返回 `None`。
pub(in crate::task::service) fn describe(
    registry: &Registry,
    wire: &[u8],
) -> Option<DeadLetterFailure> {
    describe_with(wire, |kind, error| {
        registry.business_failure(kind, error).unzip()
    })
}

/// `business` 按 Task 类型的 `KEY` 与编码后的业务错误给出 code 与文本。
pub(crate) fn describe_with(
    wire: &[u8],
    business: impl Fn(u64, &[u8]) -> (Option<&'static str>, Option<String>),
) -> Option<DeadLetterFailure> {
    let stored = decode_bounded::<StoredResult>(wire).ok()?;
    let business = |bytes: &[u8]| business(stored.kind, bytes);
    let (failure, code): (TaskFailure<String>, Option<&'static str>) = match &stored.outcome {
        StoredOutcome::FailedBusiness(bytes) => {
            let (code, message) = business(bytes);
            (TaskFailure::Business(shown(message)), code)
        }
        StoredOutcome::FailedMap(bytes) => {
            let (code, message) = business(bytes);
            (TaskFailure::Map(shown(message)), code)
        }
        StoredOutcome::FailedReduce(bytes) => {
            let (code, message) = business(bytes);
            (TaskFailure::Reduce(shown(message)), code)
        }
        StoredOutcome::FailedMapNotSealed => (TaskFailure::MapNotSealed, None),
        StoredOutcome::FailedMapperStateTooLarge { limit } => {
            (TaskFailure::MapperStateTooLarge { limit: *limit }, None)
        }
        StoredOutcome::FailedChildren(report) => (TaskFailure::Children { report: *report }, None),
        StoredOutcome::RetryExhausted { attempts, last } => {
            let (code, message) = business(last);
            let failure = TaskFailure::RetryExhausted {
                attempts: *attempts,
                last: shown(message),
            };
            (failure, code)
        }
        StoredOutcome::FailedPanic => (TaskFailure::Panic, None),
        StoredOutcome::FailedCodec => (TaskFailure::Codec, None),
        StoredOutcome::FailedResultTooLarge { limit } => {
            (TaskFailure::ResultTooLarge { limit: *limit }, None)
        }
        StoredOutcome::FailedAttemptTimeout { attempt } => {
            (TaskFailure::AttemptTimeout { attempt: *attempt }, None)
        }
        StoredOutcome::FailedNoExecutor => (TaskFailure::NoExecutor, None),
        StoredOutcome::FailedNotExecuted { attempt } => {
            (TaskFailure::NotExecuted { attempt: *attempt }, None)
        }
        StoredOutcome::FailedIndeterminate { attempt } => {
            (TaskFailure::Indeterminate { attempt: *attempt }, None)
        }
        StoredOutcome::FailedUnreadable => (TaskFailure::Unreadable, None),
        StoredOutcome::Lost => {
            return Some(DeadLetterFailure {
                code: "task_lost",
                message: "Task exceeded its lease takeovers and was settled as lost".to_owned(),
            });
        }
        _ => return None,
    };
    let mut message = failure.to_string();
    message.truncate(message.floor_char_boundary(MESSAGE_BYTES));
    Some(DeadLetterFailure {
        code: code.unwrap_or_else(|| failure.failure_code()),
        message,
    })
}

fn shown(message: Option<String>) -> String {
    message.unwrap_or_else(|| "business error without CallFailure".to_owned())
}
