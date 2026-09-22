//! Tabs：默认形态是纯客户端的 Alpine 局部状态，切换零往返但不可分享也不可回退。
//! `persist_tab` 把当前页签换成 URL 状态，页签变成 `data-livecell-navigate` 链接，
//! 换进程重挂后仍停在同一页。两种形态都渲染全部面板，整张表单因此始终完整提交。

use super::query;
use super::span::{layouts_style, span_declarations, style_attribute, token};
use crate::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ColumnSpan, ElementKind, IntoClosure,
    IntoSchema, Schema, SchemaSource,
};
use crate::{Assets, Html, HtmlA, HtmlButton, HtmlDiv, ToHtml};

pub struct Tab {
    label: Closure<String>,
    slug: Option<Closure<String>>,
    schema: SchemaSource,
    disabled: Closure<bool>,
}

impl Tab {
    pub fn make(label: impl IntoClosure<String>) -> Self {
        Self {
            label: label.into_closure(),
            slug: None,
            schema: Schema::new().into_schema(),
            disabled: Closure::value(false),
        }
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    /// 本页签在 URL 里的取值。缺省是下标，声明之后地址变成可读的 `?settings_tab=security`。
    pub fn slug(mut self, slug: impl IntoClosure<String>) -> Self {
        self.slug = Some(slug.into_closure());
        self
    }

    pub fn disabled(self) -> Self {
        self.disabled_if(true)
    }

    pub fn disabled_if(mut self, disabled: impl IntoClosure<bool>) -> Self {
        self.disabled = disabled.into_closure();
        self
    }

    fn slug_value(&self, index: usize, ctx: &ClosureCtx<'_>) -> String {
        match &self.slug {
            Some(slug) => token(&slug.get(ctx), "tab"),
            None => index.to_string(),
        }
    }
}

pub struct Tabs {
    name: Closure<String>,
    tabs: Vec<Tab>,
    active: Closure<usize>,
    persist: bool,
    path: String,
    query: String,
    span: ColumnSpan,
    assets: Assets,
}

impl Tabs {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            name: name.into_closure(),
            tabs: Vec::new(),
            active: Closure::value(0),
            persist: false,
            path: String::new(),
            query: String::new(),
            span: ColumnSpan::default(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);
    crate::layouts::layout_span_builders!(span);

    pub fn tabs(mut self, tabs: impl IntoIterator<Item = Tab>) -> Self {
        self.tabs.extend(tabs);
        self
    }

    /// 没有 URL 取值时用哪一个页签。
    pub fn active(mut self, active: impl IntoClosure<usize>) -> Self {
        self.active = active.into_closure();
        self
    }

    /// 当前页签进 URL。必须同时用 `location` 交出本次请求的地址，
    /// 否则链接只带得动自己这一个键，同页其他查询参数会在切换时丢掉。
    pub fn persist_tab(mut self) -> Self {
        self.persist = true;
        self
    }

    /// 本次渲染的地址。组件在 mount、Navigate 与 Remount 三条路径上都交同一份，
    /// 页签因此不依赖任何进程内残留。
    pub fn location(mut self, path: impl Into<String>, query: Option<&str>) -> Self {
        self.path = path.into();
        self.query = query
            .unwrap_or_default()
            .trim_start_matches('?')
            .to_string();
        self
    }

    pub fn render(&self) -> Html {
        self.render_with_context(&ClosureCtx::empty())
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let name = token(&self.name.get(ctx), "tabs");
        let active = self.resolve_active(ctx);
        let mut list = HtmlDiv::new()
            .class(ElementKind::TAB_LIST.default_classes())
            .role("tablist");
        let mut panels = Vec::with_capacity(self.tabs.len());
        for (index, tab) in self.tabs.iter().enumerate() {
            let ids = Ids::new(&name, index);
            list = list.child(self.trigger(tab, index, active, &ids, ctx));
            panels.push(self.panel(tab, index, active, &ids, ctx));
        }
        let mut wrapper = HtmlDiv::new().class(ElementKind::TABS.default_classes());
        if !self.persist {
            wrapper = wrapper.attr("x-data", format!("{{active:{active}}}"));
        }
        if let Some(style) = style_attribute(span_declarations(&self.span, ctx)) {
            wrapper = wrapper.attr("style", style);
        }
        let html = wrapper.child(list).children(panels).to_html();
        // 页签链接的样式只有持久化形态才用得到，Alpine 形态的资产集合不变。
        let html = if self.persist {
            html.style(layouts_style())
        } else {
            html
        };
        html.with_assets(&self.assets)
    }

    /// 本组页签在 URL 里占用的键，形如 `settings_tab`。
    pub fn url_key(&self, ctx: &ClosureCtx<'_>) -> String {
        tab_url_key(&self.name.get(ctx))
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

    fn trigger(
        &self,
        tab: &Tab,
        index: usize,
        active: usize,
        ids: &Ids,
        ctx: &ClosureCtx<'_>,
    ) -> Html {
        let selected = active == index;
        let label = Html::text(&tab.label.get(ctx));
        if self.persist && !tab.disabled.get(ctx) {
            let key = self.url_key(ctx);
            let href = query::location(
                &self.path,
                &query::with_value(&self.query, &key, &tab.slug_value(index, ctx)),
            );
            return HtmlA::new()
                .id(&ids.tab)
                .class(ElementKind::TAB.default_classes())
                .class(ElementKind::TAB_LINK.default_classes())
                .role("tab")
                .href(href)
                .data("livecell-navigate", "")
                .aria("selected", selected.to_string())
                .aria("controls", &ids.panel)
                .tabindex(if selected { 0 } else { -1 })
                .child(label)
                .to_html();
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

/// 一组页签在 URL 里占用的键名后缀，完整键形如 `settings_tab`。
pub const TAB_KEY: &str = "tab";

/// 一组页签在 URL 里占用的键。多组页签同页时用组名做前缀隔开。
pub fn tab_url_key(name: &str) -> String {
    format!("{}_{TAB_KEY}", token(name, "tabs"))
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
