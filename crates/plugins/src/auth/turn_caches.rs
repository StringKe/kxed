//! 单一 `tokio::task_local!` 回合级认证/授权/身份/Viewer 缓存容器。
//! 将四个子缓存合并在同一个 `TurnCaches` 内，避免多层嵌套 `TaskLocalFuture` 消耗调试模式 Tokio 线程栈空间。

use crate::auth::engine::closure_cache::ClosureRequestCache;
use crate::auth::stateful::request_cache::AuthRequestCache;
#[cfg(feature = "identity")]
use crate::identity::turn_cache::IdentityTurnCache;
#[cfg(feature = "livecell")]
use crate::livecell::viewer_identity::ViewerIdentityCache;
use parking_lot::Mutex;
use std::future::Future;
#[cfg(feature = "livecell")]
use std::pin::Pin;
use std::sync::Arc;
#[cfg(feature = "livecell")]
use std::task::{Context, Poll};

#[derive(Clone, Default)]
pub(crate) struct TurnCaches {
    pub(crate) request: Arc<Mutex<AuthRequestCache>>,
    pub(crate) closure: Arc<Mutex<ClosureRequestCache>>,
    #[cfg(feature = "identity")]
    pub(crate) identity: Arc<Mutex<IdentityTurnCache>>,
    #[cfg(feature = "livecell")]
    pub(crate) viewer: Arc<Mutex<ViewerIdentityCache>>,
}

tokio::task_local! {
    static TURN_CACHES: Arc<TurnCaches>;
}

/// 在当前异步任务上开启全新的一体化回合缓存作用域（仅 1 层 `TaskLocalFuture`）。
pub(crate) fn scope<F: Future>(future: F) -> impl Future<Output = F::Output> {
    TURN_CACHES.scope(Arc::new(TurnCaches::default()), future)
}

/// 基于当前外层缓存（若存在）克隆一份容器并仅替换指定子缓存，供单模块作用域测试或独立入口使用。
#[cfg(test)]
pub(crate) fn scope_with<F: Future>(
    mutate: impl FnOnce(&mut TurnCaches),
    future: F,
) -> impl Future<Output = F::Output> {
    let mut next = TURN_CACHES
        .try_with(|current| (**current).clone())
        .unwrap_or_default();
    mutate(&mut next);
    TURN_CACHES.scope(Arc::new(next), future)
}

#[cfg(feature = "livecell")]
pub(crate) fn is_scoped() -> bool {
    TURN_CACHES.try_with(|_| ()).is_ok()
}

pub(crate) fn current_request() -> Option<Arc<Mutex<AuthRequestCache>>> {
    TURN_CACHES
        .try_with(|caches| Arc::clone(&caches.request))
        .ok()
}

pub(crate) fn current_closure() -> Option<Arc<Mutex<ClosureRequestCache>>> {
    TURN_CACHES
        .try_with(|caches| Arc::clone(&caches.closure))
        .ok()
}

#[cfg(feature = "identity")]
pub(crate) fn current_identity() -> Option<Arc<Mutex<IdentityTurnCache>>> {
    TURN_CACHES
        .try_with(|caches| Arc::clone(&caches.identity))
        .ok()
}

#[cfg(feature = "livecell")]
pub(crate) fn current_viewer() -> Option<Arc<Mutex<ViewerIdentityCache>>> {
    TURN_CACHES
        .try_with(|caches| Arc::clone(&caches.viewer))
        .ok()
}

/// 清空当前回合内的全部认证、授权闭包、身份与 viewer 缓存。
pub(crate) fn invalidate_all() {
    let _ = TURN_CACHES.try_with(|caches| {
        caches.request.lock().clear();
        caches.closure.lock().invalidate();
        #[cfg(feature = "identity")]
        caches.identity.lock().invalidate();
        #[cfg(feature = "livecell")]
        caches.viewer.lock().clear();
    });
}

#[cfg(feature = "livecell")]
struct CarryTurnCaches<F> {
    caches: Option<Arc<TurnCaches>>,
    future: Pin<Box<F>>,
}

#[cfg(feature = "livecell")]
impl<F: Future> Future for CarryTurnCaches<F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.as_mut().get_mut();
        let Some(caches) = this.caches.as_ref() else {
            return this.future.as_mut().poll(cx);
        };
        // 同任务原地轮询（如 `PluginDetachable` 在调用方 await 期间）直接透传，零额外栈帧。
        if TURN_CACHES
            .try_with(|current| Arc::ptr_eq(current, caches))
            .unwrap_or(false)
        {
            return this.future.as_mut().poll(cx);
        }
        TURN_CACHES.sync_scope(Arc::clone(caches), || this.future.as_mut().poll(cx))
    }
}

/// 将当前回合的 `TurnCaches` 句柄带入新 spawn 的任务（原地轮询零额外 `TaskLocal` 嵌套，跨任务仅 1 层 `sync_scope`）。
#[cfg(feature = "livecell")]
pub(crate) fn carry<F: Future>(future: F) -> impl Future<Output = F::Output> {
    let caches = TURN_CACHES.try_with(Arc::clone).ok();
    CarryTurnCaches {
        caches,
        future: Box::pin(future),
    }
}
