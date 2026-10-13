//! 声明式校验的字段错误与按请求改写文案的 SPI。不依赖 garde：i18n plugin 不打开 `validate` 也能提供 [`ValidationMessages`]。

use crate::handler::AppErr;
use crate::RequestContext;
use axum::http::header::{ACCEPT_LANGUAGE, COOKIE};
use axum::http::{Extensions, HeaderMap, StatusCode};
use serde_json::{Map, Value};
use std::borrow::Cow;
use std::sync::Arc;

/// 校验失败时的 `error` 码，状态码是 422。
pub const VALIDATION_FAILED: &str = "validation_failed";

const VALIDATION_MESSAGE: &str = "request validation failed";

/// 422 `validation_failed`：每条 [`FieldViolation`] 的文案进 `fields`，整条进 `violations`；`Valid` 与 multipart 的类型拒绝共用。
pub(crate) fn validation_failed(violations: Vec<FieldViolation>) -> AppErr {
    violations.into_iter().fold(
        AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, VALIDATION_MESSAGE)
            .with_code(VALIDATION_FAILED),
        AppErr::with_violation,
    )
}

/// 应用装了 [`ValidationMessages`] 时，按本次请求的头改写文案；裸 axum 路由没有 `RequestContext`，保持英文。
#[derive(Debug)]
pub(crate) struct Localizer {
    messages: Arc<ValidationMessages>,
    headers: HeaderMap,
}

impl Localizer {
    pub(crate) fn of(extensions: &Extensions, headers: &HeaderMap) -> Option<Self> {
        let messages = extensions
            .get::<RequestContext>()?
            .state::<ValidationMessages>()?;
        Some(Self::new(messages, headers))
    }

    pub(crate) fn new(messages: Arc<ValidationMessages>, headers: &HeaderMap) -> Self {
        Self {
            messages,
            headers: negotiation_headers(headers),
        }
    }

    pub(crate) fn rewrite(&self, violations: &mut [FieldViolation]) {
        self.messages.rewrite(&self.headers, violations);
    }
}

/// 请求体解析会消费整条请求；只留语言协商要读的两个头，校验通过的请求不必复制整份 HeaderMap。
fn negotiation_headers(headers: &HeaderMap) -> HeaderMap {
    let mut kept = HeaderMap::new();
    for name in [ACCEPT_LANGUAGE, COOKIE] {
        for value in headers.get_all(&name) {
            kept.append(name.clone(), value.clone());
        }
    }
    kept
}

/// 一条字段校验失败：`rule` 是稳定的规则 code（如 `length_min`），`params` 是规则参数，`message` 是发给客户端的文案。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldViolation {
    field: String,
    rule: Cow<'static, str>,
    params: Vec<(Cow<'static, str>, String)>,
    message: String,
}

impl FieldViolation {
    pub fn new(
        field: impl Into<String>,
        rule: &'static str,
        params: Vec<(&'static str, String)>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            field: field.into(),
            rule: Cow::Borrowed(rule),
            params: params
                .into_iter()
                .map(|(key, value)| (Cow::Borrowed(key), value))
                .collect(),
            message: message.into(),
        }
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
