use super::normal::encode_result;
use crate::codec::decode_payload;
use crate::durable::followers::HookInput;
use crate::runtime::Execution;
use crate::{NormalTask, TaskCtx, TaskOutcome};
use bytes::Bytes;
use kxed_core::audit::within_actor;
use std::sync::Arc;

/// 钩子记录载荷里是父记录的业务输入与失败结果；任何一层解不开都按输入不可读处理，交给重试与 `Codec` 收尾。
pub(super) async fn run_failed<T: NormalTask>(
    payload: Bytes,
    context: TaskCtx,
    result_limit: usize,
) -> Execution {
    let Ok(HookInput { task, result }) = decode_payload::<HookInput>(&payload) else {
        return Execution::InputUnreadable;
    };
    let opened = crate::sealed::open::<T>(context.as_ref(), task);
    let Ok(task) = opened.and_then(|task| decode_payload::<T>(&task)) else {
        return Execution::InputUnreadable;
    };
    let failure = match crate::service::decode_typed::<T>(&result).map(Arc::try_unwrap) {
        Ok(Ok(TaskOutcome::Failed(failure))) => failure,
        _ => return Execution::InputUnreadable,
    };
    let actor = context.actor().clone();
    within_actor(actor, async move { task.failed(&context, failure).await }).await;
    encode_result(&(), result_limit, Execution::Success)
}
