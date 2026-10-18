use super::{routes, Entry, Label, Panel};
use crate::dashboard::{DashboardContract, DashboardPage};
use kxed_livecell_sdui::{ComponentBox, MountCtx};
use std::sync::Arc;

impl Panel {
    /// 注册有导航入口的仪表盘页，条目名取 `D::label`、图标取 `D::navigation_icon`。入口与 `page` 一样经 Panel 权限检查，
    /// 卡片级的权限由各卡片的 `load` 返回 `Denied` 表达，只让那一块卡片显示无权。
    pub fn dashboard<D, F>(mut self, path: impl AsRef<str>, factory: F) -> Self
    where
        D: DashboardContract,
        F: Fn() -> D + Send + Sync + 'static,
    {
        let label = Label::localized(|ctx: &MountCtx<'_>| D::label(ctx));
        self.shared.entries.push(Entry {
            path: routes::join(&self.base, path.as_ref()),
            label: Some(label.with_icon(D::navigation_icon())),
            factory: Arc::new(move |_| Ok(ComponentBox::new(DashboardPage::make(factory())))),
            visible: None,
            crumb: None,
        });
        self
    }
}
