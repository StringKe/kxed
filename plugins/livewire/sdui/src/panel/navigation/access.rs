//! 导航裁剪的异步入口。render 是同步的，因此权限判定必须发生在 mount 或 event 里：
//! 组件先 await 一次 `Navigation::resolve`，把可见树存进自己的状态，render 只读那份结果。

use crate::{ComponentFuture, Viewer};
use std::future::Future;
use std::sync::Arc;

/// 单条导航目标的裁决结果。借用活到 await 结束，实现可以直接查库或调远端 authz。
pub type NavigationAccessFuture<'a> = ComponentFuture<'a, bool>;

/// 逐条判断导航目标对当前 viewer 是否可达。合同保持 dyn 安全，
/// 面板因此能持有 `Arc<dyn NavigationAccess>`，宿主接自己的 authz 服务。
pub trait NavigationAccess: Send + Sync + 'static {
    fn allows<'a>(&'a self, url: &'a str, viewer: &'a Viewer) -> NavigationAccessFuture<'a>;
}

/// 闭包裁决：宿主手里已有的异步判定函数直接接上，不必写 trait impl。
/// 闭包收到的是路径与 viewer 的副本，实现因此可以把它们 move 进 'static future。
pub struct NavigationAccessFn<F> {
    allows: F,
}

impl<F, Fut> NavigationAccessFn<F>
where
    F: Fn(String, Viewer) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = bool> + Send + 'static,
{
    pub fn new(allows: F) -> Self {
        Self { allows }
    }
}

impl<F, Fut> NavigationAccess for NavigationAccessFn<F>
where
    F: Fn(String, Viewer) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = bool> + Send + 'static,
{
    fn allows<'a>(&'a self, url: &'a str, viewer: &'a Viewer) -> NavigationAccessFuture<'a> {
        Box::pin((self.allows)(url.to_string(), viewer.clone()))
    }
}

/// 把异步裁决闭包包成可共享的裁剪器，直接交给 `Navigation::resolve`。
pub fn navigation_access<F, Fut>(allows: F) -> Arc<dyn NavigationAccess>
where
    F: Fn(String, Viewer) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = bool> + Send + 'static,
{
    Arc::new(NavigationAccessFn::new(allows))
}

/// 全部放行。没有 authz 的单机页面用它，`resolve` 因此只有一条代码路径。
pub struct AllowAllNavigation;

impl NavigationAccess for AllowAllNavigation {
    fn allows<'a>(&'a self, _url: &'a str, _viewer: &'a Viewer) -> NavigationAccessFuture<'a> {
        Box::pin(async { true })
    }
}
