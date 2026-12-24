use super::access::record_decision_timeout;
use super::layout::group_key;
use super::Shared;
use crate::fly::ResourceRoutes;
use crate::sdui::{
    Language, MountCtx, Navigation, NavigationAccess, NavigationGroup, NavigationItem,
    ResolvedNavigation, Viewer,
};
use std::sync::{Arc, OnceLock};
use tokio::time::timeout;

pub(super) fn bind(shared: &Shared, ctx: &MountCtx<'_>) -> Navigation {
    bind_with(shared, &ctx.language(), |name| ctx.param(name))
}

/// 没有 `MountCtx` 的页面（导入页）按路由参数与请求语言绑定同一份导航。
pub(super) fn bind_with<'a>(
    shared: &Shared,
    language: &Language,
    param: impl Fn(&str) -> Option<&'a str>,
) -> Navigation {
    let items = shared.entries.iter().filter_map(|entry| {
        let label = entry.label.as_ref()?;
        let path = ResourceRoutes::new(&entry.path).bind_with(&param)?.index();
        let mut item = NavigationItem::make(label.text(language), path);
        // Cluster 侧栏根入口在命中 Cluster 前缀下任意子路由时保持高亮。
        if let Some(root) = &entry.cluster_root {
            if let Some(bound_root) = ResourceRoutes::new(root).bind_with(&param) {
                let prefix = bound_root.index().trim_end_matches('/').to_owned();
                item = item.active_with(move |current| {
                    let current = current.trim_end_matches('/');
                    current == prefix
                        || current
                            .strip_prefix(&prefix)
                            .is_some_and(|rest| rest.starts_with('/'))
                });
            }
        } else if parents_another(shared, &entry.path) {
            // Panel 首页这类挂在别的导航条目上一级的页面只在自己的地址上激活，否则子页面会同时点亮两条菜单。
            item = item.active_exact();
        }
        if let Some(icon) = &label.icon {
            item = item.icon(icon.clone());
        }
        if let Some(skeleton) = &entry.skeleton {
            item = item.skeleton(skeleton.clone());
        }
        let item = match &entry.visible {
            Some(visible) => {
                let (visible, limit, item_path) = (
                    visible.clone(),
                    shared.deadlines.navigation,
                    entry.path.clone(),
                );
                item.authorize_with(move |viewer| {
                    let visible = visible.clone();
                    let item_path = item_path.clone();
                    async move {
                        visible(viewer, limit)
                            .await
                            .map_err(|err| format!("navigation item `{item_path}`: {err}"))
                    }
                })
            }
            None => item,
        };
        Some((entry.group, item))
    });
    let mut sections: Vec<(Option<usize>, Vec<NavigationItem>)> = Vec::new();
    for (group, item) in items {
        match sections.iter_mut().find(|(owner, _)| *owner == group) {
            Some((_, members)) => members.push(item),
            None => sections.push((group, vec![item])),
        }
    }
    Navigation::new().groups(sections.into_iter().map(|(group, items)| {
        let Some(index) = group else {
            return NavigationGroup::ungrouped().items(items);
        };
        let label = &shared.groups[index];
        let mut declared = NavigationGroup::make(label.text(language)).key(group_key(index));
        if shared.collapsible_groups {
            declared = declared.collapsible();
        }
        if let Some(icon) = &label.icon {
            declared = declared.icon(icon.clone());
        }
        declared.items(items)
    }))
}

fn parents_another(shared: &Shared, path: &str) -> bool {
    let prefix = path.trim_end_matches('/');
    shared.entries.iter().any(|other| {
        other.label.is_some()
            && other
                .path
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.len() > 1 && rest.starts_with('/'))
    })
}

/// 当前页与各导航条目在一次 `allows_paths` 中裁决，会话只校验一次；当前页被拒时返回 `None`。
/// 裁决与异步可见性的任一失败都让整体失败，这部分合同由 `Navigation::resolve` 承担。
pub(super) async fn authorize(
    shared: &Arc<Shared>,
    navigation: &Navigation,
    viewer: &Viewer,
    current_path: &str,
) -> Result<Option<ResolvedNavigation>, String> {
    authorize_for(shared, navigation, viewer, current_path, current_path).await
}

/// 区分准入裁决路径（`access_path`）与侧栏高亮路径（`active_path`）：例如账户中心页按宿主 Panel 根路径做准入裁决，但传空高亮路径以避免误点亮业务 Resource 菜单项。
pub(super) async fn authorize_for(
    shared: &Arc<Shared>,
    navigation: &Navigation,
    viewer: &Viewer,
    access_path: &str,
    active_path: &str,
) -> Result<Option<ResolvedNavigation>, String> {
    let access = PanelNavigation {
        shared: shared.clone(),
        current_path: access_path.to_string(),
        current: OnceLock::new(),
    };
    let resolved = navigation.resolve(&access, viewer, active_path).await?;
    match access.current.get() {
        Some(true) => Ok(Some(resolved)),
        Some(false) => Ok(None),
        None => Err("Panel navigation skipped the current page decision".to_string()),
    }
}

/// 把当前页塞进导航的那一批裁决里，结果单独记下；当前页被拒时导航条目一律按拒绝处理，异步可见性因此不会为一个进不去的页面再发查询。
struct PanelNavigation {
    shared: Arc<Shared>,
    current_path: String,
    current: OnceLock<bool>,
}

impl NavigationAccess for PanelNavigation {
    async fn allows(&self, url: &str, viewer: &Viewer) -> Result<bool, String> {
        self.shared
            .access
            .allows(&self.shared.id, viewer, url)
            .await
    }

    /// 整批以本 Panel 的导航期限为界：到期与裁决失败同样是暂时故障，页面回可重试的 503，不放行也不等到命令期限。
    async fn allows_all(&self, urls: &[String], viewer: &Viewer) -> Result<Vec<bool>, String> {
        let paths: Vec<String> = std::iter::once(self.current_path.clone())
            .chain(urls.iter().cloned())
            .collect();
        let decision = self
            .shared
            .access
            .allows_paths(&self.shared.id, viewer, &paths);
        let limit = self.shared.deadlines.navigation;
        let Ok(grants) = timeout(limit, decision).await else {
            record_decision_timeout(&self.shared.id, &self.current_path, limit);
            return Err("Panel access decision timed out".to_string());
        };
        let grants = grants?;
        if grants.len() != paths.len() {
            return Err("Panel access returned a mismatched decision count".to_string());
        }
        let _ = self.current.set(grants[0]);
        Ok(if grants[0] {
            grants[1..].to_vec()
        } else {
            vec![false; urls.len()]
        })
    }
}
