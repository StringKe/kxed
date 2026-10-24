//! 请求记录页：持有进程最近的业务请求，新的在前；详情页列出这个请求的 SQL 语句形状与 WARN 以上日志。只读，没有动作。

use super::gate::{OperatorGate, Read};
use super::{InspectedRequest, RequestLog};
use crate::account::{Operators, OperatorsError};
use crate::i18n::{msg, text};
use crate::{
    ResourceAccess, ResourceContract, ResourceError, ResourceErrorKind, ResourceOperation,
};
use kxed_livecell_sdui::widgets::iso_utc;
use kxed_livecell_sdui::{
    cell_text, BadgeColumn, ClosureCtx, CodeEntry, Color, DateColumn, Infolist, NumberColumn,
    NumberEntry, PageLanguage, Record, RecordPage, RepeatableEntry, Schema, Table, TableQuery,
    TableState, TextColumn, TextEntry, Viewer,
};
use serde_json::{json, Value};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

/// 记录 id 是持有进程内的序号。只对 `operators` 登记的运维开放，其他人在导航里看不到这一页，直接打开得到无权页。
#[derive(Clone)]
pub struct RequestsResource {
    log: Arc<dyn RequestLog>,
    gate: OperatorGate,
}

impl RequestsResource {
    /// 参数与错误同 [`super::QueuesResource::new`]，数据面换成 [`RequestLog`]。
    pub fn new<F, Fut>(
        log: Arc<dyn RequestLog>,
        operators: Operators,
        role_of: F,
    ) -> Result<Self, OperatorsError>
    where
        F: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Option<String>, ResourceError>> + Send + 'static,
    {
        Ok(Self {
            log,
            gate: OperatorGate::new(operators, role_of)?,
        })
    }

    async fn record(&self, id: &str) -> Result<InspectedRequest, ResourceError> {
        let not_found = || ResourceError::operation(ResourceErrorKind::NotFound);
        let id = id.parse::<u64>().map_err(|_| not_found())?;
        self.log.request(id).await?.ok_or_else(not_found)
    }
}

impl ResourceContract for RequestsResource {
    type Record = Value;
    type Id = String;

    fn label() -> String {
        "Request".to_owned()
    }

    fn plural_label() -> String {
        "Requests".to_owned()
    }

    fn localized_label(page: &impl PageLanguage) -> String {
        text(page, "fly-requests-label", &[])
    }

    fn localized_plural_label(page: &impl PageLanguage) -> String {
        text(page, "fly-requests-plural-label", &[])
    }

    fn empty_heading(page: &impl PageLanguage) -> Option<String> {
        Some(text(page, "fly-requests-empty", &[]))
    }

    fn empty_description(page: &impl PageLanguage) -> Option<String> {
        Some(text(page, "fly-requests-empty-description", &[]))
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        format!(
            "{} {}",
            cell_text(record.get("method")),
            cell_text(record.get("route"))
        )
    }

