//! 已解析的导航树：授权裁剪与激活判定都已完成，剩下的只有同步求值的展示闭包。
//! 组件把它存进自己的状态，render 只读，不在渲染路径上发起裁决。

use super::badge::NavigationBadge;
use crate::sdui::PreEscaped;
use crate::sdui::panel::RouteSkeleton;
use crate::sdui::schema::{Closure, ClosureCtx};

#[derive(Clone, Default)]
pub struct ResolvedNavigation {
    pub(crate) groups: Vec<ResolvedGroup>,
    pub(crate) current_path: String,
}

#[derive(Clone)]
pub struct ResolvedGroup {
    pub(crate) key: String,
    pub(crate) label: Option<Closure<String>>,
    pub(crate) icon: Option<Closure<PreEscaped<String>>>,
    pub(crate) collapsible: bool,
    pub(crate) collapsed: bool,
    pub(crate) visible: Closure<bool>,
    pub(crate) items: Vec<ResolvedItem>,
    pub(crate) groups: Vec<ResolvedGroup>,
}

#[cfg(feature = "fly")]
impl ResolvedNavigation {
    /// 导航结构指纹（当前路径、分组键与可见项 URL/激活态），供面板外壳缓存判断权限裁决后导航是否变化。
    pub(crate) fn same_structure(&self, other: &Self) -> bool {
        self.current_path == other.current_path
            && self.groups.len() == other.groups.len()
            && self
                .groups
                .iter()
                .zip(&other.groups)
                .all(|(a, b)| same_group(a, b))
    }
}

#[cfg(feature = "fly")]
fn same_group(a: &ResolvedGroup, b: &ResolvedGroup) -> bool {
    a.key == b.key
        && a.collapsible == b.collapsible
        && a.collapsed == b.collapsed
        && a.items.len() == b.items.len()
        && a.groups.len() == b.groups.len()
        && a.items.iter().zip(&b.items).all(|(x, y)| same_item(x, y))
        && a.groups
            .iter()
            .zip(&b.groups)
            .all(|(x, y)| same_group(x, y))
}

#[cfg(feature = "fly")]
fn same_item(a: &ResolvedItem, b: &ResolvedItem) -> bool {
    a.key == b.key
        && a.url == b.url
        && a.active == b.active
        && a.external == b.external
        && a.new_tab == b.new_tab
        && a.icon.is_some() == b.icon.is_some()
        && a.badge.is_some() == b.badge.is_some()
        && a.skeleton.is_some() == b.skeleton.is_some()
        && a.children.len() == b.children.len()
        && a.children
            .iter()
            .zip(&b.children)
            .all(|(x, y)| same_item(x, y))
}

#[derive(Clone)]
pub struct ResolvedItem {
    pub(crate) key: String,
    pub(crate) label: Closure<String>,
    pub(crate) url: String,
    pub(crate) icon: Option<Closure<PreEscaped<String>>>,
    pub(crate) badge: Option<NavigationBadge>,
    pub(crate) visible: Closure<bool>,
    pub(crate) active: bool,
    pub(crate) external: bool,
    pub(crate) new_tab: bool,
    pub(crate) skeleton: Option<RouteSkeleton>,
    pub(crate) children: Vec<ResolvedItem>,
}

impl ResolvedNavigation {
    pub fn groups(&self) -> &[ResolvedGroup] {
        &self.groups
    }

    /// 解析时的当前路径，已规范化。面包屑与二级导航复用它，避免各自再算一遍。
    pub fn current_path(&self) -> &str {
        &self.current_path
    }

    pub fn is_empty(&self) -> bool {
        self.groups.iter().all(ResolvedGroup::is_empty)
    }

    /// 从顶层到激活条目的一条链。面包屑用它生成默认层级，没有条目激活时返回空，调用方自己决定要不要补一段。
    pub fn active_trail(&self) -> Vec<&ResolvedItem> {
        for group in &self.groups {
            let mut trail = Vec::new();
            if collect_group_trail(group, &mut trail) {
                return trail;
            }
        }
        Vec::new()
    }

    /// 导航里有没有这个地址的条目。条目都已经过授权裁剪，有就说明 viewer 能进这个页面。
    pub fn has_path(&self, path: &str) -> bool {
        self.groups.iter().any(|group| group_has_path(group, path))
    }

    /// 给地址等于 `path` 的每个条目挂上角标，覆盖原有角标；没有这个条目时不变。
    /// 宿主在 render 前把组件状态里的计数挂到已解析导航的副本上，解析结果本身不必重算。
    #[cfg(feature = "fly")]
    pub(crate) fn set_badge(&mut self, path: &str, badge: NavigationBadge) {
        fn walk(items: &mut [ResolvedItem], path: &str, badge: &NavigationBadge) {
            for item in items {
                if item.url == path {
                    item.badge = Some(badge.clone());
                }
                walk(&mut item.children, path, badge);
            }
        }
        fn walk_group(group: &mut ResolvedGroup, path: &str, badge: &NavigationBadge) {
            walk(&mut group.items, path, badge);
            for sub in &mut group.groups {
                walk_group(sub, path, badge);
            }
        }
        for group in &mut self.groups {
            walk_group(group, path, &badge);
        }
    }

