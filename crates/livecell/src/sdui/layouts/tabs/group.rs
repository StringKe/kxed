//! 页签分组：相邻同组的页签共用一个带组名的外框，按组筛选只在浏览器里收起页签，面板始终在 DOM 里照常提交。

use super::{Tab, Tabs};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr};
use std::ops::Range;

/// 浏览器状态里「全部」与「没有分组的页签」共用的组号。
const NO_GROUP: i32 = -1;

/// 一组页签的分组结果。筛选按组名归并，外框按相邻归并，因此同名组可以有多个外框。
pub(super) struct TabGroups {
    names: Vec<String>,
    of: Vec<Option<usize>>,
}

impl TabGroups {
    pub(super) fn resolve(tabs: &[Tab], ctx: &ClosureCtx<'_>) -> Self {
        let mut names: Vec<String> = Vec::new();
        let of = tabs
            .iter()
            .map(|tab| {
                let name = tab.group.as_ref()?.get(ctx);
                if name.is_empty() {
                    return None;
                }
                Some(
                    names
                        .iter()
                        .position(|seen| *seen == name)
                        .unwrap_or_else(|| {
                            names.push(name);
                            names.len() - 1
                        }),
                )
            })
            .collect();
        Self { names, of }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    fn position(&self, name: &str) -> Option<usize> {
        self.names.iter().position(|seen| seen == name)
    }

    fn members(&self, group: usize) -> impl Iterator<Item = usize> + '_ {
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
        group_number(self.of[index])
    }
}

fn group_number(group: Option<usize>) -> i32 {
    group.map_or(NO_GROUP, |group| {
        i32::try_from(group).expect("tab group count fits i32")
    })
}

/// 打开了按组筛选的页签条的首屏状态。
pub(super) struct TabFilter {
    all_label: String,
    group: Option<usize>,
}

impl TabFilter {
    fn shows(&self, own: i32) -> bool {
        self.group.is_none() || group_number(self.group) == own
    }

    /// 没有分组的页签与分组外框由 `hidden` 收起，首屏先按服务端状态写好，Alpine 接手后由绑定维护。
    pub(super) fn hide(&self, attrs: AttrBag, own: i32) -> AttrBag {
        attrs
            .boolean("hidden", !self.shows(own))
            .attr("x-bind:hidden", format!("!shows({own})"))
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
    pub(super) fn all(strip: &TabStrip<'_>) -> Vec<Self> {
        let mut ids = Vec::new();
        for (group, range) in strip.groups.runs() {
            let group_name = group.map(|_| strip.group_name_id(range.start));
            ids.extend(range.map(|index| Self {
                tab: tab_id(strip.name, index),
                panel: format!("{}-panel-{index}", strip.name),
                group_name: group_name.clone(),
            }));
        }
        ids
    }
}

fn tab_id(name: &str, index: usize) -> String {
    format!("{name}-tab-{index}")
}

/// 页签条渲染用到的共同输入。
pub(super) struct TabStrip<'a> {
    pub(super) name: &'a str,
    pub(super) active: usize,
    pub(super) groups: TabGroups,
    pub(super) filter: Option<TabFilter>,
}

impl<'a> TabStrip<'a> {
    pub(super) fn resolve(tabs: &Tabs, name: &'a str, active: usize, ctx: &ClosureCtx<'_>) -> Self {
        let groups = TabGroups::resolve(&tabs.tabs, ctx);
        let filter = tabs.group_filter.as_ref().map(|label| {
            assert!(
                !tabs.persist,
                "Tabs `{name}`: group_filter 只切换浏览器本地状态，不能与 persist_tab 同用"
            );
            TabFilter {
                all_label: label.get(ctx),
                group: tabs
                    .active_group
                    .get(ctx)
                    .and_then(|group| groups.position(&group)),
            }
        });
        let mut strip = Self {
            name,
            active,
            groups,
            filter,
        };
        if let Some(group) = strip.filter.as_ref().and_then(|filter| filter.group)
            && strip.groups.of.get(active).copied().flatten() != Some(group)
        {
            strip.active = strip.first_enabled(tabs, group, ctx).unwrap_or(active);
        }
        strip
    }

    fn first_enabled(&self, tabs: &Tabs, group: usize, ctx: &ClosureCtx<'_>) -> Option<usize> {
        self.groups
            .members(group)
            .find(|index| !tabs.tabs[*index].disabled.get(ctx))
    }

    /// 没有筛选时只有 `active` 一个状态；有筛选时多记当前组与选中页签所在的组。
    pub(super) fn state(&self) -> String {
        let active = self.active;
        match &self.filter {
            None => format!("{{active:{active}}}"),
            Some(filter) => format!(
                "kxedTabGroups({{active:{active},group:{},own:{}}})",
                group_number(filter.group),
                self.groups
                    .of
                    .get(active)
                    .map_or(NO_GROUP, |group| group_number(*group)),
            ),
        }
    }

    pub(super) fn select(&self, index: usize) -> String {
        match &self.filter {
            None => format!("active = {index}"),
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

    pub(super) fn group_name_id(&self, first: usize) -> String {
        format!("{}-group-{first}", self.name)
    }

    /// 组名只是给看得见的人的标题，tablist 里不能有页签以外的角色；读屏经每个页签的 aria-describedby 读到组名。
    pub(super) fn render_group(
        &self,
        group: usize,
        first: usize,
        items: impl Fn(&mut RenderSink<'_>),
        sink: &mut RenderSink<'_>,
    ) {
        let own = group_number(Some(group));
        let mut attrs = AttrBag::new().class("kxed-tab-group").role("presentation");
        if let Some(filter) = &self.filter {
            attrs = filter
                .hide(attrs, own)
                .boolean("data-kxed-bare", filter.group.is_some())
                .attr("x-bind:data-kxed-bare", "group >= 0");
        }
        let id = self.group_name_id(first);
        let name = self.groups.names[group].as_str();
        let items = Lazy::new(items);
        crate::view! {
            <span ..attrs>
                <span class="kxed-tab-group-name" id={id.as_str()} aria-hidden="true">{name}</span>
                {items}
            </span>
        }
        .render_to(sink);
    }

    /// 筛选按钮的 aria-controls 列出本组页签，浏览器据此把各页签的错误数汇总到按钮上。
    pub(super) fn render_filter(
        &self,
        tabs: &Tabs,
        filter: &TabFilter,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let all = AttrBag::new().attr("x-on:click", format!("filter({NO_GROUP}, {NO_GROUP})"));
        let mut buttons = vec![(filter.all_label.as_str(), None, all)];
        for (group, name) in self.groups.names.iter().enumerate() {
            let ids: Vec<String> = self
                .groups
                .members(group)
                .map(|index| tab_id(self.name, index))
                .collect();
            let first = group_number(self.first_enabled(tabs, group, ctx));
            let attrs = AttrBag::new()
                .aria("controls", ids.join(" "))
                .attr("x-on:click", format!("filter({group}, {first})"));
            buttons.push((name.as_str(), Some(group), attrs));
        }
        let buttons = Lazy::new(|s: &mut RenderSink<'_>| {
            for (label, group, attrs) in &buttons {
                let attrs = attrs
                    .clone()
                    .class("kxed-tab-filter-item")
                    .attr("type", "button")
                    .aria("pressed", (*group == filter.group).to_string())
                    .attr(
                        "x-bind:aria-pressed",
                        format!("group === {}", group_number(*group)),
                    );
                crate::view! { <button ..attrs>{*label}</button> }.render_to(s);
            }
        });
        crate::view! { <div class="kxed-tab-filter">{buttons}</div> }.render_to(sink);
    }
}
