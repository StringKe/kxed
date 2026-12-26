//! 客户端能力协商的任务级上下文，用于 HTTP 命令与重挂路径向运行时传递 `X-Kxed-Livecell-Caps`。

use std::future::Future;

tokio::task_local! {
    static CLIENT_REGION_PATCH_CAP: bool;
}

/// 在给定客户端 `region-patch` 能力声明下执行一次请求处理。
pub async fn with_region_patch_cap<F: Future>(supported: bool, fut: F) -> F::Output {
    CLIENT_REGION_PATCH_CAP.scope(supported, fut).await
}

/// 读取当前 HTTP 作用域的客户端能力声明；不在 HTTP 能力作用域内（例如 WS 帧循环或直接单测调用）时返回 `None`。
pub fn current_client_region_patch_cap() -> Option<bool> {
    CLIENT_REGION_PATCH_CAP.try_with(|cap| *cap).ok()
}

/// 在调用点立即捕获当前任务的能力声明，并透传给 `tokio::spawn` 派生出的后台任务。
pub fn carry_region_patch_cap<F: Future>(fut: F) -> impl Future<Output = F::Output> {
    let cap = current_client_region_patch_cap();
    async move {
        match cap {
            Some(supported) => with_region_patch_cap(supported, fut).await,
            None => fut.await,
        }
    }
}
