use crate::nsh::NshHandle;
use kxed_core::http::Router;
use std::sync::Arc;

/// 构建 NSH 服务端更新与吊销列表 HTTP 路由（委托 [`crate::delivery`] 挂载于 `handle.prefix()` 下）。
pub(crate) fn router(handle: Arc<NshHandle>) -> Router {
    crate::delivery::router_with_prefix(handle.delivery().clone(), handle.prefix())
}
