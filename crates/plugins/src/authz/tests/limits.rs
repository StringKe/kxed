use super::support::{harness, policy};
use crate::authz::{AuthorizationConfig, AuthorizationService};
use kxed_core::{ConfigLoader, GuardName, Identity};
use serde_json::{json, Value};

const MAX_RULES: usize = 8_192;
const MAX_PATH_RULES: usize = 128;
const MAX_NAME_BYTES: usize = 256;

fn policies(count: usize) -> Value {
    (0..count)
        .map(|index| {
            let object = format!("/r/{index}");
            policy(
                "role",
                &format!("role-{index}"),
                "tenant-a",
                &object,
                "exact",
                "GET",
                "allow",
            )
        })
        .collect()
}

fn grouping(count: usize) -> Value {
    (0..count)
        .map(|index| json!({"subject": format!("user-{index}"), "role": format!("role-{index}"), "domain": "tenant-a"}))
        .collect()
}

fn paths(prefix: &str, count: usize) -> Value {
    (0..count)
        .map(|index| format!("/{prefix}/{index}"))
        .collect()
}

fn section(overrides: &[(&str, Value)]) -> Result<(), String> {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, value.clone()).unwrap();
    }
    loader
        .load()
        .unwrap()
        .config::<AuthorizationConfig>()
        .map(drop)
        .map_err(|error| error.to_string())
}

#[test]
fn rule_counts_and_name_bytes_accept_their_limits_and_reject_one_more() {
    for (path, rules, message) in [
        (
            "authorization.policies",
            policies as fn(usize) -> Value,
            "policies exceed 8192 entries",
        ),
        (
            "authorization.grouping",
            grouping,
            "grouping rules exceed 8192 entries",
        ),
    ] {
        assert!(section(&[(path, rules(MAX_RULES))]).is_ok(), "{path}");
        let error = section(&[(path, rules(MAX_RULES + 1))])
            .expect_err("one rule over the limit must fail");
        assert!(error.contains(message), "{error}");
    }

    let half = MAX_PATH_RULES / 2;
    let exact = [
        ("authorization.public_paths", paths("public", half)),
        ("authorization.protected_paths", paths("protected", half)),
    ];
    assert!(section(&exact).is_ok());
    let over = [
        ("authorization.public_paths", paths("public", half + 1)),
        ("authorization.protected_paths", paths("protected", half)),
    ];
    let error = section(&over).expect_err("one path rule over the shared limit must fail");
    assert!(error.contains("path rules exceed 128 entries"), "{error}");

    let longest = "n".repeat(MAX_NAME_BYTES);
    let exact = policy("role", &longest, "tenant-a", "/ok", "exact", "GET", "allow");
    assert!(section(&[("authorization.policies", json!([exact]))]).is_ok());
    let oversized = format!("{longest}n");
    let over = policy(
        "role", &oversized, "tenant-a", "/ok", "exact", "GET", "allow",
    );
    let error = section(&[("authorization.policies", json!([over]))])
        .expect_err("a 257 byte name must fail");
    assert!(error.contains("oversized"), "{error}");
    assert!(!error.contains(&oversized), "{error}");
}

/// 两张表都装满时，最后一条 grouping 仍能经最后一条 policy 放行，相邻规则不串用。
#[tokio::test]
async fn full_policy_and_grouping_tables_still_decide_their_last_entries() {
    let config = json!({"policies": policies(MAX_RULES), "grouping": grouping(MAX_RULES), "public_paths": paths("public", MAX_PATH_RULES)});
    let mut running = harness(config).boot().await.unwrap();
    let service = running.require_state::<AuthorizationService>().unwrap();
    let last = MAX_RULES - 1;
    let user = GuardName::new("user").unwrap();
    let identity = Identity::new(user, format!("user-{last}"), "test")
        .unwrap()
        .with_tenant("tenant-a")
        .unwrap();
    assert_eq!(
        service
            .allows_path(&identity, &format!("/r/{last}"), "GET")
            .await,
        Ok(true)
    );
    assert_eq!(
        service
            .allows_path(&identity, &format!("/r/{}", last - 1), "GET")
            .await,
        Ok(false)
    );
    assert_eq!(
        service
            .allows_path(&identity, &format!("/r/{last}"), "POST")
            .await,
        Ok(false)
    );
    running.shutdown().await.unwrap();
}
