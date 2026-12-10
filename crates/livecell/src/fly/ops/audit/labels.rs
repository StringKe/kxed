use crate::fly::i18n::builtin;
use crate::sdui::ClosureCtx;

pub(super) fn kind_label_key(raw: &str) -> Option<&'static str> {
    match raw {
        "entity" => Some("fly-audit-log-kind-entity"),
        "record" => Some("fly-audit-log-kind-record"),
        "auth" => Some("fly-audit-log-kind-auth"),
        "authz_change" => Some("fly-audit-log-kind-authz-change"),
        "authz_decision" => Some("fly-audit-log-kind-authz-decision"),
        _ => None,
    }
}

pub(super) fn entity_label_key(raw: &str) -> Option<&'static str> {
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

pub(super) fn localized_entity(ctx: &ClosureCtx<'_>, raw: &str) -> String {
    match entity_label_key(raw) {
        Some(key) => builtin().text(ctx, key),
        None => raw.to_owned(),
    }
}

pub(super) fn action_label_key(raw: &str) -> Option<&'static str> {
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

pub(super) fn localized_action(ctx: &ClosureCtx<'_>, raw: &str) -> String {
    match action_label_key(raw) {
        Some(key) => builtin().text(ctx, key),
        None => raw.to_owned(),
    }
}
