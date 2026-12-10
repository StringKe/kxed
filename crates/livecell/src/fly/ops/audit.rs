//! 只读操作审计日志页：直接读取框架已有的 `kxed_audit_log` 表，支持按 `kind`、`entity`、`actor_id` 筛选与游标分页，详情页展示变更前后 JSON 与脱敏字段列表。

use crate::fly::i18n::{builtin, msg, text};
use crate::fly::{ResourceContract, ResourceProcedures};
use crate::sdui::{
    cell_text, BadgeColumn, ClosureCtx, CodeEntry, Color, CustomFilter, DateColumn, FilterOption,
    Html, Infolist, PageLanguage, Schema, Section, SelectFilter, Surface, Table, TableQuery,
    TableState, TextColumn, TextEntry, TextInput,
};
use serde_json::Value;

/// 操作审计日志只读资源页。只对 `operators` 登记的运维开放，其他人在导航里看不到这一页，直接打开得到无权页。
#[derive(Clone, Default)]
pub struct AuditLogResource {
    multi_tenant: bool,
}

impl AuditLogResource {
    /// 审计日志页的授权判定统一由宿主 `kxed_core::auth::Authorizer` 与 procedure 承担。
    pub fn new() -> Self {
        Self {
            multi_tenant: false,
        }
    }

