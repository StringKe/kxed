//! `Panel::fly_page` 与 `Panel::fly_page_at` 注册入口：将 [`PageContract`] 接入 Panel 导航、
//! 权限可见性（含 `navigation_timeout`）、`has_inner_page = true`、骨架屏与 procedure 声明校验。

use super::access::record_decision_timeout;
use super::{Entry, Label, Panel, Visibility, routes};
use crate::fly::pages::{FlyPage, PageContract};
use crate::sdui::{ComponentBox, Viewer};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::{Instant, timeout_at};

impl Panel {
    /// 按 [`PageContract::route`] 注册一等公民自定义 Fly 页面，自动同步侧栏导航、图标、骨架屏与权限可见性。
    pub fn fly_page<P, F>(self, factory: F) -> Self
    where
        P: PageContract,
        F: Fn() -> P + Send + Sync + 'static,
    {
        self.fly_page_at(P::route(), factory)
    }

    /// 在显式路由路径下注册 [`PageContract`]（适合同一契约类型挂载到多个路径或带参数路径）。
    pub fn fly_page_at<P, F>(mut self, path: impl AsRef<str>, factory: F) -> Self
    where
        P: PageContract,
        F: Fn() -> P + Send + Sync + 'static,
    {
        let full_path = routes::join(&self.base, path.as_ref());
        let factory = Arc::new(factory);
        let probe = factory();
        let owner = format!("FlyPage {full_path}");
        self.procedures.collect_actions(owner, &probe.actions());
        let label = P::is_in_navigation().then(|| {
            let mut label = Label::new(|page| P::localized_label(page));
            label.icon = P::icon();
            label
        });
        let visible = P::is_in_navigation().then(|| {
            let source = factory.clone();
            let panel = self.shared.id.clone();
            let entry = full_path.clone();
            let visibility: Visibility = Arc::new(move |viewer: Viewer, limit: Duration| {
                let page = source();
                let (panel, entry) = (panel.clone(), entry.clone());
                let deadline = Instant::now() + limit;
                Box::pin(async move {
                    let Ok(decision) = timeout_at(deadline, page.allows(&viewer)).await else {
                        record_decision_timeout(&panel, &entry, limit);
                        return Ok(false);
                    };
                    match decision {
                        Ok(allowed) => Ok(allowed),
                        Err(error) if error.is_retryable() => Err(error.to_string()),
                        Err(_) => Ok(false),
                    }
                })
            });
            visibility
        });
        self.last_entry_start = Some(self.shared.entries.len());
        self.shared.entries.push(Entry {
            path: full_path,
            label,
            factory: Arc::new(move |_, _| Ok(ComponentBox::new(FlyPage::new(factory())))),
            visible,
            crumb: None,
            group: self.group,
            skeleton: P::skeleton(),
            cluster: None,
            cluster_root: None,
            has_inner_page: true,
            clear_on_forbidden_event: false,
            badge: None,
        });
        self
    }
}
