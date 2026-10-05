use super::ErasedRunner;
use crate::codec::{decode_bounded, encode_bounded};
use crate::runtime::Execution;
use crate::{NormalTask, TaskContext, TaskFuture, TaskMode};
use bytes::Bytes;
use kxed_core::audit::as_actor;
use std::marker::PhantomData;

pub(super) struct NormalRunner<T>(pub PhantomData<T>);

impl<T: NormalTask> ErasedRunner for NormalRunner<T> {
    fn mode(&self) -> TaskMode {
        TaskMode::Normal
    }

    fn identity(&self) -> &'static str {
        T::IDENTITY
    }

    fn version(&self) -> u32 {
        T::VERSION
    }

    fn priority(&self) -> crate::TaskPriority {
        T::PRIORITY
    }

    fn queue(&self) -> Option<&'static str> {
        Some(T::QUEUE)
    }

    /// 解不开的错误交给 `RetryPolicy` 决定，不凭猜测把它标成永久失败。
    fn business_retryable(&self, error: &[u8]) -> bool {
        match decode_bounded::<T::Error>(error) {
            Ok(error) => T::is_retryable(&error),
            Err(_) => true,
        }
    }

    fn execute_normal(
        &self,
        payload: Bytes,
        context: TaskContext,
        result_limit: usize,
    ) -> TaskFuture<'static, Execution> {
        Box::pin(async move {
            let task: T = match decode_bounded(&payload) {
                Ok(task) => task,
                Err(_) => return Execution::Codec,
            };
            let actor = context.actor().clone();
            match as_actor(actor, async move { task.run(context).await }).await {
                Ok(output) => encode_result(&output, result_limit, Execution::Success),
                Err(error) => encode_result(&error, result_limit, Execution::Business),
            }
        })
    }
}

pub(crate) fn encode_result<T: serde::Serialize>(
    value: &T,
    limit: usize,
    success: impl FnOnce(Bytes) -> Execution,
) -> Execution {
    match encode_bounded(value, limit) {
        Ok(bytes) => success(bytes),
        Err(postcard::Error::SerializeBufferFull) => Execution::ResultTooLarge,
        Err(_) => Execution::Codec,
    }
}
