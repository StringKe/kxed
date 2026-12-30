//! 字段自声明联动原语：同步/异步值变化回调、依赖字段声明、Repeater 同行读写与变更集。
//! 回调在事件阶段异步调度，渲染阶段严格同步；异步回调以只读快照入参、声明式变更集出参，配合序号校验防止乱序覆盖。

mod context;

pub(crate) use context::FieldMutationOp;
pub use context::{FieldMutations, FieldUpdateCtx, FieldUpdateInput};

use crate::sdui::PageLanguage;
use serde_json::Value;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// 字段联动回调错误：同时兼容纯 SDUI 字符串错误与 Fly `ResourceError`。
#[derive(Debug)]
#[non_exhaustive]
pub enum FieldHookError {
    Message(String),
    #[cfg(feature = "fly")]
    Resource(crate::fly::ResourceError),
}

impl FieldHookError {
    pub fn new(message: impl Into<String>) -> Self {
        Self::Message(message.into())
    }

    pub fn localized_message(&self, page: &impl PageLanguage) -> String {
        let _ = page;
        match self {
            Self::Message(message) => message.clone(),
            #[cfg(feature = "fly")]
            Self::Resource(error) => error.localized_message(page),
        }
    }
}

impl From<String> for FieldHookError {
    fn from(message: String) -> Self {
        Self::Message(message)
    }
}

impl From<&str> for FieldHookError {
    fn from(message: &str) -> Self {
        Self::Message(message.to_owned())
    }
}

/// 浏览器只能看到 `message()`，带 source 的原文只进日志；启用 `fly` 时保留错误种类，无权仍是 403。
impl From<crate::LiveError> for FieldHookError {
    fn from(error: crate::LiveError) -> Self {
        if std::error::Error::source(&error).is_some() {
            tracing::warn!(target: "kxed::livecell", %error, "field hook failed");
        }
        #[cfg(feature = "fly")]
        return Self::Resource(error.into());
        #[cfg(not(feature = "fly"))]
        Self::Message(error.message().to_owned())
    }
}

#[cfg(feature = "fly")]
impl From<crate::fly::ResourceError> for FieldHookError {
    fn from(error: crate::fly::ResourceError) -> Self {
        Self::Resource(error)
    }
}

#[cfg(feature = "fly")]
impl From<FieldHookError> for crate::fly::ResourceError {
    fn from(error: FieldHookError) -> Self {
        match error {
            FieldHookError::Message(message) => Self::failed(message),
            FieldHookError::Resource(error) => error,
        }
    }
}

/// 同步联动回调返回值转换：支持直接返回 `()` 或 `Result<(), E>`。
pub trait IntoFieldHookOutcome {
    fn into_field_hook_outcome(self) -> Result<(), FieldHookError>;
}

impl IntoFieldHookOutcome for () {
    fn into_field_hook_outcome(self) -> Result<(), FieldHookError> {
        Ok(())
    }
}

impl<E: Into<FieldHookError>> IntoFieldHookOutcome for Result<(), E> {
    fn into_field_hook_outcome(self) -> Result<(), FieldHookError> {
        self.map_err(Into::into)
    }
}

/// 异步联动回调返回值转换：支持直接返回 `FieldMutations` 或 `Result<FieldMutations, E>`。
pub trait IntoFieldMutationsOutcome {
    fn into_field_mutations_outcome(self) -> Result<FieldMutations, FieldHookError>;
}

impl IntoFieldMutationsOutcome for FieldMutations {
    fn into_field_mutations_outcome(self) -> Result<FieldMutations, FieldHookError> {
        Ok(self)
    }
}

impl<E: Into<FieldHookError>> IntoFieldMutationsOutcome for Result<FieldMutations, E> {
    fn into_field_mutations_outcome(self) -> Result<FieldMutations, FieldHookError> {
        self.map_err(Into::into)
    }
}

pub type SyncFieldHook =
    Arc<dyn Fn(&mut FieldUpdateCtx<'_, '_>) -> Result<(), FieldHookError> + Send + Sync>;

pub type AsyncFieldHook = Arc<
    dyn Fn(
            FieldUpdateInput,
        ) -> Pin<Box<dyn Future<Output = Result<FieldMutations, FieldHookError>> + Send>>
        + Send
        + Sync,
>;

/// 挂在 `Field` 上的自声明联动元数据：由 `FieldSet` 在事件阶段收集并按路径或模板行匹配执行。
#[derive(Clone, Default)]
pub struct FieldReactivity {
    pub depends_on: Vec<String>,
    pub on_updated: Vec<SyncFieldHook>,
    pub on_updated_async: Vec<AsyncFieldHook>,
}

impl FieldReactivity {
    pub fn has_hooks(&self) -> bool {
        !self.on_updated.is_empty() || !self.on_updated_async.is_empty()
    }

    pub fn is_empty(&self) -> bool {
        self.depends_on.is_empty() && !self.has_hooks()
    }
}

pub(crate) fn resolve_sibling(row_scope: Option<&str>, name: &str) -> String {
    match row_scope {
        Some(scope) if !scope.is_empty() => format!("{scope}.{name}"),
        _ => name.to_owned(),
    }
}

pub(crate) fn ensure_display_key(name: &str) -> String {
    if name.starts_with('$') {
        name.to_owned()
    } else {
        format!("${name}")
    }
}

pub(crate) fn is_blank_value(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => true,
        Some(Value::String(text)) => text.is_empty(),
        Some(Value::Array(items)) => items.is_empty(),
        _ => false,
    }
}
