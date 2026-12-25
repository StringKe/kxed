//! 整棵导航的声明与解析。解析做三件事：按 `parent` 重新嵌套、按 `sort` 稳定排序、整批交给 `NavigationAccess` 裁剪，产出的 `ResolvedNavigation` 只剩同步求值的展示闭包。

use super::access::{NAVIGATION_CONCURRENCY, NavigationAccess};
use super::active::normalize_path;
use super::group::NavigationGroup;
use super::item::NavigationItem;
use super::nest::{nest, sorted};
use super::resolved::{ResolvedGroup, ResolvedItem, ResolvedNavigation};
use crate::sdui::Viewer;
use futures_util::stream::{self, StreamExt, TryStreamExt};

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

    /// 不做授权裁剪的解析。公开站点与已在别处裁过权的页面用它；它是同步的，因此也能直接在 render 之外的任何位置调用。
    pub fn resolve_public(&self, current_path: &str) -> ResolvedNavigation {
        let path = normalize_path(current_path).to_string();
        let prepared = prepare_groups(&self.groups, None);
        let groups = build_groups(&prepared, &path);
        ResolvedNavigation {
            groups,
            current_path: path,
        }
    }

    /// 按权限裁剪出可见树，只能在 mount 或 event 里 await，结果存进组件状态供 render 读取。
    /// 整棵树需要裁决的目标交给一次 `allows_all`，放行后再并发求值 `authorize_with`；
    /// 任一裁决或授权求值失败，整次解析以 `Err` 结束，不返回半棵树。
    pub async fn resolve(
        &self,
        access: &impl NavigationAccess,
        viewer: &Viewer,
        current_path: &str,
    ) -> Result<ResolvedNavigation, String> {
        let path = normalize_path(current_path).to_string();
        let prepared = prepare_groups(&self.groups, None);
        let mut flat = Vec::new();
        preorder_groups(&prepared, &mut flat);
        let urls: Vec<String> = flat
            .iter()
            .filter(|item| needs_check(item))
            .map(|item| item.url.clone())
            .collect();
        let grants = access.allows_all(&urls, viewer).await?;
        if grants.len() != urls.len() {
            return Err("Navigation access returned a mismatched decision count".to_string());
        }
        let mut grants = grants.into_iter();
        let granted: Vec<bool> = flat
            .iter()
            .map(|item| !needs_check(item) || grants.next().unwrap_or(false))
            .collect();
        let mut reachable = Vec::with_capacity(flat.len());
        let mut cursor = granted.into_iter();
        reach_groups(&prepared, &mut cursor, &mut reachable);
        let shown = visibility(&flat, reachable, viewer).await?;
        let mut shown = shown.into_iter();
        let groups = shown_groups(&prepared, &mut shown, &path);
        Ok(ResolvedNavigation {
            groups,
            current_path: path,
        })
    }
}

struct PreparedGroup<'a> {
    group: &'a NavigationGroup,
    key: String,
    items: Vec<NavigationItem>,
    groups: Vec<PreparedGroup<'a>>,
}

fn prepare_groups<'a>(
    groups: &'a [NavigationGroup],
    parent_key: Option<&str>,
) -> Vec<PreparedGroup<'a>> {
    let mut prepared: Vec<PreparedGroup<'a>> = groups
        .iter()
        .enumerate()
        .map(|(index, group)| {
            let key = group_key(group, index, parent_key);
            let subgroups = prepare_groups(&group.groups, Some(&key));
            PreparedGroup {
                group,
                key,
                items: sorted(nest(&group.items)),
                groups: subgroups,
            }
        })
        .collect();
    prepared.sort_by_key(|entry| entry.group.sort);
    prepared
}

fn group_key(group: &NavigationGroup, index: usize, parent_key: Option<&str>) -> String {
    if !group.key.is_empty() {
        return group.key.clone();
    }
    match parent_key {
        Some(parent) => format!("{parent}-group-{index}"),
        None => format!("group-{index}"),
    }
}

fn preorder_groups<'a>(groups: &'a [PreparedGroup<'a>], out: &mut Vec<&'a NavigationItem>) {
    for group in groups {
        preorder(&group.items, out);
        preorder_groups(&group.groups, out);
    }
}

