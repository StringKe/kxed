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

/// 各条目的裁决彼此独立，并发发起，事件延迟不随条目数线性增长；任一裁决失败即整体失败。
pub(super) async fn resolve(
    shared: &Shared,
    entries: &[BoundNavigation],
    viewer: &Viewer,
    current_path: &str,
) -> Result<ResolvedNavigation, String> {
    let shown = try_join_all(entries.iter().map(|entry| shown(shared, entry, viewer))).await?;
    let navigation = entries
        .iter()
        .zip(shown)
        .filter(|(_, shown)| *shown)
        .fold(Navigation::new(), |navigation, (entry, _)| {
            navigation.item(NavigationItem::make(&entry.label, &entry.path))
        });
    Ok(navigation.resolve_public(current_path))
}

async fn shown(shared: &Shared, entry: &BoundNavigation, viewer: &Viewer) -> Result<bool, String> {
    if !shared
        .access
        .allows(&shared.id, viewer, &entry.path)
        .await?
    {
        return Ok(false);
    }
    match &entry.visible {
        Some(visible) => visible(viewer).await,
        None => Ok(true),
    }
}
