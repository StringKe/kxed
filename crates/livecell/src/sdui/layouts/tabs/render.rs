//! 页签的 DOM：页签条（可选的额外区与新增按钮）、每个页签的触发器与关闭按钮、全部面板。

use super::{Tab, Tabs, TabsType};
use crate::sdui::layouts::query;
use crate::sdui::layouts::span::{span_declarations, style_attribute, token};
use crate::sdui::schema::{ClosureCtx, ElementKind, Size, Surface};
use crate::sdui::{push_assets, push_style, write_el, AttrBag, AttrBagExt, RenderSink};

impl Tabs {
    /// 方向键、Home/End 与 Delete 由 runtime 的 `data-livecell-tabs` 处理：只移动焦点不切换页签，Enter 与 Space 经原生 click 切换，与 WAI-ARIA 的手动激活一致；同一扩展把 ink 移到选中页签下。
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let name = token(&self.name.get(ctx), "tabs");
        let active = self.resolve_active(ctx);
        let ids: Vec<Ids> = (0..self.tabs.len())
            .map(|index| Ids::new(&name, index))
            .collect();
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
            attrs = attrs.attr("x-data", format!("{{active:{active}}}"));
        }
        if let Some(style) = style_attribute(span_declarations(&self.span, ctx)) {
            attrs = attrs.attr("style", style);
        }
        write_el(sink, "div", &attrs, |s| {
            self.render_bar(active, &ids, ctx, s);
            for (index, tab) in self.tabs.iter().enumerate() {
                self.render_panel(tab, index, active, &ids[index], ctx, s);
            }
        });
        push_style(sink, crate::sdui::style!(file: "assets/tabs.css"));
        push_assets(sink, &self.assets);
    }

    fn render_list(
        &self,
        active: usize,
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
        write_el(sink, "div", &attrs, |s| {
            for (index, tab) in self.tabs.iter().enumerate() {
                self.render_tab_item(tab, index, active, &ids[index], ctx, s);
            }
            // 卡片形态靠外框标出选中项，只有下划线形态带滑动的 ink。
            if self.kind == TabsType::Line {
                let ink_attrs = AttrBag::new()
                    .class("kxed-tab-ink")
                    .aria("hidden", "true");
                write_el(s, "span", &ink_attrs, |_| {});
            }
        });
    }

    /// 没有额外区与新增按钮时页签条就是 tablist 本身；否则包一层横排容器，额外区与新增按钮放在 tablist 之外，tablist 里因此只有页签。
    fn render_bar(
        &self,
        active: usize,
        ids: &[Ids],
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let add = self
            .add_action
            .as_ref()
            .filter(|_| self.kind == TabsType::EditableCard);
        if self.extra.is_none() && add.is_none() {
            self.render_list(active, ids, ctx, sink);
            return;
        }
        let bar_attrs = AttrBag::new().class("kxed-tab-bar");
        write_el(sink, "div", &bar_attrs, |s| {
            self.render_list(active, ids, ctx, s);
            if let Some(action) = add {
                let label = self.add_label.get(ctx);
                let btn_attrs = AttrBag::new()
                    .class("kxed-tab-add")
                    .aria("label", &label)
                    .data("livecell-click", action)
                    .attr("type", "button");
                let icon = crate::sdui::icons::plus();
                write_el(s, "button", &btn_attrs, |s2| {
                    let span_attrs = AttrBag::new().aria("hidden", "true");
                    write_el(s2, "span", &span_attrs, |s3| s3.buf.push_raw(&icon.0));
                });
            }
            if let Some(extra) = &self.extra {
                let extra_attrs = AttrBag::new().class("kxed-tab-extra");
                let html = extra.get(ctx);
                write_el(s, "div", &extra_attrs, |s2| s2.buf.push_raw(&html.0));
            }
        });
    }

    fn resolve_active(&self, ctx: &ClosureCtx<'_>) -> usize {
        let last = self.tabs.len().saturating_sub(1);
        if self.persist {
            if let Some(raw) = query::value(&self.query, &self.url_key(ctx)) {
                if let Some(index) = self.index_of(&raw, ctx) {
                    return index.min(last);
                }
            }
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
        active: usize,
        ids: &Ids,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let close = self.close_action.as_ref().filter(|_| {
            self.kind == TabsType::EditableCard && tab.closable.get(ctx) && !tab.disabled.get(ctx)
        });
        let Some(action) = close else {
            self.render_trigger(tab, index, active, ids, ctx, false, sink);
            return;
        };
        let label = tab.label.get(ctx);
        let params =
            serde_json::to_string(&[tab.slug_value(index, ctx)]).expect("tab params serialize");
        let item_attrs = AttrBag::new()
            .class("kxed-tab-item")
            .role("presentation");
        write_el(sink, "span", &item_attrs, |s| {
            self.render_trigger(tab, index, active, ids, ctx, true, s);
            let close_attrs = AttrBag::new()
                .class("kxed-tab-close")
                .attr("type", "button")
                .tabindex(-1)
                .aria("hidden", "true")
                .aria("label", format!("{} {label}", self.close_label.get(ctx)))
                .data("livecell-click", action)
                .data("livecell-params", params);
            let icon = crate::sdui::icons::x();
            write_el(s, "button", &close_attrs, |s2| {
                let span_attrs = AttrBag::new().aria("hidden", "true");
                write_el(s2, "span", &span_attrs, |s3| s3.buf.push_raw(&icon.0));
            });
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn render_trigger(
        &self,
        tab: &Tab,
        index: usize,
        active: usize,
        ids: &Ids,
        ctx: &ClosureCtx<'_>,
        closable: bool,
        sink: &mut RenderSink<'_>,
    ) {
        let selected = active == index;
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
            if closable {
                attrs = attrs.aria("keyshortcuts", "Delete");
            }
            write_el(sink, "a", &attrs, |s| s.buf.push_escaped(&label));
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
        if tab.disabled.get(ctx) {
            attrs = attrs.boolean("disabled", true);
            write_el(sink, "button", &attrs, |s| s.buf.push_escaped(&label));
            return;
        }
        if !self.persist {
            attrs = attrs
                .attr("x-bind:aria-selected", format!("active === {index}"))
                .attr("x-bind:tabindex", format!("active === {index} ? 0 : -1"))
                .attr("x-on:click", format!("active = {index}"));
        }
        if closable {
            attrs = attrs.aria("keyshortcuts", "Delete");
        }
        write_el(sink, "button", &attrs, |s| s.buf.push_escaped(&label));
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
                .attr("x-show", format!("active === {index}"));
        }
        write_el(sink, "div", &attrs, |s| {
            tab.schema.get(ctx).render(ctx, s);
        });
    }
}

struct Ids {
    tab: String,
    panel: String,
}

impl Ids {
    fn new(name: &str, index: usize) -> Self {
        Self {
            tab: format!("{name}-tab-{index}"),
            panel: format!("{name}-panel-{index}"),
        }
    }
}
