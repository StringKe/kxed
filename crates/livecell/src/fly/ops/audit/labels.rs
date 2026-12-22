use crate::fly::i18n::builtin;
use crate::fly::ops::AuditLogPresenter;
use crate::sdui::display::empty_text;
use crate::sdui::{cell_text, ClosureCtx, Color};
use crate::Language;

/// 列表与详情共用的取值到徽章颜色映射：权限变更蓝、认证事件青、越权拒绝红，其余灰。
pub(super) const KIND_COLORS: [(&str, Color); 6] = [
    ("entity", Color::Gray),
    ("record", Color::Gray),
    ("auth", Color::Info),
    ("authz_change", Color::Primary),
    ("authz_decision", Color::Gray),
    ("denied", Color::Danger),
];

/// 创建与授予绿、更新青、撤销与删除红；其余动作灰，见 [`action_colors`]。
const ACTION_TINTS: [(&str, Color); 9] = [
    ("create", Color::Success),
    ("entity_created", Color::Success),
    ("edge_granted", Color::Success),
    ("update", Color::Info),
    ("entity_updated", Color::Info),
    ("delete", Color::Danger),
    ("entity_deleted", Color::Danger),
    ("policy_deleted", Color::Danger),
    ("edge_revoked", Color::Danger),
];

/// 徽章列与条目对没登记的取值用主色，所以内置动作要逐个写出颜色，没特别着色的显式落到灰色。
pub(super) fn action_colors() -> Vec<(&'static str, Color)> {
    ACTIONS
        .iter()
        .map(|(raw, _)| (*raw, color_of(&ACTION_TINTS, raw)))
        .collect()
}

pub(super) fn color_of(colors: &[(&str, Color)], raw: &str) -> Color {
    colors
        .iter()
        .find(|(known, _)| *known == raw)
        .map_or(Color::Gray, |(_, color)| *color)
}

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

/// 内置动作原始值与文案键：列表与详情按原始值正查，动作筛选器的选项直接取这张表。
pub(super) const ACTIONS: [(&str, &str); 23] = [
    ("create", "fly-audit-log-action-create"),
    ("update", "fly-audit-log-action-update"),
    ("delete", "fly-audit-log-action-delete"),
    ("restore", "fly-audit-log-action-restore"),
    ("enable", "fly-audit-log-action-enable"),
    ("disable", "fly-audit-log-action-disable"),
    ("reset", "fly-audit-log-action-reset"),
    ("allow", "fly-audit-log-action-allow"),
    ("deny", "fly-audit-log-action-deny"),
    ("evaluation_error", "fly-audit-log-action-eval-error"),
    ("login", "fly-audit-log-action-login"),
    ("logout", "fly-audit-log-action-logout"),
    ("export", "fly-audit-log-action-export"),
    ("import", "fly-audit-log-action-import"),
    ("policy_published", "fly-audit-log-action-policy-published"),
    ("policy_deleted", "fly-audit-log-action-policy-deleted"),
    ("entity_created", "fly-audit-log-action-entity-created"),
    ("entity_updated", "fly-audit-log-action-entity-updated"),
    ("entity_deleted", "fly-audit-log-action-entity-deleted"),
    ("edge_granted", "fly-audit-log-action-edge-granted"),
    ("edge_revoked", "fly-audit-log-action-edge-revoked"),
    ("role_deprecated", "fly-audit-log-action-role-deprecated"),
    ("role_migrated", "fly-audit-log-action-role-migrated"),
];

pub(super) fn action_label_key(raw: &str) -> Option<&'static str> {
    ACTIONS
        .iter()
        .find(|(known, _)| *known == raw)
        .map(|(_, key)| *key)
}

/// 列表与详情共用的取值文案：登记的展示名优先，其次内置文案，最后原始值。
pub(super) fn entity_display(ctx: &ClosureCtx<'_>) -> String {
    let custom = cell_text(ctx.get("entity_label"));
    if !custom.is_empty() {
        return custom;
    }
    let raw = cell_text(ctx.get("entity"));
    localized_entity(ctx, &raw)
}

pub(super) fn action_display(ctx: &ClosureCtx<'_>) -> String {
    let custom = cell_text(ctx.get("action_label"));
    if !custom.is_empty() {
        return custom;
    }
    let raw = cell_text(ctx.get("action"));
    match action_label_key(&raw) {
        Some(key) => builtin().text(ctx, key),
        None => raw,
    }
}

pub(super) fn kind_display(ctx: &ClosureCtx<'_>) -> String {
    let raw = cell_text(ctx.get("kind"));
    kind_label_key(&raw).map_or(raw, |key| builtin().text(ctx, key))
}

/// 系统操作写「系统」；解析出名字用名字，否则退回 `类型:标识` 原文。
pub(super) fn actor_display(ctx: &ClosureCtx<'_>) -> String {
    let label = cell_text(ctx.get("actor_label"));
    let raw = cell_text(ctx.get("actor"));
    if label == "system" || raw == "system" {
        builtin().text(ctx, "fly-audit-log-actor-system")
    } else if !label.is_empty() {
        label
    } else {
        raw
    }
}

pub(super) fn subject_display(ctx: &ClosureCtx<'_>) -> String {
    let label = cell_text(ctx.get("subject_label"));
    if label.is_empty() {
        cell_text(ctx.get("subject_id"))
    } else {
        label
    }
}

pub(super) fn tenant_display(ctx: &ClosureCtx<'_>) -> String {
    let raw = cell_text(ctx.get("tenant_id"));
    if raw.is_empty() {
        empty_text().to_owned()
    } else if raw == "default" {
        builtin().text(ctx, "fly-audit-log-tenant-default")
    } else {
        raw
    }
}
