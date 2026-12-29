//! 页签分组：相邻同组的页签共用一个带底色的外框，外框颜色按组轮换。按组筛选只在浏览器里收起页签，面板始终在 DOM 里照常提交。

use super::{Tab, Tabs};
use crate::sdui::directive::Directive;
use crate::sdui::schema::{Closure, ClosureCtx};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr};
use std::ops::Range;

/// 浏览器状态里「全部」与「没有分组的页签」共用的组号。
pub(super) const NO_GROUP: i32 = -1;

/// tab-groups.css 里轮换的外框配色数。
const TONES: usize = 3;

/// 一组页签的分组结果。筛选按组名归并，外框按相邻归并，因此同名组可以有多个外框。
pub(super) struct TabGroups {
    pub(super) names: Vec<String>,
    of: Vec<Option<usize>>,
}

impl TabGroups {
    pub(super) fn resolve<'a>(
        groups: impl Iterator<Item = Option<&'a Closure<String>>>,
        ctx: &ClosureCtx<'_>,
    ) -> Self {
        let mut names: Vec<String> = Vec::new();
        let of = groups
            .map(|group| {
                let name = group?.get(ctx);
                if name.is_empty() {
                    return None;
                }
                let seen = names.iter().position(|seen| *seen == name);
                Some(seen.unwrap_or_else(|| {
                    names.push(name);
                    names.len() - 1
                }))
            })
            .collect();
        Self { names, of }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    pub(super) fn position(&self, name: Option<String>) -> Option<usize> {
        let name = name?;
        self.names.iter().position(|seen| *seen == name)
    }

    pub(super) fn members(&self, group: usize) -> impl Iterator<Item = usize> + '_ {
        (0..self.of.len()).filter(move |index| self.of[*index] == Some(group))
    }

    /// 相邻且同组的页签连成一段；没有分组的页签各自成段。
    pub(super) fn runs(&self) -> Vec<(Option<usize>, Range<usize>)> {
        let mut runs: Vec<(Option<usize>, Range<usize>)> = Vec::new();
        for (index, group) in self.of.iter().copied().enumerate() {
            match runs.last_mut() {
                Some((last, range)) if group.is_some() && *last == group => range.end = index + 1,
                _ => runs.push((group, index..index + 1)),
            }
        }
        runs
    }

    fn own(&self, index: usize) -> i32 {
        group_number(self.of.get(index).copied().flatten())
    }
}

pub(super) fn group_number(group: Option<usize>) -> i32 {
    group.map_or(NO_GROUP, |group| {
        i32::try_from(group).expect("tab group count fits i32")
    })
}

/// 按组筛选时页签条的首屏状态。
pub(super) struct TabFilter {
    group: Option<usize>,
}

impl TabFilter {
    /// 没有分组的页签与分组外框由 `hidden` 收起，首屏先按服务端状态写好，Alpine 接手后由绑定维护。
    fn hide(&self, attrs: AttrBag, own: i32) -> AttrBag {
        let shown = self.group.is_none() || group_number(self.group) == own;
        attrs
            .boolean("hidden", !shown)
            .directive("x-bind:hidden", format!("!shows({own})"))
    }
}

/// 一个页签用到的元素 id。
pub(super) struct Ids {
    pub(super) tab: String,
    pub(super) panel: String,
    /// 所在分组的组名元素。
    pub(super) group_name: Option<String>,
}

impl Ids {
    pub(super) fn close(&self) -> String {
        format!("{}-close", self.tab)
    }

    pub(super) fn all(strip: &TabStrip<'_>) -> Vec<Self> {
        let mut ids = Vec::new();
        for (group, range) in strip.groups.runs() {
            let group_name = group.map(|_| strip.group_name_id(range.start));
            ids.extend(range.map(|index| Self {
                tab: format!("{}-tab-{index}", strip.name),
                panel: panel_id(strip.name, index),
                group_name: group_name.clone(),
            }));
        }
        ids
    }
}

pub(super) fn panel_id(name: &str, index: usize) -> String {
    format!("{name}-panel-{index}")
}

