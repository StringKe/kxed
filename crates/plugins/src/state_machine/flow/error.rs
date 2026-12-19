use super::model::RunStatus;
use crate::state_machine::StateMachineError;
use kxed_core::{AppErr, StatusCode};
use thiserror::Error;

/// 分步骤流程的定义、调度与存储错误。
#[non_exhaustive]
#[derive(Debug, Error)]
pub enum FlowError {
    #[error("invalid flow definition: {0}")]
    InvalidDefinition(String),

    #[error("flow run not found: {flow}/{run_id}")]
    NotFound { flow: String, run_id: String },

    /// 已有执行者持有租约，或本次调用在抢占时输给了另一个执行者。
    #[error("flow run is held by another executor: {flow}/{run_id}")]
    Busy { flow: String, run_id: String },

    /// 运行停在失败步骤，需要人工确认后调用 `resume`。
    #[error("flow run is stopped at a failed step and needs resume: {flow}/{run_id}")]
    NeedsResume { flow: String, run_id: String },

    #[error("flow run {flow}/{run_id} is `{status}`, cannot {operation}")]
    InvalidState {
        flow: String,
        run_id: String,
        status: String,
        operation: &'static str,
    },

    /// 当前执行者的租约已被接管，已停止写入。
    #[error("flow run lost its executor lease: {flow}/{run_id}")]
    LeaseLost { flow: String, run_id: String },

    /// 续跑和取消必须带操作人，写入审计历史。
    #[error("flow resume or cancel requires a non-empty actor")]
    ActorRequired,

    #[error("flow step `{step}` is not part of the definition")]
    UnknownStep { step: String },

    #[error(transparent)]
    Machine(Box<StateMachineError>),
}

impl From<StateMachineError> for FlowError {
    fn from(error: StateMachineError) -> Self {
        Self::Machine(Box::new(error))
    }
}

impl FlowError {
    pub(super) fn invalid_state(
        flow: &str,
        run_id: &str,
        status: RunStatus,
        operation: &'static str,
    ) -> Self {
        use crate::state_machine::StateKey;
        Self::InvalidState {
            flow: flow.to_owned(),
            run_id: run_id.to_owned(),
            status: status.as_str().to_owned(),
            operation,
        }
    }
}

impl From<FlowError> for AppErr {
    fn from(error: FlowError) -> Self {
        let error = match error {
            FlowError::Machine(inner) => return (*inner).into(),
            other => other,
        };
        let (status, code) = match &error {
            FlowError::NotFound { .. } => (StatusCode::NOT_FOUND, "flow_not_found"),
            FlowError::Busy { .. } => (StatusCode::CONFLICT, "flow_busy"),
            FlowError::NeedsResume { .. } => (StatusCode::CONFLICT, "flow_needs_resume"),
            FlowError::InvalidState { .. } => (StatusCode::CONFLICT, "flow_invalid_state"),
            FlowError::Machine(_) => (StatusCode::INTERNAL_SERVER_ERROR, "flow_error"),
            FlowError::LeaseLost { .. } => (StatusCode::CONFLICT, "flow_lease_lost"),
            FlowError::ActorRequired => (StatusCode::UNPROCESSABLE_ENTITY, "flow_actor_required"),
            FlowError::InvalidDefinition(_) | FlowError::UnknownStep { .. } => {
                (StatusCode::INTERNAL_SERVER_ERROR, "flow_error")
            }
        };
        AppErr::new(status, code).with_detail("reason", error.to_string())
    }
}
