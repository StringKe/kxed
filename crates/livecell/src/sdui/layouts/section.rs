//! Section：分节容器，可紧凑、可选外观、可折叠。折叠态放在 Alpine 的 `x-data` 里会被每一次服务端 morph 重新初始化，因此用 `<details>` 拿原生开合，再用 `$set` 把结果暂存进 field store；暂存值随下一次批次与重挂回到服务端，渲染出的 `open` 与浏览器一致。

use super::span::{layouts_style, span_declarations, style_attribute, token, GridColumns};
use crate::sdui::schema::{
    field_api::component_asset_builders, Closure, ClosureCtx, ColumnSpan, ElementKind, IntoClosure,
    IntoSchema, Schema, SchemaSource, Surface,
};
use crate::sdui::{
    Assets, Html, HtmlDetails, HtmlDiv, HtmlH2, HtmlP, HtmlSection, HtmlSpan, HtmlSummary, ToHtml,
};

/// 分节折叠态在 field store 里的顶层命名空间。展开态是可回退的 UI 状态而不是字段值，独占一个顶层键才不会与产品字段撞名，也不会被字段的 dehydrate 带进提交面。
pub const SECTION_FIELD_ROOT: &str = "$section";

pub struct Section {
    key: Option<Closure<String>>,
    heading: Closure<String>,
    description: Option<Closure<String>>,
    collapsed: Closure<bool>,
    collapsible: Closure<bool>,
    compact: Closure<bool>,
    surface: Closure<Surface>,
    schema: SchemaSource,
    children: Vec<Html>,
    columns: GridColumns,
    span: ColumnSpan,
    assets: Assets,
}

impl Section {
    pub fn make(heading: impl IntoClosure<String>) -> Self {
        Self {
            key: None,
            heading: heading.into_closure(),
            description: None,
            collapsed: Closure::value(false),
            collapsible: Closure::value(false),
            compact: Closure::value(false),
            surface: Closure::value(Surface::default()),
            schema: Schema::new().into_schema(),
            children: Vec::new(),
            columns: GridColumns::default(),
            span: ColumnSpan::default(),
            assets: Assets::default(),
        }
    }

    component_asset_builders!(assets);
    crate::sdui::layouts::layout_span_builders!(span);
    crate::sdui::layouts::layout_columns_builders!(columns);

    /// 折叠态在 store 里的键。缺省时由标题规整而来，同页出现同名标题时用它区分开。
    pub fn key(mut self, key: impl IntoClosure<String>) -> Self {
        self.key = Some(key.into_closure());
        self
    }

    pub fn description(mut self, description: impl IntoClosure<String>) -> Self {
        self.description = Some(description.into_closure());
        self
    }

    /// 收紧内边距与行距，供密集排布的次级分节使用。
    pub fn compact(self) -> Self {
        self.compact_if(true)
    }

    pub fn compact_if(mut self, compact: impl IntoClosure<bool>) -> Self {
        self.compact = compact.into_closure();
        self
    }

    /// 容器外观，缺省 `Surface::Auto`：最外层是卡片，嵌在其他容器里是无边框分组。
    pub fn surface(mut self, surface: impl IntoClosure<Surface>) -> Self {
        self.surface = surface.into_closure();
        self
    }

    pub fn collapsible(self) -> Self {
        self.collapsible_if(true)
    }

    pub fn collapsible_if(mut self, collapsible: impl IntoClosure<bool>) -> Self {
        self.collapsible = collapsible.into_closure();
        self
    }

    /// 初始折叠。store 里已有该分节的展开态时以 store 为准，这里只是首次渲染的默认值。
    pub fn collapsed(self) -> Self {
        self.collapsed_if(true)
    }

    pub fn collapsed_if(mut self, collapsed: impl IntoClosure<bool>) -> Self {
        self.collapsed = collapsed.into_closure();
        self.collapsible = Closure::value(true);
        self
    }

