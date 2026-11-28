//! 整棵导航的声明与解析。解析做三件事：按 `parent` 重新嵌套、按 `sort` 稳定排序、整批交给 `NavigationAccess` 裁剪，产出的 `ResolvedNavigation` 只剩同步求值的展示闭包。

use super::access::{NavigationAccess, NAVIGATION_CONCURRENCY};
use super::active::normalize_path;
use super::group::NavigationGroup;
use super::item::NavigationItem;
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
        let mut groups = Vec::new();
        for (index, group) in self.groups.iter().enumerate() {
            let nested = sorted(nest(&group.items));
            push_group(&mut groups, group, index, build_items(&nested, &path));
        }
        self.finish(groups, path)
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
        let nested: Vec<Vec<NavigationItem>> = self
            .groups
            .iter()
            .map(|group| sorted(nest(&group.items)))
            .collect();
        let mut flat = Vec::new();
        for items in &nested {
            preorder(items, &mut flat);
        }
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
        for items in &nested {
            reach(items, &mut cursor, true, &mut reachable);
        }
        let shown = visibility(&flat, reachable, viewer).await?;
        let mut shown = shown.into_iter();
        let mut groups = Vec::new();
        for ((index, group), items) in self.groups.iter().enumerate().zip(&nested) {
            push_group(
                &mut groups,
                group,
                index,
                shown_items(items, &mut shown, &path),
            );
        }
        Ok(self.finish(groups, path))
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

fn preorder<'a>(items: &'a [NavigationItem], out: &mut Vec<&'a NavigationItem>) {
    for item in items {
        out.push(item);
        preorder(&item.children, out);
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
        skeleton: item.skeleton,
        children,
    }
}

/// 空 url 是纯容器条目，没有可裁决的目标，直接放行。
fn needs_check(item: &NavigationItem) -> bool {
    item.authorized && !item.url.is_empty()
}

/// 按 `parent` 重新嵌套，与声明顺序无关：先为每条算出父条目，再从根往下挂。
/// 目标 key 不存在或父子成环时条目留在顶层，拼错一个 key 只该丢掉层级，不该让整条菜单从侧栏消失。
fn nest(items: &[NavigationItem]) -> Vec<NavigationItem> {
    let parents = parent_indexes(items);
    (0..items.len())
        .filter(|index| parents[*index].is_none())
        .map(|index| build(index, items, &parents))
        .collect()
}

/// 每条声明挂在哪条声明的子树下。父 key 落在自己子树里或沿父链绕回自己都算成环。
fn parent_indexes(items: &[NavigationItem]) -> Vec<Option<usize>> {
    let declared: Vec<Option<usize>> = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let key = item.parent.as_deref()?;
            items
                .iter()
                .position(|owner| contains_key(owner, key))
                .filter(|owner| *owner != index)
        })
        .collect();
    (0..items.len())
        .map(|start| {
            let mut cursor = declared[start];
            for _ in 0..items.len() {
                match cursor {
                    Some(index) if index == start => return None,
                    Some(index) => cursor = declared[index],
                    None => break,
                }
            }
            declared[start]
        })
        .collect()
}

/// 子条目按声明顺序挂到父条目子树里 key 相符的节点下，同权重的兄弟因此保持声明顺序。
fn build(index: usize, items: &[NavigationItem], parents: &[Option<usize>]) -> NavigationItem {
    let mut node = items[index].clone();
    for (child, parent) in parents.iter().enumerate() {
        if *parent != Some(index) {
            continue;
        }
        let key = items[child].parent.clone().unwrap_or_default();
        let subtree = build(child, items, parents);
        if let Err(orphan) = attach(std::slice::from_mut(&mut node), &key, subtree) {
            node.children.push(*orphan);
        }
    }
    node
}

fn contains_key(item: &NavigationItem, key: &str) -> bool {
    item.key == key || item.children.iter().any(|child| contains_key(child, key))
}

/// 挂不上时把条目原样交还给调用方，因此 `Err` 载荷装箱：`NavigationItem` 很大，直接放进 `Result` 会让每层递归的返回值都按它对齐。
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
