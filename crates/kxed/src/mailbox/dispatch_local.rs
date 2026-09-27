use super::dispatch::{local_handler_error, run_local_until, DispatchRoute};
use super::dispatch_wire::{dispatch_reply_bytes, local_request_payload, DispatchReply};
use crate::{AppErr, AskHandlerError, Bytes};
use kxed_core::audit::as_actor;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::future::Future;

/// `#[dispatch]` 选中本机时的执行入口。参数与应答仍经 postcard 往返，信封只判定长度：
/// 帧上限、编码失败、解码失败与操作者作用域都和远端执行相同，省掉的是信封编解码与操作者 wire。
/// 参数在返回 future 之前同步编码，future 不借用 `args`，调用方 future 的 `Send` 不受参数类型影响。
#[doc(hidden)]
pub fn dispatch_local_until<A, T, E, F, Fut>(
    route: DispatchRoute,
    identity: &'static str,
    version: u32,
    args: &A,
    deadline: tokio::time::Instant,
    call: F,
) -> impl Future<Output = std::result::Result<T, E>> + use<A, T, E, F, Fut>
where
    A: Serialize + DeserializeOwned,
    T: Serialize + DeserializeOwned,
    E: Serialize + DeserializeOwned + From<AppErr>,
    F: FnOnce(A) -> Fut,
    Fut: Future<Output = std::result::Result<T, E>>,
{
    let prepared = local_request_payload(identity, version, args);
    async move {
        let (payload, actor) = prepared.map_err(E::from)?;
        let execution = as_actor(actor, async move {
            let decoded = crate::postcard_from::<A>(&payload)
                .ok_or_else(|| AskHandlerError::from(Bytes::from_static(b"decode")))?;
            let reply = match call(decoded).await {
                Ok(value) => DispatchReply::Ok(value),
                Err(error) => DispatchReply::BusinessErr(error),
            };
            dispatch_reply_bytes(identity, &reply)
        });
        let outcome = run_local_until(&route.runtime, identity, execution, deadline).await;
        drop(route);
        let reply = match outcome {
            Ok(Ok(reply)) => reply,
            Ok(Err(error)) => return Err(E::from(local_handler_error(error))),
            Err(error) => return Err(E::from(error.into_app())),
        };
        match crate::postcard_from::<DispatchReply<T, E>>(&reply) {
            Some(DispatchReply::Ok(value)) => Ok(value),
            Some(DispatchReply::BusinessErr(error)) => Err(error),
            None => Err(E::from(AppErr::message("dispatch decode"))),
        }
    }
}
