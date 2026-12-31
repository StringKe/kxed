//! 请求记录页：持有进程最近的业务请求，新的在前；详情页列出这个请求的 SQL 语句形状与 WARN 以上日志。只读，没有动作。

use crate::fly::i18n::{msg, text};
use crate::fly::{ResourceContract, ResourceProcedures};
use crate::sdui::{
    BadgeColumn, ClosureCtx, CodeEntry, Color, DateColumn, Icon, Infolist, NumberColumn,
    NumberEntry, PageLanguage, PreEscaped, RepeatableEntry, Schema, Section, Surface, Table,
    TableQuery, TableSort, TableState, TextColumn, TextEntry, cell_text,
};
use serde_json::Value;

/// 记录 id 是持有进程内的序号。只对 `operators` 登记的运维开放，其他人在导航里看不到这一页，直接打开得到无权页。
#[derive(Clone, Default)]
pub struct RequestsResource;

impl RequestsResource {
    /// 请求记录页的授权由宿主 `kxed_core::auth::Authorizer` 与 procedure 判定。
    pub fn new() -> Self {
        Self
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

    fn icon() -> Option<PreEscaped<String>> {
        Some(crate::fly::icons::requests())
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
            .viewer_time_zone()
            .sortable();
        let method = BadgeColumn::make("method")
            .label(msg("fly-requests-method"))
            .colors([
                ("GET", Color::Info),
                ("POST", Color::Primary),
                ("PUT", Color::Primary),
                ("PATCH", Color::Primary),
                ("DELETE", Color::Danger),
            ]);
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
            NumberColumn::make(name)
                .label(msg(label))
                .precision(2)
                .sortable()
        };
        Table::make(state)
            .refreshable()
            .column(started_at)
            .column(method)
            .column(
                TextColumn::make("route")
                    .label(msg("fly-requests-route"))
                    .min_width("10rem"),
            )
            .column(status)
            .column(milliseconds("elapsed_ms", "fly-requests-elapsed"))
            .column(
                NumberColumn::make("statement_count")
                    .label(msg("fly-requests-statement-count"))
                    .sortable(),
            )
            .column(milliseconds(
                "statement_elapsed_ms",
                "fly-requests-statement-elapsed",
            ))
            .column(
                TextColumn::make("request_id")
                    .label(msg("fly-requests-request-id"))
                    .nowrap()
                    .copyable(),
            )
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new()
            .cursor_pagination()
            .with_sort(TableSort::descending("started_at"))
    }

    fn form() -> Schema {
        Schema::new()
    }

    fn infolist(record: &Value) -> Infolist {
        summary_infolist(record)
            .entry(statements_entry())
            .entry(logs_entry())
            .entry(NumberEntry::make("logs_omitted").label(msg("fly-requests-logs-omitted")))
    }

    fn detail(record: &Value) -> Schema {
        let overview = Section::make(msg("fly-requests-label"))
            .icon(Icon::Info)
            .schema(
                Schema::new().component(
                    summary_infolist(record)
                        .columns(1u8)
                        .columns_sm(2u8)
                        .columns_md(3u8)
                        .surface(Surface::Plain),
                ),
            );
        let statements = Section::make(msg("fly-requests-statements"))
            .icon(Icon::Database)
            .schema(
                Schema::new().component(
                    Infolist::make(record.clone())
                        .surface(Surface::Plain)
                        .entry(statements_entry().hidden_label().table()),
                ),
            );
        let logs = Section::make(msg("fly-requests-logs"))
            .icon(Icon::AlertTriangle)
            .schema(
                Schema::new().component(
                    Infolist::make(record.clone())
                        .surface(Surface::Plain)
                        .entry(logs_entry().hidden_label().table())
                        .entry(
                            NumberEntry::make("logs_omitted")
                                .label(msg("fly-requests-logs-omitted")),
                        ),
                ),
            );
        Schema::new()
            .component(overview)
            .component(statements)
            .component(logs)
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    /// 列表与详情都是 `ops.requests.*`，权限在宿主 procedure 里按运维范围判定。
    fn procedures() -> Option<ResourceProcedures> {
        Some(
            ResourceProcedures::new()
                .access("ops.requests.access")
                .list("ops.requests.list")
                .find("ops.requests.find"),
        )
    }
}

fn summary_infolist(record: &Value) -> Infolist {
    Infolist::make(record.clone())
        .entry(
            TextEntry::make("request_id")
                .label(msg("fly-requests-request-id"))
                .copyable(),
        )
        .entry(
            TextEntry::make("method")
                .label(msg("fly-requests-method"))
                .badge(),
        )
        .entry(TextEntry::make("route").label(msg("fly-requests-route")))
        .entry(NumberEntry::make("status").label(msg("fly-requests-status")))
        .entry(milliseconds("elapsed_ms", "fly-requests-elapsed"))
        .entry(NumberEntry::make("statement_count").label(msg("fly-requests-statement-count")))
        .entry(milliseconds(
            "statement_elapsed_ms",
            "fly-requests-statement-elapsed",
        ))
}

fn statements_entry() -> RepeatableEntry {
    RepeatableEntry::make("statements")
        .label(msg("fly-requests-statements"))
        .placeholder(msg("fly-requests-statements-none"))
        .entry(
            CodeEntry::make("sql")
                .label(msg("fly-requests-sql"))
                .syntax("sql"),
        )
        .entry(NumberEntry::make("count").label(msg("fly-requests-statement-count")))
        .entry(milliseconds("elapsed_ms", "fly-requests-statement-elapsed"))
        .entry(NumberEntry::make("failures").label(msg("fly-requests-failures")))
}

fn logs_entry() -> RepeatableEntry {
    RepeatableEntry::make("logs")
        .label(msg("fly-requests-logs"))
        .placeholder(msg("fly-requests-logs-none"))
        .entry(
            TextEntry::make("level")
                .label(msg("fly-requests-level"))
                .badge(),
        )
        .entry(TextEntry::make("target").label(msg("fly-requests-target")))
        .entry(CodeEntry::make("message").label(msg("fly-requests-message")))
}

fn milliseconds(name: &str, label: &'static str) -> NumberEntry {
    NumberEntry::make(name).label(msg(label)).precision(2)
}

fn status_text(ctx: &ClosureCtx<'_>) -> String {
    cell_text(ctx.get("status"))
}
