//! `Section` 的静态卡片与 `<details>` 折叠外壳渲染，含业务条件传播与页眉/操作/页脚槽位。

use super::{SECTION_FIELD_ROOT, Section};
use crate::sdui::layouts::span::{
    effective_condition, layouts_style, render_children, span_declarations, state_segment,
    style_attribute,
};
use crate::sdui::overlay::help_mark;
use crate::sdui::schema::{
    ClosureCtx, ElementKind, SchemaComponent, Surface, nested::collecting_hidden, shape,
};
use crate::sdui::{
    AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr, push_assets, push_style,
};

impl Section {
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let section_cond = effective_condition(ctx, self.visible_when.as_ref());
        let section_ctx = section_cond
            .as_ref()
            .map(|cond| ctx.with_condition(cond))
            .unwrap_or(*ctx);
        if !self.visible.get(ctx) {
            if collecting_hidden(ctx) {
                self.render_header_slots(&section_ctx, sink);
                let body_cond = effective_condition(&section_ctx, self.body_visible_when.as_ref());
                let body_ctx = body_cond
                    .as_ref()
                    .map(|cond| section_ctx.with_condition(cond))
                    .unwrap_or(section_ctx);
                render_children(&self.schema, &self.children, &body_ctx, sink);
                if let Some(footer) = &self.footer {
                    footer.render(&body_ctx, sink);
                }
            }
            return;
        }
        let collapsed = self.collapsed.get(&section_ctx);
        let collapsible = self.collapsible.get(&section_ctx) || collapsed;
        let mut declarations = span_declarations(&self.span, &section_ctx);
        if let Some(condition) = &self.visible_when
            && !condition.matches_for_x_show(ctx)
        {
            declarations.push("display:none".to_string());
        }
        let style = style_attribute(declarations);
        let modifiers = self.modifiers(&section_ctx, collapsible);
        let block = shape::Block::section(self.show_heading, collapsible, collapsed);
        let look = (
            self.surface.get(&section_ctx),
            self.compact.get(&section_ctx),
        );
        let _shape = shape::open_as(&section_ctx, block, look, &self.columns, &self.span);
        let active_ctx = &section_ctx.shaped_if(!collapsed);
        if collapsible {
            self.render_disclosure(active_ctx, &modifiers, style, collapsed, sink);
        } else {
            self.render_static_shell(active_ctx, &modifiers, style, sink);
        }
        // 只有形态修饰真的用上时才带样式表，普通分节的资产集合因此不变。
        if !modifiers.is_empty() || self.footer.is_some() {
            push_style(sink, layouts_style());
        }
        push_assets(sink, &self.assets);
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
        state_segment(&raw, "section")
    }

    fn shell_attrs(
        &self,
        ctx: &ClosureCtx<'_>,
        modifiers: &[&'static str],
        style: Option<String>,
        has_x_data: bool,
    ) -> AttrBag {
        let mut attrs = AttrBag::new()
            .class(ElementKind::SECTION.default_classes())
            .data(Surface::DATA, self.surface.get(ctx).name());
        for class in modifiers {
            attrs = attrs.class(*class);
        }
        if let Some(condition) = &self.visible_when {
            if !has_x_data {
                attrs = attrs.attr("x-data", "{}");
            }
            attrs = attrs.attr("x-show", condition.expression(ctx));
        }
        if let Some(style) = style {
            attrs = attrs.attr("style", style);
        }
        attrs
    }

    fn render_header_slots(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let ctx = &ctx.shaped_if(false);
        if let Some(actions) = &self.header_actions {
            actions.render(ctx, sink);
        }
        if let Some(header) = &self.header {
            header.render(ctx, sink);
        }
    }

    /// `leading_actions` 为真时标题后的操作区排在正文最前面，折叠分节用它；包一层是为了在默认两列的正文里独占一行。
    fn render_body(&self, ctx: &ClosureCtx<'_>, leading_actions: bool, sink: &mut RenderSink<'_>) {
        let body_cond = effective_condition(ctx, self.body_visible_when.as_ref());
        let body_ctx = body_cond
            .as_ref()
            .map(|cond| ctx.with_condition(cond))
            .unwrap_or(*ctx);
        let mut attrs = AttrBag::new().class(ElementKind::SECTION_BODY.default_classes());
        let mut declarations = self.columns.declarations(&body_ctx);
        if !declarations.is_empty() {
            attrs = attrs.class(ElementKind::GRID.default_classes());
        }
        if let Some(condition) = &self.body_visible_when {
            attrs = attrs
                .attr("x-data", "{}")
                .attr("x-show", condition.expression(ctx));
            // 首屏按服务端求值结果隐藏，Alpine 接管前不闪一下正文。
            if !condition.matches_for_x_show(ctx) {
                declarations.push("display:none".to_string());
            }
        }
        if let Some(style) = style_attribute(declarations) {
            attrs = attrs.attr("style", style);
        }
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            if leading_actions {
                let slot_ctx = &ctx.shaped_if(false);
                if let Some(actions) = &self.header_actions {
                    actions.render_non_empty(slot_ctx, s, |html, inner| {
                        crate::view! {
                            <div style="--kxed-span-full:1/-1">{PreEscaped(html)}</div>
                        }
                        .render_to(inner);
                    });
                }
                if let Some(header) = &self.header {
                    header.render_non_empty(slot_ctx, s, |html, inner| {
                        crate::view! {
                            <div class="kxed-section-header-extra" style="--kxed-span-full:1/-1">{PreEscaped(html)}</div>
                        }
                        .render_to(inner);
                    });
                }
            }
            render_children(&self.schema, &self.children, &body_ctx, s);
        });
        crate::view! {
            <div ..attrs>{body}</div>
        }
        .render_to(sink);
        self.render_footer(ctx, &body_ctx, sink);
    }

    fn render_footer(
        &self,
        header_ctx: &ClosureCtx<'_>,
        body_ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let Some(footer) = &self.footer else {
            return;
        };
        footer.render_non_empty(body_ctx, sink, |html, s| {
            let mut attrs = AttrBag::new().class(ElementKind::SECTION_FOOTER.default_classes());
            if let Some(condition) = &self.body_visible_when {
                attrs = attrs
                    .attr("x-data", "{}")
                    .attr("x-show", condition.expression(header_ctx));
                if !condition.matches_for_x_show(header_ctx) {
                    attrs = attrs.attr("style", "display:none");
                }
            }
            crate::view! {
                <div ..attrs>{PreEscaped(html)}</div>
            }
            .render_to(s);
        });
    }

    fn render_static_shell(
        &self,
        ctx: &ClosureCtx<'_>,
        modifiers: &[&'static str],
        style: Option<String>,
        sink: &mut RenderSink<'_>,
    ) {
        let attrs = self.shell_attrs(ctx, modifiers, style, false);
        let heading = self
            .show_heading
            .then(|| self.heading.get(ctx))
            .filter(|text| !text.is_empty());
        let mut description = self
            .description
            .as_ref()
            .map(|d| d.get(ctx))
            .filter(|text| !text.is_empty());
        let slot_ctx = &ctx.shaped_if(false);
        let mut actions_html = None;
        if let Some(actions) = &self.header_actions {
            actions.render_non_empty(slot_ctx, sink, |html, _| {
                actions_html = Some(html.to_owned());
            });
        }
        let mut custom_header_html = None;
        if let Some(header) = &self.header {
            header.render_non_empty(slot_ctx, sink, |html, _| {
                custom_header_html = Some(html.to_owned());
            });
        }
        let has_actions = actions_html.is_some();
        let has_custom_header = custom_header_html.is_some();
        let has_header =
            heading.is_some() || description.is_some() || has_actions || has_custom_header;
        let mark = if heading.is_some() && !self.description_inline {
            let key = format!("section-{}", self.state_key(ctx));
            description.take().map(|text| help_mark(text, key, ctx))
        } else {
            None
        };
        let has_title_row = mark.is_some() || has_actions;
        let body = Lazy::new(|s: &mut RenderSink<'_>| self.render_body(ctx, false, s));
        let title = Lazy::new(|s: &mut RenderSink<'_>| {
            if let Some(mark) = &mark {
                mark.render_schema(ctx, s);
            }
        });
        crate::view! {
            <section ..attrs>
                @if has_header {
                    <div class={ElementKind::SECTION_HEADER.default_classes()}>
                        @if has_title_row {
                            <div class="kxed-section-title">
                                @if let Some(ref heading) = heading { <h2>{heading}</h2> }
                                {title}
                                @if let Some(ref html) = actions_html {
                                    <div class="kxed-section-suffix">{PreEscaped(html.as_str())}</div>
                                }
                            </div>
                        } else {
                            @if let Some(ref heading) = heading { <h2>{heading}</h2> }
                        }
                        @if let Some(ref text) = description {
                            <p class={ElementKind::SECTION_DESCRIPTION.default_classes()}>{text}</p>
                        }
                        @if let Some(ref html) = custom_header_html {
                            <div class="kxed-section-header-extra">{PreEscaped(html.as_str())}</div>
                        }
                    </div>
                }
                {body}
            </section>
        }
        .render_to(sink);
    }

    fn render_disclosure(
        &self,
        ctx: &ClosureCtx<'_>,
        modifiers: &[&'static str],
        style: Option<String>,
        collapsed: bool,
        sink: &mut RenderSink<'_>,
    ) {
        let key = self.state_key(ctx);
        let path = format!("{SECTION_FIELD_ROOT}.{key}");
        let open = ctx
            .get(&path)
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(!collapsed);
        let mut attrs = self
            .shell_attrs(ctx, modifiers, style, true)
            .data("livecell-key", format!("section:{key}"));
        if open {
            attrs = attrs.boolean("open", true);
        }
        attrs = attrs
            .attr("x-data", "{}")
            .data("kxed-fold", &path)
            .attr("x-on:toggle", format!("$set('{path}', $el.open)"));
        let summary = Lazy::new(|s: &mut RenderSink<'_>| self.render_summary(ctx, s));
        let body = Lazy::new(|s: &mut RenderSink<'_>| self.render_body(ctx, true, s));
        crate::view! {
            <details ..attrs>
                {summary}
                {body}
            </details>
        }
        .render_to(sink);
    }

    /// `<summary>` 只收 phrasing content 与 heading content，说明因此用 `<span>` 而不是 `<p>`。
    fn render_summary(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let class = format!(
            "{} {}",
            ElementKind::SECTION_HEADER.default_classes(),
            ElementKind::SECTION_TOGGLE.default_classes()
        );
        let heading = self.heading.get(ctx);
        let description = self
            .description
            .as_ref()
            .map(|d| d.get(ctx))
            .filter(|text| !text.is_empty());
        crate::view! {
            <summary class={class.as_str()}>
                <h2>{heading}</h2>
                @if let Some(ref text) = description {
                    <span class={ElementKind::SECTION_DESCRIPTION.default_classes()}>{text}</span>
                }
            </summary>
        }
        .render_to(sink);
    }
}
