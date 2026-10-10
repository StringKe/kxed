use crate::authorize_bounded;
use kxed_livecell_sdui::{ComponentFuture, Viewer};
use std::future::Future;

/// 入口、事件和只读查询都重新裁决，导航是否显示不构成授权。实现方把两个方法写成 `async fn`。
pub trait PanelAccess: Send + Sync + 'static {
    fn allows(
        &self,
        panel: &str,
        viewer: &Viewer,
        path: &str,
    ) -> impl Future<Output = Result<bool, String>> + Send;

    /// 同一 viewer 的多条路径一次裁决，结果与 `paths` 顺序一致；实现可在此只校验一次会话，
    /// 避免每个导航条目重复读取同一会话记录；逐路径裁决用 `authorize_bounded` 限制在途数量。
    fn allows_paths(
        &self,
        panel: &str,
        viewer: &Viewer,
        paths: &[String],
    ) -> impl Future<Output = Result<Vec<bool>, String>> + Send {
        authorize_bounded(paths.iter().map(|path| self.allows(panel, viewer, path)))
    }
}

/// Panel 以 `Arc<dyn>` 持有裁决者，而返回 `impl Future` 的 trait 不能做成 trait object，经这一层装箱。
pub(crate) trait ErasedPanelAccess: Send + Sync + 'static {
    fn allows<'a>(
        &'a self,
        panel: &'a str,
        viewer: &'a Viewer,
        path: &'a str,
    ) -> ComponentFuture<'a, Result<bool, String>>;

    fn allows_paths<'a>(
        &'a self,
        panel: &'a str,
        viewer: &'a Viewer,
        paths: &'a [String],
    ) -> ComponentFuture<'a, Result<Vec<bool>, String>>;
}

impl<A: PanelAccess> ErasedPanelAccess for A {
    fn allows<'a>(
        &'a self,
        panel: &'a str,
        viewer: &'a Viewer,
        path: &'a str,
    ) -> ComponentFuture<'a, Result<bool, String>> {
        Box::pin(PanelAccess::allows(self, panel, viewer, path))
    }

    fn allows_paths<'a>(
        &'a self,
        panel: &'a str,
        viewer: &'a Viewer,
        paths: &'a [String],
    ) -> ComponentFuture<'a, Result<Vec<bool>, String>> {
        Box::pin(PanelAccess::allows_paths(self, panel, viewer, paths))
    }
}
