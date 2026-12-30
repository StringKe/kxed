//! `Fly::Action::"App.Access"` 声明式 Cedar 策略构造器与防通配启动校验。

use super::FLY_APP_ACCESS_ACTION;
use crate::auth::{CedarAuthorizer, MemoryEntityStore, StoredEdge, StoredEntity};
use kxed_core::audit::Actor;
use kxed_core::auth::{Authorizer, AuthzRequest, EntityUid, SchemaRegistry};
use std::collections::BTreeMap;
use std::sync::Arc;

/// 声明式生成 `Fly::Action::"App.Access"` 精准放行策略的配置。
#[derive(Debug, Clone)]
pub struct AppAccessPolicyConfig<'a> {
    /// 策略 `@id(...)` 前缀；为空时默认 `"app"`。
    pub policy_prefix: &'a str,
    /// 允许经 `AppRole::"<slug>:<role>"` 放行的目标应用 slug 列表（自动去重并小写化）。
    pub target_slugs: &'a [&'a str],
    /// 跨应用 `AppRole` 角色名集合（如 `&["admin", "operator", "viewer"]`）。
    pub app_roles: &'a [&'a str],
    /// 当前应用 slug（Spoke 场景下自动并入目标列表并可为本地 `Role` 生成本应用放行策略）。
    pub current_app_slug: Option<&'a str>,
    /// 仅对 `current_app_slug` 放行 `App.Access` 的本地 `Role` 列表（如 `&["operator", "viewer"]`）。
    pub local_roles: &'a [&'a str],
    /// 是否附加 `when { principal is Employee && principal.active }` 条件（Hub 侧通常为 `true`）。
    pub require_active_employee: bool,
}

/// 按 [`AppAccessPolicyConfig`] 生成逐应用、逐角色精准收敛的 `Fly::Action::"App.Access"` Cedar 策略文本，
/// 杜绝跨应用无资源约束通配。
pub fn app_access_policies(config: &AppAccessPolicyConfig<'_>) -> String {
    let prefix = match config.policy_prefix.trim() {
        "" => "app",
        other => other,
    };
    let normalized_current = config
        .current_app_slug
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let mut slugs: Vec<String> = Vec::with_capacity(config.target_slugs.len() + 1);
    for raw in config.target_slugs {
        let normalized = raw.trim().to_ascii_lowercase();
        if !normalized.is_empty() && !slugs.contains(&normalized) {
            slugs.push(normalized);
        }
    }
    if let Some(current) = &normalized_current
        && !slugs.contains(current)
    {
        slugs.push(current.clone());
    }

    let guard = if config.require_active_employee {
        " when {\n    principal is Employee && principal.active\n}"
    } else {
        ""
    };

    let mut out = String::new();
    for target_slug in &slugs {
        for &raw_role in config.app_roles {
            let role = raw_role.trim();
            if role.is_empty() {
                continue;
            }
            out.push_str(&format!(
                "\n@id(\"{prefix}-app-access-{target_slug}-{role}\")\npermit(\n    principal in AppRole::\"{target_slug}:{role}\",\n    action == Fly::Action::\"App.Access\",\n    resource == Resource::\"app:{target_slug}\"\n){guard};\n"
            ));
        }
    }

    if let Some(current) = &normalized_current {
        for &raw_role in config.local_roles {
            let role = raw_role.trim();
            if role.is_empty() {
                continue;
            }
            out.push_str(&format!(
                "\n@id(\"{prefix}-local-role-app-access-{role}\")\npermit(\n    principal in Role::\"{role}\",\n    action == Fly::Action::\"App.Access\",\n    resource == Resource::\"app:{current}\"\n);\n"
            ));
        }
    }

    out
}

/// 生成本应用管理员（`Role::"admin"` 与 `AppRole::"<slug>:admin"`）的防通配全放行策略：
/// 对业务动作全放行，对 `Fly::Action::"App.Access"` 严格收敛到 `Resource::"app:<slug>"`。
pub fn scoped_app_admin_policies(app_slug: &str) -> String {
    let normalized = app_slug.trim().to_ascii_lowercase();
    if normalized.is_empty() {
        return String::new();
    }
    format!(
        r#"
@id("{normalized}-admin-all")
permit(
    principal in Role::"admin",
    action,
    resource
) when {{
    action != Fly::Action::"App.Access" || resource == Resource::"app:{normalized}"
}};

@id("{normalized}-approle-admin-all")
permit(
    principal in AppRole::"{normalized}:admin",
    action,
    resource
) when {{
    action != Fly::Action::"App.Access" || resource == Resource::"app:{normalized}"
}};
"#
    )
}

