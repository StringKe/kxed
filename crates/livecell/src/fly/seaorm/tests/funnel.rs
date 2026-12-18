#![cfg(feature = "fly-sqlite")]

use super::*;
use crate::fly::seaorm::{
    FilterStage, FunnelCtx, FunnelOutcome, QueryFunnel, DEFAULT_IN_CHUNK_SIZE,
};
use crate::fly::ResourceErrorKind;
use crate::sdui::{DateRangeKey, FilterKey, Language, TableQuery};
use sea_orm::{ColumnTrait, Condition, DatabaseBackend, EntityTrait, Statement};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Mutex,
};

const BOUGHT_SKU: FilterKey = FilterKey::new("bought_sku");
const BOUGHT_AT: DateRangeKey = DateRangeKey::new("bought_at");

fn basic_note_store(db: &DatabaseConnection) -> SeaOrmStore<note::Entity> {
    SeaOrmStore::new(
        db.clone(),
        [
            ColumnRule::new(note::Column::DisplayName).writable(),
            ColumnRule::new(note::Column::Score).writable(),
        ],
        |v| async move {
            Ok(DataScope::tenant(
                note::Column::TenantId,
                v.tenant().unwrap(),
            ))
        },
        |r: &note::Model| json!({"displayName": r.display_name}),
    )
    .unwrap()
}

async fn seed_notes(store: &SeaOrmStore<note::Entity>, owner: &Viewer, names: &[&str]) {
    for name in names {
        store
            .create(owner, &json!({"displayName": name, "score": 10}))
            .await
            .unwrap();
    }
}

fn bought_product_stage<C: ColumnTrait + Copy + Send + Sync + 'static>(
    owner_col: C,
) -> FilterStage {
    FilterStage::keys(BOUGHT_SKU)
        .with_key(BOUGHT_AT)
        .with_async(move |ctx: FunnelCtx, _viewer, query| async move {
            let sku = BOUGHT_SKU.str(&query);
            let range = BOUGHT_AT.read(&query).map_err(ResourceError::from)?;
            if sku.is_none() && range.is_none() {
                return Ok(FunnelOutcome::Pass);
            }
            let mut sql = String::from("SELECT owner_id FROM funnel_orders WHERE 1 = 1");
            let mut params: Vec<sea_orm::Value> = Vec::new();
            if let Some(sku) = sku {
                sql.push_str(" AND sku = ?");
                params.push(sku.into());
            }
            if let Some(range) = range {
                if let Some(start) = range.start_unix_secs {
                    sql.push_str(" AND paid_at >= ?");
                    params.push(start.into());
                }
                if let Some(end) = range.end_exclusive_unix_secs {
                    sql.push_str(" AND paid_at < ?");
                    params.push(end.into());
                }
            }
            let stmt = Statement::from_sql_and_values(DatabaseBackend::Sqlite, sql, params);
            let ids: Vec<i64> = ctx
                .db()
                .query_all_raw(stmt)
                .await?
                .into_iter()
                .filter_map(|row| row.try_get_by_index::<i64>(0).ok())
                .collect();
            FunnelOutcome::narrow(owner_col, ids, 500, DEFAULT_IN_CHUNK_SIZE)
        })
}

