use super::TaskRegisterError;
use crate::{
    TaskMode, TaskSpec, MAX_TASK_INPUT_BYTES, MAX_TASK_RESULT_BYTES, MIN_ENCODED_RESULT_BYTES,
};

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 256
        && name.is_ascii()
        && !name.bytes().any(|byte| byte.is_ascii_whitespace())
}

pub(super) fn validate_spec<T: TaskSpec>() -> Result<(), TaskRegisterError> {
    let key = T::KEY;
    if key <= crate::identity::RESERVED_TASK_KEY_MAX {
        return Err(TaskRegisterError::ReservedKey { key });
    }
    if !valid_name(T::NAME) || !T::ALIASES.iter().all(|alias| valid_name(alias)) {
        return Err(TaskRegisterError::InvalidName { key });
    }
    if T::VERSION == 0 {
        return Err(TaskRegisterError::InvalidVersion { key });
    }
    // N=1 与 N>1 共用声明上限，输入与完整执行信封必须能够装进同一帧。
    if !(1..=MAX_TASK_INPUT_BYTES).contains(&T::MAX_ENCODED_INPUT_BYTES) {
        return Err(TaskRegisterError::InvalidInputLimit {
            name: T::NAME,
            declared: T::MAX_ENCODED_INPUT_BYTES,
            limit: MAX_TASK_INPUT_BYTES,
        });
    }
    // 结果还要再套一层 RemoteExecuteReply：满额声明必须留出信封开销，
    // 否则远端编不出应答，coordinator 只能按「未尝试」处置。
    if !(MIN_ENCODED_RESULT_BYTES..=MAX_TASK_RESULT_BYTES).contains(&T::MAX_ENCODED_RESULT_BYTES) {
        return Err(TaskRegisterError::InvalidResultLimit {
            name: T::NAME,
            declared: T::MAX_ENCODED_RESULT_BYTES,
            min: MIN_ENCODED_RESULT_BYTES,
            limit: MAX_TASK_RESULT_BYTES,
        });
    }
    // child 由图生命周期结算并计入图报告，不进死信；图 root 只有一次 attempt。
    if T::DEAD_LETTER && T::MODE != TaskMode::Normal {
        return Err(TaskRegisterError::DeadLetterNotNormal { key });
    }
    if T::QUEUE != crate::DEFAULT_TASK_QUEUE && T::MODE != TaskMode::Normal {
        return Err(TaskRegisterError::QueueNotNormal { key });
    }
    let limited = T::RATE.is_some() || T::GLOBAL_CONCURRENCY.is_some();
    let rate = T::RATE.is_none_or(|rate| rate.is_valid());
    let slots = T::GLOBAL_CONCURRENCY
        .is_none_or(|slots| (1..=crate::MAX_GLOBAL_CONCURRENCY).contains(&slots));
    if !rate || !slots || (limited && T::MODE != TaskMode::Normal) {
        return Err(TaskRegisterError::InvalidLimit { key });
    }
    Ok(())
}
