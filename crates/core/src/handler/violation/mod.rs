//! 声明式校验的字段错误与按请求改写文案的 SPI。不依赖 garde：i18n plugin 不打开 `validate` 也能提供 [`ValidationMessages`]。

#[cfg(any(feature = "validate", feature = "multipart"))]
mod request;

#[cfg(any(feature = "validate", feature = "multipart"))]
pub(crate) use request::{validation_failed, Localizer};

use axum::http::HeaderMap;
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::sync::Arc;

/// 校验失败时的 `error` 码，状态码是 422。
pub const VALIDATION_FAILED: &str = "validation_failed";

/// 一条字段校验失败：`rule` 是稳定的规则 code（如 `length_min`），`params` 是规则参数，`message` 是发给客户端的文案。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldViolation {
    field: String,
    rule: Cow<'static, str>,
    params: Vec<(Cow<'static, str>, String)>,
    message: String,
}

impl FieldViolation {
    /// `FieldViolation::new("email", "unique", "email is already taken")`；规则参数用 [`FieldViolation::with_param`] 逐个加。
    pub fn new(field: impl Into<String>, rule: &'static str, message: impl Into<String>) -> Self {
        Self {
            field: field.into(),
            rule: Cow::Borrowed(rule),
            params: Vec::new(),
            message: message.into(),
        }
    }

    /// 追加一个规则参数，本地化文案里按同名 Fluent 参数取用（`length_min` 的 `min`）。
    #[must_use]
    pub fn with_param(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.params.push((Cow::Borrowed(name), value.into()));
        self
    }

    /// 从 wire 解码，规则 code 与参数名不再是 `'static`。
    pub(crate) fn decoded(
        field: String,
        rule: String,
        params: Vec<(String, String)>,
        message: String,
    ) -> Self {
        Self {
            field,
            rule: Cow::Owned(rule),
            params: params
                .into_iter()
                .map(|(key, value)| (Cow::Owned(key), value))
                .collect(),
            message,
        }
    }

    pub fn field(&self) -> &str {
        &self.field
    }

    pub fn rule(&self) -> &str {
        &self.rule
    }

    /// 按添加顺序返回 `(参数名, 值)`。
    pub fn params(&self) -> impl Iterator<Item = (&str, &str)> {
        self.params
            .iter()
            .map(|(key, value)| (key.as_ref(), value.as_str()))
    }

    pub fn param(&self, name: &str) -> Option<&str> {
        self.params()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value)
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn set_message(&mut self, message: impl Into<String>) {
        self.message = message.into();
    }

    /// 响应体 `violations` 数组里的一项。
    pub fn to_json(&self) -> Value {
        let params: Map<String, Value> = self
            .params()
            .map(|(key, value)| (key.to_owned(), Value::String(value.to_owned())))
            .collect();
        let mut item = Map::new();
        item.insert("field".to_owned(), Value::String(self.field.clone()));
        item.insert("rule".to_owned(), Value::String(self.rule.to_string()));
        item.insert("params".to_owned(), Value::Object(params));
        item.insert("message".to_owned(), Value::String(self.message.clone()));
        Value::Object(item)
    }
}

type Rewrite = dyn Fn(&HeaderMap, &mut [FieldViolation]) + Send + Sync;

/// 放进 AppState 后，`Valid<..>` 在返回 422 前用它按请求头改写每条 [`FieldViolation`] 的文案；
/// 传入的头只有 `Accept-Language` 与 `Cookie`，一次请求只调用一次。`I18nPlugin` 在 start 时提供它。
#[derive(Clone)]
pub struct ValidationMessages(Arc<Rewrite>);

impl ValidationMessages {
    pub fn new(
        rewrite: impl Fn(&HeaderMap, &mut [FieldViolation]) + Send + Sync + 'static,
    ) -> Self {
        Self(Arc::new(rewrite))
    }

    pub fn rewrite(&self, headers: &HeaderMap, violations: &mut [FieldViolation]) {
        (self.0)(headers, violations);
    }
}

impl std::fmt::Debug for ValidationMessages {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("ValidationMessages")
    }
}

/// `#[garde(custom)]` 等不经过 garde `I18n` 的失败使用的规则 code，`message` 是校验函数返回的原文。
pub const CUSTOM_RULE: &str = "custom";

/// Fluent key 是 `validation-` 加规则 code，下划线换成连字符，例如 `length_min` -> `validation-length-min`；
/// `custom` 规则用校验函数返回的原文代替 code。
pub fn validation_message_key(rule: &str) -> String {
    format!("validation-{}", rule.replace('_', "-"))
}
