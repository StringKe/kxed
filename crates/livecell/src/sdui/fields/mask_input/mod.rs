//! MaskInput 字段：按 mask 实时格式化的文本框，可见输入框只做展示，整值写进隐藏载体。
//! 服务端规则要求值完整匹配 mask，提交面按 mask 规范化成格式化值，`unmasked` 时改为只含槽位字符的原值。

mod pattern;
#[cfg(test)]
mod tests;

use super::pin_input::{carrier, is_blank, scalar_text};
use crate::sdui::schema::{
    field::{Field, FieldChrome},
    field_api::field_builders,
    validation::Rule,
    Closure, ClosureCtx, ElementKind, IntoClosure,
};
use crate::sdui::{write_void_el, AttrBagExt, Lazy, RenderSink};
use pattern::Mask;
use serde_json::Value;

const MASK_INPUT: ElementKind = ElementKind::input_control("kxed-mask-input");
const RULE_KEY: &str = "mask";

pub struct MaskInput {
    pub(super) field: Field,
    value: Closure<String>,
    pattern: String,
    mask: Mask,
    unmasked: bool,
    autocomplete: Option<Closure<String>>,
}

impl MaskInput {
    /// `mask` 里 `9` 是数字、`a` 是字母、`*` 是任意非控制字符，`\` 转义下一个字符，其余字符原样作为字面量。
    pub fn make(name: impl IntoClosure<String>, mask: impl Into<String>) -> Self {
        let pattern = mask.into();
        let mask = Mask::parse(&pattern);
        let mut field = Field::new(name, MASK_INPUT);
        field.assets = std::mem::take(&mut field.assets).styles([carrier::style()]);
        field.placeholder = Some(Closure::value(mask.placeholder('_')));
        let mut input = Self {
            field,
            value: Closure::value(String::new()),
            pattern,
            mask,
            unmasked: false,
            autocomplete: None,
        };
        input.sync();
        input
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    /// 提交只含槽位字符的原值，例如 `(555) 123-4567` 提交为 `5551234567`。
    /// 规范化占用 `dehydrate_state_using`，两者不能同时声明。
    pub fn unmasked(mut self) -> Self {
        self.unmasked = true;
        self.sync();
        self
    }

    pub fn autocomplete(mut self, autocomplete: impl IntoClosure<String>) -> Self {
        self.autocomplete = Some(autocomplete.into_closure());
        self
    }

    pub(crate) fn render_with_context(&self, ctx: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, value) = self.field.bind(&self.value, ctx);
        let raw = self.mask.raw(&value);
        let display = raw
            .as_ref()
            .map_or_else(|| value.clone(), |raw| self.mask.format(raw));
        let carried = match raw {
            Some(raw) if self.unmasked => raw,
            Some(_) => display.clone(),
            None => value,
        };
        let mut input_attrs = carrier::visible_attributes(&prepared)
            .id(&prepared.name)
            .attr("type", "text")
            .attr("value", &display)
            .attr("maxlength", self.mask.width().to_string())
            .data("livecell-mask", &self.pattern);
        if self.mask.numeric() {
            input_attrs = input_attrs.attr("inputmode", "numeric");
        }
        if self.unmasked {
            input_attrs = input_attrs.data("kxed-mask-unmasked", "");
        }
        if let Some(autocomplete) = &self.autocomplete {
            let ctx = prepared.ctx();
            input_attrs = input_attrs.attr("autocomplete", autocomplete.get(&ctx));
        }
        let prepared_ref = &prepared;
        let carrier_html = crate::sdui::render_to_string(|s| {
            carrier::carrier(prepared_ref, &carried, s);
        });
        prepared.wrap(
            Lazy(|s: &mut crate::RenderSink<'_>| {
                write_void_el(s.buf, "input", &input_attrs);
                s.buf.push_raw(&carrier_html);
            }),
            FieldChrome::Input,
            None,
            sink,
        );
    }

    /// 规则与提交面转换按当前 mask 与 `unmasked` 重建，builder 调用顺序因此不影响服务端结论。
    fn sync(&mut self) {
        self.field.rules.retain(|rule| rule.key() != RULE_KEY);
        let (mask, pattern) = (self.mask.clone(), self.pattern.clone());
        self.field
            .rules
            .push(Rule::custom_with_key(RULE_KEY, move |value, ctx| {
                let matched = scalar_text(value).is_some_and(|text| mask.raw(&text).is_some());
                if is_blank(value) || matched {
                    return Ok(());
                }
                Err(ctx.sdui_with("sdui-rule-mask", &[("format", pattern.as_str().into())]))
            }));
        let (mask, unmasked) = (self.mask.clone(), self.unmasked);
        self.field.dehydrate.state_using = Some(Closure::new(move |ctx: &ClosureCtx<'_>| {
            let text = ctx.state().unwrap_or_default();
            if text.is_empty() {
                return ctx.get(ctx.name()).cloned().unwrap_or(Value::Null);
            }
            match mask.raw(text) {
                Some(raw) if unmasked => Value::String(raw),
                Some(raw) => Value::String(mask.format(&raw)),
                None => Value::String(text.to_string()),
            }
        }));
    }
}

field_builders!(MaskInput);
