//! 字段取值的水合与提交面转换。三条路径共用同一份 store 语义：渲染用 `bind`/`bind_bool`，校验用 `validate`，提交用 `dehydrated`。

use super::Field;
use crate::sdui::schema::prepared::PreparedField;
use crate::sdui::schema::validation::{is_empty_value, Rule};
use crate::sdui::schema::ClosureCtx;
use crate::sdui::value::{cell_text, is_truthy, text_state};
use serde_json::Value;

impl Field {
    /// 解析出本次渲染用的 `PreparedField`：限定字段名并补上 context 里的校验错误。不读取字段值的组件用它，读值的组件用 `bind` 或 `bind_bool`。
    pub fn prepare<'a>(&self, ctx: &ClosureCtx<'a>) -> PreparedField<'a> {
        PreparedField::new(self.clone(), ctx)
    }

    /// 解析并取文本值：FieldStore 里已有的值优先，没有才用 `value` 声明的 default。返回的 state 是 `after_state_hydrated` 之后的值，返回的文本另外经过 `format_state`，因此格式化在 store 命中时同样生效。
    pub fn bind<'a>(
        &self,
        value: &crate::sdui::schema::Closure<String>,
        ctx: &ClosureCtx<'a>,
    ) -> (PreparedField<'a>, String) {
        let prepared = self.prepare(ctx);
        let authored = value.get(&prepared.ctx());
        // FieldStore 是 morph 后的真源；authored 只在 store 没有该字段时作为 default。
        let raw = bind_text(&prepared, authored);
        let prepared = prepared.with_state(raw.clone());
        let hydrated = match &self.after_state_hydrated {
            Some(hook) => hook.get(&prepared.ctx()),
            None => raw,
        };
        let prepared = prepared.with_state(hydrated.clone());
        let display = match &self.format_state {
            Some(format) => format.get(&prepared.ctx()),
            None => hydrated,
        };
        (prepared, display)
    }

    /// 布尔字段版本的 `bind`，把 store 里的字符串与数字按 checkbox 语义归一成 bool。checkbox 没有展示文本，`format_state` 在这条路径上没有落点，只有状态钩子生效。
    pub fn bind_bool<'a>(
        &self,
        value: &crate::sdui::schema::Closure<bool>,
        ctx: &ClosureCtx<'a>,
    ) -> (PreparedField<'a>, bool) {
        let prepared = self.prepare(ctx);
        let authored = value.get(&prepared.ctx());
        let raw = if bind_flag(&prepared, authored) {
            "true"
        } else {
            "false"
        };
        let prepared = prepared.with_state(raw);
        let hydrated = match &self.after_state_hydrated {
            Some(hook) => hook.get(&prepared.ctx()),
            None => raw.to_string(),
        };
        let flag = text_state(&hydrated) == Some(true);
        (prepared.with_state(hydrated), flag)
    }

    /// 多值字段版本的 `bind`：合并视图里已有取值（字符串、数字、布尔或它们的数组，空数组表示清空）时以它为准，没有取值才求 `declared` 作 default。选项类字段都经这里取已选值，state 以逗号拼接。
    pub fn bind_values<'a>(
        &self,
        ctx: &ClosureCtx<'a>,
        declared: impl FnOnce(&ClosureCtx<'_>) -> Vec<String>,
    ) -> (PreparedField<'a>, Vec<String>) {
        let prepared = self.prepare(ctx);
        let mut values = match stored_values(&prepared) {
            Some(values) => values,
            None => declared(&prepared.ctx()),
        };
        if let Some(known) = &self.option_values {
            let known = known.get(&prepared.ctx());
            values.retain(|value| value.is_empty() || known.contains(value));
        }
        (prepared.with_state(values.join(",")), values)
    }

    /// 跑完本字段的全部规则，返回按声明顺序排列且已去重的错误文案。`required` 属性本身就是一条隐含规则，无需再显式声明 `Rule::required()`。不可见的字段不渲染，错误无处显示，因此不参与校验。
    pub fn validate(&self, ctx: &ClosureCtx<'_>) -> Vec<String> {
        let prepared = self.prepare(ctx);
        let value = self
            .known_option_value(prepared.ctx().get(&prepared.name), &prepared.ctx())
            .filter(|value| !self.is_blank(value));
        let prepared = prepared.with_state(cell_text(value.as_ref()));
        let ctx = prepared.ctx();
        if !self.is_visible(&ctx) {
            return Vec::new();
        }
        // 取值不进提交面的字段以锁定状态求规则，准入规则据此放过用户改不了的存量取值。
        let ctx = ctx.locked_if(!self.is_saved(&ctx));
        let mut messages = Vec::new();
        if self.required.get(&ctx) && is_empty_value(value.as_ref()) {
            push_unique(&mut messages, self.required_text(&ctx));
        }
        for rule in &self.rules {
            if !rule.applies_to_empty() && is_empty_value(value.as_ref()) {
                continue;
            }
            let Err(default) = rule.check(value.as_ref(), &ctx) else {
                continue;
            };
            push_unique(&mut messages, self.failure_text(rule, &default, &ctx));
        }
        if !is_empty_value(value.as_ref()) {
            self.validate_constraints(value.as_ref(), &ctx, &mut messages);
        }
        messages
    }

    /// 字段声明 `required` 时的失败文案。
    pub(super) fn required_text(&self, ctx: &ClosureCtx<'_>) -> String {
        self.message_for(
            "required",
            &ctx.sdui(crate::sdui::schema::validation::REQUIRED_MESSAGE),
            ctx,
        )
    }

    /// 一条规则失败时给用户的文案：规则自带的覆盖优先，其次字段按 key 的覆盖，最后是默认文案。服务端判定与下发给浏览器的规则共用它。
    pub(super) fn failure_text(&self, rule: &Rule, default: &str, ctx: &ClosureCtx<'_>) -> String {
        match rule.override_message(ctx) {
            Some(text) => self.interpolate(text, ctx),
            None => self.message_for(rule.key(), default, ctx),
        }
    }

    /// 字段在提交面上的最终取值。`None` 表示该字段整条路径都不该进提交面：disabled 与 readonly 只是浏览器属性，攻击者去掉属性改值就能写进 store，因此默认排除；不可见字段里隐藏前写入的值同样默认排除。显式 `saved` 覆盖这三条。
    pub fn dehydrated(&self, value: Option<&Value>, ctx: &ClosureCtx<'_>) -> Option<Value> {
        let prepared = self.prepare(ctx);
        let value = self
            .known_option_value(value, &prepared.ctx())
            .filter(|value| !self.is_blank(value));
        let value = value.as_ref();
        let prepared = prepared.with_state(cell_text(value));
        let ctx = prepared.ctx();
        self.is_saved(&ctx)
            .then(|| self.dehydrate.apply(value, &ctx))
    }

    /// 取值是否进提交面。`validate` 与 `dehydrated` 共用这一处判定。
    fn is_saved(&self, ctx: &ClosureCtx<'_>) -> bool {
        match &self.dehydrate.saved {
            Some(saved) => saved.get(ctx),
            None => self.is_visible(ctx) && !self.disabled.get(ctx) && !self.readonly.get(ctx),
        }
    }

    fn is_blank(&self, value: &Value) -> bool {
        self.blank_value.is_some_and(|blank| blank(value))
    }

    /// 按 `option_values` 过滤 store 取值：单值不在选项里变成空串，数组只留选项里的项。没有声明时原样返回。
    fn known_option_value(&self, value: Option<&Value>, ctx: &ClosureCtx<'_>) -> Option<Value> {
        let Some(known) = &self.option_values else {
            return value.cloned();
        };
        let known = known.get(ctx);
        let listed = |value: &Value| {
            scalar_text(value).is_some_and(|text| text.is_empty() || known.contains(&text))
        };
        Some(match value? {
            Value::Array(items) => {
                Value::Array(items.iter().filter(|item| listed(item)).cloned().collect())
            }
            Value::Null => Value::Null,
            item if listed(item) => item.clone(),
            _ => Value::String(String::new()),
        })
    }

    pub(super) fn message_for(&self, key: &str, default: &str, ctx: &ClosureCtx<'_>) -> String {
        let text = match self.validation_messages.get(key) {
            Some(message) => message.get(ctx),
            None => default.to_string(),
        };
        self.interpolate(text, ctx)
    }

    fn interpolate(&self, text: String, ctx: &ClosureCtx<'_>) -> String {
        text.replace(":attribute", &self.attribute_name(ctx))
    }
}

fn push_unique(messages: &mut Vec<String>, message: String) {
    if !messages.contains(&message) {
        messages.push(message);
    }
}

fn bind_text(prepared: &PreparedField<'_>, authored: String) -> String {
    match prepared.ctx().get(&prepared.name) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        Some(Value::Bool(flag)) => flag.to_string(),
        _ => authored,
    }
}

fn scalar_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        Value::Bool(flag) => Some(flag.to_string()),
        _ => None,
    }
}

fn stored_values(prepared: &PreparedField<'_>) -> Option<Vec<String>> {
    match prepared.ctx().get(&prepared.name)? {
        Value::Array(values) => Some(values.iter().filter_map(scalar_text).collect()),
        value => scalar_text(value).map(|value| vec![value]),
    }
}

fn bind_flag(prepared: &PreparedField<'_>, authored: bool) -> bool {
    match prepared.ctx().get(&prepared.name) {
        Some(value @ (Value::Bool(_) | Value::String(_) | Value::Number(_))) => {
            is_truthy(Some(value))
        }
        _ => authored,
    }
}
