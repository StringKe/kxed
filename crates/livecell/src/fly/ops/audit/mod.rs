//! 只读操作审计日志页：直接读取框架已有的 `kxed_audit_log` 表，支持搜索框与 `kind`、`action`、`entity`、`subject_id`、`actor_id`、`request_id`、日期区间筛选，游标分页，详情页展示变更前后 JSON 与脱敏字段列表。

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

use crate::fly::i18n::{msg, text};
use crate::fly::ops::AuditLogPresenter;
use crate::fly::{RecordHeading, ResourceContract, ResourceProcedures};
use crate::sdui::{
    cell_text, Badge, Infolist, PageLanguage, PreEscaped, Schema, Section, Surface, Table,
    TableQuery, TableSort, TableState, TextEntry,
};
use detail::{changes_entry, summary_infolist};
pub use history_relation::{
    audit_history_relation, AuditHistoryAuthorizer, RecordAuditHistoryResource,
};
pub use labels::audit_entity_candidates;
use labels::{action_label_key, color_of, entity_label_key, kind_label_key, KIND_COLORS};
use serde_json::Value;
use view::build_table;

/// 操作审计日志只读资源页。只对 `operators` 登记的运维开放，其他人在导航里看不到这一页，直接打开得到无权页。
#[derive(Clone, Default)]
pub struct AuditLogResource {
    presenter: Option<AuditLogPresenter>,
}

impl AuditLogResource {
    /// 审计日志页的授权判定统一由宿主 `kxed_core::auth::Authorizer` 与 procedure 承担。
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

    /// 标题旁是类型徽章，标题下是日志 ID。
    fn record_heading(record: &Value, page: &impl PageLanguage) -> RecordHeading {
        let kind = cell_text(record.get("kind"));
        let label = kind_label_key(&kind).map_or_else(|| kind.clone(), |key| text(page, key, &[]));
        let id = cell_text(record.get("id"));
        RecordHeading::new()
            .status(Badge::make(label).color(color_of(&KIND_COLORS, &kind)))
            .subheading(text(page, "fly-audit-log-heading-id", &[("id", id.into())]))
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

    fn should_show_view_row_action() -> bool {
        true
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
        let overview = Section::make(msg("fly-audit-log-label")).schema(
            Schema::new().component(
                summary_infolist(record)
                    .horizontal()
                    .columns(1u8)
                    .columns_sm(2u8)
                    .columns_md(3u8)
                    .surface(Surface::Plain),
            ),
        );
        let changes = Section::make(msg("fly-audit-log-changes"))
            .collapsible()
            .schema(
                Schema::new().component(
                    Infolist::make(record.clone())
                        .surface(Surface::Plain)
                        .entry(
                            TextEntry::make("redacted_summary")
                                .label(msg("fly-audit-log-redacted"))
                                .placeholder(msg("fly-audit-log-redacted-none")),
                        )
                        .entry(changes_entry().hidden_label()),
                ),
            );
        Schema::new().component(overview).component(changes)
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