async fn setup_orders_table(db: &DatabaseConnection) {
    // 2026-01-10=1768003200，2026-01-15T12:00Z=1768478400，2026-02-01=1769904000
    db.execute_unprepared(
        "CREATE TABLE funnel_orders (id INTEGER PRIMARY KEY, owner_id INTEGER NOT NULL, sku TEXT NOT NULL, paid_at INTEGER NOT NULL);
         INSERT INTO funnel_orders VALUES
            (1, 1, 'SKU-GOLD', 1768003200), (2, 2, 'SKU-GOLD', 1768478400),
            (3, 2, 'SKU-GOLD', 1768478400), (4, 3, 'SKU-GOLD', 1769904000),
            (5, 1, 'SKU-SILVER', 1768478400);",
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn reusable_filter_stage_expands_keys_and_applies_to_different_tables() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    schema(&db).await;
    setup_orders_table(&db).await;

    let note_stage = bought_product_stage(note::Column::Id);
    for key in ["bought_sku", "bought_at_from", "bought_at_to"] {
        assert!(note_stage.handled_keys().contains(key));
    }

    let note_store = basic_note_store(&db).with_filter_stage(note_stage);
    let ticket_store = SeaOrmStore::<models::ticket::Entity>::new(
        db.clone(),
        [
            ColumnRule::new(models::ticket::Column::Title).writable(),
            ColumnRule::new(models::ticket::Column::LockVersion).writable(),
        ],
        |v| async move {
            Ok(DataScope::tenant(
                models::ticket::Column::TenantId,
                v.tenant().unwrap(),
            ))
        },
        |r| json!({"title": r.title, "ownerId": r.lock_version}),
    )
    .unwrap()
    .with_filter_stage(bought_product_stage(models::ticket::Column::LockVersion));

    let alpha = viewer("alpha");
    seed_notes(&note_store, &alpha, &["user-1", "user-2", "user-3"]).await;
    for owner in 1_i64..=3 {
        let payload = json!({"title": format!("ticket-{owner}"), "lockVersion": owner});
        ticket_store.create(&alpha, &payload).await.unwrap();
    }

    let query = TableQuery::new()
        .with_filter("bought_sku", json!("SKU-GOLD"))
        .with_filter("bought_at_from", json!("2026-01-12"))
        .with_filter("bought_at_to", json!("2026-01-20"));

    let note_page = note_store.list(&alpha, &query).await.unwrap();
    assert_eq!(note_page.total(), Some(1));
    assert_eq!(note_page.records()[0].value()["displayName"], "user-2");

    let ticket_page = ticket_store.list(&alpha, &query).await.unwrap();
    assert_eq!(ticket_page.total(), Some(1));
    assert_eq!(ticket_page.records()[0].value()["title"], "ticket-2");
}

#[tokio::test]
async fn chained_async_funnel_narrows_context_intersects_and_short_circuits() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    schema(&db).await;

    let stage2_seen = Arc::new(Mutex::new(None::<Vec<i64>>));
    let stage3_seen = Arc::new(Mutex::new(None::<Vec<i64>>));
    let stage3_calls = Arc::new(AtomicUsize::new(0));
    let (s2, s3, calls) = (
        stage2_seen.clone(),
        stage3_seen.clone(),
        stage3_calls.clone(),
    );

    let store = basic_note_store(&db)
        .with_filter_stage(FilterStage::keys(FilterKey::new("s1")).with_async(
            |_ctx, _v, q| async move {
                let ids = match q.filter_str("s1").unwrap_or_default() {
                    "overlap" => vec![1_i64, 2, 2, 3],
                    "disjoint" => vec![1_i64, 2],
                    _ => vec![],
                };
                FunnelOutcome::narrow(note::Column::Id, ids, 100, 2)
            },
        ))
        .with_filter_stage(
            FilterStage::keys(FilterKey::new("s2")).with_async(move |ctx, _v, q| {
                let seen = s2.clone();
                async move {
                    *seen.lock().unwrap() = ctx.narrowed_i64();
                    let ids = match q.filter_str("s2").unwrap_or_default() {
                        "overlap" => vec![2_i64, 3, 99],
                        "disjoint" => vec![3_i64, 4],
                        _ => vec![],
                    };
                    FunnelOutcome::narrow(note::Column::Id, ids, 100, 2)
                }
            }),
        )
        .with_filter_stage(FilterStage::keys(FilterKey::new("s3")).with_async(
            move |ctx, _v, _q| {
                let (seen, calls) = (s3.clone(), calls.clone());
                async move {
                    calls.fetch_add(1, Ordering::SeqCst);
                    *seen.lock().unwrap() = ctx.narrowed_i64();
                    Ok(FunnelOutcome::Pass)
                }
            },
        ));

    let alpha = viewer("alpha");
    seed_notes(&store, &alpha, &["n1", "n2", "n3", "n4"]).await;

    let overlap_q = TableQuery::new()
        .with_filter("s1", json!("overlap"))
        .with_filter("s2", json!("overlap"))
        .with_filter("s3", json!("probe"));
    let overlap = store.list(&alpha, &overlap_q).await.unwrap();
    assert_eq!(stage2_seen.lock().unwrap().clone(), Some(vec![1, 2, 3]));
    assert_eq!(stage3_seen.lock().unwrap().clone(), Some(vec![2, 3]));
    assert_eq!(stage3_calls.load(Ordering::SeqCst), 1);
    let names: Vec<_> = overlap
        .records()
        .iter()
        .map(|r| r.value()["displayName"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["n2", "n3"]);

    stage3_calls.store(0, Ordering::SeqCst);
    let disjoint_q = TableQuery::new()
        .with_filter("s1", json!("disjoint"))
        .with_filter("s2", json!("disjoint"))
        .with_filter("s3", json!("probe"));
    let disjoint = store.list(&alpha, &disjoint_q).await.unwrap();
    assert_eq!(disjoint.total(), Some(0));
    assert!(disjoint.records().is_empty());
    assert_eq!(stage3_calls.load(Ordering::SeqCst), 0);
}

fn assert_too_broad(err: super::super::StoreError) {
    let res = ResourceError::from(err);
    assert_eq!(res.kind(), ResourceErrorKind::Invalid);
    assert_eq!(
        res.builtin_message().map(|m| m.key()),
        Some("fly-filter-funnel-too-broad")
    );
    assert_eq!(
        res.localized_message(&Language::parse("zh-CN").unwrap()),
        "筛选命中范围过大，请补充时间区间或增加筛选条件"
    );
}

#[tokio::test]
async fn funnel_enforces_max_ids_guard_and_outer_data_scope() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    schema(&db).await;

    let dedup = FunnelOutcome::narrow(note::Column::Id, [1_i64, 1, 2, 2, 3, 3], 3, 500).unwrap();
    assert!(matches!(dedup, FunnelOutcome::Narrow(ref n) if n.len() == 3));

    assert_too_broad(
        FunnelOutcome::narrow(note::Column::Id, 1_i64..=5, 3, DEFAULT_IN_CHUNK_SIZE).unwrap_err(),
    );
    assert_too_broad(
        FunnelOutcome::from_in_values_bounded(note::Column::Id, 1_i64..=5, 3, 500).unwrap_err(),
    );

    let store = basic_note_store(&db)
        .with_filter_stage(FilterStage::keys(FilterKey::new("broad")).with_async(
            |_ctx, _v, _q| async move {
                FunnelOutcome::narrow(note::Column::Id, 1_i64..=10, 2, DEFAULT_IN_CHUNK_SIZE)
            },
        ))
        .with_filter_stage(
            FilterStage::keys(FilterKey::new("cross_tenant"))
                .with_sync(|_v, _q| {
                    Ok(Some(
                        Condition::any()
                            .add(note::Column::DisplayName.eq("alpha-1"))
                            .add(note::Column::DisplayName.eq("beta-1")),
                    ))
                })
                .with_async(|_ctx, _v, _q| async move {
                    // chunk_size = 1 强制展开 OR 分片，验证仍受外层 DataScope 隔离。
                    FunnelOutcome::narrow(note::Column::Id, [1_i64, 2, 3], 100, 1)
                }),
        );

    let (alpha, beta) = (viewer("alpha"), viewer("beta"));
    seed_notes(&store, &alpha, &["alpha-1"]).await;
    seed_notes(&store, &beta, &["beta-1"]).await;
    seed_notes(&store, &alpha, &["alpha-2"]).await;

    assert_too_broad(
        store
            .list(&alpha, &TableQuery::new().with_filter("broad", json!("1")))
            .await
            .unwrap_err(),
    );

    let scoped = store
        .list(
            &alpha,
            &TableQuery::new().with_filter("cross_tenant", json!("1")),
        )
        .await
        .unwrap();
    assert_eq!(scoped.total(), Some(1));
    assert_eq!(scoped.records()[0].value()["displayName"], "alpha-1");
}

