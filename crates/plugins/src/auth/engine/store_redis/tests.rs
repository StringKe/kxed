use super::*;
use crate::auth::engine::store_contract::{check_deletion, check_policies, graph_nodes};
use crate::auth::engine::{now_utc_us, MemoryAuthzAuditSink};
use crate::auth::stateful::store::redis_ops::{is_same_slot, key_slot};
use crate::redis::{RedisPlugin, RedisPool};
use kxed_core::testing::PluginHarness;
use std::collections::BTreeSet;

#[test]
fn store_keys_share_slot_and_resist_prefix_braces() {
    let prefixes = ["kxed", "app{evil}", "app{}empty", "app%25{tag}", ""];
    for prefix in prefixes {
        let keys = [
            store_key(prefix, "entities"),
            store_key(prefix, "all_edges"),
            store_key(prefix, "policies"),
            store_key(prefix, "policy_templates"),
            store_key(prefix, "template_links"),
            store_key(prefix, "manifests"),
            store_key(prefix, "revision"),
            store_key(prefix, "authoritative_revision"),
            store_key(prefix, "authority_id"),
            store_key(prefix, "authoritative_authority_id"),
        ];
        assert!(is_same_slot(&keys), "prefix={prefix} keys={keys:?}");
        for key in &keys {
            assert!(!key.contains("{}"), "empty hash tag forbidden: {key}");
        }
    }
    let slots: BTreeSet<u16> = (0..32)
        .map(|i| key_slot(&store_key(&format!("app-{i}"), "entities")))
        .collect();
    assert!(
        slots.len() >= 16,
        "distinct prefixes must shard across slots: {}",
        slots.len()
    );
}

#[test]
fn entity_edge_keys_co_locate_per_entity_and_shard_across_entities() {
    for prefix in ["kxed", "app{evil}", "app{}empty"] {
        let uid = EntityUid::new("User", "alice{admin}%25").unwrap();
        let out_key = entity_edge_key(prefix, &uid, "edges");
        let in_key = entity_edge_key(prefix, &uid, "parent_edges");
        assert!(
            is_same_slot(&[&out_key, &in_key]),
            "out={out_key} in={in_key}"
        );
        assert!(!out_key.contains("{}"));
    }
    let uid_a = EntityUid::new("User", "a{b}").unwrap();
    let uid_b = EntityUid::new("User", "a%7Bb%7D").unwrap();
    assert_ne!(
        entity_edge_key("kxed", &uid_a, "edges"),
        entity_edge_key("kxed", &uid_b, "edges"),
    );
    let slots: BTreeSet<u16> = (0..32)
        .map(|i| {
            let uid = EntityUid::new("User", format!("u-{i}")).unwrap();
            key_slot(&entity_edge_key("kxed", &uid, "edges"))
        })
        .collect();
    assert!(
        slots.len() >= 16,
        "entities must shard across slots: {}",
        slots.len()
    );
}

#[tokio::test]
#[ignore = "需要 KXED_TEST_REDIS_URL 或 KXED_TEST_REDIS_CLUSTER_URL 指向专用 Redis 或 Valkey"]
async fn local_and_replicated_deletes_preserve_only_unrelated_edges() {
    let url = std::env::var("KXED_TEST_REDIS_URL")
        .or_else(|_| std::env::var("KXED_TEST_REDIS_CLUSTER_URL"))
        .expect("KXED_TEST_REDIS_URL or KXED_TEST_REDIS_CLUSTER_URL");
    let mut running = PluginHarness::new()
        .config_override("redis.url", url)
        .plugin(RedisPlugin::new())
        .boot()
        .await
        .unwrap();
    let pool = running.state::<RedisPool>().unwrap();
    let nodes = graph_nodes();
    let prefix = format!("kxed:entities-{}-{}", std::process::id(), now_utc_us());
    for removed in &nodes {
        for replicate in [true, false] {
            let sink = Arc::new(MemoryAuthzAuditSink::new());
            let store = RedisEntityStore::new(
                pool.next().clone(),
                format!("{prefix}:{removed}:{replicate}"),
            )
            .with_audit_sink(sink.clone());
            check_deletion(&store, &nodes, removed, replicate)
                .await
                .unwrap();
            let count = if replicate { 7 } else { 9 };
            assert_eq!(store.current_revision().await.unwrap(), count);
            assert_eq!(sink.changes().len(), count as usize);
            check_templates(&store, &nodes[0]).await.unwrap();
            check_policies(&store).await.unwrap();
            clear_fixture(&store, &nodes).await;
        }
    }
    running.shutdown().await.unwrap();
}

async fn check_templates(store: &dyn EntityStore, principal: &EntityUid) -> Result<(), AuthzError> {
    let actor = Actor::new("AdminUser", "root").unwrap();
    let revision = store.current_revision().await?;
    let template = StoredPolicyTemplate::new(
        "group",
        "permit(principal == ?principal, action, resource);",
    );
    assert_eq!(
        store.put_policy_template(template, &actor, "发布").await?,
        revision + 1
    );
    let link = StoredTemplateLink::new(
        "link",
        "group",
        Some(principal.clone()),
        None,
        &actor,
        "绑定",
    );
    assert_eq!(
        store.link_template(link, &actor, "绑定").await?,
        revision + 2
    );
    let mut snapshot = store.export_delta(0, 0).await?;
    assert_eq!(snapshot.policy_templates.len(), 1);
    assert_eq!(snapshot.template_links.len(), 1);
    snapshot.revision = snapshot.revision.max(store.authoritative_revision().await?) + 1;
    store.apply_delta(&snapshot).await?;
    assert_eq!(
        store.list_policy_templates().await?,
        snapshot.policy_templates
    );
    assert_eq!(store.list_template_links(0).await?, snapshot.template_links);
    Ok(())
}

async fn clear_fixture(store: &RedisEntityStore, nodes: &[EntityUid]) {
    let mut keys = vec![
        store.entities_key(),
        store.all_edges_key(),
        store.policies_key(),
        store.policy_templates_key(),
        store.template_links_key(),
        store.manifests_key(),
        store.revision_key(),
        store.authoritative_revision_key(),
        store.self_authority_id_key(),
        store.authoritative_authority_id_key(),
    ];
    for uid in nodes {
        keys.extend([store.edges_key(uid), store.parent_edges_key(uid)]);
    }
    store.del_keys(&keys, "clear fixture").await.unwrap();
}
