//! 只读操作审计日志页：直接读取框架已有的 `kxed_audit_log` 表，支持搜索框与 `kind`、`action`、`entity`、`subject_id`、`actor_id`、`request_id`、日期区间筛选，游标分页，详情页展示改动对比表，原始记录与脱敏字段默认收起。

mod detail;
mod history_format;
mod history_relation;
#[cfg(test)]
mod history_relation_tests;
mod labels;
#[cfg(test)]
mod tests;
mod view;
#[cfg(test)]
mod view_tests;

use crate::fly::ViewerTimezone;
use crate::fly::i18n::{msg, text};
use crate::fly::ops::AuditLogPresenter;
use crate::fly::{RecordHeading, ResourceContract, ResourceProcedures};
use crate::sdui::{
    Badge, ClosureCtx, Color, Icon, Infolist, MessageArg, PageLanguage, PreEscaped, Schema,
    Section, Surface, Table, TableQuery, TableSort, TableState, TextEntry, cell_text,
};
use detail::{changes_entry, changes_table, info_infolist, summary_infolist};
pub use history_relation::{
    AuditHistoryAuthorizer, RecordAuditHistoryResource, audit_history_relation,
};
pub use labels::audit_entity_candidates;
use labels::{KIND_COLORS, action_label_key, color_of, entity_label_key, kind_label_key};
use serde_json::Value;
use view::build_table;

/// 按查看者时区写 `YYYY-MM-DD HH:mm:ss`，原值带小数秒时补上毫秒；解析不了就照原样。
fn heading_time(created_at: &str) -> String {
    let Ok(mut time) = ViewerTimezone::current().format_iso(created_at) else {
        return created_at.to_owned();
    };
    if let Some((_, fraction)) = created_at.split_once('.') {
        let millis: String = fraction
            .chars()
            .take_while(char::is_ascii_digit)
            .take(3)
            .collect();
        time = format!("{time}.{millis:0<3}");
    }
    time
}

/// 操作审计日志只读资源页。只对 `operators` 登记的运维开放，其他人在导航里看不到这一页，直接打开得到无权页。
#[derive(Clone, Default)]
pub struct AuditLogResource {
    presenter: Option<AuditLogPresenter>,
}

impl AuditLogResource {
    /// 审计日志页的授权由宿主 `kxed_core::auth::Authorizer` 与 procedure 判定。
    pub fn new() -> Self {
        Self { presenter: None }
    }

    /// 绑定 [`AuditLogPresenter`] 以在列表页自动渲染从 `changes` 载荷抽取的自定义扩展列（如 `result`、`reason`）。
    pub fn with_presenter(mut self, presenter: AuditLogPresenter) -> Self {
        self.presenter = Some(presenter);
        self
    }
}

impl ResourceContract for AuditLogResource {
    type Record = Value;
    type Id = String;

    fn label() -> String {
        "Audit log".to_owned()
    }

    fn plural_label() -> String {
        "Audit logs".to_owned()
    }

    fn localized_label(page: &impl PageLanguage) -> String {
        text(page, "fly-audit-log-label", &[])
    }

    fn localized_plural_label(page: &impl PageLanguage) -> String {
        text(page, "fly-audit-log-plural-label", &[])
    }

    fn icon() -> Option<PreEscaped<String>> {
        Some(crate::fly::icons::audit_log())
    }

    fn table_heading_icon() -> Option<PreEscaped<String>> {
        Self::icon()
    }

    fn empty_heading(page: &impl PageLanguage) -> Option<String> {
        Some(text(page, "fly-audit-log-empty", &[]))
    }

    fn empty_description(page: &impl PageLanguage) -> Option<String> {
        Some(text(page, "fly-audit-log-empty-description", &[]))
    }

