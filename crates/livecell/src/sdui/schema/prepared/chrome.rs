//! 字段外壳的排版：内容槽位、label、hint、helper 与 error；复制键见 `copy.rs`。

use super::slots::{render_inline_row, render_slot, render_slot_html};
use super::{PreparedField, resolved};
use crate::sdui::overlay::{help_mark, tooltip_id};
use crate::sdui::schema::field::{FieldChrome, humanize};
use crate::sdui::schema::{ClosureCtx, ElementKind, SchemaComponent};
use crate::sdui::{AttrBag, AttrBagExt, Lazy, PreEscaped, RenderSink, RenderSsr};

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
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            if let Some(prefix) = &self.field.prefix {
                render_affix(&prefix.get(ctx), s);
            }
            control.render_to(s);
            if let Some(suffix) = &self.field.suffix {
                render_affix(&suffix.get(ctx), s);
            }
            if let Some(text) = self.copy_text(ctx) {
                self.render_copy_section(&text, ctx, s);
            }
        });
        crate::view! {
            <div class={ElementKind::INPUT_WRAP.default_classes()}>{body}</div>
        }
        .render_to(sink);
    }

    pub(super) fn render_body(
        &self,
        control: &impl RenderSsr,
        chrome: FieldChrome,
        ctx: &ClosureCtx<'_>,
        header_action: Option<&impl RenderSsr>,
        sink: &mut RenderSink<'_>,
    ) {
        // 顺序照 Mantine 的 inputWrapperOrder 默认值：label、description、input、error；勾选类的说明跟在 label 后。
        if matches!(chrome, FieldChrome::Boolean) {
            self.render_content_section(control, chrome, ctx, sink);
            self.render_label_section(chrome, ctx, header_action, sink);
            self.render_helper(ctx, sink);
        } else {
            self.render_label_section(chrome, ctx, header_action, sink);
            self.render_helper(ctx, sink);
            self.render_content_section(control, chrome, ctx, sink);
        }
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
        match chrome {
            FieldChrome::Boolean => {
                render_slot(
                    ElementKind::SLOT_BEFORE_LABEL,
                    &slots.before_label,
                    ctx,
                    sink,
                );
                self.render_titled_label(ctx, sink);
                if let Some(hint) = resolved(&self.field.hint, ctx) {
                    crate::view! {
                        <span class={ElementKind::HINT.default_classes()}>{hint}</span>
                    }
                    .render_to(sink);
                }
                render_slot(ElementKind::SLOT_AFTER_LABEL, &slots.after_label, ctx, sink);
            }
            _ => self.render_header(ctx, header_action, sink),
        }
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
        let before = render_slot_html(&slots.before_content, ctx, sink);
        let after = render_slot_html(&slots.after_content, ctx, sink);
        let render_control = |s: &mut RenderSink<'_>| {
            self.render_with_chrome(control, chrome, ctx, s);
            if let (false, Some(text)) = (matches!(chrome, FieldChrome::Input), self.copy_text(ctx))
            {
                self.render_copy_button(&text, ctx, s);
            }
        };
        if before.is_some() || after.is_some() {
            render_inline_row(
                "kxed-field-content-row",
                before
                    .as_deref()
                    .map(|h| (ElementKind::SLOT_BEFORE_CONTENT, h)),
                render_control,
                after
                    .as_deref()
                    .map(|h| (ElementKind::SLOT_AFTER_CONTENT, h)),
                sink,
            );
        } else {
            render_control(sink);
        }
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
        let slots = &self.field.slots;
        let before = render_slot_html(&slots.before_label, ctx, sink);
        let after = render_slot_html(&slots.after_label, ctx, sink);
        let has_slots = before.is_some() || after.is_some();
        let has_label =
            self.label_text(ctx).is_some() || resolved(&self.field.tooltip, ctx).is_some();
        let hint = resolved(&self.field.hint, ctx);
        let has_trailing = hint.is_some() || action.is_some();
        if !has_label && !has_slots && !has_trailing {
            return;
        }
        if !has_slots && !has_trailing {
            self.render_titled_label(ctx, sink);
            return;
        }
        let render_label_row = |s: &mut RenderSink<'_>| {
            render_inline_row(
                "kxed-field-label-row",
                before
                    .as_deref()
                    .map(|h| (ElementKind::SLOT_BEFORE_LABEL, h)),
                |inner| {
                    if has_label {
                        self.render_titled_label(ctx, inner);
                    }
                },
                after.as_deref().map(|h| (ElementKind::SLOT_AFTER_LABEL, h)),
                s,
            );
        };
        if !has_trailing {
            render_label_row(sink);
            return;
        }
        let hint_class = ElementKind::HINT.default_classes();
        let leading = Lazy::new(|s: &mut RenderSink<'_>| {
            if has_slots {
                render_label_row(s);
            } else if has_label {
                self.render_titled_label(ctx, s);
            }
        });
        let trailing = Lazy::new(|s: &mut RenderSink<'_>| {
            let actions = Lazy::new(|inner: &mut RenderSink<'_>| {
                if let Some(hint) = &hint {
                    crate::view! { <span class={hint_class}>{hint}</span> }.render_to(inner);
                }
                if let Some(action) = action {
                    action.render_to(inner);
                }
            });
            crate::view! { <div class="kxed-field-header-actions">{actions}</div> }.render_to(s);
        });
        crate::view! {
            <div class={ElementKind::FIELD_HEADER.default_classes()}>{leading}{trailing}</div>
        }
        .render_to(sink);
    }

    /// label 文字与是否只对辅助技术可见。未声明 label 时按字段名推导一个视觉隐藏的称呼，控件因此总有可访问名称；显式写空串表示作者不要 label。
    pub(super) fn label_text(&self, ctx: &ClosureCtx<'_>) -> Option<(String, bool)> {
        if self.field.label.is_some() {
            return resolved(&self.field.label, ctx).map(|label| {
                (
                    label,
                    self.field.hidden_label.get(ctx) || ctx.hides_child_labels(),
                )
            });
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
        self.name_with_label("sdui-options-search")
    }

    /// 字段附属控件的可访问名称：message `key` 用 `{ $label }` 占位放字段称呼。
    pub(crate) fn name_with_label(&self, key: &str) -> String {
        let ctx = self.ctx();
        let label = self
            .label_text(&ctx)
            .map_or_else(|| self.field.attribute_name(&ctx), |(label, _)| label);
        ctx.sdui_with(key, &[("label", label.into())])
    }

    fn render_label(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let Some((label, hidden)) = self.label_text(ctx) else {
            return;
        };
        let id = format!("{}-label", self.name);
        let class = if hidden {
            format!("{} kxed-sr-only", ElementKind::LABEL.default_classes())
        } else {
            ElementKind::LABEL.default_classes().to_owned()
        };
        let required = self.field.is_marked_required(ctx);
        let req_class = ElementKind::REQUIRED.default_classes();
        crate::view! {
            <label id={id.as_str()} class={class.as_str()} for={self.name.as_str()}>
                @if required {
                    <span class={req_class} aria-hidden="true">"* "</span>
                }
                {label}
            </label>
        }
        .render_to(sink);
    }

    fn render_helper(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let Some(helper) = resolved(&self.field.helper_text, ctx) else {
            return;
        };
        let id = format!("{}-helper", self.name);
        crate::view! {
            <p id={id.as_str()} class={ElementKind::HELPER.default_classes()}>{helper}</p>
        }
        .render_to(sink);
    }

    /// 错误位总是渲染：浏览器先行校验直接往里写文字，服务端错误回来时只是原位换文字，结构不变。
    fn render_error(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let error = resolved(&self.field.error, ctx);
        let id = format!("{}-error", self.name);
        let error_for = self.base.item_path(&self.name);
        let is_hidden = error.is_none();
        let text = error.unwrap_or_default();
        crate::view! {
            <p
                id={id.as_str()}
                class={ElementKind::ERROR.default_classes()}
                data-livecell-error-for={error_for.as_str()}
                role="alert"
                hidden={is_hidden}
            >{text}</p>
        }
        .render_to(sink);
    }

    /// 声明了 `tooltip` 时 label 后面跟一个问号标记，说明由包住它的 SDUI Tooltip 在悬停或聚焦时给出。
    fn render_titled_label(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let Some(tooltip) = resolved(&self.field.tooltip, ctx) else {
            self.render_label(ctx, sink);
            return;
        };
        let tooltip_node = help_mark(tooltip, self.tooltip_key(), ctx);
        let body = Lazy::new(|s: &mut RenderSink<'_>| {
            self.render_label(ctx, s);
            tooltip_node.render_schema(ctx, s);
        });
        crate::view! {
            <span class={ElementKind::FIELD_TITLE.default_classes()}>{body}</span>
        }
        .render_to(sink);
    }

    fn tooltip_key(&self) -> String {
        format!("field-{}", self.name)
    }

    /// 控件的 `aria-describedby` 指向说明面板：面板被 `x-show` 藏起时读屏仍按引用读出说明。
    pub(super) fn tooltip_panel_id(&self) -> String {
        tooltip_id(&self.tooltip_key())
    }
}

fn render_affix(content: &str, sink: &mut RenderSink<'_>) {
    crate::view! {
        <span class={ElementKind::AFFIX.default_classes()}>{PreEscaped(content)}</span>
    }
    .render_to(sink);
}
