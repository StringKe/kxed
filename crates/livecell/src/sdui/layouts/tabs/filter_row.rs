//! 按组筛选的那一排页签。它可以和目标页签条隔着别的分节摆放，浏览器里两边共用 `kxedTabGroups`，靠页签组的名字互相通知。

use super::group::{NO_GROUP, TabGroups, group_number, panel_id};
use crate::sdui::directive::Directive;
use crate::sdui::layouts::span::{effective_condition, span_declarations, style_attribute, token};
use crate::sdui::schema::{
    Closure, ClosureCtx, ColumnSpan, Condition, ElementKind, SchemaComponent,
};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, RenderSink, RenderSsr, push_style};

/// 「全部」加每个组名各一个页签。声明都从目标页签复制，组名、顺序、首屏选中项与跨列因此总与目标一致。
pub(in crate::sdui::layouts) struct FilterRow {
    pub(in crate::sdui::layouts) name: Closure<String>,
    pub(in crate::sdui::layouts) all_label: Closure<String>,
    pub(in crate::sdui::layouts) items: Vec<(Closure<bool>, Option<Closure<String>>)>,
    pub(in crate::sdui::layouts) active_group: Closure<Option<String>>,
    pub(in crate::sdui::layouts) visible: Closure<bool>,
    pub(in crate::sdui::layouts) visible_when: Option<Condition>,
    pub(in crate::sdui::layouts) span: ColumnSpan,
}

impl SchemaComponent for FilterRow {
    fn render_schema(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if !self.visible.get(ctx) {
            return;
        }
        let cond = effective_condition(ctx, self.visible_when.as_ref());
        let child_ctx = cond.as_ref().map(|c| ctx.with_condition(c)).unwrap_or(*ctx);
        let visible_groups: Vec<Option<&Closure<String>>> = self
            .items
            .iter()
            .filter(|(visible, _)| visible.get(&child_ctx))
            .map(|(_, group)| group.as_ref())
            .collect();
        if visible_groups.is_empty() {
            return;
        }
        crate::sdui::bundles::push_ui_extras(sink);
        crate::sdui::bundles::push_sdui_components(sink);
        let name = token(&self.name.get(&child_ctx), "tabs");
        let groups = TabGroups::resolve(visible_groups.into_iter(), &child_ctx);
        let active = group_number(groups.position(self.active_group.get(&child_ctx)));
        let mut attrs = AttrBag::new()
            .class(ElementKind::TAB_LIST.default_classes())
            .class("kxed-tab-group-filter")
            .role("tablist")
            .data("livecell-tabs", "")
            .data("kxed-errors-label", child_ctx.sdui("sdui-tabs-errors"))
            .directive(
                "x-data",
                format!("kxedTabGroups({{tabs:'{name}',group:{active}}})"),
            );
        let mut declarations = span_declarations(&self.span, &child_ctx);
        if let Some(condition) = &self.visible_when {
            attrs = condition.toggle(attrs, ctx);
            if !condition.matches_for_x_show(ctx) {
                declarations.push("display:none".to_string());
            }
        }
        if let Some(style) = style_attribute(declarations) {
            attrs = attrs.attr("style", style);
        }
        let all_label = self.all_label.get(&child_ctx);
        let tabs = Lazy::new(|s: &mut RenderSink<'_>| {
            render_tab(&all_label, NO_GROUP, active, None, s);
            for (group, label) in groups.names.iter().enumerate() {
                // 浏览器按 aria-controls 列出的面板汇总出错字段数，收起的组也看得到。
                let panels: Vec<String> = groups
                    .members(group)
                    .map(|index| panel_id(&name, index))
                    .collect();
                let number = group_number(Some(group));
                render_tab(label, number, active, Some(panels.join(" ")), s);
            }
        });
        crate::view! {
            <div ..attrs>{tabs}</div>
        }
        .render_to(sink);
        push_style(sink, crate::sdui::style!(file: "assets/tabs.css"));
    }
}

fn render_tab(
    label: &str,
    group: i32,
    active: i32,
    panels: Option<String>,
    sink: &mut RenderSink<'_>,
) {
    let selected = group == active;
    let mut attrs = AttrBag::new()
        .class(ElementKind::TAB.default_classes())
        .attr("type", "button")
        .role("tab")
        .aria("selected", selected.to_string())
        .tabindex(if selected { 0 } else { -1 })
        .directive("x-bind:aria-selected", format!("group === {group}"))
        .directive("x-bind:tabindex", format!("group === {group} ? 0 : -1"))
        .directive("x-on:click", format!("pick({group})"));
    if let Some(panels) = panels {
        attrs = attrs.aria("controls", panels);
    }
    crate::view! { <button ..attrs>{label}</button> }.render_to(sink);
}