    fn record_label(record: &Value, page: &impl PageLanguage) -> String {
        let entity = {
            let custom = cell_text(record.get("entity_label"));
            if !custom.is_empty() {
                custom
            } else {
                let raw = cell_text(record.get("entity"));
                entity_label_key(&raw).map_or(raw, |key| text(page, key, &[]))
            }
        };
        let action = {
            let custom = cell_text(record.get("action_label"));
            if !custom.is_empty() {
                custom
            } else {
                let raw = cell_text(record.get("action"));
                action_label_key(&raw).map_or(raw, |key| text(page, key, &[]))
            }
        };
        format!("{entity} · {action}")
    }

    /// 标题旁是类型徽章，标题下是操作者与时间。
    fn record_heading(record: &Value, page: &impl PageLanguage) -> RecordHeading {
        let kind = cell_text(record.get("kind"));
        let label = kind_label_key(&kind).map_or_else(|| kind.clone(), |key| text(page, key, &[]));
        let mut actor = cell_text(record.get("actor_label"));
        if actor.is_empty() {
            actor = cell_text(record.get("actor"));
        }
        if actor == "system" {
            actor = text(page, "fly-audit-log-actor-system", &[]);
        }
        let time = heading_time(&cell_text(record.get("created_at")));
        RecordHeading::new()
            .status(Badge::make(label).color(color_of(&KIND_COLORS, &kind)))
            .subheading(text(
                page,
                "fly-audit-log-heading-actor",
                &[
                    ("actor", actor.as_str().into()),
                    ("time", time.as_str().into()),
                ],
            ))
    }

    fn table(state: &TableState) -> Table {
        build_table(state, &[])
    }

    fn table_for(&self, state: &TableState) -> Table {
        let extras = self
            .presenter
            .as_ref()
            .map(AuditLogPresenter::extra_columns)
            .unwrap_or(&[]);
        build_table(state, extras)
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new()
            .cursor_pagination()
            .with_sort(TableSort::descending("created_at"))
    }

    fn form() -> Schema {
        Schema::new()
    }

    fn infolist(record: &Value) -> Infolist {
        summary_infolist(record).entry(changes_entry())
    }

    fn detail(record: &Value) -> Schema {
        let overview = Section::make(msg("fly-audit-log-info"))
            .icon(Icon::ClipboardList)
            .schema(
                Schema::new().component(
                    info_infolist(record)
                        .horizontal()
                        .columns(1u8)
                        .columns_sm(2u8)
                        .columns_md(3u8)
                        .surface(Surface::Plain),
                ),
            );
        let compared = record.get("change_compared") == Some(&Value::Bool(true));
        let mut changes = Section::make(msg("fly-audit-log-changes"))
            .icon(Icon::Edit)
            .schema(
                Schema::new().component(
                    Infolist::make(record.clone())
                        .surface(Surface::Plain)
                        .entry(changes_table(compared)),
                ),
            );
        if compared {
            let count = record
                .get("change_rows")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            changes = changes.heading_badge(
                Badge::make(move |ctx: &ClosureCtx<'_>| {
                    text(
                        ctx,
                        "fly-audit-log-change-count",
                        &[("count", MessageArg::Number(count as f64))],
                    )
                })
                .color(Color::Gray),
            );
        }
        let has_redacted = !cell_text(record.get("redacted_summary")).is_empty();
        let raw = Section::make(msg("fly-audit-log-raw"))
            .icon(Icon::Code)
            .collapsed()
            .schema(
                Schema::new().component(
                    Infolist::make(record.clone())
                        .surface(Surface::Plain)
                        .entry(
                            TextEntry::make("redacted_summary")
                                .label(msg("fly-audit-log-redacted"))
                                .visible(has_redacted),
                        )
                        .entry(changes_entry().hidden_label()),
                ),
            );
        Schema::new()
            .component(overview)
            .component(changes)
            .component(raw)
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    /// 列表与详情都是 `ops.audit_log.*`，权限在宿主 procedure 里按运维范围判定。
    fn procedures() -> Option<ResourceProcedures> {
        Some(
            ResourceProcedures::new()
                .access("ops.audit_log.access")
                .list("ops.audit_log.list")
                .find("ops.audit_log.find"),
        )
    }
}
