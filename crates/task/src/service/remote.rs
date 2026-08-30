use super::TaskService;
use crate::adapter::{RemoteExecuteReply, RemoteExecuteRequest};
use crate::runtime::Execution;
use crate::{TaskContext, TaskOrigin, TaskSubmitError};
use bytes::Bytes;

impl TaskService {
    pub async fn accept_remote_execution(&self, wire: Bytes) -> Result<Bytes, TaskSubmitError> {
        let request: RemoteExecuteRequest =
            crate::codec::decode_bounded(&wire).map_err(|_| TaskSubmitError::Serialization)?;
        let runner = self
            .inner
            .registry
            .runner_by_kind(request.kind)
            .ok_or(TaskSubmitError::NoExecutor)?;
        let context = TaskContext::new(
            super::next_id(),
            0,
            crate::TaskMode::Normal,
            TaskOrigin::Instance(crate::InstanceTrigger::Now),
            None,
            std::sync::Arc::new(crate::context::Cancellation::new(None)),
            None,
        );
        let execution = runner
            .execute_normal(request.payload, context, request.result_limit as usize)
            .await;
        let reply = match execution {
            Execution::Success(value) => RemoteExecuteReply::Success(value),
            Execution::Business(value) => RemoteExecuteReply::Business(value),
            Execution::Reduce(value) => RemoteExecuteReply::Reduce(value),
            Execution::ResultTooLarge => RemoteExecuteReply::ResultTooLarge,
            Execution::Codec => RemoteExecuteReply::Codec,
        };
        crate::codec::encode_bounded(&reply, u32::MAX as usize)
            .map_err(|_| TaskSubmitError::Serialization)
    }
}
