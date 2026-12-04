use super::scripts::{
    apps_key, decode_grant, decode_manifest, encode_grant, encode_grant_template, encode_manifest,
    format_app_prefix, grants_key, normalize_prefix, user_tenants_key,
};
use super::{RedisIamStore, DEFAULT_REDIS_PREFIX};
use crate::mesh::iam::store::IamStore;
use crate::mesh::iam::types::{AppGrant, AppManifest, PermissionSpec};
use std::collections::BTreeSet;

/// 按 Redis Cluster 规范提取首个非空 `{...}` hash tag。
fn cluster_hash_tag(key: &str) -> Option<&str> {
    let start = key.find('{')? + 1;
    let end = key[start..].find('}')?;
    (end > 0).then_some(&key[start..start + end])
}

#[test]
fn key_builders_and_prefix_isolation() {
    assert_eq!(format_app_prefix("hub_prod"), "kxed:mesh_iam:hub_prod");
    assert_eq!(format_app_prefix("  "), DEFAULT_REDIS_PREFIX);
    assert_eq!(normalize_prefix("custom:ns:::"), "custom:ns");

    let prefix = format_app_prefix("hub_a");
    assert_eq!(apps_key(&prefix), "kxed:mesh_iam:hub_a:apps");
    assert_eq!(
        grants_key(&prefix, "u42", "tenant_x"),
        "kxed:mesh_iam:hub_a:{user:u42}:grants:tenant_x"
    );
    assert_eq!(
        user_tenants_key(&prefix, "u42"),
        "kxed:mesh_iam:hub_a:{user:u42}:user_tenants"
    );
}

#[test]
fn grants_and_user_tenants_share_identical_cluster_hash_tag() {
    let prefix = format_app_prefix("hub_cluster");
    let users = [
        "u42",
        "user:with:colon",
        "a{b}c",
        "}leading{trailing}",
        "percent%7Bescaped%7D",
    ];
    let mut seen_tags = BTreeSet::new();
    for user_id in users {
        let tenants = user_tenants_key(&prefix, user_id);
        let grants_a = grants_key(&prefix, user_id, "tenant_a");
        let grants_b = grants_key(&prefix, user_id, "tenant_{b}");

        let tenants_tag = cluster_hash_tag(&tenants).expect("user_tenants_key must carry hash tag");
        let grants_a_tag = cluster_hash_tag(&grants_a).expect("grants_key(a) must carry hash tag");
        let grants_b_tag = cluster_hash_tag(&grants_b).expect("grants_key(b) must carry hash tag");

        assert_eq!(tenants_tag, grants_a_tag);
        assert_eq!(tenants_tag, grants_b_tag);
        assert!(
            seen_tags.insert(tenants_tag.to_owned()),
            "distinct user_id `{user_id}` must not collide on hash tag"
        );
    }
}

#[test]
fn grant_template_and_manifest_json_round_trip() {
    let empty_perms = AppGrant::new("u1", "t1", "billing", "viewer").with_version(7);
    let (prefix, suffix) = encode_grant_template(&empty_perms).expect("encode template");
    let stitched = format!("{prefix}7{suffix}");
    assert_eq!(decode_grant(&stitched).expect("decode"), empty_perms);
    assert_eq!(stitched, encode_grant(&empty_perms).expect("encode grant"));

    let grant = AppGrant::new("u1", "t1", "billing", "editor")
        .with_permissions(["billing.read", "billing.write"])
        .with_version(42);
    let (prefix, suffix) = encode_grant_template(&grant).expect("encode template");
    let stitched = format!("{prefix}42{suffix}");
    assert_eq!(decode_grant(&stitched).expect("decode grant"), grant);

    let manifest = AppManifest::new("billing", "Billing", "https://billing.local")
        .with_role("editor")
        .with_permission(PermissionSpec::new("billing.read", "Read"));
    let raw = encode_manifest(&manifest).expect("encode manifest");
    assert_eq!(decode_manifest(&raw).expect("decode manifest"), manifest);
}

