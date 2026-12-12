//! 字段外壳的排版：内容槽位、label、hint、helper、error 与复制按钮。

use super::{resolved, PreparedField};
use crate::sdui::overlay::tooltip_id;
use crate::sdui::schema::field::{humanize, FieldChrome};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, SchemaComponent};
use crate::sdui::{
    render_to_string, write_el, AttrBag, AttrBagExt, OverlayPlacement, RenderSink, RenderSsr,
    Tooltip,
};

const FIELD_COPY: ElementKind = ElementKind::new("kxed-field-copy");

impl PreparedField<'_> {
    pub(super) fn render_with_chrome(
        &self,
        control: &impl RenderSsr,
        chrome: FieldChrome,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        if !matches!(chrome, FieldChrome::Input) {
            control.render_to(sink);
            return;
        }
        let attrs = AttrBag::new().class(ElementKind::INPUT_WRAP.default_classes());
        write_el(sink, "div", &attrs, |s| {
            if let Some(prefix) = &self.field.prefix {
                render_affix(&prefix.get(ctx), s);
            }
            control.render_to(s);
            if let Some(suffix) = &self.field.suffix {
                render_affix(&suffix.get(ctx), s);
            }
        });
    }

    pub(super) fn render_body(
        &self,
        control: &impl RenderSsr,
        chrome: FieldChrome,
        ctx: &ClosureCtx<'_>,
        header_action: Option<&impl RenderSsr>,
        sink: &mut RenderSink<'_>,
    ) {
        if matches!(chrome, FieldChrome::Boolean) {
            self.render_content_section(control, chrome, ctx, sink);
            self.render_label_section(chrome, ctx, header_action, sink);
        } else {
            self.render_label_section(chrome, ctx, header_action, sink);
            self.render_content_section(control, chrome, ctx, sink);
        }
        self.render_helper(ctx, sink);
        self.render_error(ctx, sink);
    }

    fn render_label_section(
        &self,
        chrome: FieldChrome,
        ctx: &ClosureCtx<'_>,
        header_action: Option<&impl RenderSsr>,
        sink: &mut RenderSink<'_>,
    ) {
        let slots = &self.field.slots;
        render_slot(ElementKind::SLOT_ABOVE_LABEL, &slots.above_label, ctx, sink);
        render_slot(
            ElementKind::SLOT_BEFORE_LABEL,
            &slots.before_label,
            ctx,
            sink,
        );
        match chrome {
            FieldChrome::Boolean => self.render_titled_label(ctx, sink),
            _ => self.render_header(ctx, header_action, sink),
        }
        render_slot(ElementKind::SLOT_AFTER_LABEL, &slots.after_label, ctx, sink);
        render_slot(ElementKind::SLOT_BELOW_LABEL, &slots.below_label, ctx, sink);
    }

    fn render_content_section(
        &self,
        control: &impl RenderSsr,
        chrome: FieldChrome,
        ctx: &ClosureCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) {
        let slots = &self.field.slots;
        render_slot(
            ElementKind::SLOT_ABOVE_CONTENT,
            &slots.above_content,
            ctx,
            sink,
        );
        render_slot(
            ElementKind::SLOT_BEFORE_CONTENT,
            &slots.before_content,
            ctx,
            sink,
        );
        self.render_with_chrome(control, chrome, ctx, sink);
        self.render_copy_button(ctx, sink);
        render_slot(
            ElementKind::SLOT_AFTER_CONTENT,
            &slots.after_content,
            ctx,
            sink,
        );
        render_slot(
            ElementKind::SLOT_BELOW_CONTENT,
            &slots.below_content,
            ctx,
            sink,
        );
    }

    fn render_header(
        &self,
        ctx: &ClosureCtx<'_>,
        action: Option<&impl RenderSsr>,
        sink: &mut RenderSink<'_>,
    ) {
        let has_label = self.label_text(ctx).is_some() || resolved(&self.field.tooltip, ctx).is_some();
        let hint = resolved(&self.field.hint, ctx);
        let has_trailing = hint.is_some() || action.is_some();
        if !has_label && !has_trailing {
            return;
        }
        if !has_trailing {
            self.render_titled_label(ctx, sink);
            return;
        }
        let header_attrs = AttrBag::new().class(ElementKind::FIELD_HEADER.default_classes());
        let hint_attrs = AttrBag::new().class(ElementKind::HINT.default_classes());
        write_el(sink, "div", &header_attrs, |s| {
            if has_label {
                self.render_titled_label(ctx, s);
            }
            match (&hint, action) {
                (Some(hint), None) => {
                    write_el(s, "span", &hint_attrs, |s2| s2.buf.push_escaped(hint));
                }
                (None, Some(action)) => {
                    action.render_to(s);
                }
                (Some(hint), Some(action)) => {
                    let wrap = AttrBag::new().class("kxed-field-header-actions");
                    write_el(s, "div", &wrap, |s2| {
                        write_el(s2, "span", &hint_attrs, |s3| s3.buf.push_escaped(hint));
                        action.render_to(s2);
                    });
                }
                (None, None) => {}
            }
        });
    }

    /// label 文字与是否只对辅助技术可见。未声明 label 时按字段名推导一个视觉隐藏的称呼，控件因此总有可访问名称；显式写空串表示作者不要 label。
    fn label_text(&self, ctx: &ClosureCtx<'_>) -> Option<(String, bool)> {
        if self.field.label.is_some() {
            return resolved(&self.field.label, ctx)
                .map(|label| (label, self.field.hidden_label.get(ctx)));
        }
        let derived = humanize(&self.field.name.get(ctx));
        (!derived.is_empty()).then_some((derived, true))
    }

    /// 渲染出的 label 元素 id。`<label for>` 管不到的控件（自定义元素、listbox）用它做 `aria-labelledby`。
    fn label_id(&self, ctx: &ClosureCtx<'_>) -> Option<String> {
        self.label_text(ctx).map(|_| format!("{}-label", self.name))
    }

    /// 给非 labelable 控件挂可访问名称：有 label 时指向它，否则退回字段称呼。
    pub(crate) fn labelled(&self, attributes: AttrBag) -> AttrBag {
        let ctx = self.ctx();
        match self.label_id(&ctx) {
            Some(id) => attributes.aria("labelledby", id),
            None => attributes.aria("label", self.field.attribute_name(&ctx)),
        }
    }

    /// 字段附属搜索框的可访问名称，形如「搜索 类目」；placeholder 不算名称，搜索框必须另挂 aria-label。
    pub(crate) fn search_label(&self) -> String {
        let ctx = self.ctx();
        let label = self
            .label_text(&ctx)
            .map_or_else(|| self.field.attribute_name(&ctx), |(label, _)| label);
        ctx.sdui_with("sdui-options-search", &[("label", label.into())])
    }

    fn render_label(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let Some((label, hidden)) = self.label_text(ctx) else {
            return;
        };
        let mut attrs = AttrBag::new()
            .id(format!("{}-label", self.name))
            .class(ElementKind::LABEL.default_classes());
        if hidden {
            attrs = attrs.class("kxed-sr-only");
        }
        attrs = attrs.attr("for", &self.name);
        let required = self.field.is_marked_required(ctx);
        write_el(sink, "label", &attrs, |s| {
            s.buf.push_escaped(&label);
            if required {
                let req = AttrBag::new()
                    .class(ElementKind::REQUIRED.default_classes())
                    .aria("hidden", "true");
                write_el(s, "span", &req, |s2| s2.buf.push_static(" *"));
            }
        });
    }

    fn render_helper(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let Some(helper) = resolved(&self.field.helper_text, ctx) else {
            return;
        };
        let attrs = AttrBag::new()
            .id(format!("{}-helper", self.name))
            .class(ElementKind::HELPER.default_classes());
        write_el(sink, "p", &attrs, |s| s.buf.push_escaped(&helper));
    }

    /// 错误位总是渲染：浏览器先行校验直接往里写文字，服务端错误回来时只是原位换文字，结构不变。
    fn render_error(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let error = resolved(&self.field.error, ctx);
        let attrs = AttrBag::new()
            .id(format!("{}-error", self.name))
            .class(ElementKind::ERROR.default_classes())
            .data("livecell-error-for", self.base.item_path(&self.name))
            .role("alert")
            .boolean("hidden", error.is_none());
        let text = error.unwrap_or_default();
        write_el(sink, "p", &attrs, |s| s.buf.push_escaped(&text));
    }

    /// 声明了 `tooltip` 时 label 后面跟一个问号标记，说明由包住它的 SDUI Tooltip 在悬停或聚焦时给出。说明出在问号的行尾一侧：Tooltip 不做视口碰撞检测，居中在上方时贴着容器起始边的字段会被视口裁掉一截。
    fn render_titled_label(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let Some(tooltip) = resolved(&self.field.tooltip, ctx) else {
            self.render_label(ctx, sink);
            return;
        };
        let btn_attrs = AttrBag::new()
            .attr("type", "button")
            .class(ElementKind::FIELD_TOOLTIP.default_classes())
            .aria("label", ctx.sdui("sdui-field-tooltip"));
        let mark_html = render_to_string(|s| {
            write_el(s, "button", &btn_attrs, |s2| {
                s2.buf.push_static("<span aria-hidden=\"true\">?</span>");
            });
        });
        let tooltip_node = Tooltip::raw_html(tooltip, mark_html)
            .key(self.tooltip_key())
            .placement(OverlayPlacement::End)
            .inline_panel();
        let title_attrs = AttrBag::new().class(ElementKind::FIELD_TITLE.default_classes());
        write_el(sink, "span", &title_attrs, |s| {
            self.render_label(ctx, s);
            tooltip_node.render_schema(ctx, s);
        });
    }

    fn tooltip_key(&self) -> String {
        format!("field-{}", self.name)
    }

    /// 控件的 `aria-describedby` 指向说明面板：面板被 `x-show` 藏起时读屏仍按引用读出说明。
    pub(super) fn tooltip_panel_id(&self) -> String {
        tooltip_id(&self.tooltip_key())
    }

    fn render_copy_button(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let text = self.field.state.clone().unwrap_or_default();
        if !self.field.copyable.get(ctx) || text.is_empty() {
            return;
        }
        let label = self.field.copy_label.get(ctx);
        let attrs = AttrBag::new()
            .attr("type", "button")
            .class(FIELD_COPY.default_classes())
            .data("livecell-copy", text);
        write_el(sink, "button", &attrs, |s| s.buf.push_escaped(&label));
    }
}

fn render_affix(content: &str, sink: &mut RenderSink<'_>) {
    let attrs = AttrBag::new().class(ElementKind::AFFIX.default_classes());
    write_el(sink, "span", &attrs, |s| s.buf.push_raw(content));
}

fn render_slot(
    kind: ElementKind,
    slot: &Option<Closure<String>>,
    ctx: &ClosureCtx<'_>,
    sink: &mut RenderSink<'_>,
) {
    let Some(slot) = slot else {
        return;
    };
    let attrs = AttrBag::new().class(kind.default_classes());
    let content = slot.get(ctx);
    write_el(sink, "div", &attrs, |s| s.buf.push_raw(&content));
}
