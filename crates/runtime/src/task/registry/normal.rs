use super::ErasedRunner;
use crate::task::codec::{PayloadError, decode_payload, encode_payload};
use crate::task::runtime::Execution;
use crate::task::{NormalTask, TaskCtx, TaskFuture, TaskMode, TaskOrigin, TaskSpec};
use bytes::Bytes;
use kxed_core::FailureClass;
use kxed_core::audit::within_actor;
use std::marker::PhantomData;

pub(super) struct NormalRunner<T>(pub PhantomData<T>);

/// 三种 Task 共用的 `ErasedRunner::business_failure`。
pub(super) fn classified<T: TaskSpec>(error: &[u8]) -> Option<(&'static str, String)> {
    let error = decode_payload::<T::Error>(error).ok()?;
    T::call_failure(&error).map(|failure| (failure.code(), failure.to_string()))
}

impl<T: NormalTask> ErasedRunner for NormalRunner<T> {
    fn mode(&self) -> TaskMode {
        TaskMode::Normal
    }

    fn name(&self) -> &'static str {
        T::NAME
    }

    fn version(&self) -> u32 {
        T::VERSION
    }

    fn priority(&self) -> crate::task::TaskPriority {
        T::PRIORITY
    }

    fn queue(&self) -> Option<&'static str> {
        Some(T::QUEUE)
    }

    fn max_input_bytes(&self) -> usize {
        T::MAX_ENCODED_INPUT_BYTES
    }

    fn sealer(&self) -> crate::task::sealed::Sealer {
        crate::task::sealed::Sealer::of::<T>()
    }

    fn app_middleware(&self) -> bool {
        T::APP_MIDDLEWARE
    }

    fn slow_threshold(&self) -> Option<std::time::Duration> {
        T::SLOW_THRESHOLD
    }

    /// 解不开的业务错误不能凭猜测判成已定，按结果未知交给 `RetryPolicy` 的档位决定。
    fn business_class(&self, error: &[u8]) -> FailureClass {
        decode_payload::<T::Error>(error).map_or(FailureClass::Indeterminate, |error| {
            <T as TaskSpec>::failure_class(&error)
        })
    }

    fn business_failure(&self, error: &[u8]) -> Option<(&'static str, String)> {
        classified::<T>(error)
    }

    fn execute_normal(
        &self,
        payload: Bytes,
        context: TaskCtx,
        result_limit: usize,
    ) -> TaskFuture<'static, Execution> {
        Box::pin(async move {
            if matches!(context.origin(), TaskOrigin::Failed(_)) {
                return super::hook::run_failed::<T>(payload, context, result_limit).await;
            }
            let opened = crate::task::sealed::open::<T>(context.as_ref(), payload);
            let Ok(task) = opened.and_then(|payload| decode_payload::<T>(&payload)) else {
                return Execution::InputUnreadable;
            };
            let actor = context.actor().clone();
            match within_actor(actor, async move { task.run(&context).await }).await {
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
    match encode_payload(value, limit) {
        Ok(bytes) => success(bytes),
        Err(PayloadError::TooLarge) => Execution::ResultTooLarge,
        Err(PayloadError::Invalid) => Execution::Codec,
    }
}
