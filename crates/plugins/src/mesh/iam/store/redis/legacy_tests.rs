use super::scripts::{
    encode_grant, format_app_prefix, grants_key, legacy_grants_key, legacy_user_tenants_key,
    merge_grants, user_tenants_key,
};
use super::RedisIamStore;
use crate::mesh::iam::store::IamStore;
use crate::mesh::iam::types::{AppGrant, AppManifest};

#[test]
fn legacy_key_builders_are_distinct_from_cluster_tagged_keys() {
    let prefix = format_app_prefix("hub_a");
    assert_eq!(
        legacy_grants_key(&prefix, "u42", "tenant_x"),
        "kxed:mesh_iam:hub_a:grants:u42:tenant_x"
    );
    assert_eq!(
        legacy_user_tenants_key(&prefix, "u42"),
        "kxed:mesh_iam:hub_a:user_tenants:u42"
    );
    assert_ne!(
        grants_key(&prefix, "u42", "tenant_x"),
        legacy_grants_key(&prefix, "u42", "tenant_x")
    );
    assert_ne!(
        user_tenants_key(&prefix, "u42"),
        legacy_user_tenants_key(&prefix, "u42")
    );
}

#[test]
fn merge_grants_prefers_new_keys_and_preserves_legacy_fallback_sorted() {
    let legacy = vec![
        AppGrant::new("u1", "t1", "crm", "viewer").with_version(2),
        AppGrant::new("u1", "t1", "billing", "viewer").with_version(3),
    ];
    let current = vec![
        AppGrant::new("u1", "t1", "billing", "admin").with_version(4),
        AppGrant::new("u1", "t1", "analytics", "editor").with_version(1),
    ];

    let merged = merge_grants(current, legacy);
    let summary: Vec<(&str, &str, u64)> = merged
        .iter()
        .map(|grant| (grant.app_slug.as_str(), grant.role.as_str(), grant.version))
        .collect();
    assert_eq!(
        summary,
        vec![
            ("analytics", "editor", 1),
            ("billing", "admin", 4),
            ("crm", "viewer", 2),
        ]
    );
}

#[tokio::test]
async fn redis_store_live_legacy_upgrade_migration_if_configured() {
    use crate::redis::fred::prelude::{
        ClientLike, Config, HashesInterface, KeysInterface, Pool, SetsInterface,
    };

    let Ok(url) = std::env::var("KXED_TEST_REDIS_URL") else {
        return;
    };
    let config = Config::from_url(&url).expect("parse KXED_TEST_REDIS_URL");
    let pool = Pool::new(config, None, None, None, 2).expect("build redis pool");
    let _conn = pool.connect();
    pool.wait_for_connect().await.expect("connect redis/valkey");

    let prefix = format!("kxed:mesh_iam:legacy_test:{}", uuid::Uuid::new_v4());
    let store = RedisIamStore::new(pool.clone()).with_prefix(prefix);

    for slug in ["billing", "crm", "reports"] {
        store
            .register_app(
                AppManifest::new(slug, slug, format!("https://{slug}.local"))
                    .with_roles(["viewer", "editor", "admin"]),
            )
            .await
            .expect("register app");
    }

    // 模拟 v0.0.14-alpha 存量旧格式键：直接写入 legacy grants Hash 与 legacy user_tenants Set。
    let legacy_t1_key = store.legacy_grants_key("alice", "t1");
    let legacy_t2_key = store.legacy_grants_key("alice", "t2");
    let legacy_tenants_key = store.legacy_user_tenants_key("alice");
    let legacy_billing = encode_grant(
        &AppGrant::new("alice", "t1", "billing", "viewer")
            .with_permissions(["billing.read"])
            .with_version(5),
    )
    .expect("encode legacy billing");
    let legacy_crm = encode_grant(
        &AppGrant::new("alice", "t1", "crm", "editor")
            .with_permissions(["crm.edit"])
            .with_version(2),
    )
    .expect("encode legacy crm");
    let legacy_reports = encode_grant(
        &AppGrant::new("alice", "t2", "reports", "viewer")
            .with_permissions(["reports.read"])
            .with_version(3),
    )
    .expect("encode legacy reports");

    let _: i64 = pool
        .hset(
            &legacy_t1_key,
            vec![("billing", legacy_billing), ("crm", legacy_crm)],
        )
        .await
        .expect("seed legacy t1");
    let _: i64 = pool
        .hset(&legacy_t2_key, ("reports", legacy_reports))
        .await
        .expect("seed legacy t2");
    let _: i64 = pool
        .sadd(&legacy_tenants_key, vec!["t1", "t2"])
        .await
        .expect("seed legacy user_tenants");

    // 1. 新版 resolve_access 与 list_user_grants 必须命中存量旧授权。
    let access = store
        .resolve_access("alice", "t1", "billing")
        .await
        .expect("resolve legacy billing");
    assert!(access.has_access());
    assert_eq!(access.role.as_deref(), Some("viewer"));
    assert_eq!(access.version, 5);
    assert_eq!(
        store
            .list_user_grants("alice", "t1")
            .await
            .expect("list legacy t1")
            .len(),
        2
    );

    // 2. 新版 upsert_grant 应单调递增旧版本并自动迁移删除旧键对应字段。
    let migrated = store
        .upsert_grant(
            AppGrant::new("alice", "t1", "billing", "admin").with_permissions(["billing.write"]),
        )
        .await
        .expect("upsert migrated billing");
    assert_eq!(migrated.version, 6);
    let legacy_billing_exists: bool = pool
        .hexists(&legacy_t1_key, "billing")
        .await
        .expect("hexists legacy billing");
    assert!(
        !legacy_billing_exists,
        "migrated field must be removed from legacy hash"
    );

    // 3. 新版 revoke_grant 应能删除仅存于旧键的授权。
    assert!(store
        .revoke_grant("alice", "t1", "crm")
        .await
        .expect("revoke legacy crm"));
    assert!(!store
        .resolve_access("alice", "t1", "crm")
        .await
        .expect("resolve revoked crm")
        .has_access());

    // 4. 新版 revoke_user_all 后，新键与旧键（含 t2 遗留授权与旧索引）必须全部清零。
    let removed = store
        .revoke_user_all("alice")
        .await
        .expect("revoke_user_all");
    assert_eq!(removed, 2, "1 migrated in t1 + 1 legacy in t2");
    for key in [
        store.grants_key("alice", "t1"),
        store.grants_key("alice", "t2"),
        store.user_tenants_key("alice"),
        legacy_t1_key,
        legacy_t2_key,
        legacy_tenants_key,
    ] {
        let exists: i64 = pool.exists(&key).await.expect("exists key");
        assert_eq!(exists, 0, "key `{key}` must have 0 residue");
    }
    assert!(!store
        .resolve_access("alice", "t2", "reports")
        .await
        .expect("resolve revoked reports")
        .has_access());

    let _ = pool.quit().await;
}
