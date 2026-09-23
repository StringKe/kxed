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
}
