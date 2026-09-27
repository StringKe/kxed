use super::Shared;
use crate::ResourceRoutes;
use kxed_livecell_sdui::{
    MountContext, Navigation, NavigationAccess, NavigationAccessFuture, NavigationBatchFuture,
    NavigationItem, ResolvedNavigation, Viewer,
};
use std::sync::{Arc, OnceLock};

pub(super) fn bind(shared: &Shared, context: &MountContext<'_>) -> Navigation {
    shared
        .entries
        .iter()
        .filter_map(|entry| {
            let label = entry.label.as_ref()?;
            let path = ResourceRoutes::new(&entry.path).bind(context)?.index();
            let item = NavigationItem::make(label, path);
            Some(match &entry.visible {
                Some(visible) => item.visible_for(visible.clone()),
                None => item,
            })
        })
        .fold(Navigation::new(), Navigation::item)
}

/// 当前页与各导航条目在一次 `allows_paths` 中裁决，会话只校验一次；当前页被拒时返回 `None`。
/// 裁决与异步可见性的任一失败都让整体失败，这部分合同由 `Navigation::resolve` 承担。
pub(super) async fn authorize(
    shared: &Arc<Shared>,
    navigation: &Navigation,
    viewer: &Viewer,
    current_path: &str,
) -> Result<Option<ResolvedNavigation>, String> {
    let access = PanelNavigation {
        shared: shared.clone(),
        current_path: current_path.to_string(),
        current: OnceLock::new(),
    };
    let resolved = navigation.resolve(&access, viewer, current_path).await?;
    match access.current.get() {
        Some(true) => Ok(Some(resolved)),
        Some(false) => Ok(None),
        None => Err("Panel navigation skipped the current page decision".to_string()),
    }
}

/// 把当前页塞进导航的那一批裁决里，结果单独记下；当前页被拒时导航条目一律按拒绝处理，
/// 异步可见性因此不会为一个进不去的页面再发查询。
struct PanelNavigation {
    shared: Arc<Shared>,
    current_path: String,
    current: OnceLock<bool>,
}

impl NavigationAccess for PanelNavigation {
    fn allows<'a>(&'a self, url: &'a str, viewer: &'a Viewer) -> NavigationAccessFuture<'a> {
        self.shared.access.allows(&self.shared.id, viewer, url)
    }

    fn allows_all<'a>(
        &'a self,
        urls: &'a [String],
        viewer: &'a Viewer,
    ) -> NavigationBatchFuture<'a> {
        Box::pin(async move {
            let paths: Vec<String> = std::iter::once(self.current_path.clone())
                .chain(urls.iter().cloned())
                .collect();
            let grants = self
                .shared
                .access
                .allows_paths(&self.shared.id, viewer, &paths)
                .await?;
            if grants.len() != paths.len() {
                return Err("Panel access returned a mismatched decision count".to_string());
            }
            let _ = self.current.set(grants[0]);
            Ok(if grants[0] {
                grants[1..].to_vec()
            } else {
                vec![false; urls.len()]
            })
        })
    }
}
