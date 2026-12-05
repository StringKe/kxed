//! 页签的 DOM：页签条（可选的额外区与新增按钮）、每个页签的触发器与关闭按钮、全部面板。

use super::{Tab, Tabs, TabsType};
use crate::sdui::layouts::query;
use crate::sdui::layouts::span::{span_declarations, style_attribute, token};
use crate::sdui::schema::{ClosureCtx, ElementKind, Size, Surface};
use crate::sdui::{Html, HtmlA, HtmlButton, HtmlDiv, HtmlSpan, ToHtml};

impl Tabs {
    /// 方向键、Home/End 与 Delete 由 runtime 的 `data-livecell-tabs` 处理：只移动焦点不切换页签，Enter 与 Space 经原生 click 切换，与 WAI-ARIA 的手动激活一致；同一扩展把 ink 移到选中页签下。
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let name = token(&self.name.get(ctx), "tabs");
        let active = self.resolve_active(ctx);
        let mut list = HtmlDiv::new()
            .class(ElementKind::TAB_LIST.default_classes())
            .role("tablist")
            .data("livecell-tabs", "");
        if self.placement.vertical() {
            list = list.aria("orientation", "vertical");
        }
        if let Some(size) = self.size.get(ctx).data_value() {
            list = list.data(Size::DATA, size);
        }
        let mut panels = Vec::with_capacity(self.tabs.len());
        for (index, tab) in self.tabs.iter().enumerate() {
            let ids = Ids::new(&name, index);
            list = list.child(self.tab_item(tab, index, active, &ids, ctx));
            panels.push(self.panel(tab, index, active, &ids, ctx));
        }
        // 卡片形态靠外框标出选中项，只有下划线形态带滑动的 ink。
        if self.kind == TabsType::Line {
            list = list.child(HtmlSpan::new().class("kxed-tab-ink").aria("hidden", "true"));
        }
        let mut wrapper = HtmlDiv::new()
            .class(ElementKind::TABS.default_classes())
            .data(Surface::DATA, self.surface.get(ctx).name());
        match self.kind {
            TabsType::Line => {}
            TabsType::Card => wrapper = wrapper.class("kxed-tabs-card"),
            TabsType::EditableCard => {
                wrapper = wrapper.class("kxed-tabs-card").class("kxed-tabs-editable")
            }
        }
        if let Some(class) = self.placement.class() {
            wrapper = wrapper.class(class);
        }
        if !self.persist {
            wrapper = wrapper.attr("x-data", format!("{{active:{active}}}"));
        }
        if let Some(style) = style_attribute(span_declarations(&self.span, ctx)) {
            wrapper = wrapper.attr("style", style);
        }
        wrapper
            .child(self.bar(list, ctx))
            .children(panels)
            .to_html()
            .style(crate::sdui::style!(file: "assets/tabs.css"))
            .with_assets(&self.assets)
    }

    /// 没有额外区与新增按钮时页签条就是 tablist 本身；否则包一层横排容器，额外区与新增按钮放在 tablist 之外，tablist 里因此只有页签。
    fn bar(&self, list: HtmlDiv, ctx: &ClosureCtx<'_>) -> Html {
        let add = self
            .add_action
            .as_ref()
            .filter(|_| self.kind == TabsType::EditableCard);
        if self.extra.is_none() && add.is_none() {
            return list.to_html();
        }
        let mut bar = HtmlDiv::new().class("kxed-tab-bar").child(list);
        if let Some(action) = add {
            let label = self.add_label.get(ctx);
            bar = bar.child(
                HtmlButton::new()
                    .class("kxed-tab-add")
                    .r#type("button")
                    .aria("label", &label)
                    .data("livecell-click", action)
                    .child(
                        HtmlSpan::new()
                            .aria("hidden", "true")
                            .child(crate::sdui::icons::plus()),
                    ),
            );
        }
        if let Some(extra) = &self.extra {
            bar = bar.child(HtmlDiv::new().class("kxed-tab-extra").child(extra.get(ctx)));
        }
        bar.to_html()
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
    fn tab_item(
        &self,
        tab: &Tab,
        index: usize,
        active: usize,
        ids: &Ids,
        ctx: &ClosureCtx<'_>,
    ) -> Html {
        let close = self.close_action.as_ref().filter(|_| {
            self.kind == TabsType::EditableCard && tab.closable.get(ctx) && !tab.disabled.get(ctx)
        });
        let Some(action) = close else {
            return self.trigger(tab, index, active, ids, ctx, false);
        };
        let label = tab.label.get(ctx);
        let params =
            serde_json::to_string(&[tab.slug_value(index, ctx)]).expect("tab params serialize");
        HtmlSpan::new()
            .class("kxed-tab-item")
            .role("presentation")
            .child(self.trigger(tab, index, active, ids, ctx, true))
            .child(
                HtmlButton::new()
                    .class("kxed-tab-close")
                    .r#type("button")
                    .tabindex(-1)
                    .aria("hidden", "true")
                    .aria("label", format!("{} {label}", self.close_label.get(ctx)))
                    .data("livecell-click", action)
                    .data("livecell-params", params)
                    .child(
                        HtmlSpan::new()
                            .aria("hidden", "true")
                            .child(crate::sdui::close_icon()),
                    ),
            )
            .to_html()
    }

    fn trigger(
        &self,
        tab: &Tab,
        index: usize,
        active: usize,
        ids: &Ids,
        ctx: &ClosureCtx<'_>,
        closable: bool,
    ) -> Html {
        let selected = active == index;
        let label = Html::text(&tab.label.get(ctx));
        // 关闭按钮移出了 Tab 顺序，键盘用户在页签上按 Delete 点击紧随其后的关闭按钮，读屏软件经 aria-keyshortcuts 得知。
        if self.persist && !tab.disabled.get(ctx) {
            let key = self.url_key(ctx);
            let href = query::location(
                &self.path,
                &query::replace_value(&self.query, &key, &tab.slug_value(index, ctx)),
            );
            let mut link = HtmlA::new()
                .id(&ids.tab)
                .class(ElementKind::TAB.default_classes())
                .class(ElementKind::TAB_LINK.default_classes())
                .role("tab")
                .href(href)
                .data("livecell-navigate", "")
                .aria("selected", selected.to_string())
                .aria("controls", &ids.panel)
                .tabindex(if selected { 0 } else { -1 })
                .child(label);
            if closable {
                link = link.aria("keyshortcuts", "Delete");
            }
            return link.to_html();
        }
        let mut button = HtmlButton::new()
            .id(&ids.tab)
            .class(ElementKind::TAB.default_classes())
            .r#type("button")
            .role("tab")
            .aria("selected", selected.to_string())
            .aria("controls", &ids.panel)
            .tabindex(if selected { 0 } else { -1 })
            .child(label);
        if tab.disabled.get(ctx) {
            return button.disabled().to_html();
        }
        if !self.persist {
            button = button
                .attr("x-bind:aria-selected", format!("active === {index}"))
                .attr("x-bind:tabindex", format!("active === {index} ? 0 : -1"))
                .attr("x-on:click", format!("active = {index}"));
        }
        if closable {
            button = button.aria("keyshortcuts", "Delete");
        }
        button.to_html()
    }

    fn panel(
        &self,
        tab: &Tab,
        index: usize,
        active: usize,
        ids: &Ids,
        ctx: &ClosureCtx<'_>,
    ) -> Html {
        let mut panel = HtmlDiv::new()
            .id(&ids.panel)
            .class(ElementKind::TAB_PANEL.default_classes())
            .role("tabpanel")
            .aria("labelledby", &ids.tab);
        panel = if self.persist {
            panel.hidden(active != index)
        } else {
            panel
                .attr("x-cloak", "")
                .attr("x-show", format!("active === {index}"))
        };
        panel.child(tab.schema.get(ctx).render(ctx)).to_html()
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
