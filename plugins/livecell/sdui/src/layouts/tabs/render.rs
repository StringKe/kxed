//! 页签的 DOM：页签条（可选的额外区与新增按钮）、每个页签的触发器与关闭按钮、全部面板。

use super::{Tab, TabPlacement, Tabs, TabsType};
use crate::layouts::query;
use crate::layouts::span::{layouts_style, span_declarations, style_attribute, token};
use crate::schema::{ClosureCtx, ElementKind};
use crate::{Html, HtmlA, HtmlButton, HtmlDiv, HtmlSpan, ToHtml};

/// 方向键在可用页签之间移动焦点，Home 与 End 跳到两端；横向条用左右键，纵向条用上下键。
/// 只移动焦点不切换页签，Enter 与 Space 经原生 click 切换，与 WAI-ARIA 的手动激活一致。
const ARROW_KEYS: &str = "const tabs = [...$el.querySelectorAll('[role=tab]:not([disabled])')]; const index = tabs.indexOf(document.activeElement); if (index < 0) return; const vertical = $el.getAttribute('aria-orientation') === 'vertical'; const step = { ArrowRight: vertical ? 0 : 1, ArrowLeft: vertical ? 0 : -1, ArrowDown: vertical ? 1 : 0, ArrowUp: vertical ? -1 : 0 }[$event.key]; const target = $event.key === 'Home' ? tabs[0] : $event.key === 'End' ? tabs.at(-1) : step ? tabs[(index + step + tabs.length) % tabs.length] : null; if (target) { $event.preventDefault(); target.focus() }";

impl Tabs {
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let name = token(&self.name.get(ctx), "tabs");
        let active = self.resolve_active(ctx);
        let mut list = HtmlDiv::new()
            .class(ElementKind::TAB_LIST.default_classes())
            .role("tablist")
            .attr("x-on:keydown", ARROW_KEYS);
        if self.persist {
            list = list.attr("x-data", "{}");
        }
        if self.placement.vertical() {
            list = list.aria("orientation", "vertical");
        }
        let mut panels = Vec::with_capacity(self.tabs.len());
        for (index, tab) in self.tabs.iter().enumerate() {
            let ids = Ids::new(&name, index);
            list = list.child(self.tab_item(tab, index, active, &ids, ctx));
            panels.push(self.panel(tab, index, active, &ids, ctx));
        }
        let mut wrapper = HtmlDiv::new().class(ElementKind::TABS.default_classes());
        let styled = self.kind != TabsType::Line
            || self.placement != TabPlacement::Top
            || self.extra.is_some();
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
        let html = wrapper
            .child(self.bar(list, ctx))
            .children(panels)
            .to_html();
        // 页签链接与各种变体的样式只有用到时才带上，默认 Alpine 形态的资产集合不变。
        let html = if self.persist || styled {
            html.style(layouts_style())
                .style(crate::style!(file: "assets/tabs.css"))
        } else {
            html
        };
        html.with_assets(&self.assets)
    }

    /// 没有额外区与新增按钮时页签条就是 tablist 本身；否则包一层横排容器，
    /// 额外区与新增按钮放在 tablist 之外，tablist 里因此只有页签。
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
                            .child(Html::text("+")),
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

    /// 关闭按钮与页签是兄弟节点：按钮不能嵌进 role="tab" 的按钮里。包装层是 presentation，
    /// tablist 的可访问子树里仍然只有页签。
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
                    .aria("label", format!("{} {label}", self.close_label.get(ctx)))
                    .data("livecell-click", action)
                    .data("livecell-params", params)
                    .child(
                        HtmlSpan::new()
                            .aria("hidden", "true")
                            .child(Html::text("\u{00d7}")),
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
        // 关闭按钮移出了 Tab 顺序，键盘用户在页签上按 Delete 关闭，读屏软件经 aria-keyshortcuts 得知。
        let delete = "$el.nextElementSibling?.click()";
        if self.persist && !tab.disabled.get(ctx) {
            let key = self.url_key(ctx);
            let href = query::location(
                &self.path,
                &query::with_value(&self.query, &key, &tab.slug_value(index, ctx)),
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
                link = link
                    .aria("keyshortcuts", "Delete")
                    .attr("x-on:keydown.delete.prevent", delete);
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
            button = button
                .aria("keyshortcuts", "Delete")
                .attr("x-on:keydown.delete.prevent", delete);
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
