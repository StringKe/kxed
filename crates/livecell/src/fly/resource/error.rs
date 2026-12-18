//! Resource 操作的失败面。打开页面时的失败按种类渲染结果页：找不到是 404，无权是 403，其余带返回或重试；
//! 事件里的失败按种类发通知，标了字段的失败落到字段上。错误文案会直接进页面，实现方不要把内部细节写进来。
//! 无权在这一层叫 `Denied`，转成 runtime 的 `LiveError`、SDUI 的 `ViewState` 与 `RecordError` 时跟随 HTTP 403 叫 `Forbidden`。

use super::actions::BulkReport;
use crate::sdui::i18n::BuiltinMessage;
use crate::sdui::table::records::LocalizedError;
use crate::sdui::table::{FilterValueError, RecordError};
use crate::sdui::{
    FieldErrors, Language, LiveError, LiveErrorKind, PageLanguage, RenderOperation, Validator,
    Viewer,
};
use serde_json::Value;
use std::fmt;

/// 失败的种类。页面据此选结果页（`NotFound` 是 404 结果页，不是空态）或通知，产品据此决定要不要重试。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResourceErrorKind {
    /// 记录不存在，或者当前 viewer 不该知道它存在。
    NotFound,
    /// 当前 viewer 无权执行这个操作。
    Denied,
    /// 输入不合法：服务端二次校验、类型不符、无效筛选或游标。改了输入才会成功，原样重试没有用。
    Invalid,
    /// 并发写冲突、唯一约束冲突这类重试前需要用户介入的失败。
    Conflict,
    /// 写入的结果未确认，例如 COMMIT 回执丢失：记录可能已经生效，重提前要先核对。
    Unconfirmed,
    /// 其余失败，重试可能成功。
    Failed,
}

/// 一次 Resource 操作的失败。`field` 指向出错的表单字段，页面把文案落到该字段下方。
/// 带目录文案的失败（Fly 内置或 [`Self::with_builtin_message`]）按 page locale 解析；应用传入的纯文本原样显示。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResourceError {
    kind: ResourceErrorKind,
    message: String,
    localized: Option<Box<LocalizedError>>,
    field: Option<String>,
    field_errors: FieldErrors,
    bulk: Option<Box<BulkReport>>,
}

