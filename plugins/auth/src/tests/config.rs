use crate::{AuthConfig, AuthPlugin};
use kxed_core::plugin::PluginManager;
use kxed_core::{is_path_rule, ConfigLoader, MAX_PATH_RULE_BYTES};
use serde_json::json;

#[test]
fn argon2_combined_memory_and_work_budgets_are_enforced() {
    let memory = ConfigLoader::testing()
        .with_override("auth.password.max_concurrency", 9)
        .unwrap()
        .with_override("auth.password.max_memory_kib", 65_536)
        .unwrap()
        .load()
        .unwrap();
    let error = memory
        .section::<AuthConfig>()
        .err()
        .expect("combined memory budget must fail")
        .to_string();
    assert!(error.contains("512 MiB budget"), "{error}");

    let work = ConfigLoader::testing()
        .with_override("auth.password.max_concurrency", 8)
        .unwrap()
        .with_override("auth.password.max_memory_kib", 65_536)
        .unwrap()
        .with_override("auth.password.max_iterations", 9)
        .unwrap()
        .load()
        .unwrap();
    let error = work
        .section::<AuthConfig>()
        .err()
        .expect("combined work budget must fail")
        .to_string();
    assert!(error.contains("work budget"), "{error}");
}

#[test]
fn oversized_or_ambiguous_jwt_values_are_rejected_by_typed_config() {
    let oversized = ConfigLoader::testing()
        .with_override(
            "auth.jwt.keys",
            [json!({
                "kid": null,
                "algorithm": "HS256",
                "material": {
                    "format": "hmac_base64",
                    "value": "a".repeat(8_193)
                }
            })],
        )
        .unwrap()
        .load()
        .unwrap();
    assert!(oversized.section::<AuthConfig>().is_err());

    let padded = ConfigLoader::testing()
        .with_override("auth.jwt.issuers", [" https://issuer.example"])
        .unwrap()
        .load()
        .unwrap();
    assert!(padded.section::<AuthConfig>().is_err());

    let duplicate_subject = ConfigLoader::testing()
        .with_override(
            "auth.jwt.metadata_claims",
            [json!({"name": "subject_copy", "claim": "sub"})],
        )
        .unwrap()
        .load()
        .unwrap();
    assert!(duplicate_subject.section::<AuthConfig>().is_err());
}

#[test]
fn unknown_key_inside_jwt_key_material_is_rejected() {
    let load = |material: serde_json::Value| {
        ConfigLoader::testing()
            .with_override(
                "auth.jwt.keys",
                [json!({"algorithm": "HS256", "material": material})],
            )
            .unwrap()
            .load()
            .unwrap()
    };
    let value = "a".repeat(44);
    let clean = load(json!({"format": "hmac_base64", "value": value}));
    assert!(clean.section::<AuthConfig>().is_ok());

    let misplaced_kid = load(json!({"format": "hmac_base64", "value": value, "kid": "2024"}));
    assert!(misplaced_kid.section::<AuthConfig>().is_err());
}

#[test]
fn hmac_keys_shorter_than_the_digest_are_rejected_without_echoing_them() {
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine;
    let check = |algorithm: &str, bytes: usize| {
        let value = STANDARD.encode(vec![7u8; bytes]);
        let repository = ConfigLoader::testing()
            .with_override(
                "auth.jwt.keys",
                [json!({
                    "algorithm": algorithm,
                    "material": {"format": "hmac_base64", "value": value}
                })],
            )
            .unwrap()
            .load()
            .unwrap();
        repository
            .section::<AuthConfig>()
            .map(|_| ())
            .map_err(|error| (error.to_string(), value))
    };
    let (error, value) = check("HS256", 31).expect_err("31 bytes is below HS256");
    assert!(error.contains("at least 32 bytes"), "{error}");
    assert!(!error.contains(&value), "{error}");
    assert!(check("HS256", 32).is_ok());
    let (error, value) = check("HS512", 63).expect_err("63 bytes is below HS512");
    assert!(error.contains("at least 64 bytes"), "{error}");
    assert!(!error.contains(&value), "{error}");
    assert!(check("HS384", 48).is_ok());
}

/// 请求路径先解码再匹配，写成 URL 形式的规则永远不会命中，保护会静默失效。
#[test]
fn path_rules_must_be_written_in_decoded_form() {
    let load = |key: &str, value: serde_json::Value| {
        let repository = ConfigLoader::testing()
            .with_override(key, value)
            .unwrap()
            .load()
            .unwrap();
        repository
            .section::<AuthConfig>()
            .map(|_| ())
            .map_err(|error| error.to_string())
    };
    for path in ["/files/my%20docs", "/%61dmin", "/a//b", "/a/./b", "/a/../b"] {
        for key in ["auth.required_paths", "auth.anonymous_paths"] {
            let error = load(key, json!([path])).unwrap_err();
            assert!(error.contains("decoded"), "{key} {path}: {error}");
        }
        let rule = json!([{"prefix": path, "guard": "user"}]);
        let error = load("auth.guard_paths", rule).unwrap_err();
        assert!(error.contains("decoded"), "{path}: {error}");
    }
    assert!(load("auth.required_paths", json!(["/files/my docs", "/100%"])).is_ok());
}

/// auth 与 authz 按同一条 `is_path_rule` 校验路径规则，同一规则不能只被其中一个 plugin 接受。
#[test]
fn every_auth_path_rule_follows_the_shared_core_rule() {
    let load = |key: &str, value: serde_json::Value| {
        ConfigLoader::testing()
            .with_override(key, value)
            .unwrap()
            .load()
            .unwrap()
            .section::<AuthConfig>()
            .is_ok()
    };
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
            for key in ["auth.required_paths", "auth.anonymous_paths"] {
                assert_eq!(load(key, json!([path])), valid, "{key} {path}");
            }
            let rule = json!([{"prefix": path, "guard": "user"}]);
            assert_eq!(load("auth.guard_paths", rule), valid, "{path}");
        }
    }
}

#[tokio::test]
async fn disabled_jwt_still_rejects_invalid_configured_key_material_at_startup() {
    let secret = "invalid-base64-material";
    let repository = ConfigLoader::testing()
        .with_override(
            "auth.jwt.keys",
            [json!({
                "kid": null,
                "algorithm": "HS256",
                "material": {"format": "hmac_base64", "value": secret}
            })],
        )
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.register(AuthPlugin::new()).unwrap();
    let message = manager.boot().await.unwrap_err().to_string();
    assert!(message.contains("JWT verification key"), "{message}");
    assert!(!message.contains(secret));
}
