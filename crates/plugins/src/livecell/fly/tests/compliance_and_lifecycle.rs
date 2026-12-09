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