/// 页签条渲染用到的共同输入。
pub(super) struct TabStrip<'a> {
    pub(super) name: &'a str,
    pub(super) active: usize,
    pub(super) groups: TabGroups,
    pub(super) filter: Option<TabFilter>,
    labels_off: bool,
    /// 每组第一个可用页签，切组后当前页签不在组里时改选它。
    first: Vec<i32>,
}

impl<'a> TabStrip<'a> {
    pub(super) fn resolve(
        tabs: &Tabs,
        visible: &[(usize, &Tab)],
        name: &'a str,
        active: usize,
        ctx: &ClosureCtx<'_>,
    ) -> Self {
        let groups = TabGroups::resolve(visible.iter().map(|(_, tab)| tab.group.as_ref()), ctx);
        let filter = tabs.filtered.then(|| {
            assert!(
                !tabs.persist,
                "Tabs `{name}`: with_group_filter 只切换浏览器本地状态，不能与 persist_tab 同用"
            );
            TabFilter {
                group: groups.position(tabs.active_group.get(ctx)),
            }
        });
        let enabled = |tab: &Tab| !tab.disabled.get(ctx);
        let first_of = |group| {
            groups
                .members(group)
                .find(|index| enabled(visible[*index].1))
        };
        let first: Vec<Option<usize>> = match filter {
            Some(_) => (0..groups.names.len()).map(first_of).collect(),
            None => Vec::new(),
        };
        let shown = filter.as_ref().and_then(|filter| filter.group);
        let active = match shown {
            Some(group) if groups.own(active) != group_number(shown) => {
                first[group].unwrap_or(active)
            }
            _ => active,
        };
        Self {
            name,
            active,
            groups,
            filter,
            labels_off: tabs.group_labels_off.get(ctx),
            first: first.into_iter().map(group_number).collect(),
        }
    }

    /// 没有筛选时只有 `active` 一个状态；有筛选时多记当前组、选中页签所在的组与各组的落点。
    pub(super) fn state(&self) -> String {
        let active = self.active;
        match &self.filter {
            None => format!("kxedTabs({{active: {active}}})"),
            Some(filter) => format!(
                "kxedTabGroups({{tabs:'{}',active:{active},group:{},own:{},first:{:?}}})",
                self.name,
                group_number(filter.group),
                self.groups.own(active),
                self.first,
            ),
        }
    }

    pub(super) fn select(&self, index: usize) -> String {
        match &self.filter {
            None => format!("activate({index})"),
            Some(_) => format!("select({index}, {})", self.groups.own(index)),
        }
    }

    /// 收起单个没有分组的页签；分组里的页签随外框一起收起。
    pub(super) fn hide_ungrouped(&self, attrs: AttrBag, index: usize) -> AttrBag {
        match &self.filter {
            Some(filter) if self.groups.of[index].is_none() => filter.hide(attrs, NO_GROUP),
            _ => attrs,
        }
    }

    fn group_name_id(&self, first: usize) -> String {
        format!("{}-group-{first}", self.name)
    }

    /// 组名不显示时也留在 DOM 里：tablist 里不能有页签以外的角色，读屏经每个页签的 aria-describedby 读到组名。
    pub(super) fn render_group(
        &self,
        group: usize,
        first: usize,
        items: impl Fn(&mut RenderSink<'_>),
        sink: &mut RenderSink<'_>,
    ) {
        let mut attrs = AttrBag::new()
            .class("kxed-tab-group")
            .role("presentation")
            .data("kxed-tone", (group % TONES).to_string());
        if let Some(filter) = &self.filter {
            attrs = filter
                .hide(attrs, group_number(Some(group)))
                .boolean("data-kxed-bare", filter.group.is_some())
                .attr("x-bind:data-kxed-bare", "group >= 0");
        }
        let label = AttrBag::new()
            .class("kxed-tab-group-name")
            .id(self.group_name_id(first))
            .aria("hidden", "true")
            .boolean("hidden", self.labels_off);
        let name = self.groups.names[group].as_str();
        let items = Lazy::new(items);
        crate::view! {
            <span ..attrs>
                <span ..label>{name}</span>
                {items}
            </span>
        }
        .render_to(sink);
    }
}