#[tokio::test]
async fn redis_store_live_concurrent_version_and_revoke_all_if_configured() {
    use crate::redis::fred::prelude::{ClientLike, Config, KeysInterface, Pool};
    use std::sync::Arc;
    use tokio::sync::Barrier;

    let Ok(url) = std::env::var("KXED_TEST_REDIS_URL") else {
        return;
    };
    let config = Config::from_url(&url).expect("parse KXED_TEST_REDIS_URL");
    let pool = Pool::new(config, None, None, None, 4).expect("build redis pool");
    let _conn = pool.connect();
    pool.wait_for_connect().await.expect("connect redis/valkey");

    let prefix = format!("kxed:mesh_iam:test:{}", uuid::Uuid::new_v4());
    let store = Arc::new(RedisIamStore::new(pool.clone()).with_prefix(prefix));

    store
        .register_app(
            AppManifest::new("shubh_oracle", "Oracle", "https://oracle.local")
                .with_roles(["viewer", "editor"]),
        )
        .await
        .expect("register app");

    // 并发多次 upsert 同一授权，验证 Lua 原子提交保证版本号严格单调且无回退。
    const WORKERS: usize = 8;
    let barrier = Arc::new(Barrier::new(WORKERS));
    let mut handles = Vec::with_capacity(WORKERS);
    for idx in 0..WORKERS {
        let store = Arc::clone(&store);
        let gate = Arc::clone(&barrier);
        handles.push(tokio::spawn(async move {
            gate.wait().await;
            store
                .upsert_grant(
                    AppGrant::new("bob", "t1", "shubh_oracle", "editor")
                        .with_permissions([format!("oracle.p{idx}")]),
                )
                .await
                .expect("concurrent upsert grant")
                .version
        }));
    }
    let mut versions = BTreeSet::new();
    for handle in handles {
        versions.insert(handle.await.expect("join upsert"));
    }
    assert_eq!(versions, (1..=WORKERS as u64).collect());

    let access = store
        .resolve_access("bob", "t1", "shubh_oracle")
        .await
        .expect("resolve access");
    assert!(access.has_access());
    assert_eq!(access.version, WORKERS as u64);

    // 并发跨租户写入与 revoke_user_all 交错后，再次全撤销应保证 0 残留。
    let barrier = Arc::new(Barrier::new(5));
    let mut mixed = Vec::new();
    for tenant_idx in 0..4 {
        let store = Arc::clone(&store);
        let gate = Arc::clone(&barrier);
        mixed.push(tokio::spawn(async move {
            gate.wait().await;
            let _ = store
                .upsert_grant(AppGrant::new(
                    "bob",
                    format!("t{tenant_idx}"),
                    "shubh_oracle",
                    "editor",
                ))
                .await
                .expect("upsert tenant grant");
        }));
    }
    {
        let store = Arc::clone(&store);
        let gate = Arc::clone(&barrier);
        mixed.push(tokio::spawn(async move {
            gate.wait().await;
            let _ = store
                .revoke_user_all("bob")
                .await
                .expect("concurrent revoke_user_all");
        }));
    }
    for handle in mixed {
        handle.await.expect("join mixed");
    }

    let _ = store
        .revoke_user_all("bob")
        .await
        .expect("final revoke_user_all");
    let tenants_exists: i64 = pool
        .exists(store.user_tenants_key("bob"))
        .await
        .expect("exists user_tenants");
    assert_eq!(tenants_exists, 0, "user_tenants index must have 0 residue");
    for tenant_idx in 0..4 {
        let key = store.grants_key("bob", &format!("t{tenant_idx}"));
        let exists: i64 = pool.exists(key).await.expect("exists grants");
        assert_eq!(
            exists, 0,
            "grants key for t{tenant_idx} must have 0 residue"
        );
    }

    let _ = pool.quit().await;
}