    pub fn child(mut self, child: impl Into<Html>) -> Self {
        self.children.push(child.into());
        self
    }

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = Html>) -> Self {
        self.children.extend(children);
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>) -> Html {
        let collapsed = self.collapsed.get(ctx);
        let collapsible = self.collapsible.get(ctx) || collapsed;
        let style = style_attribute(span_declarations(&self.span, ctx));
        let modifiers = self.modifiers(ctx, collapsible);
        let body = self.body(ctx);
        let shell = if collapsible {
            self.disclosure(ctx, &modifiers, style, body, collapsed)
        } else {
            self.static_shell(ctx, &modifiers, style, body)
        };
        // 只有形态修饰真的用上时才带样式表，普通分节的资产集合因此不变。
        let shell = if modifiers.is_empty() {
            shell
        } else {
            shell.style(layouts_style())
        };
        shell.with_assets(&self.assets)
    }

    fn modifiers(&self, ctx: &ClosureCtx<'_>, collapsible: bool) -> Vec<&'static str> {
        let mut classes = Vec::new();
        if self.compact.get(ctx) {
            classes.push(ElementKind::SECTION_COMPACT.default_classes());
        }
        if collapsible {
            classes.push(ElementKind::SECTION_COLLAPSIBLE.default_classes());
        }
        classes
    }

    fn state_key(&self, ctx: &ClosureCtx<'_>) -> String {
        let raw = match &self.key {
            Some(key) => key.get(ctx),
            None => self.heading.get(ctx),
        };
        let key = token(&raw, "section");
        // 纯数字段会被 store 当成数组下标：`$section` 被建成数组，所有分节的写入都落空。
        if key.bytes().all(|byte| byte.is_ascii_digit()) {
            format!("_{key}")
        } else {
            key
        }
    }

    fn body(&self, ctx: &ClosureCtx<'_>) -> Html {
        let mut body = HtmlDiv::new().class(ElementKind::SECTION_BODY.default_classes());
        if let Some(style) = style_attribute(self.columns.declarations(ctx)) {
            body = body
                .class(ElementKind::GRID.default_classes())
                .attr("style", style);
        }
        body.child(self.schema.get(ctx).render(ctx))
            .children(self.children.clone())
            .to_html()
    }

    fn static_shell(
        &self,
        ctx: &ClosureCtx<'_>,
        modifiers: &[&'static str],
        style: Option<String>,
        body: Html,
    ) -> Html {
        let mut header = HtmlDiv::new()
            .class(ElementKind::SECTION_HEADER.default_classes())
            .child(HtmlH2::new().child(Html::text(&self.heading.get(ctx))));
        if let Some(description) = &self.description {
            header = header.child(
                HtmlP::new()
                    .class(ElementKind::SECTION_DESCRIPTION.default_classes())
                    .child(Html::text(&description.get(ctx))),
            );
        }
        let mut section = HtmlSection::new()
            .class(ElementKind::SECTION.default_classes())
            .data(Surface::DATA, self.surface.get(ctx).name());
        for class in modifiers {
            section = section.class(*class);
        }
        if let Some(style) = style {
            section = section.attr("style", style);
        }
        section.child(header).child(body).to_html()
    }

    fn disclosure(
        &self,
        ctx: &ClosureCtx<'_>,
        modifiers: &[&'static str],
        style: Option<String>,
        body: Html,
        collapsed: bool,
    ) -> Html {
        let key = self.state_key(ctx);
        let path = format!("{SECTION_FIELD_ROOT}.{key}");
        let open = ctx
            .get(&path)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(!collapsed);
        let mut details = HtmlDetails::new()
            .class(ElementKind::SECTION.default_classes())
            .data(Surface::DATA, self.surface.get(ctx).name())
            .data("livecell-key", format!("section:{key}"))
            .attr("x-data", "{}")
            .attr("x-on:toggle", format!("$set('{path}', $el.open)"));
        for class in modifiers {
            details = details.class(*class);
        }
        if let Some(style) = style {
            details = details.attr("style", style);
        }
        if open {
            details = details.open();
        }
        details.child(self.summary(ctx)).child(body).to_html()
    }

    /// `<summary>` 只收 phrasing content 与 heading content，说明因此用 `<span>` 而不是 `<p>`。
    fn summary(&self, ctx: &ClosureCtx<'_>) -> HtmlSummary {
        let mut summary = HtmlSummary::new()
            .class(ElementKind::SECTION_HEADER.default_classes())
            .class(ElementKind::SECTION_TOGGLE.default_classes())
            .child(HtmlH2::new().child(Html::text(&self.heading.get(ctx))));
        if let Some(description) = &self.description {
            summary = summary.child(
                HtmlSpan::new()
                    .class(ElementKind::SECTION_DESCRIPTION.default_classes())
                    .child(Html::text(&description.get(ctx))),
            );
        }
        summary
    }
}