/// 启动期/测试期护栏：探测非超管角色是否存在对 `Fly::Action::"App.Access"` 的无资源约束通配放行。
/// 对每个 `(entity_type, entity_id)` 构造合成员工并探测 `Resource::"app:__kxed_wildcard_probe__"`，放行即返错。
pub async fn assert_no_wildcard_app_access(
    registry: &SchemaRegistry,
    policies: &str,
    non_superadmin_roles: &[(&str, &str)],
) -> Result<(), String> {
    let store = Arc::new(MemoryEntityStore::default());
    let actor = Actor::system();
    let mut probe_emps = Vec::with_capacity(non_superadmin_roles.len());

    for (idx, &(role_type, role_id)) in non_superadmin_roles.iter().enumerate() {
        let emp_uid = EntityUid::new("Employee", format!("__kxed_probe_{idx}"))
            .map_err(|e| format!("construct probe employee uid failed: {e}"))?;
        let role_uid = EntityUid::new(role_type, role_id)
            .map_err(|e| format!("construct probe role uid {role_type}::{role_id} failed: {e}"))?;
        store.insert_entity_sync(
            StoredEntity::new(emp_uid.clone())
                .with_attr("active", true)
                .with_attr("platform_super_admin", false),
        );
        store.insert_entity_sync(StoredEntity::new(role_uid.clone()));
        store.insert_edge_sync(StoredEdge::new(
            emp_uid.clone(),
            role_uid,
            &actor,
            "kxed_app_access_probe",
        ));
        probe_emps.push((emp_uid, format!("{role_type}::\"{role_id}\"")));
    }

    let authorizer = CedarAuthorizer::build(registry, policies, store)
        .map_err(|e| format!("Cedar policy validation failed: {e}"))?;
    let probe_resource = EntityUid::new("Resource", "app:__kxed_wildcard_probe__")
        .map_err(|e| format!("construct probe resource failed: {e}"))?;

    for (emp_uid, role_label) in probe_emps {
        let req = AuthzRequest::new(emp_uid, FLY_APP_ACCESS_ACTION)
            .with_resource(probe_resource.clone(), BTreeMap::new());
        let decision = authorizer
            .inspect(&req)
            .await
            .map_err(|e| format!("probe authorization failed for {role_label}: {e}"))?;
        if decision.enforce_fail_closed().is_allowed() {
            return Err(format!(
                "wildcard Fly::Action::\"App.Access\" detected for non-superadmin {role_label}: policy allowed synthetic resource `app:__kxed_wildcard_probe__`"
            ));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::livecell::fly::fly_access_schema_fragment;
    use kxed_core::auth::{ActionSchema, AttrSchema, AttrType, EntityTypeSchema, SchemaFragment};

    fn test_registry() -> SchemaRegistry {
        let mut fragment = SchemaFragment::new(Some("Demo".to_owned()));
        fragment = fragment
            .with_entity(EntityTypeSchema::new("Role"))
            .with_entity(EntityTypeSchema::new("AppRole"))
            .with_entity(EntityTypeSchema::new("Resource"))
            .with_entity(
                EntityTypeSchema::new("Employee")
                    .with_member_of(["Role", "AppRole"])
                    .with_attr("active", AttrSchema::optional(AttrType::Bool))
                    .with_attr("platform_super_admin", AttrSchema::optional(AttrType::Bool)),
            )
            .with_action(ActionSchema {
                id: "Demo::Action::Read".to_owned(),
                namespace: "Demo".to_owned(),
                name: "Read".to_owned(),
                principal_types: vec!["Employee".to_owned()],
                resource_types: Vec::new(),
                read: true,
                write: false,
                sensitive: false,
            });
        let mut registry = SchemaRegistry::new();
        registry
            .register_fragment(fly_access_schema_fragment())
            .unwrap();
        registry.register_fragment(fragment).unwrap();
        registry
    }

    #[tokio::test]
    async fn scoped_policies_pass_guard_and_wildcard_admin_is_rejected() {
        let registry = test_registry();
        let safe_policies = format!(
            "{}\n{}",
            scoped_app_admin_policies("demo_app"),
            app_access_policies(&AppAccessPolicyConfig {
                policy_prefix: "demo_app",
                target_slugs: &["demo_app", "other_app"],
                app_roles: &["admin", "operator", "viewer"],
                current_app_slug: Some("demo_app"),
                local_roles: &["operator", "viewer"],
                require_active_employee: false,
            })
        );

        assert_no_wildcard_app_access(
            &registry,
            &safe_policies,
            &[
                ("Role", "admin"),
                ("Role", "operator"),
                ("Role", "viewer"),
                ("AppRole", "demo_app:admin"),
                ("AppRole", "other_app:viewer"),
            ],
        )
        .await
        .expect("scoped policies must pass");

        let leaky_policies = r#"
@id("leaky-admin")
permit(
    principal in Role::"admin",
    action,
    resource
);
"#;
        let err = assert_no_wildcard_app_access(&registry, leaky_policies, &[("Role", "admin")])
            .await
            .expect_err("wildcard admin must be rejected");
        assert!(err.contains("Role::\"admin\""));
    }
}
