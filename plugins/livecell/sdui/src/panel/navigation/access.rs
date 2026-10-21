//! 导航裁剪的异步入口。render 是同步的，因此权限判定必须发生在 mount 或 event 里：
//! 组件先 await 一次 `Navigation::resolve`，把可见树存进自己的状态，render 只读那份结果。

use crate::{ComponentFuture, Viewer};
use futures_util::stream::{self, StreamExt, TryStreamExt};
use std::future::Future;
use std::sync::Arc;

/// 单条裁决的在途上限：一棵大菜单不能一次把宿主的 authz 服务打满。
pub const NAVIGATION_CONCURRENCY: usize = 8;

/// 条目级异步授权，`NavigationItem::authorize_with` 收的闭包装箱后存在这里。
pub(crate) type NavigationAuthorization =
    Arc<dyn Fn(Viewer) -> ComponentFuture<'static, Result<bool, String>> + Send + Sync>;

/// 逐条判断导航目标对当前 viewer 是否可达，实现方把方法写成 `async fn`，宿主接自己的 authz 服务。
/// `Err` 表示裁决本身失败，与明确拒绝的 `Ok(false)` 分开。
pub trait NavigationAccess: Send + Sync + 'static {
    fn allows(
        &self,
        url: &str,
        viewer: &Viewer,
    ) -> impl Future<Output = Result<bool, String>> + Send;

    /// 一次 `resolve` 恰好调用一次，拿到整棵树里全部需要裁决的目标；宿主可以在这里
    /// 只校验一次会话。结果条数必须等于 `urls` 条数，否则 `resolve` 以错误结束。
    /// 缺省实现不保序地逐条裁决，一条慢裁决只占自己的名额，结果按 `urls` 的顺序返回。
    fn allows_all(
        &self,
        urls: &[String],
        viewer: &Viewer,
    ) -> impl Future<Output = Result<Vec<bool>, String>> + Send {
        async move {
            let checks: Vec<_> = urls
                .iter()
                .enumerate()
                .map(|(index, url)| {
                    let check = self.allows(url, viewer);
                    async move { check.await.map(|allowed| (index, allowed)) }
                })
                .collect();
            let mut decided: Vec<(usize, bool)> = stream::iter(checks)
                .buffer_unordered(NAVIGATION_CONCURRENCY)
                .try_collect()
                .await?;
            decided.sort_unstable_by_key(|(index, _)| *index);
            Ok(decided.into_iter().map(|(_, allowed)| allowed).collect())
        }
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
    fn allows(
        &self,
        url: &str,
        viewer: &Viewer,
    ) -> impl Future<Output = Result<bool, String>> + Send {
        (self.allows)(url.to_string(), viewer.clone())
    }
}

/// 把异步裁决闭包包成裁剪器，直接交给 `Navigation::resolve`。
pub fn navigation_access<F, Fut>(allows: F) -> NavigationAccessFn<F>
where
    F: Fn(String, Viewer) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<bool, String>> + Send + 'static,
{
    NavigationAccessFn::new(allows)
}

/// 全部放行。没有 authz 的单机页面用它，`resolve` 因此只有一条代码路径。
pub struct AllowAllNavigation;

impl NavigationAccess for AllowAllNavigation {
    async fn allows(&self, _url: &str, _viewer: &Viewer) -> Result<bool, String> {
        Ok(true)
    }
}
