use crate::{MountReason, Viewer};
use std::future::Future;
use std::pin::Pin;

/// 宿主裁决的返回通道；engine 没有 async_trait 依赖，手写 boxed future 保持 trait 可对象化。
pub type NavigationDecisionFuture<'a> =
    Pin<Box<dyn Future<Output = NavigationDecision> + Send + 'a>>;

/// 客户端可以在 navigate 与 remount 里指定任意目标路径，这些路径不再经过 HTTP router
/// 的授权层，因此 engine 必须把目标路径交回宿主重新裁决。
pub trait NavigationAuthorizer: Send + Sync + 'static {
    fn authorize<'a>(
        &'a self,
        request: NavigationAuthorizeRequest<'a>,
    ) -> NavigationDecisionFuture<'a>;
}

#[derive(Debug)]
#[non_exhaustive]
pub struct NavigationAuthorizeRequest<'a> {
    pub path: &'a str,
    pub query: Option<&'a str>,
    pub viewer: &'a Viewer,
    pub reason: MountReason,
}

impl<'a> NavigationAuthorizeRequest<'a> {
    pub(super) fn new(
        path: &'a str,
        query: Option<&'a str>,
        viewer: &'a Viewer,
        reason: MountReason,
    ) -> Self {
        Self {
            path,
            query,
            viewer,
            reason,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavigationDecision {
    Allow,
    Deny,
    /// 目标页不能沿用当前 viewer（例如属于另一个 guard）：navigate 改为整页加载，
    /// 由 HTTP 首屏按目标路径重新确定 viewer；remount 没有整页加载的出口，按拒绝处理。
    Reload,
    /// 授权后端暂时不可用：不是拒绝，按可重试的 Busy 回复，调用方稍后重试即可。
    Unavailable,
}

impl super::LivecellRuntime {
    /// navigate 与 remount 在解析出目标路径之后、查找 route 与 mount 组件之前调用；
    /// 未注入 authorizer 的进程（单机无 authz）走零构造的放行分支。
    pub(super) async fn authorize_navigation(
        &self,
        path: &str,
        query: Option<&str>,
        viewer: &Viewer,
        reason: MountReason,
    ) -> Result<NavigationDecision, super::RuntimeError> {
        let authorizer = self
            .inner
            .navigation_authorizer
            .lock()
            .expect("Livecell navigation authorizer")
            .clone();
        let Some(authorizer) = authorizer else {
            return Ok(NavigationDecision::Allow);
        };
        let request = NavigationAuthorizeRequest::new(path, query, viewer, reason);
        match authorizer.authorize(request).await {
            NavigationDecision::Deny => Err(super::RuntimeError::Forbidden),
            NavigationDecision::Reload if reason != MountReason::Navigate => {
                Err(super::RuntimeError::Forbidden)
            }
            NavigationDecision::Unavailable => {
                self.inner
                    .counters
                    .navigation_unavailable
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Err(super::RuntimeError::Busy {
                    resource: "navigation authorization",
                })
            }
            decision => Ok(decision),
        }
    }
}
