//! 跨服务增量事实流接口：`FactFeed`、`SourceFacts`、`FactSourceSpec` 与 503 + `Retry-After: 60` 水位线门控辅助。

mod cursor;
mod decode;
mod source_facts;
mod source_spec;
#[cfg(test)]
mod tests;

pub use cursor::{
    DEFAULT_FACT_PAGE_LIMIT, FACT_RETRY_AFTER_SECS, FactPageOptions, MAX_FACT_PAGE_LIMIT,
    SinceCursor,
};
pub use source_facts::SourceFacts;
pub use source_spec::FactSourceSpec;

use crate::rollups::clock::UtcDay;
use crate::rollups::cutoff::ReportCutoff;
use crate::rollups::error::RollupError;
use async_trait::async_trait;
use kxed_core::http::StatusCode;
use kxed_core::http::extract::Json;
use kxed_core::http::header::RETRY_AFTER;
use kxed_core::http::response::{IntoResponse, Response};
use sea_orm::DatabaseConnection;
use sea_orm::prelude::DateTimeUtc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// 单条标准化业务事实记录。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactRecord {
    pub fact: String,
    pub source_id: String,
    pub member_id: String,
    pub occurred_at: DateTimeUtc,
    pub updated_at: DateTimeUtc,
    pub business_day: UtcDay,
    pub business_line: String,
    pub amount: Option<i64>,
    pub currency: Option<String>,
    pub voided: bool,
    pub attributes: Value,
    pub version: i32,
}

/// 单页增量事实响应；`next_cursor` 为 `None` 表示已追平至本次 `cutoff`。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactPage {
    pub cutoff: DateTimeUtc,
    pub items: Vec<FactRecord>,
    pub next_cursor: Option<SinceCursor>,
}

/// 按事实与 UTC 日统计的条数对账项。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FactCountEntry {
    pub fact: String,
    pub day: UtcDay,
    pub count: u64,
}

/// 跨服务增量业务事实提供方契约（供应用层挂接 `#[query]` / REST / JSON-RPC）。
#[async_trait]
pub trait FactFeed: Send + Sync {
    /// 按 `(updated_at, id)` 游标增量拉取早于 `cutoff` 的一页业务事实。
    async fn list_facts(
        &self,
        db: &DatabaseConnection,
        cutoff: DateTimeUtc,
        options: &FactPageOptions,
    ) -> Result<FactPage, RollupError>;

    /// 按 `[from_day, to_day]` 统计截至 `cutoff` 的每日事实条数，用于跨服务每日核对。
    async fn count_facts(
        &self,
        db: &DatabaseConnection,
        cutoff: DateTimeUtc,
        from_day: UtcDay,
        to_day: UtcDay,
    ) -> Result<Vec<FactCountEntry>, RollupError>;
}

/// 要求全局发布水位线已就绪；未发布时返回 `RollupError::CutoffNotPublished`。
pub fn require_published_cutoff(cutoff: &ReportCutoff) -> Result<DateTimeUtc, RollupError> {
    cutoff.published_at().ok_or(RollupError::CutoffNotPublished)
}

/// 将 `FactFeed` 执行结果转换为带 `Retry-After: 60`（503）语义的 HTTP 响应。
pub fn into_fact_http_response<T: Serialize>(result: Result<T, RollupError>) -> Response {
    match result {
        Ok(payload) => (StatusCode::OK, Json(payload)).into_response(),
        Err(RollupError::CutoffNotPublished) => cutoff_not_published_response(),
        Err(error) => {
            let app_err = kxed_core::AppErr::from(error);
            let status = app_err.status();
            let code = app_err.code().unwrap_or("app_error");
            let body = json!({
                "error": {
                    "code": code,
                    "message": app_err.to_string(),
                }
            });
            (status, Json(body)).into_response()
        }
    }
}

/// 构造水位线尚未发布时的标准 503 响应（含 `Retry-After: 60` 与 `retry_after_secs: 60`）。
pub fn cutoff_not_published_response() -> Response {
    let body = json!({
        "error": {
            "code": "database_unavailable",
            "message": "rollup cutoff has not been published yet",
            "retry_after_secs": FACT_RETRY_AFTER_SECS,
        }
    });
    (
        StatusCode::SERVICE_UNAVAILABLE,
        [(RETRY_AFTER, FACT_RETRY_AFTER_SECS.to_string())],
        Json(body),
    )
        .into_response()
}
