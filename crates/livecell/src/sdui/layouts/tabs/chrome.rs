//! 页签组的字段级头尾（label、tooltip、hint、required、helper_text）与页签触发器（icon、badge、关闭按钮）。

use super::group::{Ids, TabStrip};
use super::{Tab, Tabs, TabsType};
use crate::sdui::directive::Directive;
use crate::sdui::layouts::query;
use crate::sdui::overlay::help_mark;
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, SchemaComponent, Size};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr};

pub(super) struct FieldChrome {
    pub(super) label: Option<String>,
    pub(super) tooltip: Option<String>,
    pub(super) hint: Option<String>,
    pub(super) helper: Option<String>,
    pub(super) required: bool,
}

impl FieldChrome {
    pub(super) fn resolve(tabs: &Tabs, ctx: &ClosureCtx<'_>) -> Self {
        Self {
            label: resolved(&tabs.label, ctx),
            tooltip: resolved(&tabs.tooltip, ctx),
            hint: resolved(&tabs.hint, ctx),
            helper: resolved(&tabs.helper_text, ctx),
            required: tabs.is_marked_required(ctx),
        }
    }

    pub(super) fn has_header(&self) -> bool {
        self.label.is_some() || self.tooltip.is_some() || self.hint.is_some()
    }

    pub(super) fn is_active(&self) -> bool {
        self.has_header() || self.helper.is_some()
    }

    pub(super) fn label_id(&self, name: &str) -> Option<String> {
        self.label.as_ref().map(|_| format!("{name}-label"))
    }

    pub(super) fn render_header(
        &self,
        name: &str,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        if !self.has_header() {
            return;
        }
        let has_title = self.label.is_some() || self.tooltip.is_some();
        let Some(hint) = &self.hint else {
            self.render_titled_label(name, ctx, sink);
            return;
        };
        let header_class = ElementKind::FIELD_HEADER.default_classes();
        let hint_class = ElementKind::HINT.default_classes();
        let title_view = Lazy::new(|s: &mut RenderSink<'_>| {
            if has_title {
                self.render_titled_label(name, ctx, s);
            }
        });
        crate::view! {
            <div class={header_class}>
                {title_view}
                <span class={hint_class}>{hint.as_str()}</span>
            </div>
        }
        .render_to(sink);
    }

    fn render_titled_label(&self, name: &str, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let Some(tooltip) = &self.tooltip else {
            self.render_label(name, sink);
            return;
        };
        let tooltip_node = help_mark(tooltip.clone(), format!("tabs-{name}"), ctx);
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            self.render_label(name, s);
            tooltip_node.render_schema(ctx, s);
        });
        crate::view! {
            <span class={ElementKind::FIELD_TITLE.default_classes()}>{body}</span>
        }
        .render_to(sink);
    }

    fn render_label(&self, name: &str, sink: &mut RenderSink<'_>) {
        let Some(label) = &self.label else {
            return;
        };
        let id = format!("{name}-label");
        let class = ElementKind::LABEL.default_classes();
        let req_class = ElementKind::REQUIRED.default_classes();
        crate::view! {
            <span id={id.as_str()} class={class}>
                @if self.required {
                    <span class={req_class} aria-hidden="true">"* "</span>
                }
                {label.as_str()}
            </span>
        }
        .render_to(sink);
    }

    pub(super) fn render_helper(&self, name: &str, sink: &mut RenderSink<'_>) {
        let Some(helper) = &self.helper else {
            return;
        };
        let id = format!("{name}-helper");
        crate::view! {
            <p id={id.as_str()} class={ElementKind::HELPER.default_classes()}>{helper.as_str()}</p>
        }
        .render_to(sink);
    }
}

impl Tabs {
    /// 这个页签带关闭按钮时返回关闭动作。
    pub(super) fn close_action_of(&self, tab: &Tab, ctx: &ClosureCtx<'_>) -> Option<&String> {
        self.close_action.as_ref().filter(|_| {
            self.kind == TabsType::EditableCard && tab.closable.get(ctx) && !tab.disabled.get(ctx)
        })
    }

