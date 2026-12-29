use super::labels::{
    ACTIONS, KIND_COLORS, action_colors, action_display, actor_display, entity_display,
    subject_display, tenant_display,
};
use crate::fly::i18n::msg;
use crate::fly::ops::{AuditExtraColumnKind, AuditLogExtraColumn};
use crate::sdui::display::empty_text;
use crate::sdui::{
    BadgeColumn, ClosureCtx, DateColumn, DateRangeFilter, FilterOption, SelectFilter, Table,
    TableState, TextColumn, TextFilter, cell_text,
};

pub(super) fn build_table(state: &TableState, extra_columns: &[AuditLogExtraColumn]) -> Table {
    let created_at = DateColumn::make("created_at")
        .label(msg("fly-audit-log-created-at"))
        .viewer_time_zone()
        .sortable();
    let kind = BadgeColumn::make("kind")
        .label(msg("fly-audit-log-kind"))
        .labels(KIND_KEYS.map(|(raw, key)| (raw, msg(key))))
        .colors(KIND_COLORS)
        .quick_filter();
    // 对象名与对象类型合并成一列：上行记录显示名，下行对象类型；原始记录标识放进悬停提示。
    let subject = TextColumn::make("subject_label")
        .label(msg("fly-audit-log-subject-column"))
        .format_state_using(subject_display)
        .description_below(entity_display)
        .tooltip(|ctx: &ClosureCtx<'_>| cell_text(ctx.get("subject_id")))
        .nowrap()
        .record_title()
        .always_visible();
    let action = BadgeColumn::make("action")
        .label(msg("fly-audit-log-action"))
        .format_state_using(action_display)
        .colors(action_colors());
    let actor = TextColumn::make("actor_label")
        .label(msg("fly-audit-log-actor"))
        .format_state_using(actor_display)
        .tooltip(|ctx: &ClosureCtx<'_>| cell_text(ctx.get("actor")));
    // 租户列留在列设置里按需勾选，默认不占位。
    let tenant = TextColumn::make("tenant_id")
        .label(msg("fly-audit-log-tenant"))
        .format_state_using(tenant_display)
        .tooltip(|ctx: &ClosureCtx<'_>| cell_text(ctx.get("tenant_id")))
        .hidden_by_default();

    let mut table = Table::make(state)
        .refreshable()
        .searchable()
        .search_placeholder(msg("fly-audit-log-search"))
        .column(created_at)
        .column(kind)
        .column(subject)
        .column(action)
        .column(actor);
    for extra in extra_columns {
        table = append_extra_column(table, extra);
    }
    // 类型与记录时间留在工具条；动作、对象、记录标识、操作者与请求编号收进高级筛选，URL 参数同样有效。
    table
        .column(tenant)
        .filter(kind_filter())
        .filter(action_filter())
        .filter(
            DateRangeFilter::make("created_at")
                .label(msg("fly-audit-log-created-at"))
                .viewer_time_zone(),
        )
        .filter(
            TextFilter::make("entity")
                .label(msg("fly-audit-log-entity"))
                .placeholder(msg("fly-audit-log-entity-placeholder"))
                .advanced(),
        )
        .filter(
            TextFilter::make("subject_id")
                .label(msg("fly-audit-log-subject-id"))
                .placeholder(msg("fly-audit-log-subject-id-placeholder"))
                .advanced(),
        )
        .filter(
            TextFilter::make("actor_id")
                .label(msg("fly-audit-log-actor-id"))
                .placeholder(msg("fly-audit-log-actor-id-placeholder"))
                .advanced(),
        )
        .filter(
            TextFilter::make("request_id")
                .label(msg("fly-audit-log-request-id"))
                .placeholder(msg("fly-audit-log-request-id-placeholder"))
                .advanced(),
        )
}

/// 不选类型时服务端按「实际操作」过滤：去掉表示「全部」的空项，占位写明默认范围。
fn kind_filter() -> SelectFilter {
    let kinds = KIND_KEYS.map(|(raw, key)| FilterOption::new(raw, msg(key)));
    SelectFilter::make("kind")
        .label(msg("fly-audit-log-kind"))
        .placeholder(msg("fly-audit-log-kind-operations"))
        .without_empty()
        .options(
            [
                FilterOption::new("operations", msg("fly-audit-log-kind-operations")),
                FilterOption::new("all", msg("fly-audit-log-kind-all")),
            ]
            .into_iter()
            .chain(kinds),
        )
}

fn action_filter() -> SelectFilter {
    SelectFilter::make("action")
        .label(msg("fly-audit-log-action"))
        .multiple()
        .advanced()
        .options(
            ACTIONS
                .iter()
                .map(|(raw, key)| FilterOption::new(*raw, msg(key))),
        )
}

pub(super) fn append_extra_column(table: Table, extra: &AuditLogExtraColumn) -> Table {
    let field = format!("extras.{}", extra.key());
    let placeholder = extra.placeholder_text().unwrap_or(empty_text()).to_owned();
    match extra.kind() {
        AuditExtraColumnKind::Text => {
            let column = TextColumn::make(field)
                .label(extra.label().to_owned())
                .placeholder(placeholder);
            table.column(column)
        }
        AuditExtraColumnKind::Badge => {
            let mut column = BadgeColumn::make(field)
                .label(extra.label().to_owned())
                .placeholder(placeholder);
            if !extra.value_labels().is_empty() {
                column = column.labels(
                    extra
                        .value_labels()
                        .iter()
                        .map(|(k, v)| (k.clone(), v.clone())),
                );
            }
            if !extra.value_colors().is_empty() {
                column = column.colors(extra.value_colors().iter().map(|(k, c)| (k.clone(), *c)));
            }
            table.column(column)
        }
    }
}

const KIND_KEYS: [(&str, &str); 6] = [
    ("entity", "fly-audit-log-kind-entity"),
    ("record", "fly-audit-log-kind-record"),
    ("auth", "fly-audit-log-kind-auth"),
    ("authz_change", "fly-audit-log-kind-authz-change"),
    ("authz_decision", "fly-audit-log-kind-authz-decision"),
    ("denied", "fly-audit-log-kind-denied"),
];
