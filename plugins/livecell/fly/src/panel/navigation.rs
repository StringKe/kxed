use super::{Shared, Visibility};
use crate::ResourceRoutes;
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

pub(super) async fn resolve(
    shared: &Shared,
    entries: &[BoundNavigation],
    viewer: &Viewer,
    current_path: &str,
) -> Result<ResolvedNavigation, String> {
    let mut navigation = Navigation::new();
    for entry in entries {
        if !shared
            .access
            .allows(&shared.id, viewer, &entry.path)
            .await?
        {
            continue;
        }
        if let Some(visible) = &entry.visible {
            if !visible(viewer).await? {
                continue;
            }
        }
        navigation = navigation.item(NavigationItem::make(&entry.label, &entry.path));
    }
    Ok(navigation.resolve_public(current_path))
}
