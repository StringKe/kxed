use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::error::Error as StdError;
use std::fmt;

type Source = Box<dyn StdError + Send + Sync>;

/// 组件错误的类别。前五类的 message 是写给用户的文案，原样上 wire；
/// `Unavailable` 与 `Internal` 在 wire 上只给固定文案，原因只进宿主日志。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum LiveErrorKind {
    Invalid,
    Forbidden,
    NotFound,
    Conflict,
    Unconfirmed,
    Unavailable,
    Internal,
}

pub(crate) const UNAVAILABLE_MESSAGE: &str = "livecell page dependency unavailable";
const INTERNAL_MESSAGE: &str = "livecell component failed";

impl LiveErrorKind {
    pub fn code(self) -> &'static str {
        match self {
            LiveErrorKind::Invalid => "component_invalid",
            LiveErrorKind::Forbidden => "component_forbidden",
            LiveErrorKind::NotFound => "component_not_found",
            LiveErrorKind::Conflict => "component_conflict",
            LiveErrorKind::Unconfirmed => "component_unconfirmed",
            LiveErrorKind::Unavailable => "component_unavailable",
            LiveErrorKind::Internal => "component_internal",
        }
    }

    /// 组件写的 message 能否交给浏览器。
    pub fn is_public(self) -> bool {
        !matches!(self, LiveErrorKind::Unavailable | LiveErrorKind::Internal)
    }

    /// 只读阶段（mount、query）可以按暂时故障重试；事件阶段的 handler 可能已产生副作用，不自动重发。
    pub fn is_retryable(self) -> bool {
        self == LiveErrorKind::Unavailable
    }
}

/// 组件、query、授权、drop 与上传 handler 的错误。比较只看 kind、code、message 与 fields，source 只服务日志。
#[non_exhaustive]
pub struct LiveError {
    kind: LiveErrorKind,
    code: Option<Cow<'static, str>>,
    message: Cow<'static, str>,
    fields: FieldErrors,
    source: Option<Source>,
}

/// 字段路径到该字段的文案；路径与 procedure 的 garde path 相同（`items[0].sku`）。
pub type FieldErrors = BTreeMap<String, Vec<String>>;

pub type LiveResult<T = ()> = Result<T, LiveError>;

impl LiveError {
    fn public(kind: LiveErrorKind, message: impl Into<Cow<'static, str>>) -> Self {
        Self {
            kind,
            code: None,
            message: message.into(),
            fields: FieldErrors::new(),
            source: None,
        }
    }

    fn private(kind: LiveErrorKind, message: &'static str, source: impl Into<Source>) -> Self {
        Self {
            kind,
            code: None,
            message: Cow::Borrowed(message),
            fields: FieldErrors::new(),
            source: Some(source.into()),
        }
    }

    pub fn invalid(message: impl Into<Cow<'static, str>>) -> Self {
        Self::public(LiveErrorKind::Invalid, message)
    }

    pub fn forbidden(message: impl Into<Cow<'static, str>>) -> Self {
        Self::public(LiveErrorKind::Forbidden, message)
    }

    pub fn not_found(message: impl Into<Cow<'static, str>>) -> Self {
        Self::public(LiveErrorKind::NotFound, message)
    }

    pub fn conflict(message: impl Into<Cow<'static, str>>) -> Self {
        Self::public(LiveErrorKind::Conflict, message)
    }

    /// 写入可能已生效但未得到确认：调用方应刷新状态核对，而不是重发。
    pub fn unconfirmed(message: impl Into<Cow<'static, str>>) -> Self {
        Self::public(LiveErrorKind::Unconfirmed, message)
    }

    pub fn unavailable(source: impl Into<Source>) -> Self {
        Self::private(LiveErrorKind::Unavailable, UNAVAILABLE_MESSAGE, source)
    }

    pub fn internal(source: impl Into<Source>) -> Self {
        Self::private(LiveErrorKind::Internal, INTERNAL_MESSAGE, source)
    }

    /// 把本错误的 message 挂到一个表单字段上，是只有一个字段时 [`with_fields`](Self::with_fields) 的简写。
    /// 事件阶段的 `Invalid` 会同时写进字段的校验信息。
    pub fn on_field(mut self, field: impl Into<String>) -> Self {
        let message = self.message.to_string();
        self.fields.entry(field.into()).or_default().push(message);
        self
    }

    /// 按字段给出各自的文案，例如 procedure 校验失败的全部 violations。
    pub fn with_fields(mut self, fields: FieldErrors) -> Self {
        for (field, messages) in fields {
            self.fields.entry(field).or_default().extend(messages);
        }
        self
    }

    pub fn with_source(mut self, source: impl Into<Source>) -> Self {
        self.source = Some(source.into());
        self
    }

    /// 换掉 wire 上按 kind 给的 code，让客户端区分同一类别下的具体结局；kind、状态码与文案不变。
    pub fn with_code(mut self, code: impl Into<Cow<'static, str>>) -> Self {
        let code = code.into();
        debug_assert!(
            !code.is_empty()
                && code
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'),
            "LiveError code {code:?} must be non-empty [a-z0-9_]"
        );
        self.code = Some(code);
        self
    }

    pub fn kind(&self) -> LiveErrorKind {
        self.kind
    }

    pub fn code(&self) -> &str {
        self.code.as_deref().unwrap_or(self.kind.code())
    }

    /// 可以交给浏览器的文案：公开类别是组件写的 message，其余是固定文案。
    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn fields(&self) -> &FieldErrors {
        &self.fields
    }

    /// 只给日志的原因描述，可能带连接串或内部路径，不得交给浏览器。
    pub fn detail(&self) -> String {
        match &self.source {
            Some(source) => format!("{}: {source}", self.message),
            None => self.message.to_string(),
        }
    }
}

impl fmt::Debug for LiveError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("LiveError")
            .field("kind", &self.kind)
            .field("code", &self.code())
            .field("message", &self.message)
            .field("fields", &self.fields)
            .field("source", &self.source.as_ref().map(ToString::to_string))
            .finish()
    }
}

/// Display 带 source，只能进日志；浏览器出口必须用 `message()`。
impl fmt::Display for LiveError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}: {}", self.code(), self.detail())
    }
}

impl StdError for LiveError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        self.source
            .as_deref()
            .map(|source| source as &(dyn StdError + 'static))
    }
}

impl PartialEq for LiveError {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind
            && self.code() == other.code()
            && self.message == other.message
            && self.fields == other.fields
    }
}

impl Eq for LiveError {}

/// 把任意底层错误归为依赖故障或内部错误，原文进 source，不上 wire。
pub trait LiveResultExt<T> {
    fn or_internal(self) -> LiveResult<T>;
    fn or_unavailable(self) -> LiveResult<T>;
}

impl<T, E: Into<Source>> LiveResultExt<T> for Result<T, E> {
    fn or_internal(self) -> LiveResult<T> {
        self.map_err(LiveError::internal)
    }

    fn or_unavailable(self) -> LiveResult<T> {
        self.map_err(LiveError::unavailable)
    }
}

#[cfg(test)]
mod tests;
