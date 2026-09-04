use super::{Closure, ClosureCtx, ElementKind};
use crate::{Html, HtmlAttributes, HtmlDiv, HtmlLabel, HtmlP, HtmlSpan, ToHtml};

use super::field::{Field, FieldChrome};

pub(crate) struct PreparedField<'a> {
    pub name: String,
    field: Field,
    base: ClosureCtx<'a>,
}

impl<'a> PreparedField<'a> {
    pub(super) fn new(mut field: Field, context: &ClosureCtx<'a>) -> Self {
        let name = context.qualify(&field.name.get(context));
        if field.error.is_none() {
            field.error = context
                .validation_error(&name)
                .map(|message| Closure::value(message.to_string()));
        }
        Self {
            name,
            field,
            base: *context,
        }
    }

    pub fn with_state(mut self, state: impl Into<String>) -> Self {
        self.field.state = Some(state.into());
        self
    }

    pub fn ctx(&self) -> ClosureCtx<'_> {
        self.base.for_field(&self.name, self.field.state.as_deref())
    }

    pub fn is_inline(&self) -> bool {
        self.field.inline.get(&self.ctx())
    }

    pub fn set_suffix_if_absent(&mut self, suffix: Closure<Html>) {
        if self.field.suffix.is_none() {
            self.field.suffix = Some(suffix);
        }
    }

    pub fn control_attributes(&self) -> HtmlAttributes {
        let ctx = self.ctx();
        let mut attributes = self.field.attributes.clone();
        for class in &self.field.extra_classes {
            attributes = attributes.class(class.get(&ctx));
        }
        if self.field.required.get(&ctx) {
            attributes = attributes
                .aria("required", "true")
                .boolean("required", true);
        }
        if self.field.disabled.get(&ctx) {
            attributes = attributes.boolean("disabled", true);
        }
        if self.field.readonly.get(&ctx) {
            attributes = attributes.boolean("readonly", true);
        }
        if let Some(placeholder) = resolved(&self.field.placeholder, &ctx) {
            attributes = attributes.attr("placeholder", placeholder);
        }
        if resolved(&self.field.error, &ctx).is_some() {
            attributes = attributes
                .aria("invalid", "true")
                .aria("describedby", format!("{}-error", self.name));
        } else if resolved(&self.field.helper_text, &ctx).is_some() {
            attributes = attributes.aria("describedby", format!("{}-helper", self.name));
        }
        if let Some(live) = &self.field.live {
            attributes = attributes
                .data("livewire-model", format!("field:{}", self.name))
                .data("livewire-events", live.events())
                .data(
                    "livewire-debounce",
                    self.field.debounce.get(&ctx).to_string(),
                );
        }
        if self.field.sensitive {
            crate::store::sensitive::mark(&self.name);
        } else if ctx.restore_enabled() {
            // 与 data-livewire-model 解耦：浏览器靠它回传「当前 DOM 值 != 服务端
            // 渲染 default」的脏值，覆盖非 .live() 字段的服务端盲区。
            attributes = attributes.data("livewire-restore", format!("field:{}", self.name));
        }
        for (directive, expression) in &self.field.alpine {
            attributes = attributes.attr(directive.get(&ctx), expression.get(&ctx));
        }
        apply_attrs(attributes, &self.field.extra_input_attributes, &ctx)
    }

    pub fn control_attributes_for(&self, target: impl Into<String>) -> HtmlAttributes {
        let attributes = self.control_attributes();
        if self.field.live.is_some() {
            attributes.data("livewire-model", target)
        } else {
            attributes
        }
    }

    pub fn wrap(
        self,
        control: impl Into<Html>,
        chrome: FieldChrome,
        extra_class: Option<&'static str>,
    ) -> Html {
        let ctx = self.ctx();
        if !self.field.visible.get(&ctx) {
            return Html::default();
        }
        let mut wrapper = HtmlDiv::new()
            .with_attributes(apply_attrs(
                HtmlAttributes::new(),
                &self.field.extra_attributes,
                &ctx,
            ))
            .class(ElementKind::Field.default_classes())
            .data("livewire-field", &self.name)
            .attr("x-data", self.field.wrapper_data.get(&ctx));
        if resolved(&self.field.error, &ctx).is_some() {
            wrapper = wrapper.class("kxed-field-invalid");
        }
        if self.field.inline.get(&ctx) || matches!(chrome, FieldChrome::Boolean) {
            wrapper = wrapper.class("kxed-field-inline");
        }
        if let Some(extra_class) = extra_class {
            wrapper = wrapper.class(extra_class);
        }
        let control = self.with_chrome(control.into(), chrome, &ctx);
        match chrome {
            FieldChrome::Boolean => {
                wrapper = wrapper.child(control);
                if let Some(label) = self.label_html(&ctx) {
                    wrapper = wrapper.child(label);
                }
            }
            _ => {
                if let Some(header) = self.header(&ctx) {
                    wrapper = wrapper.child(header);
                } else if let Some(label) = self.label_html(&ctx) {
                    wrapper = wrapper.child(label);
                }
                wrapper = wrapper.child(control);
            }
        }
        if let Some(helper) = self.helper_html(&ctx) {
            wrapper = wrapper.child(helper);
        }
        if let Some(error) = self.error_html(&ctx) {
            wrapper = wrapper.child(error);
        }
        wrapper.to_html().with_assets(&self.field.assets)
    }

    fn with_chrome(&self, control: Html, chrome: FieldChrome, ctx: &ClosureCtx<'_>) -> Html {
        if !matches!(chrome, FieldChrome::Input) {
            return control;
        }
        let mut wrap = HtmlDiv::new().class(ElementKind::InputWrap.default_classes());
        if let Some(prefix) = &self.field.prefix {
            wrap = wrap.child(
                HtmlSpan::new()
                    .class(ElementKind::Affix.default_classes())
                    .child(prefix.get(ctx)),
            );
        }
        wrap = wrap.child(control);
        if let Some(suffix) = &self.field.suffix {
            wrap = wrap.child(
                HtmlSpan::new()
                    .class(ElementKind::Affix.default_classes())
                    .child(suffix.get(ctx)),
            );
        }
        wrap.to_html()
    }

    fn header(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
        let label = self.label_html(ctx);
        let hint = resolved(&self.field.hint, ctx).map(|hint| {
            HtmlSpan::new()
                .class(ElementKind::Hint.default_classes())
                .child(Html::text(&hint))
                .to_html()
        });
        match (label, hint) {
            (None, None) => None,
            (Some(label), None) => Some(label),
            (label, Some(hint)) => {
                let mut header = HtmlDiv::new().class(ElementKind::FieldHeader.default_classes());
                if let Some(label) = label {
                    header = header.child(label);
                }
                Some(header.child(hint).to_html())
            }
        }
    }

    fn label_html(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
        resolved(&self.field.label, ctx).map(|label| {
            let mut element = HtmlLabel::new()
                .r#for(&self.name)
                .class(ElementKind::Label.default_classes())
                .child(Html::text(&label));
            if self.field.hidden_label.get(ctx) {
                element = element.class("kxed-sr-only");
            }
            if self.field.required.get(ctx) {
                element = element.child(
                    HtmlSpan::new()
                        .class(ElementKind::Required.default_classes())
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
                .class(ElementKind::Helper.default_classes())
                .child(Html::text(&helper))
                .to_html()
        })
    }

    fn error_html(&self, ctx: &ClosureCtx<'_>) -> Option<Html> {
        resolved(&self.field.error, ctx).map(|error| {
            HtmlP::new()
                .id(format!("{}-error", self.name))
                .class(ElementKind::Error.default_classes())
                .data("livewire-error", &self.name)
                .role("alert")
                .child(Html::text(&error))
                .to_html()
        })
    }
}

fn resolved(value: &Option<Closure<String>>, ctx: &ClosureCtx<'_>) -> Option<String> {
    let text = value.as_ref()?.get(ctx);
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

fn apply_attrs(
    mut attributes: HtmlAttributes,
    extra: &[(Closure<String>, Closure<String>)],
    ctx: &ClosureCtx<'_>,
) -> HtmlAttributes {
    for (name, value) in extra {
        attributes = attributes.attr(name.get(ctx), value.get(ctx));
    }
    attributes
}