    /// 关闭按钮与页签是兄弟节点：按钮不能嵌进 role="tab" 的按钮里。它不进 Tab 顺序，键盘经页签的 aria-keyshortcuts 用 Delete 关闭；不能对读屏隐藏，手机读屏没有 Delete 键。
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_tab_item(
        &self,
        tab: &Tab,
        index: usize,
        orig_index: usize,
        strip: &TabStrip<'_>,
        ids: &Ids,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let Some(action) = self.close_action_of(tab, ctx) else {
            self.render_trigger(tab, index, orig_index, strip, ids, ctx, false, sink);
            return;
        };
        let label = tab.label.get(ctx);
        let params = serde_json::to_string(&[tab.slug_value(orig_index, ctx)])
            .expect("tab params serialize");
        let close_aria_label = format!("{} {label}", self.close_label.get(ctx));
        let trigger = Lazy::new(|s: &mut RenderSink<'_>| {
            self.render_trigger(tab, index, orig_index, strip, ids, ctx, true, s);
        });
        // Mantine Tabs 没有关闭键，取 CloseButton sm（22）。
        let close = crate::sdui::close_button(
            close_aria_label,
            Size::Sm,
            crate::sdui::CloseVariant::Subtle,
            crate::sdui::AttrBag::new()
                .class("kxed-tab-close")
                .attr("tabindex", "-1")
                .data("livecell-click", action.as_str())
                .data("livecell-params", params),
        );
        crate::view! {
            <span class="kxed-tab-item" role="presentation">
                {trigger}
                {close}
            </span>
        }
        .render_to(sink);
    }

    #[allow(clippy::too_many_arguments)]
    fn render_trigger(
        &self,
        tab: &Tab,
        index: usize,
        orig_index: usize,
        strip: &TabStrip<'_>,
        ids: &Ids,
        ctx: &ClosureCtx<'_>,
        closable: bool,
        sink: &mut RenderSink<'_>,
    ) {
        let selected = strip.active == index;
        let label = tab.label.get(ctx);
        let content = Lazy::new(|s: &mut RenderSink<'_>| render_tab_content(tab, &label, ctx, s));
        // 关闭按钮移出了 Tab 顺序，键盘用户在页签上按 Delete 点击紧随其后的关闭按钮，读屏软件经 aria-keyshortcuts 得知。
        if self.persist && !tab.disabled.get(ctx) {
            let key = self.url_key(ctx);
            let href = query::location(
                &self.path,
                &query::replace_value(&self.query, &key, &tab.slug_value(orig_index, ctx)),
            );
            let mut attrs = AttrBag::new()
                .id(&ids.tab)
                .class(ElementKind::TAB.default_classes())
                .class(ElementKind::TAB_LINK.default_classes())
                .role("tab")
                .attr("href", href)
                .data("livecell-navigate", "")
                .aria("selected", selected.to_string())
                .aria("controls", &ids.panel)
                .tabindex(if selected { 0 } else { -1 });
            if let Some(group_name) = &ids.group_name {
                attrs = attrs.aria("describedby", group_name);
            }
            if closable {
                attrs = attrs.aria("keyshortcuts", "Delete");
            }
            crate::view! { <a ..attrs>{content}</a> }.render_to(sink);
            return;
        }
        let mut attrs = AttrBag::new()
            .id(&ids.tab)
            .class(ElementKind::TAB.default_classes())
            .attr("type", "button")
            .role("tab")
            .aria("selected", selected.to_string())
            .aria("controls", &ids.panel)
            .tabindex(if selected { 0 } else { -1 });
        if let Some(group_name) = &ids.group_name {
            attrs = attrs.aria("describedby", group_name);
        }
        attrs = strip.hide_ungrouped(attrs, index);
        if tab.disabled.get(ctx) {
            attrs = attrs.boolean("disabled", true);
            crate::view! { <button ..attrs>{content}</button> }.render_to(sink);
            return;
        }
        if !self.persist {
            attrs = attrs
                .directive("x-bind:aria-selected", format!("active === {index}"))
                .directive("x-bind:tabindex", format!("active === {index} ? 0 : -1"))
                .directive("x-on:click", strip.select(index));
        }
        if closable {
            attrs = attrs.aria("keyshortcuts", "Delete");
        }
        crate::view! { <button ..attrs>{content}</button> }.render_to(sink);
    }
}

fn render_tab_content(tab: &Tab, label: &str, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
    let icon = tab.icon.as_ref().map(|icon| icon.0.as_str());
    let badge = tab
        .badge
        .as_ref()
        .map(|badge| badge.get(ctx))
        .filter(|text| !text.is_empty());
    let mark = tab.mark.as_ref().and_then(|mark| mark.get(ctx));
    if icon.is_none() && badge.is_none() && mark.is_none() {
        label.render_to(sink);
        return;
    }
    if let Some(icon) = icon {
        crate::view! {
            <span class={ElementKind::TAB_ICON.default_classes()} aria-hidden="true">{PreEscaped(icon)}</span>
        }
        .render_to(sink);
    }
    label.render_to(sink);
    if let Some((icon, text)) = mark {
        crate::view! {
            <span class="kxed-tab-mark">
                <span aria-hidden="true">{icon}</span>
                <span class="kxed-sr-only">{text}</span>
            </span>
        }
        .render_to(sink);
    }
    if let Some(text) = badge {
        let mut attrs = AttrBag::new().class(ElementKind::TAB_BADGE.default_classes());
        if let Some(color) = &tab.badge_color {
            attrs = attrs.class(color.get(ctx).class());
        }
        crate::view! { <span ..attrs>{text}</span> }.render_to(sink);
    }
}

fn resolved(value: &Option<Closure<String>>, ctx: &ClosureCtx<'_>) -> Option<String> {
    value
        .as_ref()
        .map(|closure| closure.get(ctx))
        .filter(|text| !text.is_empty())
}