fn preorder<'a>(items: &'a [NavigationItem], out: &mut Vec<&'a NavigationItem>) {
    for item in items {
        out.push(item);
        preorder(&item.children, out);
    }
}

fn reach_groups(
    groups: &[PreparedGroup<'_>],
    granted: &mut impl Iterator<Item = bool>,
    out: &mut Vec<bool>,
) {
    for group in groups {
        reach(&group.items, granted, true, out);
        reach_groups(&group.groups, granted, out);
    }
}

/// 父条目被拒时整棵子树一起消失：只留下子项等于把一个进不去的分支摊在菜单上，用户点开每一条都被拒。子项的裁决与父项同批发出，结果按祖先链合取。
fn reach(
    items: &[NavigationItem],
    granted: &mut impl Iterator<Item = bool>,
    parent: bool,
    out: &mut Vec<bool>,
) {
    for item in items {
        let own = granted.next().unwrap_or(false);
        let reachable = parent && own;
        out.push(reachable);
        reach(&item.children, granted, reachable, out);
    }
}

/// 只对可达条目求值 `authorize_with`，被拒子树里的授权回调不会被调用。
/// 回调不保序执行，一条慢回调只占自己的名额，结果按条目序号写回。
async fn visibility(
    flat: &[&NavigationItem],
    reachable: Vec<bool>,
    viewer: &Viewer,
) -> Result<Vec<bool>, String> {
    let mut checks = Vec::new();
    for (index, (item, reachable)) in flat.iter().zip(&reachable).enumerate() {
        if let Some(authorize) = item.authorization.as_ref().filter(|_| *reachable) {
            let check = authorize(viewer.clone());
            checks.push(async move { check.await.map(|shown| (index, shown)) });
        }
    }
    let decided: Vec<(usize, bool)> = stream::iter(checks)
        .buffer_unordered(NAVIGATION_CONCURRENCY)
        .try_collect()
        .await?;
    let mut shown = reachable;
    for (index, visible) in decided {
        shown[index] = visible;
    }
    Ok(shown)
}

fn build_groups(prepared: &[PreparedGroup<'_>], path: &str) -> Vec<ResolvedGroup> {
    let mut groups = Vec::new();
    for entry in prepared {
        let items = build_items(&entry.items, path);
        let subgroups = build_groups(&entry.groups, path);
        push_group(&mut groups, entry, items, subgroups);
    }
    groups
}

fn shown_groups(
    prepared: &[PreparedGroup<'_>],
    shown: &mut impl Iterator<Item = bool>,
    path: &str,
) -> Vec<ResolvedGroup> {
    let mut groups = Vec::new();
    for entry in prepared {
        let items = shown_items(&entry.items, shown, path);
        let subgroups = shown_groups(&entry.groups, shown, path);
        push_group(&mut groups, entry, items, subgroups);
    }
    groups
}

/// 空分组不进结果：一个底下什么都没有的标题只是噪音。
fn push_group(
    groups: &mut Vec<ResolvedGroup>,
    entry: &PreparedGroup<'_>,
    items: Vec<ResolvedItem>,
    subgroups: Vec<ResolvedGroup>,
) {
    if items.is_empty() && subgroups.is_empty() {
        return;
    }
    groups.push(ResolvedGroup {
        key: entry.key.clone(),
        label: entry.group.label.clone(),
        icon: entry.group.icon.clone(),
        collapsible: entry.group.collapsible,
        collapsed: entry.group.collapsed,
        visible: entry.group.visible.clone(),
        items,
        groups: subgroups,
    });
}

/// 按先序游标重建子树；被隐藏的条目连同子树丢弃，但游标仍要走过它的后代以保持对齐。
fn shown_items(
    items: &[NavigationItem],
    shown: &mut impl Iterator<Item = bool>,
    path: &str,
) -> Vec<ResolvedItem> {
    let mut out = Vec::new();
    for item in items {
        let keep = shown.next().unwrap_or(false);
        let children = shown_items(&item.children, shown, path);
        if keep {
            out.push(resolved_item(item, children, path));
        }
    }
    out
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
        skeleton: item.skeleton.clone(),
        children,
    }
}

/// 空 url 是纯容器条目，没有可裁决的目标，直接放行。
fn needs_check(item: &NavigationItem) -> bool {
    item.authorized && !item.url.is_empty()
}
