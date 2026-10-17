use crate::authorize_bounded;
use kxed_livecell_sdui::{ComponentFuture, Viewer, ViewerProfile};
use std::future::Future;

/// 入口、事件和只读查询都重新裁决，导航是否显示不构成授权。实现方把这些方法写成 `async fn`。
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

    /// 显示名、角色与租户名，是 Panel 内 `ViewerProfile` 的唯一来源。Panel 在 mount 授权通过后取一次，交给 `tools`
    /// 与内层组件的 `ctx.viewer_profile()`；取失败时降级为空资料。缺省为空资料。
    fn profile(
        &self,
        _viewer: &Viewer,
    ) -> impl Future<Output = Result<ViewerProfile, String>> + Send {
        std::future::ready(Ok(ViewerProfile::default()))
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

    fn profile<'a>(
        &'a self,
        viewer: &'a Viewer,
    ) -> ComponentFuture<'a, Result<ViewerProfile, String>>;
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

    fn profile<'a>(
        &'a self,
        viewer: &'a Viewer,
    ) -> ComponentFuture<'a, Result<ViewerProfile, String>> {
        Box::pin(PanelAccess::profile(self, viewer))
    }
}
