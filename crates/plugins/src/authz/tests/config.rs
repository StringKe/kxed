use super::support::policy;
use crate::authz::AuthorizationConfig;
use kxed_core::{is_path_rule, ConfigLoader, ConfigSection, MAX_PATH_RULE_BYTES};
use serde_json::json;

fn load(path: &str, value: serde_json::Value) -> Result<(), String> {
    let repository = ConfigLoader::testing()
        .with_override(path, value)
        .unwrap()
        .load()
        .unwrap();
    repository
        .config::<AuthorizationConfig>()
        .map(|_| ())
        .map_err(|error| error.to_string())
}

#[test]
fn malformed_duplicate_and_conflicting_configuration_fails_closed() {
    assert!(load(
        "authorization.policies",
        json!([policy(
            "identity", "alice", "tenant-a", "relative", "exact", "GET", "allow"
        )])
    )
    .is_err());
    assert!(load(
        "authorization.policies",
        json!([policy(
            "identity", "alice", "tenant-a", "/ok", "exact", "get", "allow"
        )])
    )
    .is_err());

    let duplicate = policy(
        "identity", "alice", "tenant-a", "/ok", "exact", "GET", "allow",
    );
    assert!(load(
        "authorization.policies",
        json!([duplicate.clone(), duplicate])
    )
    .unwrap_err()
    .contains("duplicate"));

    let allow = policy(
        "identity", "alice", "tenant-a", "/ok", "exact", "GET", "allow",
    );
    let deny = policy(
        "identity", "alice", "tenant-a", "/ok", "exact", "GET", "deny",
    );
    assert!(load("authorization.policies", json!([allow, deny]))
        .unwrap_err()
        .contains("conflicting"));

    let repository = ConfigLoader::testing()
        .with_override("authorization.public_paths", ["/shared"])
        .unwrap()
        .with_override("authorization.protected_paths", ["/shared"])
        .unwrap()
        .load()
        .unwrap();
    let error = match repository.config::<AuthorizationConfig>() {
        Ok(_) => panic!("expected path conflict"),
        Err(error) => error,
    };
    assert!(error.to_string().contains("conflict"));
}

/// 预检用的配置判定与运行期的 public 前缀表同一结论：最长前缀生效，前缀按路径段匹配。
#[test]
fn the_config_answers_public_paths_without_starting_the_plugin() {
    let config = ConfigLoader::testing()
        .with_override("authorization.public_paths", ["/account"])
        .unwrap()
        .with_override("authorization.protected_paths", ["/account/settings"])
        .unwrap()
        .load()
        .unwrap()
        .config::<AuthorizationConfig>()
        .unwrap();
    assert!(config.is_public_path("/account/login"));
    assert!(!config.is_public_path("/account/settings/profile"));
    assert!(!config.is_public_path("/accounts"));
}

#[test]
fn grouping_and_all_authorization_fields_are_bounded() {
    let long = "x".repeat(257);
    assert!(load(
        "authorization.policies",
        json!([policy(
            "role", &long, "tenant-a", "/ok", "exact", "GET", "allow"
        )])
    )
    .is_err());
    assert!(load(
        "authorization.grouping",
        json!([{"subject": "same", "role": "same", "domain": "tenant-a"}])
    )
    .is_err());
    let grouping = json!({"subject": "alice", "role": "admin", "domain": "tenant-a"});
    assert!(load(
        "authorization.grouping",
        json!([grouping.clone(), grouping])
    )
    .is_err());
    assert!(load(
        "authorization.public_paths",
        json!([format!("/{}", "x".repeat(513))])
    )
    .is_err());
}

/// 请求路径先解码再匹配，写成 URL 形式的规则永远不会命中，deny 或保护覆盖会静默失效。
#[test]
fn path_rules_and_policy_objects_must_be_written_in_decoded_form() {
    for path in ["/files/my%20docs", "/%61dmin", "/a//b", "/a/./b", "/a/../b"] {
        for key in [
            "authorization.public_paths",
            "authorization.protected_paths",
        ] {
            let error = load(key, json!([path])).unwrap_err();
            assert!(error.contains("decoded form"), "{key} {path}: {error}");
        }
        let rule = policy("identity", "alice", "t", path, "prefix", "GET", "deny");
        let error = load("authorization.policies", json!([rule])).unwrap_err();
        assert!(error.contains("decoded form"), "{path}: {error}");
    }
    assert!(load(
        "authorization.protected_paths",
        json!(["/files/my docs", "/100%"])
    )
    .is_ok());
}

/// auth 与 authz 按同一条 `is_path_rule` 校验路径规则，同一规则不能只被其中一个 plugin 接受。
#[test]
fn every_authorization_path_rule_follows_the_shared_core_rule() {
    let longest = format!("/{}", "x".repeat(MAX_PATH_RULE_BYTES - 1));
    let oversized = format!("{longest}x");
    let accepted = ["/", "/api", longest.as_str()];
    let rejected = [
        "",
        "api",
        "/api/",
        "/a?b",
        "/a#b",
        "/a\tb",
        "/a\u{7f}",
        "/%61",
        oversized.as_str(),
    ];
    for (paths, valid) in [(&accepted[..], true), (&rejected[..], false)] {
        for path in paths {
            assert_eq!(is_path_rule(path), valid, "{path}");
            for key in [
                "authorization.public_paths",
                "authorization.protected_paths",
            ] {
                assert_eq!(load(key, json!([path])).is_ok(), valid, "{key} {path}");
            }
            let rule = policy("identity", "alice", "t", path, "exact", "GET", "deny");
            assert_eq!(
                load("authorization.policies", json!([rule])).is_ok(),
                valid,
                "{path}"
            );
        }
    }
}

#[test]
fn default_configuration_is_a_valid_default_deny_policy() {
    let repository = ConfigLoader::testing().load().unwrap();
    let config = repository.config::<AuthorizationConfig>().unwrap();
    assert!(config.policies.is_empty());
    assert!(config.grouping.is_empty());
    assert!(config.public_paths.is_empty());
    assert_eq!(AuthorizationConfig::NAMESPACE, "authorization");
}

#[test]
fn permission_principals_and_guard_grouping_are_validated() {
    for name in ["report.*", "*", "report view"] {
        let rule = policy("permission", name, "*", "/r", "exact", "GET", "allow");
        assert!(
            load("authorization.policies", json!([rule])).is_err(),
            "{name}"
        );
    }
    let rule = policy(
        "permission",
        "report.view",
        "*",
        "/r",
        "exact",
        "GET",
        "allow",
    );
    assert!(load("authorization.policies", json!([rule])).is_ok());
    let wildcard = json!([{"subject": "alice", "role": "admin", "domain": "*"}]);
    assert!(load("authorization.grouping", wildcard).is_err());
    let invalid = json!([{"guard": "system", "subject": "a", "role": "b", "domain": "t"}]);
    assert!(load("authorization.grouping", invalid).is_err());
    let mut user = policy("identity", "alice", "t", "/ok", "exact", "GET", "allow");
    let mut admin = user.clone();
    user["guard"] = json!("user");
    admin["guard"] = json!("admin");
    assert!(load("authorization.policies", json!([user, admin])).is_ok());
}
