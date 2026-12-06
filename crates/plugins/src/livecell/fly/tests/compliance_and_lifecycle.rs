use crate::livecell::{FlyAccountConfig, RequireTotpPolicy};
use kxed_core::{ConfigLoader, ConfigSection};

#[test]
fn fly_account_config_parses_compliance_policies_and_validates() {
    let off: FlyAccountConfig = serde_json::from_value(FlyAccountConfig::defaults()).unwrap();
    assert!(!off.force_password_change_on_reset);
    assert_eq!(off.require_totp, RequireTotpPolicy::Off);
    assert!(off.protected_usernames.is_empty());
    off.validate().unwrap();

    let mut cfg_all = FlyAccountConfig::defaults();
    cfg_all["force_password_change_on_reset"] = serde_json::json!(true);
    cfg_all["require_totp"] = serde_json::json!(true);
    cfg_all["protected_usernames"] = serde_json::json!(["root", "superadmin"]);
    let all: FlyAccountConfig = serde_json::from_value(cfg_all).unwrap();
    assert!(all.force_password_change_on_reset);
    assert_eq!(all.require_totp, RequireTotpPolicy::All);
    assert_eq!(all.protected_usernames, vec!["root", "superadmin"]);
    all.validate().unwrap();

    let mut cfg_roles = FlyAccountConfig::defaults();
    cfg_roles["require_totp"] = serde_json::json!(["admin", "owner"]);
    let roles: FlyAccountConfig = serde_json::from_value(cfg_roles).unwrap();
    assert_eq!(
        roles.require_totp,
        RequireTotpPolicy::Roles(vec!["admin".into(), "owner".into()])
    );
    roles.validate().unwrap();

    let mut bad = FlyAccountConfig::defaults();
    bad["protected_usernames"] = serde_json::json!([""]);
    let bad_cfg: FlyAccountConfig = serde_json::from_value(bad).unwrap();
    assert!(bad_cfg.validate().is_err());

    let _ = ConfigLoader::new().load().unwrap();
}

#[cfg(feature = "mesh-iam")]
#[tokio::test]
async fn mesh_iam_lifecycle_adapter_revokes_on_disable_and_preserves_grants_on_password_change() {
    use crate::livecell::fly::lifecycle::mesh_iam_adapter;
    use crate::mesh::iam::{IamRole, MeshIamHub};
    use crate::mesh::MeshClient;
    use kxed_livecell::fly::account::AccountLifecycleEvent;

    let hub = MeshIamHub::in_memory();
    let app_ctx = kxed_core::AppCtx::new(Default::default());
    let mesh = MeshClient::new(None, &app_ctx);
    let role = hub
        .upsert_role(
            Some(&mesh),
            IamRole::new("admin", "Admin").with_permission("billing:*"),
        )
        .await
        .unwrap();
    hub.assign_role_in_tenant(Some(&mesh), "42", "acme", &role.id)
        .await
        .unwrap();

    let adapter = mesh_iam_adapter(hub.clone(), mesh.clone());

    // Password change must NOT delete role bindings (only broadcast invalidation).
    adapter(AccountLifecycleEvent::PasswordChanged { user_id: 42 }).await;
    let after_pw = hub.list_user_roles_in_tenant("42", "acme").await.unwrap();
    assert_eq!(after_pw.len(), 1);

    // Role change must NOT delete bindings either.
    adapter(AccountLifecycleEvent::MemberRoleChanged {
        user_id: 42,
        tenant_id: "acme".into(),
        role: "viewer".into(),
    })
    .await;
    let after_role = hub.list_user_roles_in_tenant("42", "acme").await.unwrap();
    assert_eq!(after_role.len(), 1);

    // User disable MUST revoke all role bindings.
    adapter(AccountLifecycleEvent::UserDisabled { user_id: 42 }).await;
    let after_disable = hub.list_user_roles_in_tenant("42", "acme").await.unwrap();
    assert!(after_disable.is_empty());
}
