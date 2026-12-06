use super::scripts::{
    apps_key, bound_users_key, decode_assignee, decode_role, encode_assignee, encode_role_template,
    format_app_prefix, normalize_prefix, role_assignees_key, roles_key, user_roles_key,
    user_tenants_key, ASSIGN_ROLE_LUA, REVOKE_USER_ALL_LUA, SET_USER_ROLES_LUA, UNASSIGN_ROLE_LUA,
    UPSERT_ROLE_LUA,
};
use super::DEFAULT_REDIS_PREFIX;
use crate::mesh::iam::types::IamRole;

fn extract_hash_tag(key: &str) -> Option<&str> {
    let start = key.find('{')?;
    let rest = &key[start + 1..];
    let end = rest.find('}')?;
    (end > 0).then_some(&rest[..end])
}

#[test]
fn redis_key_formatting_and_cluster_hash_tags_keep_user_keys_in_same_slot() {
    assert_eq!(normalize_prefix("  custom:iam::: "), "custom:iam");
    assert_eq!(format_app_prefix("hub"), "kxed:mesh_iam:hub");
    assert_eq!(format_app_prefix("  "), DEFAULT_REDIS_PREFIX);
    assert_eq!(apps_key("kxed:mesh_iam"), "kxed:mesh_iam:apps");
    assert_eq!(roles_key("kxed:mesh_iam"), "kxed:mesh_iam:roles");
    assert_eq!(
        role_assignees_key("kxed:mesh_iam", "ops"),
        "kxed:mesh_iam:role_assignees:ops"
    );
    assert_eq!(
        bound_users_key("kxed:mesh_iam"),
        "kxed:mesh_iam:bound_users"
    );

    for user_id in ["alice", "u{1}:test}", "org%20/user"] {
        let r1 = user_roles_key("kxed:mesh_iam", user_id, "t1");
        let r2 = user_roles_key("kxed:mesh_iam", user_id, "t2");
        let tenants = user_tenants_key("kxed:mesh_iam", user_id);
        let tag = extract_hash_tag(&r1).expect("user roles key must carry hash tag");
        assert_eq!(extract_hash_tag(&r2), Some(tag));
        assert_eq!(extract_hash_tag(&tenants), Some(tag));
    }
}

#[test]
fn assignee_encoding_round_trips_arbitrary_separators() {
    let encoded = encode_assignee("user.with:colon", "tenant.with:colon");
    let decoded = decode_assignee(&encoded).expect("decode assignee");
    assert_eq!(
        decoded,
        (
            "user.with:colon".to_owned(),
            "tenant.with:colon".to_owned()
        )
    );
    assert!(decode_assignee("invalid").is_none());
}

#[test]
fn role_template_produces_valid_json_with_version() {
    let role = IamRole::new("ops", "Ops")
        .with_description("Cross-app ops")
        .with_permissions(["billing:*", "oracle:read"]);
    let (prefix, suffix) = encode_role_template(&role).expect("encode template");
    let full = format!("{prefix}7{suffix}");
    let decoded = decode_role(&full).expect("decode role");
    assert_eq!(decoded.id, "ops");
    assert_eq!(decoded.slug, "ops");
    assert_eq!(decoded.name, "Ops");
    assert_eq!(decoded.version, 7);
    assert_eq!(decoded.permissions, vec!["billing:*", "oracle:read"]);
}

#[test]
fn lua_scripts_respect_single_slot_invariants() {
    assert!(!UPSERT_ROLE_LUA.contains("KEYS[2]"));
    assert!(UPSERT_ROLE_LUA.contains("ERR_SLUG_CONFLICT"));
    assert!(ASSIGN_ROLE_LUA.contains("KEYS[1]") && ASSIGN_ROLE_LUA.contains("KEYS[2]"));
    assert!(UNASSIGN_ROLE_LUA.contains("KEYS[1]") && UNASSIGN_ROLE_LUA.contains("KEYS[2]"));
    assert!(SET_USER_ROLES_LUA.contains("KEYS[1]") && SET_USER_ROLES_LUA.contains("KEYS[2]"));
    assert!(REVOKE_USER_ALL_LUA.contains("KEYS[1]"));
}
