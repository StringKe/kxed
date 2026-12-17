use super::{routes, Deadlines, Entry, IntoLabel, Label, Panel};
use crate::fly::dashboard::{DashboardContract, DashboardPage, PageSchema};
use crate::sdui::{ComponentBox, RouteSkeleton};
use std::sync::Arc;

impl Panel {
    /// 注册有导航入口的仪表盘页，条目名取 `D::localized_label`、图标取 `D::icon`。
    /// 入口与 `page` 一样经 Panel 权限检查，卡片级的权限由各卡片的 `load` 返回 `Denied` 表达，只让那一块卡片显示无权。一轮取数的期限取 `D::round_timeout()` 与 runtime `command_timeout` 的一半中较小的一个。
    pub fn dashboard<D, F>(mut self, path: impl AsRef<str>, factory: F) -> Self
    where
        D: DashboardContract,
        F: Fn() -> D + Send + Sync + 'static,
    {
        let mut label = Label::new(|page| D::localized_label(page));
        label.icon = D::icon();
        self.last_entry_start = Some(self.shared.entries.len());
        self.shared.entries.push(Entry {
            path: routes::join(&self.base, path.as_ref()),
            label: Some(label),
            factory: Arc::new(move |_, deadlines: &Deadlines| {
                let page = DashboardPage::make(factory()).round_within(deadlines.round);
                Ok(ComponentBox::new(page))
            }),
            visible: None,
            crumb: None,
            group: self.group,
            skeleton: Some(RouteSkeleton::Dashboard),
            cluster: None,
            cluster_root: None,
            has_inner_page: false,
            clear_on_forbidden_event: false,
        });
        self
    }

    /// 注册声明式 `PageSchema` 组合页，直接按栅格拼装 Stat/Chart/TableWidget/Form/Tabs/Alert。
    pub fn page_schema<F>(self, path: impl AsRef<str>, label: impl IntoLabel, build: F) -> Self
    where
        F: Fn() -> PageSchema + Send + Sync + 'static,
    {
        self.page(path, label, build)
            .skeleton(RouteSkeleton::Dashboard)
    }
}
