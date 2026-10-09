use super::TaskRegistrationError;
use crate::{
    TaskMode, TaskSpec, MAX_TASK_INPUT_BYTES, MAX_TASK_RESULT_BYTES, MIN_ENCODED_RESULT_BYTES,
};

pub(super) fn valid_identity(identity: &str) -> bool {
    !identity.is_empty()
        && identity.len() <= 256
        && identity.is_ascii()
        && !identity.bytes().any(|byte| byte.is_ascii_whitespace())
}

pub(super) fn validate_spec<T: TaskSpec>() -> Result<(), TaskRegistrationError> {
    let key = T::KEY;
    if key <= crate::identity::RESERVED_TASK_KEY_MAX {
        return Err(TaskRegistrationError::ReservedKey { key });
    }
    if !valid_identity(T::IDENTITY) || !T::ALIASES.iter().all(|alias| valid_identity(alias)) {
        return Err(TaskRegistrationError::InvalidIdentity { key });
    }
    if T::VERSION == 0 {
        return Err(TaskRegistrationError::InvalidVersion { key });
    }
    // N=1 与 N>1 共用声明上限，输入与完整执行信封必须能够装进同一帧。
    if !(1..=MAX_TASK_INPUT_BYTES).contains(&T::MAX_ENCODED_INPUT_BYTES) {
        return Err(TaskRegistrationError::InvalidInputLimit {
            identity: T::IDENTITY,
            declared: T::MAX_ENCODED_INPUT_BYTES,
            limit: MAX_TASK_INPUT_BYTES,
        });
    }
    // 结果还要再套一层 RemoteExecuteReply：满额声明必须留出信封开销，
    // 否则远端编不出应答，coordinator 只能按「未尝试」处置。
    if !(MIN_ENCODED_RESULT_BYTES..=MAX_TASK_RESULT_BYTES).contains(&T::MAX_ENCODED_RESULT_BYTES) {
        return Err(TaskRegistrationError::InvalidResultLimit {
            identity: T::IDENTITY,
            declared: T::MAX_ENCODED_RESULT_BYTES,
            min: MIN_ENCODED_RESULT_BYTES,
            limit: MAX_TASK_RESULT_BYTES,
        });
    }
    // child 由图生命周期结算并计入图报告，不进死信；图 root 只有一次 attempt。
    if T::DEAD_LETTER && T::MODE != TaskMode::Normal {
        return Err(TaskRegistrationError::DeadLetterNotNormal { key });
    }
    if T::QUEUE != crate::DEFAULT_TASK_QUEUE && T::MODE != TaskMode::Normal {
        return Err(TaskRegistrationError::QueueNotNormal { key });
    }
    Ok(())
}
