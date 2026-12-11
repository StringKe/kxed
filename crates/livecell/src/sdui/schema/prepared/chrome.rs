//! 字段外壳的排版：内容槽位、label、hint、helper、error 与复制按钮。

use super::{resolved, PreparedField};
use crate::sdui::overlay::tooltip_id;
use crate::sdui::schema::field::{humanize, FieldChrome};
use crate::sdui::schema::{Closure, ClosureCtx, ElementKind, SchemaComponent};
use crate::sdui::{Html, HtmlAttributes, HtmlButton, HtmlDiv, HtmlLabel, HtmlP, HtmlSpan, ToHtml};
use crate::sdui::{OverlayPlacement, Tooltip};

const FIELD_COPY: ElementKind = ElementKind::new("kxed-field-copy");

impl PreparedField<'_> {
    pub(super) fn with_chrome(
        &self,
        control: Html,
        chrome: FieldChrome,
        ctx: &ClosureCtx<'_>,
    ) -> Html {
        if !matches!(chrome, FieldChrome::Input) {
            return control;
        }
        let mut wrap = HtmlDiv::new().class(ElementKind::INPUT_WRAP.default_classes());
        if let Some(prefix) = &self.field.prefix {
            wrap = wrap.child(affix(prefix.get(ctx)));
        }
        wrap = wrap.child(control);
        if let Some(suffix) = &self.field.suffix {
            wrap = wrap.child(affix(suffix.get(ctx)));
        }
        wrap.to_html()
    }

    pub(super) fn body(
        &self,
        control: Html,
        chrome: FieldChrome,
        ctx: &ClosureCtx<'_>,
        header_action: Option<Html>,
    ) -> Vec<Html> {
        let label = self.label_section(chrome, ctx, header_action);
        let content = self.content_section(control, ctx);
        let mut children = if matches!(chrome, FieldChrome::Boolean) {
            [content, label].concat()
        } else {
            [label, content].concat()
        };
        children.extend(self.helper_html(ctx));
        children.push(self.error_html(ctx));
        children
    }

    fn label_section(
        &self,
        chrome: FieldChrome,
        ctx: &ClosureCtx<'_>,
        header_action: Option<Html>,
    ) -> Vec<Html> {
        let slots = &self.field.slots;
        let mut children = Vec::new();
        push_slot(
            &mut children,
            ElementKind::SLOT_ABOVE_LABEL,
            &slots.above_label,
            ctx,
        );
        push_slot(
            &mut children,
            ElementKind::SLOT_BEFORE_LABEL,
            &slots.before_label,
            ctx,
        );
        let label = match chrome {
            FieldChrome::Boolean => self.titled_label(ctx),
            _ => self.header(ctx, header_action),
        };
        children.extend(label);
        push_slot(
            &mut children,
            ElementKind::SLOT_AFTER_LABEL,
            &slots.after_label,
            ctx,
        );
        push_slot(
            &mut children,
            ElementKind::SLOT_BELOW_LABEL,
            &slots.below_label,
            ctx,
        );
        children
    }

    fn content_section(&self, control: Html, ctx: &ClosureCtx<'_>) -> Vec<Html> {
        let slots = &self.field.slots;
        let mut children = Vec::new();
        push_slot(
            &mut children,
            ElementKind::SLOT_ABOVE_CONTENT,
            &slots.above_content,
            ctx,
        );
        push_slot(
            &mut children,
            ElementKind::SLOT_BEFORE_CONTENT,
            &slots.before_content,
            ctx,
        );
        children.push(control);
        children.extend(self.copy_button(ctx));
        push_slot(
            &mut children,
            ElementKind::SLOT_AFTER_CONTENT,
            &slots.after_content,
            ctx,
        );
        push_slot(
            &mut children,
            ElementKind::SLOT_BELOW_CONTENT,
            &slots.below_content,
            ctx,
        );
        children
    }

    fn header(&self, ctx: &ClosureCtx<'_>, action: Option<Html>) -> Option<Html> {
        let label = self.titled_label(ctx);
        let hint = resolved(&self.field.hint, ctx).map(|hint| {
            HtmlSpan::new()
                .class(ElementKind::HINT.default_classes())
                .child(Html::text(&hint))
                .to_html()
        });
        let trailing = match (hint, action) {
            (None, None) => None,
            (Some(hint), None) => Some(hint),
            (None, Some(action)) => Some(action),
            (Some(hint), Some(action)) => Some(
                HtmlDiv::new()
                    .class("kxed-field-header-actions")
                    .child(hint)
                    .child(action)
                    .to_html(),
            ),
        };
        match (label, trailing) {
            (None, None) => None,
            (Some(label), None) => Some(label),
            (label, Some(trailing)) => {
                let mut header = HtmlDiv::new().class(ElementKind::FIELD_HEADER.default_classes());
                if let Some(label) = label {
                    header = header.child(label);
                }
                Some(header.child(trailing).to_html())
            }
        }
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
    pub(crate) fn labelled(&self, attributes: HtmlAttributes) -> HtmlAttributes {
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

    fn label_html(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
        self.label_text(ctx).map(|(label, hidden)| {
            let mut element = HtmlLabel::new()
                .id(format!("{}-label", self.name))
                .r#for(&self.name)
                .class(ElementKind::LABEL.default_classes())
                .child(Html::text(&label));
            if hidden {
                element = element.class("kxed-sr-only");
            }
            if self.field.is_marked_required(ctx) {
                element = element.child(
                    HtmlSpan::new()
                        .class(ElementKind::REQUIRED.default_classes())
                        .attr("aria-hidden", "true")
                        .child(Html::text(" *")),
                );
            }
            element.to_html()
        })
    }

    fn helper_html(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
        resolved(&self.field.helper_text, ctx).map(|helper| {
            HtmlP::new()
                .id(format!("{}-helper", self.name))
                .class(ElementKind::HELPER.default_classes())
                .child(Html::text(&helper))
                .to_html()
        })
    }

    /// 错误位总是渲染：浏览器先行校验直接往里写文字，服务端错误回来时只是原位换文字，结构不变。
    fn error_html(&self, ctx: &ClosureCtx<'_>) -> Html {
        let error = resolved(&self.field.error, ctx);
        HtmlP::new()
            .id(format!("{}-error", self.name))
            .class(ElementKind::ERROR.default_classes())
            .data("livecell-error-for", self.base.item_path(&self.name))
            .role("alert")
            .hidden(error.is_none())
            .child(Html::text(&error.unwrap_or_default()))
            .to_html()
    }

    /// 声明了 `tooltip` 时 label 后面跟一个问号标记，说明由包住它的 SDUI Tooltip 在悬停或聚焦时给出。说明出在问号的行尾一侧：Tooltip 不做视口碰撞检测，居中在上方时贴着容器起始边的字段会被视口裁掉一截。
    fn titled_label(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
        let label = self.label_html(ctx);
        let Some(tooltip) = resolved(&self.field.tooltip, ctx) else {
            return label;
        };
        let mark = HtmlButton::new()
            .r#type("button")
            .class(ElementKind::FIELD_TOOLTIP.default_classes())
            .aria("label", ctx.sdui("sdui-field-tooltip"))
            .child(
                HtmlSpan::new()
                    .aria("hidden", "true")
                    .child(Html::text("?")),
            )
            .to_html();
        let mark = Tooltip::html(tooltip, mark)
            .key(self.tooltip_key())
            .placement(OverlayPlacement::End)
            .inline_panel()
            .render_schema(ctx);
        Some(
            HtmlSpan::new()
                .class(ElementKind::FIELD_TITLE.default_classes())
                .children(label.into_iter().chain(std::iter::once(mark)))
                .to_html(),
        )
    }

    fn tooltip_key(&self) -> String {
        format!("field-{}", self.name)
    }

    /// 控件的 `aria-describedby` 指向说明面板：面板被 `x-show` 藏起时读屏仍按引用读出说明。
    pub(super) fn tooltip_panel_id(&self) -> String {
        tooltip_id(&self.tooltip_key())
    }

    fn copy_button(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
        let text = self.field.state.clone().unwrap_or_default();
        if !self.field.copyable.get(ctx) || text.is_empty() {
            return None;
        }
        let label = self.field.copy_label.get(ctx);
        Some(
            HtmlButton::new()
                .r#type("button")
                .class(FIELD_COPY.default_classes())
                .data("livecell-copy", text)
                .child(Html::text(&label))
                .to_html(),
        )
    }
}

fn affix(content: Html) -> Html {
    HtmlSpan::new()
        .class(ElementKind::AFFIX.default_classes())
        .child(content)
        .to_html()
}

fn push_slot(
    children: &mut Vec<Html>,
    kind: ElementKind,
    slot: &Option<Closure<Html>>,
    ctx: &ClosureCtx<'_>,
) {
    let Some(slot) = slot else {
        return;
    };
    children.push(
        HtmlDiv::new()
            .class(kind.default_classes())
            .child(slot.get(ctx))
            .to_html(),
    );
}
