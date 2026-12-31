//! `Section` 的渲染入口、静态卡片与正文，含业务条件传播与页眉/操作/页脚槽位；折叠外壳在 `disclosure`。

use super::Section;
use crate::sdui::layouts::span::{
    effective_condition, render_children, span_declarations, state_segment, style_attribute,
};
use crate::sdui::overlay::help_mark;
use crate::sdui::schema::{
    ClosureCtx, Condition, ElementKind, SchemaComponent, Surface, nested::collecting_hidden, shape,
};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr, push_assets};

/// 按条件开合的一块内容；首屏按服务端求值结果隐藏，Alpine 接管前不闪一下。
pub(crate) fn toggled(condition: &Condition, attrs: AttrBag, ctx: &ClosureCtx<'_>) -> AttrBag {
    let mut attrs = condition.toggle(attrs.attr("x-data", "{}"), ctx);
    if !condition.matches_for_x_show(ctx) {
        attrs = attrs.attr("style", "display:none");
    }
    attrs
}

impl Section {
    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let section_cond = effective_condition(ctx, self.visible_when.as_ref());
        let section_ctx = section_cond
            .as_ref()
            .map(|cond| ctx.with_condition(cond))
            .unwrap_or(*ctx);
        if !self.visible.get(ctx) {
            self.actions_slot(ctx);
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
        // 折叠分节总写标题；其余分节藏掉标题时图标也不出。
        let iconed = self.icon.is_some() && (self.show_heading || collapsible);
        let active_ctx = &section_ctx
            .shaped_if(!collapsed)
            .under_section_icon_if(iconed);
        if collapsible {
            self.render_disclosure(active_ctx, &modifiers, style, collapsed, sink);
        } else {
            self.render_static_shell(active_ctx, &modifiers, style, sink);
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

    pub(super) fn icon_html(&self) -> Option<&str> {
        self.icon.as_ref().map(|icon| icon.0.as_str())
    }

    /// 标题、徽标与短注包在一起，窄屏下随标题换行，不挤到右侧操作区。徽标与短注都没有时只有 `<h2>`。
    pub(super) fn render_heading(
        &self,
        heading: &str,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let badge = self
            .heading_badge
            .as_ref()
            .filter(|badge| !badge.is_blank(ctx));
        let note = self
            .heading_note
            .as_ref()
            .map(|note| note.get(ctx))
            .filter(|text| !text.trim().is_empty());
        if badge.is_none() && note.is_none() {
            crate::view! { <h2>{heading}</h2> }.render_to(sink);
            return;
        }
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            if let Some(badge) = badge {
                badge.render_schema(ctx, s);
            }
        });
        crate::view! {
            <span class="kxed-section-heading">
                <h2>{heading}</h2>
                {body}
                @if let Some(ref text) = note {
                    <span class="kxed-section-note">{text}</span>
                }
            </span>
        }
        .render_to(sink);
    }

    pub(super) fn state_key(&self, ctx: &ClosureCtx<'_>) -> String {
        let raw = match &self.key {
            Some(key) => key.get(ctx),
            None => self.heading.get(ctx),
        };
        state_segment(&raw, "section")
    }

    pub(super) fn shell_attrs(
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
            attrs = condition.toggle(attrs, ctx);
        }
        if let Some(style) = style {
            attrs = attrs.attr("style", style);
        }
        attrs
    }

    fn render_header_slots(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let ctx = &ctx.shaped_if(false);
        if let Some(actions) = self.actions_slot(ctx) {
            actions.render(ctx, sink);
        }
        if let Some(header) = &self.header {
            header.render(ctx, sink);
        }
    }

    /// `leading_actions` 为真时标题后的操作区排在正文最前面，折叠分节用它；包一层是为了在默认两列的正文里独占一行。
    pub(super) fn render_body(
        &self,
        ctx: &ClosureCtx<'_>,
        leading_actions: bool,
        sink: &mut RenderSink<'_>,
    ) {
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
            attrs = condition.toggle(attrs.attr("x-data", "{}"), ctx);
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
                if let Some(actions) = self.actions_slot(slot_ctx) {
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
                attrs = toggled(condition, attrs, header_ctx);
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
        if let Some(actions) = self.actions_slot(slot_ctx) {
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
        let icon = self.icon_html().filter(|_| heading.is_some());
        let has_title_row = mark.is_some() || has_actions || icon.is_some();
        let heading_view = Lazy::new(|s: &mut RenderSink<'_>| {
            if let Some(heading) = &heading {
                self.render_heading(heading, ctx, s);
            }
        });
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
                                @if let Some(icon) = icon {
                                    <span class="kxed-section-icon" aria-hidden="true">{PreEscaped(icon)}</span>
                                }
                                {&heading_view}
                                {title}
                                @if let Some(ref html) = actions_html {
                                    <div class="kxed-section-suffix">{PreEscaped(html.as_str())}</div>
                                }
                            </div>
                        } else {
                            {&heading_view}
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
}
