//! 只读操作审计日志页：直接读取框架已有的 `kxed_audit_log` 表，支持按 `kind`、`entity`、`actor_id` 筛选与游标分页，详情页展示变更前后 JSON 与脱敏字段列表。

use crate::fly::account::{Operators, OperatorsError};
use crate::fly::i18n::{msg, text};
use crate::fly::{ResourceContract, ResourceProcedures};
use crate::sdui::{
    cell_text, BadgeColumn, CodeEntry, Color, CustomFilter, DateColumn, FilterOption, Html,
    Infolist, PageLanguage, Schema, Section, SelectFilter, Surface, Table, TableQuery, TableState,
    TextColumn, TextEntry, TextInput,
};
use serde_json::Value;

/// 操作审计日志只读资源页。只对 `operators` 登记的运维开放，其他人在导航里看不到这一页，直接打开得到无权页。
#[derive(Clone)]
pub struct AuditLogResource;

impl AuditLogResource {
    /// 审计日志页的判定在宿主 procedure 里，这里按 [`super::QueuesResource::new`] 的同一份 `Operators` 检查装配范围。
    pub fn new(operators: Operators) -> Result<Self, OperatorsError> {
        operators.check(&[])?;
        Ok(Self)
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

    fn icon() -> Option<Html> {
        Some(crate::fly::icons::audit_log())
    }

    fn empty_heading(page: &impl PageLanguage) -> Option<String> {
        Some(text(page, "fly-audit-log-empty", &[]))
    }

    fn empty_description(page: &impl PageLanguage) -> Option<String> {
        Some(text(page, "fly-audit-log-empty-description", &[]))
    }

    fn record_label(record: &Value, _page: &impl PageLanguage) -> String {
        format!(
            "{} · {} #{}",
            cell_text(record.get("entity")),
            cell_text(record.get("action")),
            cell_text(record.get("id"))
        )
    }

    fn table(state: &TableState) -> Table {
        let created_at = DateColumn::make("created_at")
            .label(msg("fly-audit-log-created-at"))
            .viewer_time_zone();
        let kind = BadgeColumn::make("kind")
            .label(msg("fly-audit-log-kind"))
            .colors([
                ("entity", Color::Primary),
                ("record", Color::Info),
                ("auth", Color::Warning),
            ]);
        let action = BadgeColumn::make("action")
            .label(msg("fly-audit-log-action"))
            .colors([
                ("create", Color::Success),
                ("enable", Color::Success),
                ("update", Color::Info),
                ("delete", Color::Danger),
                ("disable", Color::Danger),
                ("reset", Color::Warning),
            ]);
        let kind_filter = SelectFilter::make("kind")
            .label(msg("fly-audit-log-kind"))
            .options([
                FilterOption::new("entity", msg("fly-audit-log-kind-entity")),
                FilterOption::new("record", msg("fly-audit-log-kind-record")),
                FilterOption::new("auth", msg("fly-audit-log-kind-auth")),
            ]);
        let entity_filter =
            CustomFilter::bound(msg("fly-audit-log-entity"), ["entity"], |filter| {
                Schema::new().component(
                    TextInput::make(filter.field_name("entity"))
                        .label(msg("fly-audit-log-entity"))
                        .placeholder(msg("fly-audit-log-entity-placeholder")),
                )
            });
        let actor_filter =
            CustomFilter::bound(msg("fly-audit-log-actor-id"), ["actor_id"], |filter| {
                Schema::new().component(
                    TextInput::make(filter.field_name("actor_id"))
                        .label(msg("fly-audit-log-actor-id"))
                        .placeholder(msg("fly-audit-log-actor-id-placeholder")),
                )
            });

        Table::make(state)
            .column(created_at)
            .column(kind)
            .column(TextColumn::make("entity").label(msg("fly-audit-log-entity")))
            .column(action)
            .column(
                TextColumn::make("subject_id")
                    .label(msg("fly-audit-log-subject-id"))
                    .nowrap(),
            )
            .column(TextColumn::make("actor").label(msg("fly-audit-log-actor")))
            .column(TextColumn::make("tenant_id").label(msg("fly-audit-log-tenant")))
            .filter(kind_filter)
            .filter(entity_filter)
            .filter(actor_filter)
    }

    fn table_defaults() -> TableQuery {
        TableQuery::new().cursor_pagination()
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
                    .columns(1u8)
                    .columns_sm(2u8)
                    .columns_md(3u8)
                    .surface(Surface::Plain),
            ),
        );
        let changes = Section::make(msg("fly-audit-log-changes")).schema(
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

fn summary_infolist(record: &Value) -> Infolist {
    Infolist::make(record.clone())
        .entry(
            TextEntry::make("id")
                .label(msg("fly-audit-log-id"))
                .copyable(),
        )
        .entry(TextEntry::make("created_at").label(msg("fly-audit-log-created-at")))
        .entry(
            TextEntry::make("kind")
                .label(msg("fly-audit-log-kind"))
                .badge(),
        )
        .entry(TextEntry::make("entity").label(msg("fly-audit-log-entity")))
        .entry(
            TextEntry::make("subject_id")
                .label(msg("fly-audit-log-subject-id"))
                .placeholder("—"),
        )
        .entry(
            TextEntry::make("action")
                .label(msg("fly-audit-log-action"))
                .badge(),
        )
        .entry(TextEntry::make("actor").label(msg("fly-audit-log-actor")))
        .entry(
            TextEntry::make("tenant_id")
                .label(msg("fly-audit-log-tenant"))
                .placeholder("—"),
        )
}

fn changes_entry() -> CodeEntry {
    CodeEntry::make("changes_pretty")
        .label(msg("fly-audit-log-changes"))
        .syntax("json")
}