impl ResourceError {
    pub fn new(kind: ResourceErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            localized: None,
            field: None,
            field_errors: FieldErrors::new(),
            bulk: None,
        }
    }

    /// 服务端二次校验的结果（`Validator::run_as` 的返回值）转成 `Invalid`，全部不合格字段的文案一起退回表单；
    /// 没有错误时返回 None。`field()` 是按字段名排序的第一个，文案是 `Validator` 求值时的语言。
    pub fn from_validation(errors: FieldErrors) -> Option<Self> {
        let first = errors.keys().next()?.clone();
        let mut error = Self::operation(ResourceErrorKind::Invalid).on_field(first);
        error.field_errors = errors;
        Some(error)
    }

    /// 写入前的服务端二次校验一步写成 `ResourceError::validate(&validator, data, viewer)?`：
    /// 按可信 viewer 跑全部规则，有不合格字段时返回 [`Self::from_validation`] 的 `Invalid`。service 拿不到页面语言，文案是英文。
    pub fn validate(validator: &Validator, data: &Value, viewer: &Viewer) -> Result<(), Self> {
        Self::validate_localized(validator, data, viewer, &Language::default())
    }

    /// 已知语言时用它：页面事件里传 `EventCtx`，API handler 或导入任务传 `LivecellRuntime::language(locale)`；
    /// 规则文案与字段名按 `Validator::run_localized` 的顺序取。
    pub fn validate_localized(
        validator: &Validator,
        data: &Value,
        viewer: &Viewer,
        page: &impl PageLanguage,
    ) -> Result<(), Self> {
        let errors = validator.run_localized(data, viewer, RenderOperation::Event, page);
        Self::from_validation(errors).map_or(Ok(()), Err)
    }

    /// `new(kind, ..).with_builtin_message(message)` 的简写，`message()` 取目录条目的英文，与 `RecordError::translated` 对应。
    /// service 里拿不到页面语言，应用的失败文案要翻译时用它。
    pub fn translated(kind: ResourceErrorKind, message: BuiltinMessage) -> Self {
        Self::new(kind, message.text(&Language::default())).with_builtin_message(message)
    }

    /// 带上一份 `Builtin` 目录的条目，页面按 page locale 显示；`message()` 仍是日志与 Display 用的原文。
    /// 与 `RecordError::with_builtin_message` 同名同义。
    pub fn with_builtin_message(mut self, message: BuiltinMessage) -> Self {
        self.localized = Some(Box::new(LocalizedError::Builtin(message)));
        self
    }

    pub(crate) fn with_filter_error(mut self, error: FilterValueError) -> Self {
        self.localized = Some(Box::new(LocalizedError::Filter(error)));
        self
    }

    pub(crate) fn builtin(kind: ResourceErrorKind, key: &'static str) -> Self {
        Self::translated(kind, BuiltinMessage::new(crate::fly::i18n::builtin(), key))
    }

    /// 按种类取 Fly 内置的通用文案，页面按 page locale 显示。调用 kxed 能力失败时由 `kxed_plugin_livecell::into_resource_error` 选种类，应用不必为每个调用点另写文案。
    pub fn operation(kind: ResourceErrorKind) -> Self {
        let key = match kind {
            ResourceErrorKind::NotFound => "fly-record-not-found",
            ResourceErrorKind::Denied => "fly-operation-denied",
            ResourceErrorKind::Invalid => "fly-invalid-request",
            ResourceErrorKind::Conflict => "fly-error-data-conflict",
            ResourceErrorKind::Unconfirmed => "fly-error-operation-unconfirmed",
            ResourceErrorKind::Failed => "fly-error-operation-failed",
        };
        Self::builtin(kind, key)
    }

    /// 乐观锁冲突：记录在页面读出之后被别人改过或删掉。`SeaOrmStore::update` 在版本列不符时返回它，procedure 的 409 `database_version_conflict` 经 `into_resource_error` 同样归到这里。
    pub fn version_conflict() -> Self {
        Self::builtin(ResourceErrorKind::Conflict, "fly-error-version-conflict")
    }

    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(ResourceErrorKind::NotFound, message)
    }

    pub fn denied(message: impl Into<String>) -> Self {
        Self::new(ResourceErrorKind::Denied, message)
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ResourceErrorKind::Invalid, message)
    }

    /// 构造带字段名的表单校验失败，页面会把文案直接落在该字段下方。
    pub fn validation(field: impl Into<String>, message: impl Into<String>) -> Self {
        Self::invalid(message).on_field(field)
    }

    pub fn conflict(message: impl Into<String>) -> Self {
        Self::new(ResourceErrorKind::Conflict, message)
    }

    pub fn unconfirmed(message: impl Into<String>) -> Self {
        Self::new(ResourceErrorKind::Unconfirmed, message)
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self::new(ResourceErrorKind::Failed, message)
    }

    /// 标出出错的表单字段，名字与表单字段名相同，例如 `amount` 或 `lines.0.qty`。
    /// 不论种类，新建、编辑页与动作弹窗都把带字段的错误落在该字段下方，不带字段的才显示在提交区上方。
    pub fn on_field(mut self, field: impl Into<String>) -> Self {
        self.field = Some(field.into());
        self
    }

    /// 附带批量动作的真实逐条回执；无真实逐条结果时不要设置。
    pub fn with_bulk_report(mut self, report: BulkReport) -> Self {
        self.bulk = Some(Box::new(report));
        self
    }

    pub fn bulk_report(&self) -> Option<&BulkReport> {
        self.bulk.as_deref()
    }

    pub const fn kind(&self) -> ResourceErrorKind {
        self.kind
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    /// 目录文案的条目，`.key()` 取 key；纯文本失败为 None。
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

    /// 新建页把内置的拒权文案换成「新建」的说法；应用自带的拒权文案与其他错误原样保留。
    pub(crate) fn for_create(self) -> Self {
        match (self.kind(), self.builtin_message()) {
            (ResourceErrorKind::Denied, Some(_)) => {
                Self::builtin(ResourceErrorKind::Denied, "fly-operation-denied-create")
            }
            _ => self,
        }
    }

    /// 显示文案：目录文案按 `Builtin::text` 的顺序取，应用条目优先；纯文本原样返回 `message`。
    /// `page` 在 render 里是 ctx，在 mount 与事件里是 `MountCtx` 或 `EventCtx`。
    pub fn localized_message(&self, page: &impl PageLanguage) -> String {
        match self.localized.as_deref() {
            Some(localized) => localized.localized_message(page, |_| None),
            None => self.message.clone(),
        }
    }

    pub fn field(&self) -> Option<&str> {
        self.field.as_deref()
    }

    /// `from_validation` 带来的全部字段错误，键是字段名；其余构造器为空。
    pub fn field_errors(&self) -> &FieldErrors {
        &self.field_errors
    }

    pub const fn is_not_found(&self) -> bool {
        matches!(self.kind, ResourceErrorKind::NotFound)
    }

    /// 整页结论的首屏状态：记录不存在是 404，无权是 403，其余失败仍是 200 带结果页，首屏不因取数失败回 5xx。
    pub(crate) const fn page_status(&self) -> Option<u16> {
        match self.kind {
            ResourceErrorKind::NotFound => Some(404),
            ResourceErrorKind::Denied => Some(403),
            _ => None,
        }
    }

    pub(crate) const fn is_retryable(&self) -> bool {
        matches!(self.kind, ResourceErrorKind::Failed)
    }

    pub(crate) const fn is_unconfirmed(&self) -> bool {
        matches!(self.kind, ResourceErrorKind::Unconfirmed)
    }

    /// 通知级别：找不到、无权、输入非法与结果未确认按 warning 报；其余按 danger 报。
    pub const fn level(&self) -> &'static str {
        match self.kind {
            ResourceErrorKind::NotFound
            | ResourceErrorKind::Denied
            | ResourceErrorKind::Invalid
            | ResourceErrorKind::Unconfirmed => "warning",
            ResourceErrorKind::Conflict | ResourceErrorKind::Failed => "danger",
        }
    }

    /// 页头在没有记录可展示时退回文案的目录 key，与正文失败提示的标题对应；不退回资源名，避免和面包屑里同名的列表段相邻重复。四种页面状态各用一条文案，互不冒充。
    pub(crate) const fn status_heading(&self) -> &'static str {
        match self.kind {
            ResourceErrorKind::NotFound => "fly-record-not-found",
            ResourceErrorKind::Denied => "fly-access-denied",
            ResourceErrorKind::Invalid => "fly-invalid-request-title",
            ResourceErrorKind::Conflict
            | ResourceErrorKind::Unconfirmed
            | ResourceErrorKind::Failed => "fly-load-failed",
        }
    }
}

