//! 批量动作的真实逐条回执：只在底层执行协议（如 `SeaOrmStore::bulk` 或返回结构化 JSON 的 procedure）提供真实进度时使用，绝不猜测未回报的条目状态。

use crate::fly::ResourceError;
use crate::fly::i18n;
use crate::sdui::{EventCtx, MessageArg};
use serde_json::{Value, json};

/// Procedure 返回 JSON 时必须显式携带该标记字段（`"$kxed_bulk_report": true`）才会被识别为框架批量回执。
pub const BULK_REPORT_MARKER: &str = "$kxed_bulk_report";

/// 批量动作中单条失败记录的标识与可选失败原因。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BulkItemFailure {
    pub id: String,
    pub message: Option<String>,
}

impl BulkItemFailure {
    pub fn new(id: impl Into<String>, message: Option<String>) -> Self {
        Self {
            id: id.into(),
            message,
        }
    }
}

/// 批量动作的真实逐条执行回执。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BulkReport {
    pub succeeded: usize,
    pub failed: Vec<BulkItemFailure>,
    pub unattempted: usize,
    pub rolled_back: bool,
}

impl BulkReport {
    /// 逐条执行并在某条记录停止：前 `succeeded` 条已落库，`failed_id` 失败，后续 `unattempted` 条未尝试。
    pub fn stopped_at(succeeded: usize, failed_id: impl Into<String>, unattempted: usize) -> Self {
        Self {
            succeeded,
            failed: vec![BulkItemFailure::new(failed_id, None)],
            unattempted,
            rolled_back: false,
        }
    }

    /// 整批事务在某条记录失败并回滚：所有记录均未修改。
    pub fn rolled_back_at(failed_id: impl Into<String>, unattempted: usize) -> Self {
        Self {
            succeeded: 0,
            failed: vec![BulkItemFailure::new(failed_id, None)],
            unattempted,
            rolled_back: true,
        }
    }

    /// 整批事务提交阶段确认回滚：所有记录均未修改。
    pub fn rolled_back() -> Self {
        Self {
            succeeded: 0,
            failed: Vec::new(),
            unattempted: 0,
            rolled_back: true,
        }
    }

    /// 逐条继续执行的汇总回执：记录已确认成功数、各失败条目与未尝试数。
    pub fn partial(succeeded: usize, failed: Vec<BulkItemFailure>, unattempted: usize) -> Self {
        Self {
            succeeded,
            failed,
            unattempted,
            rolled_back: false,
        }
    }

    /// 序列化为带显式框架标记的 Procedure JSON 回执。
    pub fn to_procedure_value(&self) -> Value {
        let failed: Vec<Value> = self
            .failed
            .iter()
            .map(|item| match &item.message {
                Some(message) => json!({ "id": item.id, "message": message }),
                None => json!({ "id": item.id }),
            })
            .collect();
        json!({
            BULK_REPORT_MARKER: true,
            "succeeded": self.succeeded,
            "failed": failed,
            "unattempted": self.unattempted,
            "rolled_back": self.rolled_back,
        })
    }

    /// 仅识别显式携带 `"$kxed_bulk_report": true` 的框架批量回执 JSON。
    /// 普通 procedure 返回的业务对象（即使恰好含同名 `succeeded`/`failed` 字段）均返回 `None`，保持正常成功语义。
    pub(crate) fn from_procedure_value(value: &Value) -> Option<Self> {
        let map = value.as_object()?;
        if map.get(BULK_REPORT_MARKER) != Some(&Value::Bool(true)) {
            return None;
        }
        let succeeded = usize::try_from(map.get("succeeded")?.as_u64()?).ok()?;
        let failed_items = map.get("failed")?.as_array()?;
        let mut failed = Vec::with_capacity(failed_items.len());
        for item in failed_items {
            let entry = item.as_object()?;
            let id = match entry.get("id")? {
                Value::String(text) if !text.is_empty() => text.clone(),
                Value::Number(number) => number.to_string(),
                _ => return None,
            };
            let message = match entry.get("message") {
                None | Some(Value::Null) => None,
                Some(Value::String(text)) => Some(text.clone()),
                _ => return None,
            };
            failed.push(BulkItemFailure { id, message });
        }
        let unattempted = match map.get("unattempted") {
            None | Some(Value::Null) => 0,
            Some(value) => usize::try_from(value.as_u64()?).ok()?,
        };
        let rolled_back = match map.get("rolled_back") {
            None | Some(Value::Null) => false,
            Some(value) => value.as_bool()?,
        };
        Some(Self {
            succeeded,
            failed,
            unattempted,
            rolled_back,
        })
    }

