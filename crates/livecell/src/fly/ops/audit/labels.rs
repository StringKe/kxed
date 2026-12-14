use crate::fly::i18n::builtin;
use crate::fly::ops::AuditLogPresenter;
use crate::sdui::ClosureCtx;
use crate::Language;

pub(super) fn kind_label_key(raw: &str) -> Option<&'static str> {
    match raw {
        "entity" => Some("fly-audit-log-kind-entity"),
        "record" => Some("fly-audit-log-kind-record"),
        "auth" => Some("fly-audit-log-kind-auth"),
        "authz_change" => Some("fly-audit-log-kind-authz-change"),
        "authz_decision" => Some("fly-audit-log-kind-authz-decision"),
        "denied" => Some("fly-audit-log-kind-denied"),
        _ => None,
    }
}

/// 内置对象展示名：列表按原始名正查，对象筛选按展示名反查，两边共用这一张表。
const ENTITY_LABELS: &[(&[&str], &str)] = &[
    (
        &["user", "users", "kxed_users", "User"],
        "fly-audit-log-entity-user",
    ),
    (&["Employee", "employee"], "fly-audit-log-entity-employee"),
    (&["Policy", "policy"], "fly-audit-log-entity-policy"),
    (&["Resource", "resource"], "fly-audit-log-entity-resource"),
    (&["Role", "role"], "fly-audit-log-entity-role"),
    (&["Group", "group"], "fly-audit-log-entity-group"),
    (
        &["Tenant", "tenant", "kxed_tenants"],
        "fly-audit-log-entity-tenant",
    ),
    (&["App", "app"], "fly-audit-log-entity-app"),
    (&["session", "sessions"], "fly-audit-log-entity-session"),
    (&["api_token", "token"], "fly-audit-log-entity-api-token"),
    (&["fly_export"], "fly-audit-log-entity-export"),
    (&["fly_import"], "fly-audit-log-entity-import"),
    (
        &["setting", "settings", "kxed_settings"],
        "fly-audit-log-entity-settings",
    ),
    (
        &["feature", "features", "kxed_features"],
        "fly-audit-log-entity-features",
    ),
];

pub(super) fn entity_label_key(raw: &str) -> Option<&'static str> {
    ENTITY_LABELS
        .iter()
        .find(|(raws, _)| raws.contains(&raw))
        .map(|(_, key)| *key)
}

/// 对象筛选框里的文字换成要查的原始对象名：原文本身，加上展示名等于它的登记对象与内置对象。
/// 内置展示名按 `languages` 里的每种语言比对（含应用目录的覆盖），比对时忽略首尾空白与大小写。
pub fn audit_entity_candidates(
    text: &str,
    presenter: Option<&AuditLogPresenter>,
    languages: &[Language],
) -> Vec<String> {
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    let wanted = text.to_lowercase();
    let same = |label: &str| label.trim().to_lowercase() == wanted;
    let mut found = vec![text.to_owned()];
    if let Some(presenter) = presenter {
        found.extend(presenter.entities_labelled(same).map(str::to_owned));
    }
    for (raws, key) in ENTITY_LABELS {
        if languages
            .iter()
            .any(|language| same(&builtin().text(language, key)))
        {
            found.extend(raws.iter().map(|raw| (*raw).to_owned()));
        }
    }
    found.sort();
    found.dedup();
    found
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
