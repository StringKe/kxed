use super::labels::{kind_label_key, localized_action, localized_entity};
use crate::fly::i18n::{builtin, msg};
use crate::fly::ops::{AuditExtraColumnKind, AuditLogExtraColumn};
use crate::sdui::{
    cell_text, BadgeColumn, ClosureCtx, CodeEntry, Color, DateColumn, DateRangeFilter,
    FilterOption, Infolist, SelectFilter, Table, TableState, TextColumn, TextEntry, TextFilter,
};
use serde_json::Value;

pub(super) fn has_tenant_values(state: &TableState) -> bool {
    state
        .records()
        .iter()
        .any(|record| !cell_text(record.value().get("tenant_id")).is_empty())
}

pub(super) fn build_table(
    state: &TableState,
    show_tenant: bool,
    extra_columns: &[AuditLogExtraColumn],
) -> Table {
    let created_at = DateColumn::make("created_at")
        .label(msg("fly-audit-log-created-at"))
        .viewer_time_zone()
        .with_millis()
        .sortable();
    let kind = BadgeColumn::make("kind")
        .label(msg("fly-audit-log-kind"))
        .labels([
            ("entity", msg("fly-audit-log-kind-entity")),
            ("record", msg("fly-audit-log-kind-record")),
            ("auth", msg("fly-audit-log-kind-auth")),
            ("authz_change", msg("fly-audit-log-kind-authz-change")),
            ("authz_decision", msg("fly-audit-log-kind-authz-decision")),
            ("denied", msg("fly-audit-log-kind-denied")),
        ])
        .colors([
            ("entity", Color::Primary),
            ("record", Color::Info),
            ("auth", Color::Warning),
            ("authz_change", Color::Primary),
            ("authz_decision", Color::Default),
            ("denied", Color::Danger),
        ])
        .quick_filter()
        .tooltip(|ctx: &ClosureCtx<'_>| cell_text(ctx.get("kind")));
    let entity = TextColumn::make("entity")
        .label(msg("fly-audit-log-entity"))
        .format_state_using(|ctx: &ClosureCtx<'_>| {
            let custom = cell_text(ctx.get("entity_label"));
            if !custom.is_empty() {
                return custom;
            }
            let raw = cell_text(ctx.get("entity"));
            localized_entity(ctx, &raw)
        })
        .quick_filter()
        .tooltip(|ctx: &ClosureCtx<'_>| cell_text(ctx.get("entity")));
    let action = BadgeColumn::make("action")
        .label(msg("fly-audit-log-action"))
        .format_state_using(|ctx: &ClosureCtx<'_>| {
            let custom = cell_text(ctx.get("action_label"));
            if !custom.is_empty() {
                return custom;
            }
            let raw = cell_text(ctx.get("action"));
            localized_action(ctx, &raw)
        })
        .colors([
            ("create", Color::Success),
            ("enable", Color::Success),
            ("restore", Color::Success),
            ("allow", Color::Success),
            ("entity_created", Color::Success),
            ("edge_granted", Color::Success),
            ("policy_published", Color::Success),
            ("update", Color::Info),
            ("entity_updated", Color::Info),
            ("role_migrated", Color::Info),
            ("export", Color::Info),
            ("import", Color::Info),
            ("login", Color::Info),
            ("logout", Color::Default),
            ("delete", Color::Danger),
            ("disable", Color::Danger),
            ("deny", Color::Danger),
            ("entity_deleted", Color::Danger),
            ("edge_revoked", Color::Danger),
            ("policy_deleted", Color::Danger),
            ("reset", Color::Warning),
            ("role_deprecated", Color::Warning),
            ("evaluation_error", Color::Warning),
        ])
        .tooltip(|ctx: &ClosureCtx<'_>| cell_text(ctx.get("action")));
    let actor = TextColumn::make("actor_label")
        .label(msg("fly-audit-log-actor"))
        .format_state_using(|ctx: &ClosureCtx<'_>| {
            let label = cell_text(ctx.get("actor_label"));
            let raw = cell_text(ctx.get("actor"));
            if label == "system" || raw == "system" {
                builtin().text(ctx, "fly-audit-log-actor-system")
            } else if !label.is_empty() {
                label
            } else {
                raw
            }
        })
        .tooltip(|ctx: &ClosureCtx<'_>| cell_text(ctx.get("actor")));
    let kind_filter = SelectFilter::make("kind")
        .label(msg("fly-audit-log-kind"))
        .options([
            FilterOption::new("operations", msg("fly-audit-log-kind-operations")),
            FilterOption::new("all", msg("fly-audit-log-kind-all")),
            FilterOption::new("entity", msg("fly-audit-log-kind-entity")),
            FilterOption::new("record", msg("fly-audit-log-kind-record")),
            FilterOption::new("auth", msg("fly-audit-log-kind-auth")),
            FilterOption::new("authz_change", msg("fly-audit-log-kind-authz-change")),
            FilterOption::new("authz_decision", msg("fly-audit-log-kind-authz-decision")),
            FilterOption::new("denied", msg("fly-audit-log-kind-denied")),
        ]);
    let entity_filter = TextFilter::make("entity")
        .label(msg("fly-audit-log-entity"))
        .placeholder(msg("fly-audit-log-entity-placeholder"));
    let subject_filter = TextFilter::make("subject_id")
        .label(msg("fly-audit-log-subject-id"))
        .placeholder(msg("fly-audit-log-subject-id-placeholder"));
    let created_filter = DateRangeFilter::make("created_at")
        .label(msg("fly-audit-log-created-at"))
        .viewer_time_zone();
    let actor_filter = TextFilter::make("actor_id")
        .label(msg("fly-audit-log-actor-id"))
        .placeholder(msg("fly-audit-log-actor-id-placeholder"));
    let request_filter = TextFilter::make("request_id")
        .label(msg("fly-audit-log-request-id"))
        .placeholder(msg("fly-audit-log-request-id-placeholder"));

    let subject = TextColumn::make("subject_label")
        .label(msg("fly-audit-log-subject-id"))
        .format_state_using(|ctx: &ClosureCtx<'_>| {
            let label = cell_text(ctx.get("subject_label"));
            if !label.is_empty() {
                label
            } else {
                cell_text(ctx.get("subject_id"))
            }
        })
        .tooltip(|ctx: &ClosureCtx<'_>| cell_text(ctx.get("subject_id")))
        .nowrap();

    let mut table = Table::make(state)
        .refreshable()
        .column(created_at)
        .column(kind)
        .column(entity)
        .column(action)
        .column(subject)
        .column(actor);
    for extra in extra_columns {
        table = append_extra_column(table, extra);
    }
    if show_tenant {
        let tenant = TextColumn::make("tenant_id")
            .label(msg("fly-audit-log-tenant"))
            .format_state_using(|ctx: &ClosureCtx<'_>| {
                let raw = cell_text(ctx.get("tenant_id"));
                if raw.is_empty() {
                    "—".to_owned()
                } else if raw == "default" {
                    builtin().text(ctx, "fly-audit-log-tenant-default")
                } else {
                    raw
                }
            })
            .tooltip(|ctx: &ClosureCtx<'_>| cell_text(ctx.get("tenant_id")));
        table = table.column(tenant);
    }
    table
        .filter(kind_filter)
        .filter(entity_filter)
        .filter(subject_filter)
        .filter(actor_filter)
        .filter(request_filter)
        .filter(created_filter)
}

fn append_extra_column(table: Table, extra: &AuditLogExtraColumn) -> Table {
    let field = format!("extras.{}", extra.key());
    let placeholder = extra.placeholder_text().unwrap_or("—").to_owned();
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

pub(super) fn summary_infolist(record: &Value) -> Infolist {
    Infolist::make(record.clone())
        .entry(
            TextEntry::make("id")
                .label(msg("fly-audit-log-id"))
                .copyable(),
        )
        .entry(
            crate::sdui::DateEntry::make("created_at")
                .label(msg("fly-audit-log-created-at"))
                .viewer_time_zone()
                .with_millis(),
        )
        .entry(
            TextEntry::make("kind")
                .label(msg("fly-audit-log-kind"))
                .format_state_using(|ctx: &ClosureCtx<'_>| {
                    let raw = cell_text(ctx.get("kind"));
                    kind_label_key(&raw).map_or(raw, |key| builtin().text(ctx, key))
                })
                .badge(),
        )
        .entry(
            TextEntry::make("entity")
                .label(msg("fly-audit-log-entity"))
                .format_state_using(|ctx: &ClosureCtx<'_>| {
                    let custom = cell_text(ctx.get("entity_label"));
                    if !custom.is_empty() {
                        return custom;
                    }
                    let raw = cell_text(ctx.get("entity"));
                    localized_entity(ctx, &raw)
                }),
        )
        .entry(
            TextEntry::make("subject_id")
                .label(msg("fly-audit-log-subject-id"))
                .format_state_using(|ctx: &ClosureCtx<'_>| {
                    let label = cell_text(ctx.get("subject_label"));
                    if !label.is_empty() {
                        label
                    } else {
                        cell_text(ctx.get("subject_id"))
                    }
                })
                .placeholder("—"),
        )
        .entry(
            TextEntry::make("action")
                .label(msg("fly-audit-log-action"))
                .format_state_using(|ctx: &ClosureCtx<'_>| {
                    let custom = cell_text(ctx.get("action_label"));
                    if !custom.is_empty() {
                        return custom;
                    }
                    let raw = cell_text(ctx.get("action"));
                    localized_action(ctx, &raw)
                })
                .badge(),
        )
        .entry(
            TextEntry::make("actor")
                .label(msg("fly-audit-log-actor"))
                .format_state_using(|ctx: &ClosureCtx<'_>| {
                    let label = cell_text(ctx.get("actor_label"));
                    let raw = cell_text(ctx.get("actor"));
                    if label == "system" || raw == "system" {
                        builtin().text(ctx, "fly-audit-log-actor-system")
                    } else if !label.is_empty() {
                        label
                    } else {
                        raw
                    }
                }),
        )
        .entry(
            TextEntry::make("request_id")
                .label(msg("fly-audit-log-request-id"))
                .copyable()
                .placeholder("—"),
        )
        .entry(
            TextEntry::make("tenant_id")
                .label(msg("fly-audit-log-tenant"))
                .format_state_using(|ctx: &ClosureCtx<'_>| {
                    let raw = cell_text(ctx.get("tenant_id"));
                    if raw.is_empty() {
                        "—".to_owned()
                    } else if raw == "default" {
                        builtin().text(ctx, "fly-audit-log-tenant-default")
                    } else {
                        raw
                    }
                })
                .placeholder("—"),
        )
}

pub(super) fn changes_entry() -> CodeEntry {
    CodeEntry::make("changes_pretty")
        .label(msg("fly-audit-log-changes"))
        .syntax("json")
}
