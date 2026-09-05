//! 已解析的导航树：授权裁剪与激活判定都做完了，剩下的只有同步求值的展示闭包。
//! 组件把它存进自己的状态，render 只读，绝不在渲染路径上再发起一次裁决。

use super::badge::NavigationBadge;
use crate::schema::{Closure, ClosureCtx};
use crate::Html;

#[derive(Clone, Default)]
pub struct ResolvedNavigation {
    pub(crate) groups: Vec<ResolvedGroup>,
    pub(crate) current_path: String,
}

#[derive(Clone)]
pub struct ResolvedGroup {
    pub(crate) key: String,
    pub(crate) label: Option<Closure<String>>,
    pub(crate) icon: Option<Closure<Html>>,
    pub(crate) collapsible: bool,
    pub(crate) collapsed: bool,
    pub(crate) visible: Closure<bool>,
    pub(crate) items: Vec<ResolvedItem>,
}

#[derive(Clone)]
pub struct ResolvedItem {
    pub(crate) key: String,
    pub(crate) label: Closure<String>,
    pub(crate) url: String,
    pub(crate) icon: Option<Closure<Html>>,
    pub(crate) badge: Option<NavigationBadge>,
    pub(crate) visible: Closure<bool>,
    pub(crate) active: bool,
    pub(crate) external: bool,
    pub(crate) new_tab: bool,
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
        self.groups.iter().all(|group| group.items.is_empty())
    }

    /// 从顶层到激活条目的一条链。面包屑用它生成默认层级，
    /// 没有条目激活时返回空，调用方自己决定要不要补一段。
    pub fn active_trail(&self) -> Vec<&ResolvedItem> {
        for group in &self.groups {
            let mut trail = Vec::new();
            if collect_trail(&group.items, &mut trail) {
                return trail;
            }
        }
        Vec::new()
    }

    /// 激活条目所在的分组。侧栏之外的位置想复述当前所在业务域时用它。
    pub fn active_group(&self) -> Option<&ResolvedGroup> {
        self.groups
            .iter()
            .find(|group| group.items.iter().any(ResolvedItem::contains_active))
    }
}

impl ResolvedGroup {
    pub fn group_key(&self) -> &str {
        &self.key
    }

    pub fn items(&self) -> &[ResolvedItem] {
        &self.items
    }

    pub fn label_text(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        self.label.as_ref().map(|label| label.get(ctx))
    }

    /// 分组是否展开。默认折叠的分组在内部有激活条目时仍然展开，
    /// 否则用户当前所在的页面会藏在一个收起的分组里。
    pub fn is_expanded(&self) -> bool {
        !self.collapsed || self.items.iter().any(ResolvedItem::contains_active)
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