#[tokio::test]
async fn standalone_query_funnel_supports_chained_strings_stage_and_short_circuit() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    schema(&db).await;
    let store = basic_note_store(&db);
    let alpha = viewer("alpha");
    seed_notes(&store, &alpha, &["a", "b", "c"]).await;

    let stage = FilterStage::keys(FilterKey::new("pick")).with_async(|ctx, _v, _q| async move {
        assert_eq!(
            ctx.narrowed_strings(),
            Some(vec!["a".to_string(), "b".to_string()])
        );
        FunnelOutcome::narrow(note::Column::DisplayName, ["b", "c"], 10, 2)
    });
    let q = TableQuery::new().with_filter("pick", json!("1"));
    let funnel = QueryFunnel::new(note::Entity::find())
        .stage_with_context(&db, |_ctx| async {
            FunnelOutcome::narrow(note::Column::DisplayName, ["a", "b", "a"], 10, 2)
        })
        .await
        .unwrap()
        .apply_stage(&db, &stage, &alpha, &q)
        .await
        .unwrap();
    assert_eq!(funnel.narrowed_strings(), Some(vec!["b".to_string()]));
    let rows = funnel.into_select().unwrap().all(&db).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].display_name, "b");

    let skipped = Arc::new(AtomicUsize::new(0));
    let (p1, p2) = (skipped.clone(), skipped.clone());
    let empty_funnel = QueryFunnel::new(note::Entity::find())
        .apply(FunnelOutcome::narrow(note::Column::Id, [1_i64, 2], 10, 2).unwrap())
        .apply(FunnelOutcome::narrow(note::Column::Id, [3_i64, 4], 10, 2).unwrap())
        .stage_sync(|| {
            p1.fetch_add(1, Ordering::SeqCst);
            Ok(None)
        })
        .unwrap()
        .stage_with_context(&db, |_ctx| async move {
            p2.fetch_add(1, Ordering::SeqCst);
            Ok(FunnelOutcome::Pass)
        })
        .await
        .unwrap();
    assert!(empty_funnel.is_empty());
    assert!(empty_funnel.into_select().is_none());
    assert_eq!(skipped.load(Ordering::SeqCst), 0);
}
