use super::{EntityStore, MemoryEntityStore, StoredEdge, StoredEntity};
use kxed_core::auth::EntityUid;
use std::hint::black_box;
use std::time::Instant;

fn make_edge(child: EntityUid, parent: EntityUid) -> StoredEdge {
    StoredEdge {
        child,
        parent,
        expires_at_us: None,
        granted_by_type: "system".to_owned(),
        granted_by_id: "0".to_owned(),
        reason: "bench".to_owned(),
    }
}

#[tokio::test]
#[ignore = "manual release microbenchmark for MemoryEntityStore closure and edge queries"]
async fn bench_memory_store_hotpaths() {
    let store = MemoryEntityStore::new();
    // 2,000 users, 200 groups, 50 roles -> 5,000+ edges
    for r in 0..50 {
        let uid = EntityUid::new("Role", format!("r{r}")).unwrap();
        store.insert_entity_sync(StoredEntity::new(uid));
    }
    for g in 0..200 {
        let uid = EntityUid::new("Group", format!("g{g}")).unwrap();
        store.insert_entity_sync(StoredEntity::new(uid.clone()));
        for k in 0..3 {
            let role = EntityUid::new("Role", format!("r{}", (g + k * 7) % 50)).unwrap();
            store.insert_edge_sync(make_edge(uid.clone(), role));
        }
        if g >= 20 {
            let parent_group = EntityUid::new("Group", format!("g{}", g % 20)).unwrap();
            store.insert_edge_sync(make_edge(uid.clone(), parent_group));
        }
    }
    for u in 0..2_000 {
        let uid = EntityUid::new("User", format!("u{u}")).unwrap();
        store.insert_entity_sync(StoredEntity::new(uid.clone()));
        for k in 0..2 {
            let group = EntityUid::new("Group", format!("g{}", (u * 3 + k * 13) % 200)).unwrap();
            store.insert_edge_sync(make_edge(uid.clone(), group));
        }
    }

    let root = EntityUid::new("User", "u42").unwrap();
    let roots = vec![root.clone()];
    let role = EntityUid::new("Role", "r5").unwrap();
    let now_us = 1_700_000_000_000_000_i64;

    let closure = store.load_closure(&roots, now_us).await.unwrap();
    assert!(closure.len() >= 8);

    let iters = 500usize;
    let started = Instant::now();
    for _ in 0..iters {
        let out = store.load_closure(black_box(&roots), now_us).await.unwrap();
        black_box(out);
    }
    let ms = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "MEMORY_LOAD_CLOSURE nodes={} iters={iters} total_ms={ms:.3} per_op_us={:.2} ops_sec={:.0}",
        closure.len(),
        ms * 1_000.0 / iters as f64,
        iters as f64 / (ms / 1_000.0)
    );

    let iters_edge = 1_000usize;
    let started = Instant::now();
    for _ in 0..iters_edge {
        let out = store
            .list_edges_by_child(black_box(&root), now_us)
            .await
            .unwrap();
        black_box(out);
    }
    let ms = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "MEMORY_LIST_EDGES_BY_CHILD iters={iters_edge} total_ms={ms:.3} per_op_us={:.2} ops_sec={:.0}",
        ms * 1_000.0 / iters_edge as f64,
        iters_edge as f64 / (ms / 1_000.0)
    );

    let started = Instant::now();
    for _ in 0..iters_edge {
        let out = store
            .list_edges_by_parent(black_box(&role), now_us)
            .await
            .unwrap();
        black_box(out);
    }
    let ms = started.elapsed().as_secs_f64() * 1_000.0;
    println!(
        "MEMORY_LIST_EDGES_BY_PARENT iters={iters_edge} total_ms={ms:.3} per_op_us={:.2} ops_sec={:.0}",
        ms * 1_000.0 / iters_edge as f64,
        iters_edge as f64 / (ms / 1_000.0)
    );
}
