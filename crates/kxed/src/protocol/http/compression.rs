use crate::runtime::CompressionSettings;
use crate::AxumRouter;

/// 挂在公网 router 上、准入计数之内与 operations 端点之外；未启用时原样返回。
pub(crate) fn layer(router: AxumRouter, settings: Option<&CompressionSettings>) -> AxumRouter {
    let _ = settings;
    router
}
