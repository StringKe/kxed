//! `Section` 的 `<details>` 折叠外壳。

use super::{SECTION_FIELD_ROOT, Section};
use crate::sdui::overlay::help_mark;
use crate::sdui::schema::{ClosureCtx, ElementKind, SchemaComponent};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr};

impl Section {
    pub(super) fn render_disclosure(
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
        let mut description = self
            .description
            .as_ref()
            .map(|d| d.get(ctx))
            .filter(|text| !text.is_empty());
        let help = if self.description_inline || self.heading.get(ctx).is_empty() {
            None
        } else {
            description.take()
        };
        // 带问号时外壳换成 `<section>`：`<summary>` 里不能嵌按钮，问号只能放在 `<details>` 外面。
        let (wrapper, mut attrs) = match help {
            Some(_) => (
                Some(
                    self.shell_attrs(ctx, modifiers, style, false)
                        .class("kxed-section-helped"),
                ),
                AttrBag::new().class("kxed-section-fold"),
            ),
            None => (None, self.shell_attrs(ctx, modifiers, style, true)),
        };
        attrs = attrs.data("livecell-key", format!("section:{key}"));
        if open {
            attrs = attrs.boolean("open", true);
        }
        crate::sdui::bundles::push_sdui_components(sink);
        attrs = attrs
            .attr("x-data", "kxedFold()")
            .data("kxed-fold", path)
            .attr("x-on:toggle", "fold($event)");
        let summary =
            Lazy::new(|s: &mut RenderSink<'_>| self.render_summary(ctx, description.as_deref(), s));
        let body = Lazy::new(|s: &mut RenderSink<'_>| self.render_body(ctx, true, s));
        let (attrs, summary, body) = (&attrs, &summary, &body);
        let details = Lazy::new(|s: &mut RenderSink<'_>| {
            crate::view! {
                <details ..attrs>
                    {summary}
                    {body}
                </details>
            }
            .render_to(s);
        });
        let Some((wrapper, text)) = wrapper.zip(help) else {
            details.render_to(sink);
            return;
        };
        let mark = help_mark(text, format!("section-{key}"), ctx);
        let title = Lazy::new(|s: &mut RenderSink<'_>| self.render_title(ctx, s));
        let mark = Lazy::new(|s: &mut RenderSink<'_>| mark.render_schema(ctx, s));
        let class = format!(
            "{} kxed-section-fold-help",
            ElementKind::SECTION_HEADER.default_classes()
        );
        crate::view! {
            <section ..wrapper>
                {details}
                <div class={class.as_str()}>
                    <div class="kxed-section-title">
                        // 不可见的标题副本把问号顶到真标题后面，换行宽度随它一起变。
                        <span class="kxed-section-fold-ghost">{title}</span>
                        {mark}
                    </div>
                </div>
            </section>
        }
        .render_to(sink);
    }

    fn render_title(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if let Some(icon) = self.icon_html() {
            crate::view! {
                <span class="kxed-section-icon" aria-hidden="true">{PreEscaped(icon)}</span>
            }
            .render_to(sink);
        }
        self.render_heading(&self.heading.get(ctx), ctx, sink);
    }

    /// `<summary>` 只收 phrasing content 与 heading content，说明因此用 `<span>` 而不是 `<p>`。
    fn render_summary(
        &self,
        ctx: &ClosureCtx<'_>,
        description: Option<&str>,
        sink: &mut RenderSink<'_>,
    ) {
        let class = format!(
            "{} {}",
            ElementKind::SECTION_HEADER.default_classes(),
            ElementKind::SECTION_TOGGLE.default_classes()
        );
        let title = Lazy::new(|s: &mut RenderSink<'_>| self.render_title(ctx, s));
        let iconed = self.icon_html().is_some();
        crate::view! {
            <summary class={class.as_str()}>
                @if iconed {
                    <span class="kxed-section-title">{&title}</span>
                } else {
                    {&title}
                }
                @if let Some(text) = description {
                    <span class={ElementKind::SECTION_DESCRIPTION.default_classes()}>{text}</span>
                }
            </summary>
        }
        .render_to(sink);
    }
}
