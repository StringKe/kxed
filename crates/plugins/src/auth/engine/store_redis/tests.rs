use super::*;
use crate::auth::engine::store_contract::{check_deletion, check_policies, graph_nodes};
use crate::auth::engine::{now_utc_us, MemoryAuthzAuditSink};
use crate::redis::{RedisPlugin, RedisPool};
use kxed_core::testing::PluginHarness;

#[tokio::test]
#[ignore = "需要 KXED_TEST_REDIS_URL 指向专用 Redis 或 Valkey"]
async fn local_and_replicated_deletes_preserve_only_unrelated_edges() {
    let mut running = PluginHarness::new()
        .config_override(
            "redis.url",
            std::env::var("KXED_TEST_REDIS_URL").expect("KXED_TEST_REDIS_URL"),
        )
        .plugin(RedisPlugin::new())
        .boot()
        .await
        .unwrap();
    let pool = running.state::<RedisPool>().unwrap();
    let nodes = graph_nodes();
    let prefix = format!("kxed:{{entities-{}-{}}}", std::process::id(), now_utc_us());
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
        store.revision_key(),
        store.authoritative_revision_key(),
        store.self_authority_id_key(),
        store.authoritative_authority_id_key(),
    ];
    for uid in nodes {
        keys.extend([store.edges_key(uid), store.parent_edges_key(uid)]);
    }
    let _: i64 = store.client.del(keys).await.unwrap();
}
