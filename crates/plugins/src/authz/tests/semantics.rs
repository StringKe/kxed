use super::support::{admin, harness, policy};
use crate::authz::AuthorizationService;
use kxed_core::{GuardName, Identity};
use serde_json::json;

fn rules() -> serde_json::Value {
    json!({
        "policies": [
            policy("role", "editor", "tenant-a", "/docs", "prefix", "POST", "allow"),
            policy("role", "viewer", "tenant-a", "/docs", "prefix", "GET", "allow"),
            policy("identity", "alice", "tenant-a", "/docs/secret", "exact", "*", "deny"),
            policy("role", "viewer", "tenant-a", "/docs/archive", "prefix", "*", "deny"),
            policy("role", "staff", "*", "/staff", "prefix", "*", "allow"),
            policy("role", "viewer", "*", "/", "prefix", "HEAD", "allow"),
            policy("identity", "carol", "*", "/open", "exact", "*", "allow"),
            policy("identity", "carol", "*", "/open", "prefix", "PUT", "allow"),
            admin(policy("permission", "docs.read", "*", "/manual", "prefix", "GET", "allow")),
            admin(policy("permission", "docs.read.draft", "*", "/manual/drafts", "prefix", "GET", "deny")),
            admin(policy("role", "auditor", "*", "/audit", "prefix", "*", "allow")),
            admin(policy("role", "8", "*", "/self", "exact", "GET", "allow")),
            admin(policy("permission", "report.view", "*", "/reports", "exact", "GET", "allow")),
            admin(policy("permission", "report.export", "*", "/reports", "exact", "GET", "deny"))
        ],
        "grouping": [
            {"subject": "alice", "role": "editor", "domain": "tenant-a"},
            {"subject": "alice", "role": "viewer", "domain": "tenant-a"},
            {"subject": "editor", "role": "staff", "domain": "tenant-a"},
            {"subject": "bob", "role": "viewer", "domain": "tenant-b"}
        ]
    })
}

type Case = (
    &'static str,
    &'static str,
    Option<&'static str>,
    &'static str,
    &'static str,
    bool,
);

/// 同一请求可能同时命中 identity、grouping 角色、GuardAccess 角色与权限，裁决要合并全部来源再判 deny override。
const CASES: &[Case] = &[
    ("user", "alice", Some("tenant-a"), "/docs", "GET", true),
    ("user", "alice", Some("tenant-a"), "/docs/x/y", "POST", true),
    ("user", "alice", Some("tenant-a"), "/docs", "DELETE", false),
    ("user", "alice", Some("tenant-a"), "/docsx", "GET", false),
    ("user", "alice", Some("tenant-a"), "/docs/", "GET", true),
    (
        "user",
        "alice",
        Some("tenant-a"),
        "/docs/secret",
        "GET",
        false,
    ),
    (
        "user",
        "alice",
        Some("tenant-a"),
        "/docs/secret/",
        "GET",
        false,
    ),
    (
        "user",
        "alice",
        Some("tenant-a"),
        "/docs/secret/child",
        "POST",
        true,
    ),
    (
        "user",
        "alice",
        Some("tenant-a"),
        "/docs/archive",
        "GET",
        false,
    ),
    (
        "user",
        "alice",
        Some("tenant-a"),
        "/docs/archive/2024",
        "POST",
        false,
    ),
    (
        "user",
        "alice",
        Some("tenant-a"),
        "/staff/roster",
        "PUT",
        true,
    ),
    (
        "user",
        "alice",
        Some("tenant-a"),
        "/anything/else",
        "HEAD",
        true,
    ),
    ("user", "alice", Some("tenant-a"), "/", "HEAD", true),
    ("user", "alice", Some("tenant-b"), "/docs", "GET", false),
    ("user", "alice", None, "/docs", "GET", false),
    ("user", "bob", Some("tenant-b"), "/x", "HEAD", true),
    ("user", "bob", Some("tenant-b"), "/docs", "GET", false),
    ("user", "bob", Some("tenant-a"), "/x", "HEAD", false),
    ("user", "carol", None, "/open", "GET", true),
    ("user", "carol", None, "/open/", "GET", true),
    ("user", "carol", Some("tenant-z"), "/open", "DELETE", true),
    ("user", "carol", None, "/open/sub", "GET", false),
    ("user", "carol", None, "/open/sub", "PUT", true),
    ("user", "editor", Some("tenant-a"), "/docs", "POST", false),
    ("user", "editor", Some("tenant-a"), "/staff", "PUT", true),
    ("admin", "alice", Some("tenant-a"), "/docs", "GET", false),
    ("admin", "5", None, "/manual", "GET", true),
    ("admin", "5", None, "/manual/drafts/1", "GET", false),
    ("admin", "5", Some("tenant-a"), "/audit/log", "POST", true),
    ("admin", "6", None, "/reports", "GET", false),
    ("admin", "6", None, "/manual/intro", "GET", true),
    ("admin", "7", None, "/manual/drafts/1", "GET", true),
    ("admin", "8", None, "/manual", "GET", false),
    ("admin", "8", None, "/manual/drafts", "GET", false),
    ("admin", "8", None, "/self", "GET", true),
    ("admin", "4", None, "/manual", "GET", false),
    ("ops", "alice", Some("tenant-a"), "/docs", "GET", false),
];

#[tokio::test]
async fn decisions_follow_deny_override_roles_grouping_and_wildcards() {
    let mut running = harness(rules()).boot().await.unwrap();
    let service = running.require_state::<AuthorizationService>().unwrap();
    for &(guard, subject, tenant, object, action, expected) in CASES {
        let mut identity = Identity::new(GuardName::new(guard).unwrap(), subject, "test").unwrap();
        if let Some(tenant) = tenant {
            identity = identity.with_tenant(tenant).unwrap();
        }
        let decision = service.allows_path(&identity, object, action).await;
        assert_eq!(
            decision,
            Ok(expected),
            "{guard} {subject} {tenant:?} {action} {object}"
        );
    }
    running.shutdown().await.unwrap();
}
