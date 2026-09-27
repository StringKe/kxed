//! 导航裁剪的异步入口。render 是同步的，因此权限判定必须发生在 mount 或 event 里：
//! 组件先 await 一次 `Navigation::resolve`，把可见树存进自己的状态，render 只读那份结果。

use crate::{ComponentFuture, Viewer};
use futures_util::stream::{self, StreamExt, TryStreamExt};
use std::future::Future;
use std::sync::Arc;

/// 单条裁决的在途上限：一棵大菜单不能一次把宿主的 authz 服务打满。
pub const NAVIGATION_CONCURRENCY: usize = 8;

/// 单条导航目标的裁决结果。`Err` 表示裁决本身失败（authz 不可达、会话读取出错），
/// 与明确拒绝的 `Ok(false)` 分开：失败让整次 `resolve` 以错误结束，不能当成拒绝静默隐藏。
pub type NavigationAccessFuture<'a> = ComponentFuture<'a, Result<bool, String>>;

/// 一批导航目标的裁决结果，顺序与输入一致。
pub type NavigationBatchFuture<'a> = ComponentFuture<'a, Result<Vec<bool>, String>>;

/// 条目级异步可见性：授权放行之后再按 viewer 判定是否展示，例如 Resource 的列表权限。
pub type NavigationVisibility =
    Arc<dyn for<'a> Fn(&'a Viewer) -> NavigationAccessFuture<'a> + Send + Sync>;

/// 逐条判断导航目标对当前 viewer 是否可达。合同保持 dyn 安全，
/// 面板因此能持有 `Arc<dyn NavigationAccess>`，宿主接自己的 authz 服务。
pub trait NavigationAccess: Send + Sync + 'static {
    fn allows<'a>(&'a self, url: &'a str, viewer: &'a Viewer) -> NavigationAccessFuture<'a>;

    /// 一次 `resolve` 恰好调用一次，拿到整棵树里全部需要裁决的目标；宿主可以在这里
    /// 只校验一次会话。结果条数必须等于 `urls` 条数，否则 `resolve` 以错误结束。
    fn allows_all<'a>(
        &'a self,
        urls: &'a [String],
        viewer: &'a Viewer,
    ) -> NavigationBatchFuture<'a> {
        let checks: Vec<NavigationAccessFuture<'a>> =
            urls.iter().map(|url| self.allows(url, viewer)).collect();
        Box::pin(
            stream::iter(checks)
                .buffered(NAVIGATION_CONCURRENCY)
                .try_collect::<Vec<bool>>(),
        )
    }
}

/// 闭包裁决：宿主手里已有的异步判定函数直接接上，不必写 trait impl。
/// 闭包收到的是路径与 viewer 的副本，实现因此可以把它们 move 进 'static future。
pub struct NavigationAccessFn<F> {
    allows: F,
}

impl<F, Fut> NavigationAccessFn<F>
where
    F: Fn(String, Viewer) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<bool, String>> + Send + 'static,
{
    pub fn new(allows: F) -> Self {
        Self { allows }
    }
}

impl<F, Fut> NavigationAccess for NavigationAccessFn<F>
where
    F: Fn(String, Viewer) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<bool, String>> + Send + 'static,
{
    fn allows<'a>(&'a self, url: &'a str, viewer: &'a Viewer) -> NavigationAccessFuture<'a> {
        Box::pin((self.allows)(url.to_string(), viewer.clone()))
    }
}

/// 把异步裁决闭包包成可共享的裁剪器，直接交给 `Navigation::resolve`。
pub fn navigation_access<F, Fut>(allows: F) -> Arc<dyn NavigationAccess>
where
    F: Fn(String, Viewer) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<bool, String>> + Send + 'static,
{
    Arc::new(NavigationAccessFn::new(allows))
}

/// 全部放行。没有 authz 的单机页面用它，`resolve` 因此只有一条代码路径。
pub struct AllowAllNavigation;

impl NavigationAccess for AllowAllNavigation {
    fn allows<'a>(&'a self, _url: &'a str, _viewer: &'a Viewer) -> NavigationAccessFuture<'a> {
        Box::pin(async { Ok(true) })
    }
}
