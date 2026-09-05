//! 整棵导航的声明与解析。解析做三件事：按 `parent` 重新嵌套、按 `sort` 稳定排序、
//! 逐条交给 `NavigationAccess` 裁剪，产出的 `ResolvedNavigation` 只剩同步求值的展示闭包。

use super::access::NavigationAccess;
use super::active::normalize_path;
use super::group::NavigationGroup;
use super::item::NavigationItem;
use super::resolved::{ResolvedGroup, ResolvedItem, ResolvedNavigation};
use crate::{ComponentFuture, Viewer};

#[derive(Clone, Default)]
pub struct Navigation {
    groups: Vec<NavigationGroup>,
}

impl Navigation {
    pub const fn new() -> Self {
        Self { groups: Vec::new() }
    }

    pub fn group(mut self, group: NavigationGroup) -> Self {
        self.groups.push(group);
        self
    }

    pub fn groups(mut self, groups: impl IntoIterator<Item = NavigationGroup>) -> Self {
        self.groups.extend(groups);
        self
    }

    /// 直接挂条目：落进末尾的无标题分组，连续调用不会各自新开一个分组。
    pub fn item(mut self, item: NavigationItem) -> Self {
        if !matches!(self.groups.last(), Some(group) if group.label.is_none()) {
            self.groups.push(NavigationGroup::ungrouped());
        }
        if let Some(group) = self.groups.last_mut() {
            group.items.push(item);
        }
        self
    }

    pub fn items(mut self, items: impl IntoIterator<Item = NavigationItem>) -> Self {
        for item in items {
            self = self.item(item);
        }
        self
    }

    pub fn declared_groups(&self) -> &[NavigationGroup] {
        &self.groups
    }

    /// 不做授权裁剪的解析。公开站点与已在别处裁过权的页面用它；
    /// 它是同步的，因此也能直接在 render 之外的任何位置调用。
    pub fn resolve_public(&self, current_path: &str) -> ResolvedNavigation {
        let path = normalize_path(current_path).to_string();
        let mut groups = Vec::new();
        for (index, group) in self.groups.iter().enumerate() {
            let nested = sorted(nest(&group.items));
            push_group(&mut groups, group, index, build_items(&nested, &path));
        }
        self.finish(groups, path)
    }

    /// 按权限裁剪出可见树。`NavigationAccess::allows` 返回 future，而 render 是同步的，
    /// 因此这个方法只能在 mount 或 event 里 await，结果存进组件状态供 render 读取。
    pub async fn resolve(
        &self,
        access: &dyn NavigationAccess,
        viewer: &Viewer,
        current_path: &str,
    ) -> ResolvedNavigation {
        let path = normalize_path(current_path).to_string();
        let mut groups = Vec::new();
        for (index, group) in self.groups.iter().enumerate() {
            let nested = sorted(nest(&group.items));
            let items = authorized_items(&nested, access, viewer, &path).await;
            push_group(&mut groups, group, index, items);
        }
        self.finish(groups, path)
    }

    fn finish(&self, mut groups: Vec<ResolvedGroup>, path: String) -> ResolvedNavigation {
        groups.sort_by_key(|group| self.declared_sort(&group.key));
        ResolvedNavigation {
            groups,
            current_path: path,
        }
    }

    fn declared_sort(&self, key: &str) -> i32 {
        self.groups
            .iter()
            .enumerate()
            .find(|(index, group)| group_key(group, *index) == key)
            .map_or(0, |(_, group)| group.sort)
    }
}

/// 空分组不进结果：一个底下什么都没有的标题只是噪音。
fn push_group(
    groups: &mut Vec<ResolvedGroup>,
    group: &NavigationGroup,
    index: usize,
    items: Vec<ResolvedItem>,
) {
    if items.is_empty() {
        return;
    }
    groups.push(ResolvedGroup {
        key: group_key(group, index),
        label: group.label.clone(),
        icon: group.icon.clone(),
        collapsible: group.collapsible,
        collapsed: group.collapsed,
        visible: group.visible.clone(),
        items,
    });
}

fn group_key(group: &NavigationGroup, index: usize) -> String {
    if group.key.is_empty() {
        format!("group-{index}")
    } else {
        group.key.clone()
    }
}

/// 逐条裁决。父条目被拒时整棵子树一起消失：只留下子项等于把一个进不去的分支
/// 摊在菜单上，用户点开每一条都被拒。
fn authorized_items<'a>(
    items: &'a [NavigationItem],
    access: &'a dyn NavigationAccess,
    viewer: &'a Viewer,
    path: &'a str,
) -> ComponentFuture<'a, Vec<ResolvedItem>> {
    Box::pin(async move {
        let mut resolved = Vec::new();
        for item in items {
            if needs_check(item) && !access.allows(&item.url, viewer).await {
                continue;
            }
            let children = authorized_items(&item.children, access, viewer, path).await;
            resolved.push(resolved_item(item, children, path));
        }
        resolved
    })
}

fn build_items(items: &[NavigationItem], path: &str) -> Vec<ResolvedItem> {
    items
        .iter()
        .map(|item| resolved_item(item, build_items(&item.children, path), path))
        .collect()
}

fn resolved_item(item: &NavigationItem, children: Vec<ResolvedItem>, path: &str) -> ResolvedItem {
    ResolvedItem {
        key: item.key.clone(),
        label: item.label.clone(),
        url: item.url.clone(),
        icon: item.icon.clone(),
        badge: item.badge.clone(),
        visible: item.visible.clone(),
        active: !item.url.is_empty() && item.is_active(path),
        external: item.external,
        new_tab: item.new_tab,
        children,
    }
}

/// 空 url 是纯容器条目，没有可裁决的目标，直接放行。
fn needs_check(item: &NavigationItem) -> bool {
    item.authorized && !item.url.is_empty()
}

/// 按 `parent` 重新嵌套。目标 key 不存在时条目留在顶层，
/// 拼错一个 key 只该丢掉层级，不该让整条菜单从侧栏消失。
fn nest(items: &[NavigationItem]) -> Vec<NavigationItem> {
    let mut roots: Vec<NavigationItem> = Vec::new();
    let mut pending: Vec<NavigationItem> = Vec::new();
    for item in items {
        if item.parent.is_some() {
            pending.push(item.clone());
        } else {
            roots.push(item.clone());
        }
    }
    for item in pending {
        let parent = item.parent.clone().unwrap_or_default();
        if let Err(orphan) = attach(&mut roots, &parent, item) {
            roots.push(*orphan);
        }
    }
    roots
}

/// 挂不上时把条目原样交还给调用方，因此 `Err` 载荷装箱：`NavigationItem` 很大，
/// 直接放进 `Result` 会让每层递归的返回值都按它对齐。
fn attach(
    items: &mut [NavigationItem],
    parent: &str,
    child: NavigationItem,
) -> Result<(), Box<NavigationItem>> {
    if let Some(target) = items.iter_mut().find(|item| item.key == parent) {
        target.children.push(child);
        return Ok(());
    }
    let mut carried = child;
    for item in items.iter_mut() {
        match attach(&mut item.children, parent, carried) {
            Ok(()) => return Ok(()),
            Err(returned) => carried = *returned,
        }
    }
    Err(Box::new(carried))
}

fn sorted(mut items: Vec<NavigationItem>) -> Vec<NavigationItem> {
    items.sort_by_key(|item| item.sort);
    items
        .into_iter()
        .map(|mut item| {
            item.children = sorted(std::mem::take(&mut item.children));
            item
        })
        .collect()
}