    /// 显式开启多租户模式以始终展示「租户」列；默认单租户模式下仅在存在非空 `tenant_id` 数据时展示该列。
    pub fn multi_tenant(mut self, enabled: bool) -> Self {
        self.multi_tenant = enabled;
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

    fn icon() -> Option<Html> {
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
        format!("{entity} · {action} #{}", cell_text(record.get("id")))
    }

    fn table(state: &TableState) -> Table {
        build_table(state, has_tenant_values(state))
    }

    fn table_for(&self, state: &TableState) -> Table {
        build_table(state, self.multi_tenant || has_tenant_values(state))
    }

    fn show_view_row_action() -> bool {
        true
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

fn has_tenant_values(state: &TableState) -> bool {
    state
        .records()
        .iter()
        .any(|record| !cell_text(record.value().get("tenant_id")).is_empty())
}

fn build_table(state: &TableState, show_tenant: bool) -> Table {
    let created_at = DateColumn::make("created_at")
        .label(msg("fly-audit-log-created-at"))
        .viewer_time_zone()
        .with_millis();
    let kind = BadgeColumn::make("kind")
        .label(msg("fly-audit-log-kind"))
        .labels([
            ("entity", msg("fly-audit-log-kind-entity")),
            ("record", msg("fly-audit-log-kind-record")),
            ("auth", msg("fly-audit-log-kind-auth")),
            ("authz_change", msg("fly-audit-log-kind-authz-change")),
            ("authz_decision", msg("fly-audit-log-kind-authz-decision")),
        ])
        .colors([
            ("entity", Color::Primary),
            ("record", Color::Info),
            ("auth", Color::Warning),
            ("authz_change", Color::Primary),
            ("authz_decision", Color::Default),
        ])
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
        .column(created_at)
        .column(kind)
        .column(entity)
        .column(action)
        .column(subject)
        .column(actor);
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
        .filter(actor_filter)
}

fn summary_infolist(record: &Value) -> Infolist {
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

fn kind_label_key(raw: &str) -> Option<&'static str> {
    match raw {
        "entity" => Some("fly-audit-log-kind-entity"),
        "record" => Some("fly-audit-log-kind-record"),
        "auth" => Some("fly-audit-log-kind-auth"),
        "authz_change" => Some("fly-audit-log-kind-authz-change"),
        "authz_decision" => Some("fly-audit-log-kind-authz-decision"),
        _ => None,
    }
}

fn entity_label_key(raw: &str) -> Option<&'static str> {
    match raw {
        "user" | "users" | "kxed_users" | "User" => Some("fly-audit-log-entity-user"),
        "Employee" | "employee" => Some("fly-audit-log-entity-employee"),
        "Policy" | "policy" => Some("fly-audit-log-entity-policy"),
        "Resource" | "resource" => Some("fly-audit-log-entity-resource"),
        "Role" | "role" => Some("fly-audit-log-entity-role"),
        "Group" | "group" => Some("fly-audit-log-entity-group"),
        "Tenant" | "tenant" | "kxed_tenants" => Some("fly-audit-log-entity-tenant"),
        "App" | "app" => Some("fly-audit-log-entity-app"),
        "session" | "sessions" => Some("fly-audit-log-entity-session"),
        "api_token" | "token" => Some("fly-audit-log-entity-api-token"),
        "fly_export" => Some("fly-audit-log-entity-export"),
        "fly_import" => Some("fly-audit-log-entity-import"),
        "setting" | "settings" | "kxed_settings" => Some("fly-audit-log-entity-settings"),
        "feature" | "features" | "kxed_features" => Some("fly-audit-log-entity-features"),
        _ => None,
    }
}

fn localized_entity(ctx: &ClosureCtx<'_>, raw: &str) -> String {
    match entity_label_key(raw) {
        Some(key) => builtin().text(ctx, key),
        None => raw.to_owned(),
    }
}

fn action_label_key(raw: &str) -> Option<&'static str> {
    match raw {
        "create" => Some("fly-audit-log-action-create"),
        "update" => Some("fly-audit-log-action-update"),
        "delete" => Some("fly-audit-log-action-delete"),
        "restore" => Some("fly-audit-log-action-restore"),
        "enable" => Some("fly-audit-log-action-enable"),
        "disable" => Some("fly-audit-log-action-disable"),
        "reset" => Some("fly-audit-log-action-reset"),
        "allow" => Some("fly-audit-log-action-allow"),
        "deny" => Some("fly-audit-log-action-deny"),
        "evaluation_error" => Some("fly-audit-log-action-eval-error"),
        "login" => Some("fly-audit-log-action-login"),
        "logout" => Some("fly-audit-log-action-logout"),
        "export" => Some("fly-audit-log-action-export"),
        "import" => Some("fly-audit-log-action-import"),
        "policy_published" => Some("fly-audit-log-action-policy-published"),
        "policy_deleted" => Some("fly-audit-log-action-policy-deleted"),
        "entity_created" => Some("fly-audit-log-action-entity-created"),
        "entity_updated" => Some("fly-audit-log-action-entity-updated"),
        "entity_deleted" => Some("fly-audit-log-action-entity-deleted"),
        "edge_granted" => Some("fly-audit-log-action-edge-granted"),
        "edge_revoked" => Some("fly-audit-log-action-edge-revoked"),
        "role_deprecated" => Some("fly-audit-log-action-role-deprecated"),
        "role_migrated" => Some("fly-audit-log-action-role-migrated"),
        _ => None,
    }
}

fn localized_action(ctx: &ClosureCtx<'_>, raw: &str) -> String {
    match action_label_key(raw) {
        Some(key) => builtin().text(ctx, key),
        None => raw.to_owned(),
    }
}

fn changes_entry() -> CodeEntry {
    CodeEntry::make("changes_pretty")
        .label(msg("fly-audit-log-changes"))
        .syntax("json")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sdui::schema::SchemaComponent;
    use crate::sdui::{Language, RenderOperation, Viewer};
    use serde_json::json;
    use std::collections::BTreeMap;

    #[test]
    fn record_label_localizes_entity_and_action_and_prefers_custom_labels() {
        let zh = Language::parse("zh-CN").unwrap();
        let builtin_record = json!({
            "id": 42,
            "entity": "user",
            "action": "create"
        });
        assert_eq!(
            AuditLogResource::record_label(&builtin_record, &zh),
            "用户 · 新建 #42"
        );

        let custom_record = json!({
            "id": 99,
            "entity": "order",
            "entity_label": "自定义订单",
            "action": "approve",
            "action_label": "审批通过"
        });
        assert_eq!(
            AuditLogResource::record_label(&custom_record, &zh),
            "自定义订单 · 审批通过 #99"
        );
    }

    #[test]
    fn summary_infolist_localizes_fields_and_renders_millis_timestamp() {
        let zh = Language::parse("zh-CN").unwrap();
        let record = json!({
            "id": 7,
            "created_at": "2026-04-01T08:30:15.456Z",
            "kind": "auth",
            "entity": "user",
            "subject_id": "u-7",
            "action": "login",
            "actor_id": "a-1",
            "actor_label": "管理员甲",
            "tenant_id": "default",
            "request_id": "req-1"
        });
        let errors = BTreeMap::new();
        let viewer = Viewer::anonymous();
        let ctx = ClosureCtx::for_render(&errors, &record, &viewer, RenderOperation::Direct, false)
            .with_language(zh.locale(), zh.catalog());
        let html = summary_infolist(&record).render_schema(&ctx).into_string();
        assert!(html.contains("2026-04-01 08:30:15.456"), "{html}");
        assert!(html.contains("datetime-ms"), "{html}");
        assert!(html.contains("认证事件"), "{html}");
        assert!(html.contains("用户"), "{html}");
        assert!(html.contains("登录"), "{html}");
        assert!(html.contains("管理员甲"), "{html}");
        assert!(html.contains(">默认</dd>"), "{html}");
    }

    #[tokio::test]
    async fn single_tenant_hides_empty_tenant_column_and_enables_view_row_action() {
        use crate::sdui::table::MemoryRecords;

        let mut single_state = TableState::new(
            "audit_logs",
            MemoryRecords::new([json!({
                "id": "1",
                "created_at": "2026-04-01T08:30:15.456Z",
                "kind": "auth",
                "entity": "user",
                "subject_id": "u-1",
                "action": "login",
                "actor": "web:1",
                "tenant_id": ""
            })]),
        );
        single_state.load().await;

        let resource = AuditLogResource::new();
        let single_table = resource.table_for(&single_state);
        assert!(
            !single_table
                .capabilities()
                .declared_columns()
                .contains(&"tenant_id".to_owned()),
            "single-tenant audit table should hide empty tenant_id column"
        );

        let multi_table = AuditLogResource::new()
            .multi_tenant(true)
            .table_for(&single_state);
        assert!(
            multi_table
                .capabilities()
                .declared_columns()
                .contains(&"tenant_id".to_owned()),
            "multi-tenant audit table should keep tenant_id column"
        );

        let mut populated_state = TableState::new(
            "audit_logs",
            MemoryRecords::new([json!({
                "id": "2",
                "created_at": "2026-04-01T08:30:15.456Z",
                "kind": "auth",
                "entity": "user",
                "subject_id": "u-2",
                "action": "login",
                "actor": "web:2",
                "tenant_id": "acme"
            })]),
        );
        populated_state.load().await;
        let auto_multi = AuditLogResource::table(&populated_state);
        assert!(
            auto_multi
                .capabilities()
                .declared_columns()
                .contains(&"tenant_id".to_owned()),
            "audit table should show tenant_id when records contain non-empty tenant values"
        );
        assert!(AuditLogResource::show_view_row_action());
    }
}
