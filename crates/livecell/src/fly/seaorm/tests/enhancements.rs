#![cfg(feature = "fly-sqlite")]

use super::*;
use crate::fly::seaorm::{escape_like, like_contains_pattern, like_prefix_pattern};
use crate::sdui::table::PaginationMode;
use crate::sdui::{Record, RecordGroup, TableQuery};
use sea_orm::{ColumnTrait, Condition, EntityTrait, QueryFilter, QueryOrder};
use std::sync::atomic::AtomicUsize;

#[tokio::test]
async fn custom_filter_supports_composite_conditions_viewer_context_and_strict_mode() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    schema(&db).await;

    let store = SeaOrmStore::<note::Entity>::new(
        db.clone(),
        [
            ColumnRule::new(note::Column::DisplayName)
                .writable()
                .indexed()
                .searchable_prefix()
                .sortable(),
            ColumnRule::new(note::Column::Score)
                .writable()
                .indexed()
                .filterable_range()
                .sortable(),
            ColumnRule::new(note::Column::OptionalTag)
                .writable()
                .indexed()
                .filterable_exact(),
        ],
        |viewer| async move {
            Ok(DataScope::tenant(
                note::Column::TenantId,
                viewer.tenant().unwrap(),
            ))
        },
        |row| {
            json!({
                "displayName": row.display_name,
                "score": row.score,
                "optionalTag": row.optional_tag,
            })
        },
    )
    .unwrap()
    .with_strict_indexed_filters()
    .unwrap()
    .with_custom_filter("pending_publish", |value| match value.as_str() {
        Some("yes") => Ok(Some(
            Condition::any()
                .add(note::Column::Score.gte(50))
                .add(note::Column::OptionalTag.eq("draft")),
        )),
        Some("all") => Ok(None),
        _ => Err(ResourceError::invalid("invalid pending_publish").into()),
    })
    .with_custom_filter_for("owner_min_score", |viewer, value| {
        let bonus = if viewer.subject() == Some("vip") {
            10
        } else {
            0
        };
        let min = value.as_i64().unwrap_or(0) + bonus;
        Ok(Some(Condition::all().add(note::Column::Score.gte(min))))
    });

    let alice = viewer("alpha");
    for (name, score, tag) in [
        ("n1", 10, None),
        ("n2", 20, Some("draft")),
        ("n3", 55, None),
        ("n4", 80, Some("live")),
    ] {
        store
            .create(
                &alice,
                &json!({"displayName": name, "score": score, "optionalTag": tag}),
            )
            .await
            .unwrap();
    }

    let pending = store
        .list(
            &alice,
            &TableQuery::default().with_filter("pending_publish", json!("yes")),
        )
        .await
        .unwrap();
    let names: Vec<&str> = pending
        .records()
        .iter()
        .map(|r| r.value()["displayName"].as_str().unwrap())
        .collect();
    assert_eq!(names, vec!["n2", "n3", "n4"]);
    assert_eq!(pending.total(), Some(3));

    let ignored = store
        .list(
            &alice,
            &TableQuery::default().with_filter("pending_publish", json!("all")),
        )
        .await
        .unwrap();
    assert_eq!(ignored.total(), Some(4));

    let vip = Viewer::authenticated("vip").with_tenant("alpha");
    let vip_rows = store
        .list(
            &vip,
            &TableQuery::default().with_filter("owner_min_score", json!(50)),
        )
        .await
        .unwrap();
    assert_eq!(vip_rows.total(), Some(1));
    assert_eq!(vip_rows.records()[0].value()["displayName"], json!("n4"));
}

