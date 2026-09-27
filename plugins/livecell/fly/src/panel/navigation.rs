use super::{Shared, Visibility};
use crate::ResourceRoutes;
use futures_util::future::try_join_all;
use kxed_livecell_sdui::{MountContext, Navigation, NavigationItem, ResolvedNavigation, Viewer};

pub(super) struct BoundNavigation {
    label: String,
    path: String,
    visible: Option<Visibility>,
}

pub(super) fn bind(shared: &Shared, context: &MountContext<'_>) -> Vec<BoundNavigation> {
    shared
        .entries
        .iter()
        .filter_map(|entry| {
            let label = entry.label.as_ref()?;
            let path = ResourceRoutes::new(&entry.path).bind(context)?.index();
            Some(BoundNavigation {
                label: label.clone(),
                path,
                visible: entry.visible.clone(),
            })
        })
        .collect()
}

/// 当前页与各导航条目在一次 `allows_paths` 中裁决，会话只校验一次；当前页被拒时返回 `None`。
/// 任一裁决失败即整体失败。
pub(super) async fn authorize(
    shared: &Shared,
    entries: &[BoundNavigation],
    viewer: &Viewer,
    current_path: &str,
) -> Result<Option<ResolvedNavigation>, String> {
    let paths: Vec<String> = std::iter::once(current_path.to_string())
        .chain(entries.iter().map(|entry| entry.path.clone()))
        .collect();
    let grants = shared
        .access
        .allows_paths(&shared.id, viewer, &paths)
        .await?;
    if grants.len() != paths.len() {
        return Err("Panel access returned a mismatched decision count".to_string());
    }
    if !grants[0] {
        return Ok(None);
    }
    let shown = try_join_all(
        entries
            .iter()
            .zip(&grants[1..])
            .map(|(entry, granted)| shown(entry, *granted, viewer)),
    )
    .await?;
    let navigation = entries
        .iter()
        .zip(shown)
        .filter(|(_, shown)| *shown)
        .fold(Navigation::new(), |navigation, (entry, _)| {
            navigation.item(NavigationItem::make(&entry.label, &entry.path))
        });
    Ok(Some(navigation.resolve_public(current_path)))
}

async fn shown(entry: &BoundNavigation, granted: bool, viewer: &Viewer) -> Result<bool, String> {
    match &entry.visible {
        Some(visible) if granted => visible(viewer).await,
        _ => Ok(granted),
    }
}
