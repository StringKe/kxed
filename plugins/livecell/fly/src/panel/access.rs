use crate::authorize_bounded;
use kxed_livecell_sdui::{ComponentFuture, Viewer};

pub type PanelFuture<'a, T> = ComponentFuture<'a, Result<T, String>>;

/// 入口、事件和只读查询都重新裁决，导航是否显示不构成授权。
pub trait PanelAccess: Send + Sync + 'static {
    fn allows<'a>(
        &'a self,
        panel: &'a str,
        viewer: &'a Viewer,
        path: &'a str,
    ) -> PanelFuture<'a, bool>;

    /// 同一 viewer 的多条路径一次裁决，结果与 `paths` 顺序一致；实现可在此只校验一次会话，
    /// 避免每个导航条目重复读取同一会话记录；逐路径裁决用 `authorize_bounded` 限制在途数量。
    fn allows_paths<'a>(
        &'a self,
        panel: &'a str,
        viewer: &'a Viewer,
        paths: &'a [String],
    ) -> PanelFuture<'a, Vec<bool>> {
        Box::pin(authorize_bounded(
            paths.iter().map(|path| self.allows(panel, viewer, path)),
        ))
    }
}
