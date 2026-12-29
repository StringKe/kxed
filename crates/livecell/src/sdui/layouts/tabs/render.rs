//! 页签的 DOM：页签条（可选的额外区与新增按钮）、全部面板与字段外壳包装。

use super::chrome::FieldChrome;
use super::group::{Ids, TabStrip};
use super::{Tab, Tabs, TabsType};
use crate::sdui::directive::Directive;
use crate::sdui::layouts::query;
use crate::sdui::layouts::span::{
    GridColumns, effective_condition, span_declarations, style_attribute, token,
};
use crate::sdui::schema::{
    ClosureCtx, ElementKind, Size, Surface, nested::collecting_hidden, shape,
};
use crate::sdui::{
    AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr, push_assets, push_style,
};

impl Tabs {
    /// 方向键、Home/End 与 Delete 由 runtime 的 `data-livecell-tabs` 处理：只移动焦点不切换页签，Enter 与 Space 经原生 click 切换，与 WAI-ARIA 的手动激活一致；同一扩展把 ink 移到选中页签下。
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let cond = effective_condition(ctx, self.visible_when.as_ref());
        let child_ctx = cond.as_ref().map(|c| ctx.with_condition(c)).unwrap_or(*ctx);
        if collecting_hidden(ctx) {
            for tab in &self.tabs {
                let _language = tab
                    .locale
                    .clone()
                    .map(crate::sdui::rich_text::enter_language);
                tab.schema.get(&child_ctx).render(&child_ctx, sink);
            }
            return;
        }
        if !self.visible.get(ctx) {
            return;
        }
        let visible: Vec<(usize, &Tab)> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, tab)| tab.visible.get(&child_ctx))
            .collect();
        if visible.is_empty() {
            return;
        }
        crate::sdui::bundles::push_ui_extras(sink);
        let name = token(&self.name.get(&child_ctx), "tabs");
        let active = self.resolve_active(&visible, &child_ctx);
        let strip = TabStrip::resolve(self, &visible, &name, active, &child_ctx);
        let active = strip.active;
        let surface = self.surface.get(&child_ctx);
        let compact = self.compact.get(&child_ctx);
        let contained = self.contained.get(&child_ctx);
        let block = shape::Block::Tabs(visible.len());
        let look = (surface, compact);
        let _shape = shape::open_as(&child_ctx, block, look, &GridColumns::default(), &self.span);
        let chrome = FieldChrome::resolve(self, &child_ctx);
        let label_id = chrome.label_id(&name);
        let ids = Ids::all(&strip);
        let mut attrs = AttrBag::new()
            .class(ElementKind::TABS.default_classes())
            .data(Surface::DATA, surface.name());
        if compact {
            attrs = attrs.class(ElementKind::TABS_COMPACT.default_classes());
        }
        if contained {
            attrs = attrs.class(ElementKind::TABS_CONTAINED.default_classes());
        }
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
            crate::sdui::bundles::push_sdui_components(sink);
            attrs = attrs.directive("x-data", strip.state());
        }
        let render_tabs = |tabs_attrs: AttrBag, s: &mut RenderSink<'_>| {
            let body = Lazy::new(|inner: &mut RenderSink<'_>| {
                self.render_bar(
                    &visible,
                    &strip,
                    &ids,
                    label_id.as_deref(),
                    &child_ctx,
                    inner,
                );
                for (index, (_, tab)) in visible.iter().enumerate() {
                    self.render_panel(tab, index, active, &ids[index], &child_ctx, inner);
                }
            });
            crate::view! { <div ..tabs_attrs>{body}</div> }.render_to(s);
        };
        // 跨列与显隐写在最外层元素上：有字段头尾时是字段外壳，否则是页签容器自己。
        let (mut attrs, framed) = if chrome.is_active() {
            let field = AttrBag::new().class(ElementKind::FIELD.default_classes());
            (field, Some(attrs))
        } else {
            (attrs, None)
        };
        let mut declarations = span_declarations(&self.span, &child_ctx);
        if let Some(condition) = &self.visible_when {
            if framed.is_some() || self.persist {
                attrs = attrs.attr("x-data", "{}");
            }
            attrs = condition.toggle(attrs, ctx);
            if !condition.matches_for_x_show(ctx) {
                declarations.push("display:none".to_string());
            }
        }
        if let Some(style) = style_attribute(declarations) {
            attrs = attrs.attr("style", style);
        }
        if let Some(tabs_attrs) = framed {
            let body = Lazy::new(|s: &mut RenderSink<'_>| {
                chrome.render_header(&name, &child_ctx, s);
                render_tabs(tabs_attrs.clone(), s);
                chrome.render_helper(&name, s);
            });
            crate::view! { <div ..attrs>{body}</div> }.render_to(sink);
        } else {
            render_tabs(attrs, sink);
        }
        push_style(sink, crate::sdui::style!(file: "assets/tabs.css"));
        if strip.filter.is_some() || !strip.groups.is_empty() {
            push_style(sink, crate::sdui::style!(file: "assets/tab-groups.css"));
        }
        push_assets(sink, &self.assets);
    }

    fn render_list(
        &self,
        visible: &[(usize, &Tab)],
        strip: &TabStrip<'_>,
        ids: &[Ids],
        label_id: Option<&str>,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        // tablist 只允许页签作子节点，关闭按钮却要与页签相邻才排得出版面：有可关闭页签时 tablist 另放一个元素，经 aria-owns 领走页签。
        let detached = visible
            .iter()
            .any(|(_, tab)| self.close_action_of(tab, ctx).is_some());
        let vertical = self.placement.vertical();
        let named = |mut attrs: AttrBag| {
            if let Some(id) = label_id {
                attrs = attrs.aria("labelledby", id);
            }
            if vertical {
                attrs = attrs.aria("orientation", "vertical");
            }
            attrs
        };
        let mut attrs = AttrBag::new().class(ElementKind::TAB_LIST.default_classes());
        attrs = if detached {
            let attrs = attrs.data("livecell-tabs", "");
            if vertical {
                attrs.data("kxed-orientation", "vertical")
            } else {
                attrs
            }
        } else {
            named(attrs.role("tablist").data("livecell-tabs", ""))
        };
        if let Some(size) = self.size.get(ctx).data_value() {
            attrs = attrs.data(Size::DATA, size);
        }
        attrs = attrs.data("kxed-errors-label", ctx.sdui("sdui-tabs-errors"));
        let items = Lazy::new(|s: &mut RenderSink<'_>| {
            for (group, range) in strip.groups.runs() {
                let first = range.start;
                let items = |s: &mut RenderSink<'_>| {
                    for index in range.clone() {
                        let (orig_index, tab) = visible[index];
                        self.render_tab_item(tab, index, orig_index, strip, &ids[index], ctx, s);
                    }
                };
                match group {
                    Some(group) => strip.render_group(group, first, items, s),
                    None => items(s),
                }
            }
        });
        crate::view! {
            <div ..attrs>{items}</div>
        }
        .render_to(sink);
        if detached {
            let owned: Vec<&str> = ids.iter().map(|ids| ids.tab.as_str()).collect();
            let list = named(AttrBag::new().class("kxed-sr-only").role("tablist"))
                .aria("owns", owned.join(" "));
            crate::view! { <span ..list></span> }.render_to(sink);
        }
    }

    /// 没有额外区与新增按钮时页签条就是 tablist 本身；否则包一层横排容器，额外区与新增按钮放在 tablist 之外，tablist 里因此只有页签。
    fn render_bar(
        &self,
        visible: &[(usize, &Tab)],
        strip: &TabStrip<'_>,
        ids: &[Ids],
        label_id: Option<&str>,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let add = self
            .add_action
            .as_ref()
            .filter(|_| self.kind == TabsType::EditableCard);
        if self.extra.is_none() && add.is_none() {
            self.render_list(visible, strip, ids, label_id, ctx, sink);
            return;
        }
        let list = Lazy::new(|s: &mut RenderSink<'_>| {
            self.render_list(visible, strip, ids, label_id, ctx, s);
        });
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

    /// URL 取值先按 slug 匹配，再按原始下标解析；命中不可见项时退回首个可见可用页签。
    fn resolve_active(&self, visible: &[(usize, &Tab)], ctx: &ClosureCtx<'_>) -> usize {
        let first_enabled = || {
            visible
                .iter()
                .position(|(_, tab)| !tab.disabled.get(ctx))
                .unwrap_or(0)
        };
        if self.persist
            && let Some(raw) = query::value(&self.query, &self.url_key(ctx))
        {
            if let Some(index) = visible
                .iter()
                .enumerate()
                .find(|(_, (orig, tab))| tab.slug_value(*orig, ctx) == raw)
                .map(|(index, _)| index)
                .or_else(|| {
                    let parsed = raw.parse::<usize>().ok()?;
                    visible.iter().position(|(orig, _)| *orig == parsed)
                })
            {
                return index;
            }
            let matched_hidden = self
                .tabs
                .iter()
                .enumerate()
                .any(|(index, tab)| tab.slug_value(index, ctx) == raw)
                || raw
                    .parse::<usize>()
                    .is_ok_and(|index| index < self.tabs.len());
            if matched_hidden {
                return first_enabled();
            }
        }
        let requested = self.active.get(ctx);
        visible
            .iter()
            .position(|(orig, _)| *orig == requested)
            .unwrap_or_else(first_enabled)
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
        if !self.persist {
            attrs = attrs
                .attr("x-cloak", "")
                .directive("x-show", format!("active === {index}"));
        }
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            let _language = tab
                .locale
                .clone()
                .map(crate::sdui::rich_text::enter_language);
            let panel_ctx = ctx.shaped_if(active == index);
            let panel_ctx = if self.auto_hide_child_labels.get(ctx) {
                panel_ctx.hiding_child_labels()
            } else {
                panel_ctx
            };
            tab.schema.get(&panel_ctx).render(&panel_ctx, s);
        });
        crate::view! {
            <div ..attrs>{body}</div>
        }
        .render_to(sink);
    }
}