#[tokio::test]
async fn page_enricher_runs_once_per_non_empty_page_and_preserves_metadata() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    schema(&db).await;

    let calls = Arc::new(AtomicUsize::new(0));
    let calls_ref = calls.clone();
    let store = SeaOrmStore::<note::Entity>::new(
        db.clone(),
        [
            ColumnRule::new(note::Column::DisplayName)
                .writable()
                .sortable(),
            ColumnRule::new(note::Column::Score).writable().sortable(),
        ],
        |viewer| async move {
            Ok(DataScope::tenant(
                note::Column::TenantId,
                viewer.tenant().unwrap(),
            ))
        },
        |row| json!({"displayName": row.display_name, "score": row.score}),
    )
    .unwrap()
    .with_page_enricher(move |_db, viewer, models, mut records| {
        let calls_ref = calls_ref.clone();
        async move {
            calls_ref.fetch_add(1, Ordering::SeqCst);
            let tenant = viewer.tenant().unwrap_or("").to_owned();
            for (model, record) in models.iter().zip(records.iter_mut()) {
                record.value_mut().as_object_mut().unwrap().insert(
                    "enriched_label".to_owned(),
                    json!(format!("{tenant}:{}#{}", model.display_name, model.score)),
                );
            }
            Ok(records)
        }
    });

    let alice = viewer("alpha");
    let empty_page = store.list(&alice, &TableQuery::default()).await.unwrap();
    assert!(empty_page.is_empty());
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "empty page must skip enricher"
    );

    for (name, score) in [("a", 1), ("b", 2), ("c", 3)] {
        store
            .create(&alice, &json!({"displayName": name, "score": score}))
            .await
            .unwrap();
    }

    let page = store
        .list(&alice, &TableQuery::default().with_per_page(2).with_page(1))
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(page.total(), Some(3));
    assert_eq!(page.len(), 2);
    assert_eq!(
        page.records()[0].value()["enriched_label"],
        json!("alpha:a#1")
    );
    assert_eq!(
        page.records()[1].value()["enriched_label"],
        json!("alpha:b#2")
    );
}

#[tokio::test]
async fn paginate_query_async_and_record_page_helpers_preserve_pagination_metadata() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    schema(&db).await;

    let store = notes(db.clone(), Arc::new(AtomicBool::new(true)));
    let alice = viewer("alpha");
    for (name, score) in [("p1", 10), ("p2", 20), ("p3", 30)] {
        store
            .create(&alice, &json!({"displayName": name, "score": score}))
            .await
            .unwrap();
    }

    let simple_query = TableQuery::default()
        .with_pagination_mode(PaginationMode::Simple)
        .with_per_page(2)
        .with_page(1);
    let page = SeaOrmStore::<note::Entity>::paginate_query_async(
        &db,
        note::Entity::find().order_by_asc(note::Column::Score),
        &simple_query,
        |models| async move {
            Ok(models
                .into_iter()
                .map(|m| Record::new(m.id.to_string(), json!({"name": m.display_name})))
                .collect())
        },
    )
    .await
    .unwrap();
    assert_eq!(page.len(), 2);
    assert!(page.has_more());
    assert_eq!(page.total(), None);

    let mapped = page
        .with_groups([RecordGroup::new("g", 0, 2)])
        .with_summaries([("score", json!(30))])
        .map_records(|mut rec| {
            rec.value_mut()
                .as_object_mut()
                .unwrap()
                .insert("tag".into(), json!("ok"));
            rec
        })
        .try_map_records_async(|mut records| async move {
            for rec in &mut records {
                rec.value_mut()
                    .as_object_mut()
                    .unwrap()
                    .insert("async".into(), json!(true));
            }
            Ok::<_, ResourceError>(records)
        })
        .await
        .unwrap();
    assert!(mapped.has_more());
    assert_eq!(mapped.groups().len(), 1);
    assert_eq!(mapped.summary("score"), Some(&json!(30)));
    assert_eq!(mapped.records()[0].value()["tag"], json!("ok"));
    assert_eq!(mapped.records()[0].value()["async"], json!(true));
}

#[tokio::test]
async fn public_like_helpers_escape_wildcards_literally() {
    assert_eq!(escape_like(r"100%_a\b"), r"100\%\_a\\b");

    let db = Database::connect("sqlite::memory:").await.unwrap();
    schema(&db).await;
    let store = notes(db.clone(), Arc::new(AtomicBool::new(true)));
    let alice = viewer("alpha");
    for name in ["100%_off", "1000X_off", "pre_100%_mid"] {
        store
            .create(&alice, &json!({"displayName": name, "score": 1}))
            .await
            .unwrap();
    }

    let prefix_hits = note::Entity::find()
        .filter(note::Column::DisplayName.like(like_prefix_pattern("100%_")))
        .all(&db)
        .await
        .unwrap();
    assert_eq!(prefix_hits.len(), 1);
    assert_eq!(prefix_hits[0].display_name, "100%_off");

    let contains_hits = note::Entity::find()
        .filter(note::Column::DisplayName.like(like_contains_pattern("100%_")))
        .all(&db)
        .await
        .unwrap();
    assert_eq!(contains_hits.len(), 2);
}
