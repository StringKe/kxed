use crate::sdui::i18n::BuiltinMessage;
use crate::sdui::table::query::FilterValueError;
use crate::sdui::{Language, PageLanguage};
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LocalizedError {
    Builtin(BuiltinMessage),
    Filter(FilterValueError),
}

impl LocalizedError {
    pub(crate) const fn builtin_message(&self) -> Option<BuiltinMessage> {
        match self {
            Self::Builtin(message) => Some(*message),
            Self::Filter(_) => None,
        }
    }

    pub(crate) const fn filter_error(&self) -> Option<&FilterValueError> {
        match self {
            Self::Filter(error) => Some(error),
            Self::Builtin(_) => None,
        }
    }

    pub(crate) fn localized_message(
        &self,
        page: &impl PageLanguage,
        resolve_label: impl FnOnce(&str) -> Option<String>,
    ) -> String {
        match self {
            Self::Filter(filter_error) => {
                let label = resolve_label(&filter_error.key);
                filter_error.localized_message(page, label.as_deref())
            }
            Self::Builtin(message) => message.text(page),
        }
    }
}

/// 永久失败可能表示权限撤销，表格据此清除快照，临时失败则保留快照供重试。
/// `message` 原样渲染给最终用户，内部错误由数据源自行记录，不能直接 `to_string` 进来。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordError {
    message: String,
    localized: Option<Box<LocalizedError>>,
    retryable: bool,
    forbidden: bool,
}

impl RecordError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            localized: None,
            retryable: true,
            forbidden: false,
        }
    }

    /// 重试不会变好的失败，例如筛选条件非法或游标失效。无权读这张表用 `forbidden`。
    pub fn permanent(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            localized: None,
            retryable: false,
            forbidden: false,
        }
    }

    /// 当前 viewer 无权读这张表。它是永久失败，表格另外渲染无权限态而不是空态，用户因此不会把「看不到」误读成「没有数据」。
    pub fn forbidden(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            localized: None,
            retryable: false,
            forbidden: true,
        }
    }

    /// `new(..).with_builtin_message(message)` 的简写，`message()` 取目录条目的英文，与 `ResourceError::translated` 对应。
    pub fn translated(message: BuiltinMessage) -> Self {
        Self::new(message.text(&Language::default())).with_builtin_message(message)
    }

    /// 表格改按 page locale 渲染组件库内置目录里的文案；`message` 仍是日志与 Display 用的原文。
    pub fn with_builtin_message(mut self, message: BuiltinMessage) -> Self {
        self.localized = Some(Box::new(LocalizedError::Builtin(message)));
        self
    }

    /// 附加结构化筛选校验失败，渲染时按 page locale 与筛选控件显示名翻译。
    pub(crate) fn with_filter_error(mut self, error: FilterValueError) -> Self {
        self.localized = Some(Box::new(LocalizedError::Filter(error)));
        self
    }

    #[cfg(feature = "fly")]
    pub(crate) fn with_localized(mut self, localized: Option<Box<LocalizedError>>) -> Self {
        self.localized = localized;
        self
    }

    #[cfg(feature = "fly")]
    pub(crate) fn into_localized(self) -> Option<Box<LocalizedError>> {
        self.localized
    }

    /// SDUI 自己判定的永久失败：显示取内置目录 `key`，`message()` 是它的英文。
    pub(crate) fn builtin_permanent(key: &'static str) -> Self {
        let message = crate::sdui::i18n::builtin().message(key);
        Self::permanent(message.text(&Language::default())).with_builtin_message(message)
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub fn builtin_message(&self) -> Option<BuiltinMessage> {
        self.localized
            .as_deref()
            .and_then(LocalizedError::builtin_message)
    }

    pub fn filter_error(&self) -> Option<&FilterValueError> {
        self.localized
            .as_deref()
            .and_then(LocalizedError::filter_error)
    }

    /// 显示文案：筛选校验错误按内置目录本地化，目录文案按 `Builtin::text` 的顺序取，纯文本原样返回 `message`，与 `ResourceError::localized_message` 同义。
    pub fn localized_message(&self, page: &impl PageLanguage) -> String {
        self.localized_message_with_filter_label(page, |_| None)
    }

    /// 显示文案：存在结构化筛选校验失败时先按 `resolve_label` 取筛选控件显示名再按 page locale 格式化。
    pub fn localized_message_with_filter_label(
        &self,
        page: &impl PageLanguage,
        resolve_label: impl FnOnce(&str) -> Option<String>,
    ) -> String {
        match self.localized.as_deref() {
            Some(localized) => localized.localized_message(page, resolve_label),
            None => self.message.clone(),
        }
    }

    pub const fn is_retryable(&self) -> bool {
        self.retryable
    }

    pub const fn is_forbidden(&self) -> bool {
        self.forbidden
    }
}

impl fmt::Display for RecordError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for RecordError {}

impl From<String> for RecordError {
    fn from(message: String) -> Self {
        Self::new(message)
    }
}

impl From<&str> for RecordError {
    fn from(message: &str) -> Self {
        Self::new(message)
    }
}