    pub(crate) fn has_failure(&self) -> bool {
        self.rolled_back || !self.failed.is_empty() || self.unattempted > 0
    }
}

pub(crate) fn format_bulk_report(
    report: &BulkReport,
    error: Option<&ResourceError>,
    ctx: &EventCtx<'_>,
) -> String {
    let fallback_error = error
        .map(|err| err.localized_message(ctx))
        .unwrap_or_default();
    if report.rolled_back {
        if let Some(first) = report.failed.first() {
            let detail = first.message.as_deref().unwrap_or(&fallback_error);
            return i18n::text(
                ctx,
                "fly-bulk-action-rolled-back-at",
                &[("id", first.id.as_str().into()), ("error", detail.into())],
            );
        }
        return i18n::text(
            ctx,
            "fly-bulk-action-rolled-back",
            &[("error", fallback_error.into())],
        );
    }
    // 单条失败且自带原因、又没有未尝试记录的回执是整批跑完了，不能写成中途停下。
    if report.failed.len() == 1
        && (report.unattempted > 0 || (error.is_some() && report.failed[0].message.is_none()))
    {
        let first = &report.failed[0];
        let detail = first.message.as_deref().unwrap_or(&fallback_error);
        return i18n::text(
            ctx,
            "fly-bulk-action-stopped",
            &[
                ("id", first.id.as_str().into()),
                (
                    "succeeded",
                    MessageArg::from(i64::try_from(report.succeeded).unwrap_or_default()),
                ),
                (
                    "unattempted",
                    MessageArg::from(i64::try_from(report.unattempted).unwrap_or_default()),
                ),
                ("error", detail.into()),
            ],
        );
    }
    if report.failed.is_empty() && report.unattempted > 0 {
        return i18n::text(
            ctx,
            "fly-bulk-action-interrupted",
            &[
                (
                    "succeeded",
                    MessageArg::from(i64::try_from(report.succeeded).unwrap_or_default()),
                ),
                (
                    "unattempted",
                    MessageArg::from(i64::try_from(report.unattempted).unwrap_or_default()),
                ),
            ],
        );
    }
    let details = report
        .failed
        .iter()
        .map(|item| match &item.message {
            Some(message) if !message.is_empty() => format!("{}: {message}", item.id),
            _ => item.id.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    if report.unattempted > 0 {
        return i18n::text(
            ctx,
            "fly-bulk-action-partial-stopped",
            &[
                (
                    "succeeded",
                    MessageArg::from(i64::try_from(report.succeeded).unwrap_or_default()),
                ),
                (
                    "failed",
                    MessageArg::from(i64::try_from(report.failed.len()).unwrap_or_default()),
                ),
                (
                    "unattempted",
                    MessageArg::from(i64::try_from(report.unattempted).unwrap_or_default()),
                ),
                ("details", details.into()),
            ],
        );
    }
    i18n::text(
        ctx,
        "fly-bulk-action-partial",
        &[
            (
                "succeeded",
                MessageArg::from(i64::try_from(report.succeeded).unwrap_or_default()),
            ),
            (
                "failed",
                MessageArg::from(i64::try_from(report.failed.len()).unwrap_or_default()),
            ),
            ("details", details.into()),
        ],
    )
}