impl fmt::Display for ResourceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ResourceError {}

/// 组件把 Resource 失败直接交给 runtime 时用：`Failed` 的原文只进日志，wire 上是固定文案。
impl From<ResourceError> for LiveError {
    fn from(error: ResourceError) -> Self {
        let live = match error.kind {
            ResourceErrorKind::NotFound => Self::not_found(error.message),
            // Fly 的 Denied 即 runtime 的 Forbidden（HTTP 403），反向转换在下方 `From<LiveError>`。
            ResourceErrorKind::Denied => Self::forbidden(error.message),
            ResourceErrorKind::Invalid => Self::invalid(error.message),
            ResourceErrorKind::Conflict => Self::conflict(error.message),
            ResourceErrorKind::Unconfirmed => Self::unconfirmed(error.message),
            ResourceErrorKind::Failed => return Self::unavailable(error),
        };
        match (error.field, error.field_errors.is_empty()) {
            (_, false) => live.with_fields(error.field_errors),
            (Some(field), true) => live.on_field(field),
            (None, true) => live,
        }
    }
}

/// Resource service 里对返回 `LiveResult` 的组件 API 直接用 `?`；调用 kxed 能力的 `LivecellAppCtx::call` 另有自己的转换。
/// 依赖故障与内部错误的原文不进通知，按 Fly 内置的「操作失败」显示。
impl From<LiveError> for ResourceError {
    fn from(error: LiveError) -> Self {
        let kind = match error.kind() {
            LiveErrorKind::Invalid => ResourceErrorKind::Invalid,
            LiveErrorKind::Forbidden => ResourceErrorKind::Denied,
            LiveErrorKind::NotFound => ResourceErrorKind::NotFound,
            LiveErrorKind::Conflict => ResourceErrorKind::Conflict,
            LiveErrorKind::Unconfirmed => ResourceErrorKind::Unconfirmed,
            _ => return Self::operation(ResourceErrorKind::Failed),
        };
        let mut resource = Self::new(kind, error.message());
        resource.field = error.fields().keys().next().cloned();
        resource.field_errors = error.fields().clone();
        resource
    }
}

/// 列表页的数据源与 Resource 操作共用同一批实现，两个错误类型因此互相可转。
/// 只有 `Failed` 值得重试；`Denied` 转成表格的无权限态，其余转成 permanent。
impl From<ResourceError> for RecordError {
    fn from(error: ResourceError) -> Self {
        let record = match error.kind {
            ResourceErrorKind::Failed => Self::new(error.message),
            ResourceErrorKind::Denied => Self::forbidden(error.message),
            _ => Self::permanent(error.message),
        };
        record.with_localized(error.localized)
    }
}

/// 无权仍是 `Denied`；permanent（非法筛选、失效游标）要用户改了输入才会好，归 `Invalid`。
/// `Conflict` 经 RecordError 往返后因此读作 `Invalid`。
impl From<RecordError> for ResourceError {
    fn from(error: RecordError) -> Self {
        let kind = if error.is_forbidden() {
            ResourceErrorKind::Denied
        } else if error.is_retryable() {
            ResourceErrorKind::Failed
        } else {
            ResourceErrorKind::Invalid
        };
        let mut resource = Self::new(kind, error.message());
        resource.localized = error.into_localized();
        resource
    }
}
