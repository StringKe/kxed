//! Top 与 Mix 布局把可见树拆成一级与二级：有标题的分组整体是一个一级入口，无标题分组里的条目各自是一个一级入口，Mix 的侧栏只放当前一级入口下的条目，没有就不出侧栏。

use super::render::shows_active;
use super::resolved::{ResolvedGroup, ResolvedItem, ResolvedNavigation};
use crate::sdui::schema::{Closure, ClosureCtx};

pub(crate) enum TopEntry<'a> {
    Group(&'a ResolvedGroup),
    Item(&'a ResolvedItem),
}

impl TopEntry<'_> {
    pub(crate) fn key(&self) -> &str {
        match self {
            Self::Group(group) => group.group_key(),
            Self::Item(item) => item.item_key(),
        }
    }

    pub(crate) fn children(&self) -> &[ResolvedItem] {
        match self {
            Self::Group(group) => group.items(),
            Self::Item(item) => item.children(),
        }
    }

    /// 只看可见条目：被 `visible` 藏起来的子项不能替一级入口占住当前位置。
    pub(crate) fn contains_active(&self, ctx: &ClosureCtx<'_>) -> bool {
        match self {
            Self::Group(group) => group_shows_active(group, ctx),
            Self::Item(item) => shows_active(item, ctx),
        }
    }

    /// 一级入口的落地条目：条目自己，没有地址时取第一个可见后代。
    pub(crate) fn landing_item(&self, ctx: &ClosureCtx<'_>) -> Option<&ResolvedItem> {
        match self {
            Self::Group(group) => first_group_target(group, ctx),
            Self::Item(item) if is_target(item) => Some(item),
            Self::Item(item) => first_target(item.children(), ctx),
        }
    }

    pub(crate) fn landing(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        self.landing_item(ctx)
            .map(|item| item.url_path().to_owned())
    }
}

pub(crate) fn top_entries<'a>(
    navigation: &'a ResolvedNavigation,
    ctx: &ClosureCtx<'_>,
) -> Vec<TopEntry<'a>> {
    let mut entries = Vec::new();
    for group in navigation
        .groups()
        .iter()
        .filter(|group| group.visible.get(ctx))
    {
        if group.label.is_some() {
            if group_has_visible(group, ctx) {
                entries.push(TopEntry::Group(group));
            }
        } else {
            entries.extend(
                group
                    .items()
                    .iter()
                    .filter(|item| item.is_visible(ctx))
                    .map(TopEntry::Item),
            );
        }
    }
    entries
}

/// Mix 侧栏里一个一级入口对应的一段。条目组成一棵只有一个无标题分组的树，分组名已经在顶栏上，侧栏不重复，`label` 只用作侧栏标题与导航区的可访问名。
pub(crate) struct Section {
    /// 一级入口在顶栏里的序号，顶栏链接的 `data-kxed-section` 写同一个值。
    pub index: usize,
    pub label: String,
    pub active: bool,
    pub navigation: ResolvedNavigation,
}

/// 每个有可见条目的一级入口各出一段，当前入口之外的段落先藏起来，点顶栏时浏览器不等往返就能换上目标段。
/// 当前入口自己没有条目时整个侧栏不出现。
pub(crate) fn sections(navigation: &ResolvedNavigation, ctx: &ClosureCtx<'_>) -> Vec<Section> {
    let entries = top_entries(navigation, ctx);
    let Some(current) = entries.iter().position(|entry| entry.contains_active(ctx)) else {
        return Vec::new();
    };
    let sections: Vec<Section> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| match entry {
            TopEntry::Group(group) => group_has_visible(group, ctx),
            TopEntry::Item(item) => item.children().iter().any(|child| child.is_visible(ctx)),
        })
        .map(|(index, entry)| Section {
            index,
            label: match entry {
                TopEntry::Group(group) => group.label_text(ctx).unwrap_or_default(),
                TopEntry::Item(item) => item.label_text(ctx),
            },
            active: index == current,
            navigation: ResolvedNavigation {
                groups: vec![ResolvedGroup {
                    key: entry.key().to_owned(),
                    label: None,
                    icon: None,
                    collapsible: false,
                    collapsed: false,
                    visible: Closure::value(true),
                    items: entry.children().to_vec(),
                    groups: match entry {
                        TopEntry::Group(group) => group.groups().to_vec(),
                        TopEntry::Item(_) => Vec::new(),
                    },
                }],
                current_path: navigation.current_path().to_owned(),
            },
        })
        .collect();
    if sections.iter().any(|section| section.active) {
        sections
    } else {
        Vec::new()
    }
}

fn is_target(item: &ResolvedItem) -> bool {
    !item.url_path().is_empty() && crate::sdui::url::is_safe_href(item.url_path())
}

fn group_has_visible(group: &ResolvedGroup, ctx: &ClosureCtx<'_>) -> bool {
    group.visible.get(ctx)
        && (group.items().iter().any(|item| item.is_visible(ctx))
            || group
                .groups()
                .iter()
                .any(|sub| group_has_visible(sub, ctx)))
}

fn group_shows_active(group: &ResolvedGroup, ctx: &ClosureCtx<'_>) -> bool {
    group.visible.get(ctx)
        && (group.items().iter().any(|item| shows_active(item, ctx))
            || group
                .groups()
                .iter()
                .any(|sub| group_shows_active(sub, ctx)))
}

fn first_group_target<'a>(
    group: &'a ResolvedGroup,
    ctx: &ClosureCtx<'_>,
) -> Option<&'a ResolvedItem> {
    if !group.visible.get(ctx) {
        return None;
    }
    first_target(group.items(), ctx).or_else(|| {
        group
            .groups()
            .iter()
            .find_map(|sub| first_group_target(sub, ctx))
    })
}

fn first_target<'a>(items: &'a [ResolvedItem], ctx: &ClosureCtx<'_>) -> Option<&'a ResolvedItem> {
    items
        .iter()
        .filter(|item| item.is_visible(ctx))
        .find_map(|item| {
            if is_target(item) {
                Some(item)
            } else {
                first_target(item.children(), ctx)
            }
        })
}