    /// 导航里排在最前的站内可见条目，是面板的首页（多标签页栏据此固定首页标签）。
    pub(crate) fn first_item(&self, ctx: &ClosureCtx<'_>) -> Option<&ResolvedItem> {
        self.groups
            .iter()
            .find_map(|group| first_group_page(group, ctx))
    }

    /// 激活条目所在的分组。侧栏之外的位置想复述当前所在业务域时用它。
    pub fn active_group(&self) -> Option<&ResolvedGroup> {
        self.groups.iter().find(|group| group.contains_active())
    }
}

impl ResolvedGroup {
    pub fn group_key(&self) -> &str {
        &self.key
    }

    pub fn items(&self) -> &[ResolvedItem] {
        &self.items
    }

    pub fn groups(&self) -> &[ResolvedGroup] {
        &self.groups
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.groups.iter().all(ResolvedGroup::is_empty)
    }

    pub fn contains_active(&self) -> bool {
        self.items.iter().any(ResolvedItem::contains_active)
            || self.groups.iter().any(ResolvedGroup::contains_active)
    }

    pub fn label_text(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        self.label.as_ref().map(|label| label.get(ctx))
    }

    /// 分组是否展开。默认折叠的分组在内部有激活条目时仍然展开，否则用户当前所在的页面会藏在一个收起的分组里。
    pub fn is_expanded(&self) -> bool {
        !self.collapsed || self.contains_active()
    }

    pub fn is_collapsible(&self) -> bool {
        self.collapsible
    }
}

impl ResolvedItem {
    pub fn item_key(&self) -> &str {
        &self.key
    }

    pub fn url_path(&self) -> &str {
        &self.url
    }

    pub fn children(&self) -> &[ResolvedItem] {
        &self.children
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn label_text(&self, ctx: &ClosureCtx<'_>) -> String {
        self.label.get(ctx)
    }

    /// 自己或任一后代处于激活态。父条目据此展开并标出所在分支。
    pub fn contains_active(&self) -> bool {
        self.active || self.children.iter().any(ResolvedItem::contains_active)
    }

    pub(crate) fn is_visible(&self, ctx: &ClosureCtx<'_>) -> bool {
        self.visible.get(ctx)
    }
}

/// 深度优先找第一个有站内地址的可见条目，只有标题的父条目继续往下找。
fn first_group_page<'a>(
    group: &'a ResolvedGroup,
    ctx: &ClosureCtx<'_>,
) -> Option<&'a ResolvedItem> {
    if !group.visible.get(ctx) {
        return None;
    }
    first_page(&group.items, ctx).or_else(|| {
        group
            .groups
            .iter()
            .find_map(|sub| first_group_page(sub, ctx))
    })
}

fn first_page<'a>(items: &'a [ResolvedItem], ctx: &ClosureCtx<'_>) -> Option<&'a ResolvedItem> {
    items
        .iter()
        .filter(|item| item.is_visible(ctx))
        .find_map(|item| {
            if !item.url.is_empty() && !item.external && !item.new_tab {
                Some(item)
            } else {
                first_page(&item.children, ctx)
            }
        })
}

fn group_has_path(group: &ResolvedGroup, path: &str) -> bool {
    fn walk(items: &[ResolvedItem], path: &str) -> bool {
        items
            .iter()
            .any(|item| item.url == path || walk(&item.children, path))
    }
    walk(&group.items, path) || group.groups.iter().any(|sub| group_has_path(sub, path))
}

fn collect_group_trail<'a>(group: &'a ResolvedGroup, trail: &mut Vec<&'a ResolvedItem>) -> bool {
    if group
        .groups
        .iter()
        .any(|sub| collect_group_trail(sub, trail))
    {
        return true;
    }
    collect_trail(&group.items, trail)
}

/// 深度优先找出激活分支。命中时 `trail` 自上而下记录整条链。
fn collect_trail<'a>(items: &'a [ResolvedItem], trail: &mut Vec<&'a ResolvedItem>) -> bool {
    for item in items {
        if !item.contains_active() {
            continue;
        }
        trail.push(item);
        if item.active && item.children.iter().all(|child| !child.contains_active()) {
            return true;
        }
        if collect_trail(&item.children, trail) {
            return true;
        }
        if item.active {
            return true;
        }
        trail.pop();
    }
    false
}
