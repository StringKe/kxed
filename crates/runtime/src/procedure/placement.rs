//! 流水线的第 0 步：按名字查放置表，放置为远程的调用序列化 input 后转发，不在本机执行。
//! 放置表由 `kxed-runtime::procedure` 的 `RpcRouter` 在配置了 `rpc.remote` 时发布；没有发布时全部本机。

use super::{OutputShape, Procedure, WireOutput};
use futures_util::future::BoxFuture;
use kxed_core::{AppCtx, AppErr, StatusCode};
use serde_json::Value;
use std::sync::Arc;

/// 远程执行的实现。`call` 用实现方自己保管的凭据，不采信 `ctx` 里的身份：页面 cookie 里的 subject 不能冒充远程用户。
pub trait RemoteProcedures: Send + Sync + 'static {
    fn is_remote(&self, name: &str) -> bool;

    fn call(&self, name: &str, input: Value) -> BoxFuture<'static, Result<WireOutput, AppErr>>;
}

/// AppState 里的放置表；同一进程至多发布一个。
#[derive(Clone)]
pub struct ProcedurePlacement(pub Arc<dyn RemoteProcedures>);

/// 放置为远程时返回转发出去的结果；`None` 表示在本机执行。
pub(super) fn forwarded(ctx: &AppCtx, name: &'static str) -> Option<Arc<dyn RemoteProcedures>> {
    let placement = ctx.state::<ProcedurePlacement>()?;
    placement
        .0
        .is_remote(name)
        .then(|| Arc::clone(&placement.0))
}

pub(super) async fn call_remote<P: Procedure>(
    remote: &dyn RemoteProcedures,
    input: &P::Input,
) -> Result<P::Output, AppErr> {
    let input = serde_json::to_value(input).map_err(AppErr::internal)?;
    let output = remote.call(P::descriptor().name, input).await?;
    P::Output::from_wire(output)
}

/// 远程与本机的 procedure 声明不一致，通常是两边版本错开。
pub(super) fn shape_mismatch(detail: impl std::fmt::Display) -> AppErr {
    AppErr::new(
        StatusCode::BAD_GATEWAY,
        format!("the remote answer does not match the declared output: {detail}"),
    )
    .with_code("rpc_remote_mismatch")
}
