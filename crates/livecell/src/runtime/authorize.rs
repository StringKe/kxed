use super::page_cell::PageCell;
use crate::Viewer;
use std::future::Future;
use std::pin::Pin;

/// 客户端可以在 navigate 与 remount 里指定任意目标路径，这些路径不经过 HTTP router 的授权层，因此 engine 必须把目标路径交回宿主重新裁决；
/// 已打开页面上的写入命令同样按页面路径复查，撤销的权限不会在页面关闭前一直有效。实现方把方法写成 `async fn`。
pub trait NavigationAuthorizer: Send + Sync + 'static {
    fn authorize(
        &self,
        request: NavigationAuthorizeRequest<'_>,
    ) -> impl Future<Output = NavigationDecision> + Send;
}

type DecisionFuture<'a> = Pin<Box<dyn Future<Output = NavigationDecision> + Send + 'a>>;

/// 返回 `impl Future` 的 trait 不能做成 trait object，runtime 经这一层装箱持有宿主注入的裁决者。
pub(super) trait ErasedNavigationAuthorizer: Send + Sync + 'static {
    fn authorize<'a>(&'a self, request: NavigationAuthorizeRequest<'a>) -> DecisionFuture<'a>;
}

impl<A: NavigationAuthorizer> ErasedNavigationAuthorizer for A {
    fn authorize<'a>(&'a self, request: NavigationAuthorizeRequest<'a>) -> DecisionFuture<'a> {
        Box::pin(NavigationAuthorizer::authorize(self, request))
    }
}

/// 裁决发生的位置；`Command` 是已打开页面上的 event、query 与上传。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AuthorizeReason {
    Navigate,
    Remount,
    Command,
}

#[derive(Debug)]
#[non_exhaustive]
pub struct NavigationAuthorizeRequest<'a> {
    pub path: &'a str,
    pub query: Option<&'a str>,
    pub viewer: &'a Viewer,
    pub reason: AuthorizeReason,
}

impl<'a> NavigationAuthorizeRequest<'a> {
    pub(super) fn new(
        path: &'a str,
        query: Option<&'a str>,
        viewer: &'a Viewer,
        reason: AuthorizeReason,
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
    /// 目标页不能沿用当前 viewer（例如属于另一个 guard 或要求登录）：navigate 改为整页加载，由 HTTP 首屏按目标路径重新确定 viewer；remount 与命令没有整页加载的出口，按拒绝处理。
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
        reason: AuthorizeReason,
    ) -> Result<NavigationDecision, super::RuntimeError> {
        if !self
            .inner
            .has_navigation_authorizer
            .load(std::sync::atomic::Ordering::Acquire)
        {
            return Ok(NavigationDecision::Allow);
        }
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
        match ErasedNavigationAuthorizer::authorize(&*authorizer, request).await {
            NavigationDecision::Deny => Err(super::RuntimeError::Forbidden),
            NavigationDecision::Reload if reason != AuthorizeReason::Navigate => {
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

    /// 已打开页面上的命令按 mount 时的路径复查；凭据校验之后、排队之前调用。
    pub(super) async fn authorize_page(
        &self,
        page: &PageCell,
        viewer: &Viewer,
    ) -> Result<(), super::RuntimeError> {
        let (path, query) = page.route();
        self.authorize_navigation(path, query, viewer, AuthorizeReason::Command)
            .await
            .map(|_| ())
    }
}
