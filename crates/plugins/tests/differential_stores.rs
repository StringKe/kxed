use kxed_core::audit::Actor;
use kxed_core::auth::{AttrValue, EntityUid};
use kxed_plugins::auth::{
    EntityStatus, EntityStore, MemoryEntityStore, SqlEntityStore, StoreDelta, StoredEdge,
    StoredEntity, StoredPolicy,
};
use sea_orm::Database;
use std::collections::{BTreeMap, BTreeSet};

const NOW_US: i64 = 1_700_000_000_000_000;
const SEQUENCES: usize = 64;
const STEPS_PER_SEQ: usize = 32;

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn idx(&mut self, bound: usize) -> usize {
        (self.next_u64() as usize) % bound
    }

    fn flip(&mut self) -> bool {
        (self.next_u64() & 1) == 1
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NormalizedEntity {
    uid: EntityUid,
    attrs: BTreeMap<String, AttrValue>,
    metadata_json: serde_json::Value,
    parents: BTreeSet<EntityUid>,
    status: EntityStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct NormalizedPolicy {
    id: String,
    source: String,
    enabled: bool,
}

fn entity_pool() -> Vec<EntityUid> {
    let mut pool = Vec::with_capacity(8);
    for i in 0..4 {
        pool.push(EntityUid::new("AdminUser", format!("u{i}")).unwrap());
    }
    for i in 0..4 {
        pool.push(EntityUid::new("Role", format!("r{i}")).unwrap());
    }
    pool
}

fn make_entity(rng: &mut SplitMix64, uid: EntityUid, pool: &[EntityUid]) -> StoredEntity {
    let tenant = format!("t{}", rng.idx(3));
    let level = rng.idx(5) as i64;
    let active_flag = rng.flip();
    let status = if rng.idx(5) == 0 {
        let rep = rng.flip().then(|| pool[rng.idx(pool.len())].clone());
        EntityStatus::Deprecated { replaced_by: rep }
    } else {
        EntityStatus::Active
    };
    StoredEntity::new(uid)
        .with_attr("tenant", tenant)
        .with_attr("level", level)
        .with_attr("active", active_flag)
        .with_metadata_json(serde_json::json!({ "tag": rng.idx(10) }))
        .with_status(status)
}

fn make_edge(rng: &mut SplitMix64, pool: &[EntityUid], actor: &Actor) -> StoredEdge {
    let child = pool[rng.idx(pool.len())].clone();
    let parent = pool[4 + rng.idx(4)].clone();
    let mut edge = StoredEdge::new(child, parent, actor, "diff-grant");
    match rng.idx(4) {
        0 => edge = edge.with_expires_at_us(NOW_US - 10),
        1 => edge = edge.with_expires_at_us(NOW_US),
        2 => edge = edge.with_expires_at_us(NOW_US + 60_000_000),
        _ => {}
    }
    edge
}

fn make_policy(rng: &mut SplitMix64, rev: u64) -> StoredPolicy {
    let pid = format!("p{}", rng.idx(4));
    let role_idx = rng.idx(4);
    let source =
        format!(r#"@id("{pid}") permit(principal in Role::"r{role_idx}", action, resource);"#);
    StoredPolicy {
        id: pid,
        source,
        revision: rev,
        enabled: rng.idx(4) != 0,
    }
}

fn make_delta(
    rng: &mut SplitMix64,
    pool: &[EntityUid],
    actor: &Actor,
    next_auth_rev: &mut u64,
) -> StoreDelta {
    let stale = rng.idx(6) == 0 && *next_auth_rev > 1;
    let rev = if stale {
        *next_auth_rev - 1
    } else {
        *next_auth_rev += 1 + (rng.idx(3) as u64);
        *next_auth_rev
    };
    let is_full = rng.idx(3) == 0;
    let ent_count = rng.idx(4);
    let mut entities = Vec::with_capacity(ent_count);
    let mut seen_ent = BTreeSet::new();
    for _ in 0..ent_count {
        let uid = pool[rng.idx(pool.len())].clone();
        if seen_ent.insert(uid.clone()) {
            entities.push(make_entity(rng, uid, pool));
        }
    }

    let edge_count = rng.idx(4);
    let mut edges = Vec::with_capacity(edge_count);
    let mut seen_edge = BTreeSet::new();
    for _ in 0..edge_count {
        let edge = make_edge(rng, pool, actor);
        if seen_edge.insert((edge.child.clone(), edge.parent.clone())) {
            edges.push(edge);
        }
    }

    let policy_mode = rng.idx(3);
    let policies = if policy_mode == 0 {
        Vec::new()
    } else {
        let count = 1 + rng.idx(3);
        let mut pols = Vec::with_capacity(count);
        let mut seen_p = BTreeSet::new();
        for _ in 0..count {
            let p = make_policy(rng, rev);
            if seen_p.insert(p.id.clone()) {
                pols.push(p);
            }
        }
        pols
    };

    let mut deleted_entities = Vec::new();
    let mut deleted_edges = Vec::new();
    if !is_full {
        for _ in 0..rng.idx(3) {
            let uid = pool[rng.idx(pool.len())].clone();
            if !seen_ent.contains(&uid) {
                deleted_entities.push(uid);
            }
        }
        for _ in 0..rng.idx(3) {
            let child = pool[rng.idx(pool.len())].clone();
            let parent = pool[4 + rng.idx(4)].clone();
            if !seen_edge.contains(&(child.clone(), parent.clone())) {
                deleted_edges.push((child, parent));
            }
        }
    }

    StoreDelta {
        authority_id: None,
        revision: rev,
        is_full,
        entities,
        edges,
        policies,
        deleted_entities,
        deleted_edges,
        ..Default::default()
    }
}

fn normalize_closure(items: Vec<StoredEntity>) -> BTreeMap<EntityUid, NormalizedEntity> {
    items
        .into_iter()
        .map(|e| {
            let meta = e.metadata_value();
            (
                e.uid.clone(),
                NormalizedEntity {
                    uid: e.uid,
                    attrs: e.attrs,
                    metadata_json: meta,
                    parents: e.parents,
                    status: e.status,
                },
            )
        })
        .collect()
}

fn normalize_policies(items: Vec<StoredPolicy>) -> BTreeSet<NormalizedPolicy> {
    items
        .into_iter()
        .map(|p| NormalizedPolicy {
            id: p.id,
            source: p.source,
            enabled: p.enabled,
        })
        .collect()
}

async fn assert_stores_equivalent(
    mem: &MemoryEntityStore,
    sql: &SqlEntityStore,
    roots: &[EntityUid],
    context: &str,
) {
    let mem_auth_rev = mem.authoritative_revision().await.unwrap();
    let sql_auth_rev = sql.authoritative_revision().await.unwrap();
    assert_eq!(
        mem_auth_rev, sql_auth_rev,
        "authoritative_revision mismatch at {context}"
    );

    let mem_closure = normalize_closure(mem.load_closure(roots, NOW_US).await.unwrap());
    let sql_closure = normalize_closure(sql.load_closure(roots, NOW_US).await.unwrap());
    assert_eq!(
        mem_closure, sql_closure,
        "load_closure mismatch at {context}"
    );

    let mem_policies = normalize_policies(mem.list_policies().await.unwrap());
    let sql_policies = normalize_policies(sql.list_policies().await.unwrap());
    assert_eq!(
        mem_policies, sql_policies,
        "list_policies mismatch at {context}"
    );
}

#[tokio::test]
async fn differential_memory_vs_sqlite_entity_store_64_sequences() {
    const BASE_SEED: u64 = 0xD1FF_5702_E000_0064;
    let pool = entity_pool();
    let actor = Actor::new("AdminUser", "root").unwrap();

    for seq in 0..SEQUENCES {
        let seed = BASE_SEED ^ ((seq as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut rng = SplitMix64(seed);
        let mem = MemoryEntityStore::new();
        let db = Database::connect("sqlite::memory:").await.unwrap();
        let sql = SqlEntityStore::new(db);
        sql.ensure_schema().await.unwrap();

        let mut next_auth_rev = 0u64;

        for step in 0..STEPS_PER_SEQ {
            let op = rng.idx(7);
            let ctx = format!("seq={seq} seed={seed:#x} step={step} op={op}");

            match op {
                0 => {
                    let uid = pool[rng.idx(pool.len())].clone();
                    let entity = make_entity(&mut rng, uid, &pool);
                    let m = mem
                        .upsert_entity(entity.clone(), &actor, "diff-upsert")
                        .await;
                    let s = sql.upsert_entity(entity, &actor, "diff-upsert").await;
                    assert_eq!(m.is_ok(), s.is_ok(), "upsert ok mismatch at {ctx}");
                }
                1 => {
                    let uid = pool[rng.idx(pool.len())].clone();
                    let m = mem.delete_entity(&uid, &actor, "diff-delete").await;
                    let s = sql.delete_entity(&uid, &actor, "diff-delete").await;
                    assert_eq!(m.is_ok(), s.is_ok(), "delete ok mismatch at {ctx}");
                }
                2 => {
                    let edge = make_edge(&mut rng, &pool, &actor);
                    let m = mem.grant_edge(edge.clone(), &actor, "diff-grant").await;
                    let s = sql.grant_edge(edge, &actor, "diff-grant").await;
                    assert_eq!(m.is_ok(), s.is_ok(), "grant ok mismatch at {ctx}");
                }
                3 => {
                    let child = pool[rng.idx(pool.len())].clone();
                    let parent = pool[4 + rng.idx(4)].clone();
                    let m = mem
                        .revoke_edge(&child, &parent, &actor, "diff-revoke")
                        .await;
                    let s = sql
                        .revoke_edge(&child, &parent, &actor, "diff-revoke")
                        .await;
                    assert_eq!(m.is_ok(), s.is_ok(), "revoke ok mismatch at {ctx}");
                }
                4 => {
                    let policy = make_policy(&mut rng, 0);
                    let m = mem.put_policy(policy.clone(), &actor, "diff-policy").await;
                    let s = sql.put_policy(policy, &actor, "diff-policy").await;
                    assert_eq!(m.is_ok(), s.is_ok(), "put_policy ok mismatch at {ctx}");
                }
                5 => {
                    let delta = make_delta(&mut rng, &pool, &actor, &mut next_auth_rev);
                    let m = mem.apply_delta(&delta).await;
                    let s = sql.apply_delta(&delta).await;
                    assert_eq!(m.is_ok(), s.is_ok(), "apply_delta ok mismatch at {ctx}");
                }
                _ => {
                    let root_count = 1 + rng.idx(4);
                    let roots: Vec<EntityUid> = (0..root_count)
                        .map(|_| pool[rng.idx(pool.len())].clone())
                        .collect();
                    let mem_c = normalize_closure(mem.load_closure(&roots, NOW_US).await.unwrap());
                    let sql_c = normalize_closure(sql.load_closure(&roots, NOW_US).await.unwrap());
                    assert_eq!(mem_c, sql_c, "subset load_closure mismatch at {ctx}");
                }
            }

            assert_stores_equivalent(&mem, &sql, &pool, &ctx).await;
        }
    }
}

#[tokio::test]
async fn differential_export_then_apply_delta_round_trip() {
    const SEED: u64 = 0xE790_27DE_17A0_0001;
    let mut rng = SplitMix64(SEED);
    let pool = entity_pool();
    let actor = Actor::new("AdminUser", "root").unwrap();

    let hub_mem = MemoryEntityStore::new();
    let hub_db = Database::connect("sqlite::memory:").await.unwrap();
    let hub_sql = SqlEntityStore::new(hub_db);
    hub_sql.ensure_schema().await.unwrap();

    let spoke_mem = MemoryEntityStore::new();
    let spoke_db = Database::connect("sqlite::memory:").await.unwrap();
    let spoke_sql = SqlEntityStore::new(spoke_db);
    spoke_sql.ensure_schema().await.unwrap();

    let mut since_mem = 0u64;
    let mut since_sql = 0u64;

    for step in 0..40usize {
        match rng.idx(5) {
            0 => {
                let uid = pool[rng.idx(pool.len())].clone();
                let ent = make_entity(&mut rng, uid, &pool);
                hub_mem
                    .upsert_entity(ent.clone(), &actor, "hub-upsert")
                    .await
                    .unwrap();
                hub_sql
                    .upsert_entity(ent, &actor, "hub-upsert")
                    .await
                    .unwrap();
            }
            1 => {
                let uid = pool[rng.idx(pool.len())].clone();
                hub_mem
                    .delete_entity(&uid, &actor, "hub-delete")
                    .await
                    .unwrap();
                hub_sql
                    .delete_entity(&uid, &actor, "hub-delete")
                    .await
                    .unwrap();
            }
            2 => {
                let edge = make_edge(&mut rng, &pool, &actor);
                hub_mem
                    .grant_edge(edge.clone(), &actor, "hub-grant")
                    .await
                    .unwrap();
                hub_sql.grant_edge(edge, &actor, "hub-grant").await.unwrap();
            }
            3 => {
                let child = pool[rng.idx(pool.len())].clone();
                let parent = pool[4 + rng.idx(4)].clone();
                hub_mem
                    .revoke_edge(&child, &parent, &actor, "hub-revoke")
                    .await
                    .unwrap();
                hub_sql
                    .revoke_edge(&child, &parent, &actor, "hub-revoke")
                    .await
                    .unwrap();
            }
            _ => {
                let policy = make_policy(&mut rng, 0);
                hub_mem
                    .put_policy(policy.clone(), &actor, "hub-policy")
                    .await
                    .unwrap();
                hub_sql
                    .put_policy(policy, &actor, "hub-policy")
                    .await
                    .unwrap();
            }
        }

        if step % 4 == 3 {
            let d_mem = hub_mem.export_delta(since_mem, NOW_US).await.unwrap();
            let d_sql = hub_sql.export_delta(since_sql, NOW_US).await.unwrap();
            spoke_mem.apply_delta(&d_mem).await.unwrap();
            spoke_sql.apply_delta(&d_sql).await.unwrap();
            since_mem = spoke_mem.authoritative_revision().await.unwrap();
            since_sql = spoke_sql.authoritative_revision().await.unwrap();

            let ctx = format!("export_apply step={step}");
            let m_closure = normalize_closure(spoke_mem.load_closure(&pool, NOW_US).await.unwrap());
            let s_closure = normalize_closure(spoke_sql.load_closure(&pool, NOW_US).await.unwrap());
            assert_eq!(m_closure, s_closure, "spoke closure mismatch at {ctx}");

            let m_pol = normalize_policies(spoke_mem.list_policies().await.unwrap());
            let s_pol = normalize_policies(spoke_sql.list_policies().await.unwrap());
            assert_eq!(m_pol, s_pol, "spoke policies mismatch at {ctx}");
        }
    }
}