    fn table(state: &TableState) -> Table {
        let started_at = DateColumn::make("started_at")
            .label(msg("fly-requests-started-at"))
            .viewer_time_zone();
        let status = BadgeColumn::make("status_class")
            .label(msg("fly-requests-status"))
            .format_state_using(status_text)
            .colors([
                ("2xx", Color::Success),
                ("3xx", Color::Info),
                ("4xx", Color::Warning),
                ("5xx", Color::Danger),
            ]);
        let milliseconds = |name: &str, label: &'static str| {
            NumberColumn::make(name).label(msg(label)).precision(2)
        };
        Table::make(state)
            .column(started_at)
            .column(TextColumn::make("method").label(msg("fly-requests-method")))
            .column(TextColumn::make("route").label(msg("fly-requests-route")))
            .column(status)
            .column(milliseconds("elapsed_ms", "fly-requests-elapsed"))
            .column(
                NumberColumn::make("statement_count").label(msg("fly-requests-statement-count")),
            )
            .column(milliseconds(
                "statement_elapsed_ms",
                "fly-requests-statement-elapsed",
            ))
            .column(
                TextColumn::make("request_id")
                    .label(msg("fly-requests-request-id"))
                    .copyable(),
            )
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new().cursor_pagination()
    }

    fn form() -> Schema {
        Schema::new()
    }

    fn infolist(record: &Value) -> Infolist {
        let statements = RepeatableEntry::make("statements")
            .label(msg("fly-requests-statements"))
            .placeholder(msg("fly-requests-statements-none"))
            .entry(
                CodeEntry::make("sql")
                    .label(msg("fly-requests-sql"))
                    .syntax("sql"),
            )
            .entry(NumberEntry::make("count").label(msg("fly-requests-statement-count")))
            .entry(milliseconds("elapsed_ms", "fly-requests-statement-elapsed"))
            .entry(NumberEntry::make("failures").label(msg("fly-requests-failures")));
        let logs = RepeatableEntry::make("logs")
            .label(msg("fly-requests-logs"))
            .placeholder(msg("fly-requests-logs-none"))
            .entry(
                TextEntry::make("level")
                    .label(msg("fly-requests-level"))
                    .badge(),
            )
            .entry(TextEntry::make("target").label(msg("fly-requests-target")))
            .entry(CodeEntry::make("message").label(msg("fly-requests-message")));
        Infolist::make(record.clone())
            .entry(
                TextEntry::make("request_id")
                    .label(msg("fly-requests-request-id"))
                    .copyable(),
            )
            .entry(TextEntry::make("method").label(msg("fly-requests-method")))
            .entry(TextEntry::make("route").label(msg("fly-requests-route")))
            .entry(NumberEntry::make("status").label(msg("fly-requests-status")))
            .entry(milliseconds("elapsed_ms", "fly-requests-elapsed"))
            .entry(NumberEntry::make("statement_count").label(msg("fly-requests-statement-count")))
            .entry(milliseconds(
                "statement_elapsed_ms",
                "fly-requests-statement-elapsed",
            ))
            .entry(statements)
            .entry(logs)
            .entry(NumberEntry::make("logs_omitted").label(msg("fly-requests-logs-omitted")))
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    /// 列表与详情都只给运维；没有新建、编辑与删除。
    async fn access(
        &self,
        viewer: &Viewer,
        id: Option<&String>,
    ) -> Result<ResourceAccess, ResourceError> {
        if !self.gate.allows(viewer, Read::Recent).await? {
            return Ok(ResourceAccess::none());
        }
        Ok(match id {
            None => ResourceAccess::none().allow(ResourceOperation::List),
            Some(_) => ResourceAccess::none().allow(ResourceOperation::View),
        })
    }

    /// 游标是上一页最后一条的 id，多取一条判断还有没有下一页。
    async fn list(&self, viewer: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        self.gate.require(viewer, Read::Recent).await?;
        let before = match query.cursor() {
            None => None,
            Some(cursor) => Some(
                cursor
                    .parse::<u64>()
                    .map_err(|_| ResourceError::operation(ResourceErrorKind::Invalid))?,
            ),
        };
        let limit = query.per_page() as usize;
        let mut requests = self.log.requests(before, limit + 1).await?;
        let next = (requests.len() > limit).then(|| {
            requests.truncate(limit);
            requests.last().map(|request| request.id.to_string())
        });
        let records = requests
            .iter()
            .map(|request| Record::new(request.id.to_string(), value(request)));
        Ok(RecordPage::new(records).with_cursors(None, next.flatten()))
    }

    async fn find(&self, viewer: &Viewer, id: &String) -> Result<Value, ResourceError> {
        self.gate.require(viewer, Read::Recent).await?;
        Ok(value(&self.record(id).await?))
    }
}

fn milliseconds(name: &str, label: &'static str) -> NumberEntry {
    NumberEntry::make(name).label(msg(label)).precision(2)
}

fn value(request: &InspectedRequest) -> Value {
    let statements: Vec<Value> = request
        .statements
        .iter()
        .map(|statement| {
            json!({
                "sql": statement.sql,
                "count": statement.count,
                "elapsed_ms": in_milliseconds(statement.elapsed),
                "failures": statement.failures,
            })
        })
        .collect();
    let logs: Vec<Value> = request
        .logs
        .iter()
        .map(|log| json!({ "level": log.level, "target": log.target, "message": log.message }))
        .collect();
    json!({
        "id": request.id.to_string(),
        "request_id": request.request_id,
        "method": request.method,
        "route": request.route,
        "status": request.status,
        "status_class": format!("{}xx", request.status / 100),
        "started_at": iso_utc(request.started_at),
        "elapsed_ms": in_milliseconds(request.elapsed),
        "statement_count": request.statement_count,
        "statement_elapsed_ms": in_milliseconds(request.statement_elapsed),
        "statements": statements,
        "logs": logs,
        "logs_omitted": request.logs_omitted,
    })
}

fn in_milliseconds(elapsed: Duration) -> f64 {
    elapsed.as_secs_f64() * 1000.0
}

fn status_text(ctx: &ClosureCtx<'_>) -> String {
    cell_text(ctx.get("status"))
}
