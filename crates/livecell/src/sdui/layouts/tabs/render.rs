//! 页签的 DOM：页签条（可选的额外区与新增按钮）、每个页签的触发器与关闭按钮、全部面板。

use super::group::{Ids, TabStrip};
use super::{Tab, Tabs, TabsType};
use crate::sdui::layouts::query;
use crate::sdui::layouts::span::{GridColumns, span_declarations, style_attribute, token};
use crate::sdui::schema::{ClosureCtx, ElementKind, Size, Surface, shape};
use crate::sdui::{
    AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr, push_assets, push_style,
};

impl Tabs {
    /// 方向键、Home/End 与 Delete 由 runtime 的 `data-livecell-tabs` 处理：只移动焦点不切换页签，Enter 与 Space 经原生 click 切换，与 WAI-ARIA 的手动激活一致；同一扩展把 ink 移到选中页签下。
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        crate::sdui::bundles::push_ui_extras(sink);
        let name = token(&self.name.get(ctx), "tabs");
        let strip = TabStrip::resolve(self, &name, self.resolve_active(ctx), ctx);
        if strip.filter.is_some() {
            crate::sdui::bundles::push_sdui_components(sink);
        }
        let active = strip.active;
        let block = shape::Block::Tabs(self.tabs.len());
        let _shape = shape::open(ctx, block, &GridColumns::default(), &self.span);
        let ids = Ids::all(&strip);
        let mut attrs = AttrBag::new()
            .class(ElementKind::TABS.default_classes())
            .data(Surface::DATA, self.surface.get(ctx).name());
        match self.kind {
            TabsType::Line => {}
            TabsType::Card => attrs = attrs.class("kxed-tabs-card"),
            TabsType::EditableCard => {
                attrs = attrs.class("kxed-tabs-card").class("kxed-tabs-editable");
            }
        }
        if let Some(class) = self.placement.class() {
            attrs = attrs.class(class);
        }
        if !self.persist {
            attrs = attrs.attr("x-data", strip.state());
        }
        if let Some(style) = style_attribute(span_declarations(&self.span, ctx)) {
            attrs = attrs.attr("style", style);
        }
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            match &strip.filter {
                Some(filter) => {
                    let row = Lazy::new(|s: &mut RenderSink<'_>| {
                        strip.render_filter(self, filter, ctx, s);
                    });
                    let bar = Lazy::new(|s: &mut RenderSink<'_>| {
                        self.render_bar(&strip, &ids, ctx, s);
                    });
                    crate::view! { <div class="kxed-tab-head">{row}{bar}</div> }.render_to(s);
                }
                None => self.render_bar(&strip, &ids, ctx, s),
            }
            for (index, tab) in self.tabs.iter().enumerate() {
                self.render_panel(tab, index, active, &ids[index], ctx, s);
            }
        });
        crate::view! {
            <div ..attrs>{body}</div>
        }
        .render_to(sink);
        push_style(sink, crate::sdui::style!(file: "assets/tabs.css"));
        if strip.filter.is_some() || !strip.groups.is_empty() {
            push_style(sink, crate::sdui::style!(file: "assets/tab-groups.css"));
        }
        push_assets(sink, &self.assets);
    }

    fn render_list(
        &self,
        strip: &TabStrip<'_>,
        ids: &[Ids],
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let mut attrs = AttrBag::new()
            .class(ElementKind::TAB_LIST.default_classes())
            .role("tablist")
            .data("livecell-tabs", "");
        if self.placement.vertical() {
            attrs = attrs.aria("orientation", "vertical");
        }
        if let Some(size) = self.size.get(ctx).data_value() {
            attrs = attrs.data(Size::DATA, size);
        }
        let items = Lazy::new(|s: &mut RenderSink<'_>| {
            for (group, range) in strip.groups.runs() {
                let first = range.start;
                let items = |s: &mut RenderSink<'_>| {
                    for index in range.clone() {
                        self.render_tab_item(&self.tabs[index], index, strip, &ids[index], ctx, s);
                    }
                };
                match group {
                    Some(group) => strip.render_group(group, first, items, s),
                    None => items(s),
                }
            }
        });
        // 卡片形态靠外框标出选中项，只有下划线形态带滑动的 ink。
        let show_ink = self.kind == TabsType::Line;
        crate::view! {
            <div ..attrs>
                {items}
                @if show_ink {
                    <span class="kxed-tab-ink" aria-hidden="true"></span>
                }
            </div>
        }
        .render_to(sink);
    }

    /// 没有额外区与新增按钮时页签条就是 tablist 本身；否则包一层横排容器，额外区与新增按钮放在 tablist 之外，tablist 里因此只有页签。
    fn render_bar(
        &self,
        strip: &TabStrip<'_>,
        ids: &[Ids],
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let add = self
            .add_action
            .as_ref()
            .filter(|_| self.kind == TabsType::EditableCard);
        if self.extra.is_none() && add.is_none() {
            self.render_list(strip, ids, ctx, sink);
            return;
        }
        let list = Lazy::new(|s: &mut RenderSink<'_>| self.render_list(strip, ids, ctx, s));
        let add_btn = add.map(|action| (action.as_str(), self.add_label.get(ctx)));
        let plus_icon = add_btn.as_ref().map(|_| crate::sdui::icons::plus());
        let extra = self.extra.as_ref().map(|extra| extra.get(ctx));
        let plus_icon_ref = plus_icon.as_ref().map(|i| i.0.as_str());
        crate::view! {
            <div class="kxed-tab-bar">
                {list}
                @if let Some((action, ref label)) = add_btn {
                    <button
                        class="kxed-tab-add"
                        aria-label={label.as_str()}
                        data-livecell-click={action}
                        type="button"
                    >
                        <span aria-hidden="true">
                            @if let Some(icon) = plus_icon_ref {
                                {PreEscaped(icon)}
                            }
                        </span>
                    </button>
                }
                @if let Some(ref html) = extra {
                    <div class="kxed-tab-extra">{PreEscaped(html.0.as_str())}</div>
                }
            </div>
        }
        .render_to(sink);
    }

    fn resolve_active(&self, ctx: &ClosureCtx<'_>) -> usize {
        let last = self.tabs.len().saturating_sub(1);
        if self.persist
            && let Some(raw) = query::value(&self.query, &self.url_key(ctx))
            && let Some(index) = self.index_of(&raw, ctx)
        {
            return index.min(last);
        }
        self.active.get(ctx).min(last)
    }

    /// URL 取值先按 slug 匹配，再按纯下标解析。无法命中时退回声明的默认页签。
    fn index_of(&self, raw: &str, ctx: &ClosureCtx<'_>) -> Option<usize> {
        self.tabs
            .iter()
            .enumerate()
            .find(|(index, tab)| tab.slug_value(*index, ctx) == raw)
            .map(|(index, _)| index)
            .or_else(|| raw.parse::<usize>().ok())
    }

    /// 关闭按钮与页签是兄弟节点：按钮不能嵌进 role="tab" 的按钮里。tablist 只允许页签作子节点，关闭按钮因此 aria-hidden 且不进 Tab 顺序，读屏与键盘经页签的 aria-keyshortcuts 用 Delete 关闭。
    fn render_tab_item(
        &self,
        tab: &Tab,
        index: usize,
        strip: &TabStrip<'_>,
        ids: &Ids,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let close = self.close_action.as_ref().filter(|_| {
            self.kind == TabsType::EditableCard && tab.closable.get(ctx) && !tab.disabled.get(ctx)
        });
        let Some(action) = close else {
            self.render_trigger(tab, index, strip, ids, ctx, false, sink);
            return;
        };
        let label = tab.label.get(ctx);
        let params =
            serde_json::to_string(&[tab.slug_value(index, ctx)]).expect("tab params serialize");
        let close_aria_label = format!("{} {label}", self.close_label.get(ctx));
        let trigger = Lazy::new(|s: &mut RenderSink<'_>| {
            self.render_trigger(tab, index, strip, ids, ctx, true, s);
        });
        // Mantine Tabs 没有关闭键，取 CloseButton sm（22）。
        let close = crate::sdui::close_button(
            close_aria_label,
            Size::Sm,
            crate::sdui::CloseVariant::Subtle,
            crate::sdui::AttrBag::new()
                .class("kxed-tab-close")
                .attr("tabindex", "-1")
                .aria("hidden", "true")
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
        strip: &TabStrip<'_>,
        ids: &Ids,
        ctx: &ClosureCtx<'_>,
        closable: bool,
        sink: &mut RenderSink<'_>,
    ) {
        let selected = strip.active == index;
        let label = tab.label.get(ctx);
        // 关闭按钮移出了 Tab 顺序，键盘用户在页签上按 Delete 点击紧随其后的关闭按钮，读屏软件经 aria-keyshortcuts 得知。
        if self.persist && !tab.disabled.get(ctx) {
            let key = self.url_key(ctx);
            let href = query::location(
                &self.path,
                &query::replace_value(&self.query, &key, &tab.slug_value(index, ctx)),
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
            crate::view! { <a ..attrs>{label}</a> }.render_to(sink);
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
            crate::view! { <button ..attrs>{label}</button> }.render_to(sink);
            return;
        }
        if !self.persist {
            attrs = attrs
                .attr("x-bind:aria-selected", format!("active === {index}"))
                .attr("x-bind:tabindex", format!("active === {index} ? 0 : -1"))
                .attr("x-on:click", strip.select(index));
        }
        if closable {
            attrs = attrs.aria("keyshortcuts", "Delete");
        }
        crate::view! { <button ..attrs>{label}</button> }.render_to(sink);
    }

    fn render_panel(
        &self,
        tab: &Tab,
        index: usize,
        active: usize,
        ids: &Ids,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let mut attrs = AttrBag::new()
            .id(&ids.panel)
            .class(ElementKind::TAB_PANEL.default_classes());
        if self.persist {
            attrs = attrs.boolean("hidden", active != index);
        }
        attrs = attrs.role("tabpanel").aria("labelledby", &ids.tab);
        if let Some(locale) = &tab.locale {
            attrs = attrs.attr("dir", locale.direction().as_str());
        }
        if !self.persist {
            attrs = attrs
                .attr("x-cloak", "")
                .attr("x-show", format!("active === {index}"));
        }
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            let _language = tab
                .locale
                .clone()
                .map(crate::sdui::rich_text::enter_language);
            let ctx = &ctx.shaped_if(active == index);
            tab.schema.get(ctx).render(ctx, s);
        });
        crate::view! {
            <div ..attrs>{body}</div>
        }
        .render_to(sink);
    }
}
