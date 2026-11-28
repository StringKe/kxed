use crate::entities::{actor, post, stored_post};
use kxed_plugins::seaorm::audit::{self, within_actor};
use kxed_plugins::seaorm::sea_orm::sea_query::Expr;
use kxed_plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, Condition, DatabaseConnection, DbErr,
    EntityTrait, QueryFilter, QueryOrder, Select,
};

async fn seed(db: &DatabaseConnection, ids: &[i64]) {
    for &id in ids {
        within_actor(actor("admin", "42"), post::draft(id, "seed").insert(db))
            .await
            .unwrap();
    }
}

async fn ids(db: &DatabaseConnection, select: Select<post::Entity>) -> Vec<i64> {
    let rows = select.order_by_asc(post::Column::Id).all(db).await.unwrap();
    rows.into_iter().map(|row| row.id).collect()
}

pub async fn soft_delete_hits_only_visible_rows(db: &DatabaseConnection) {
    seed(db, &[1, 2]).await;
    let first = audit::soft_delete::<post::Entity>(db, post::Column::Id.eq(1_i64));
    assert_eq!(
        within_actor(actor("admin", "43"), first)
            .await
            .unwrap()
            .rows_affected,
        1
    );
    let both = audit::soft_delete::<post::Entity>(db, post::Column::Id.is_in([1_i64, 2]));
    assert_eq!(
        within_actor(actor("admin", "44"), both)
            .await
            .unwrap()
            .rows_affected,
        1
    );

    let first = stored_post(db, 1).await;
    assert_eq!(first.deleted_at, Some(first.updated_at));
    assert_eq!(
        (first.deleted_by_id, first.deleted_by_type.as_deref()),
        (Some(43), Some("admin"))
    );
    assert_eq!((first.updated_by_id, first.created_by_id), (43, 42));
    let second = stored_post(db, 2).await;
    assert_eq!(second.deleted_at, Some(second.updated_at));
    assert_eq!((second.deleted_by_id, second.updated_by_id), (Some(44), 44));
}

/// 调用方传 OR 条件时，未删与已删的限定仍与它取 AND，不会把整张表软删或恢复。
pub async fn any_conditions_stay_within_the_deletion_state(db: &DatabaseConnection) {
    seed(db, &[1, 2, 3]).await;
    let either = || {
        Condition::any()
            .add(post::Column::Id.eq(1_i64))
            .add(post::Column::Id.eq(2_i64))
    };
    let deleted = audit::soft_delete::<post::Entity>(db, either())
        .await
        .unwrap();
    assert_eq!(deleted.rows_affected, 2);
    assert_eq!(ids(db, audit::find_visible::<post::Entity>()).await, [3]);
    let again = audit::soft_delete::<post::Entity>(db, either())
        .await
        .unwrap();
    assert_eq!(again.rows_affected, 0);

    audit::soft_delete::<post::Entity>(db, post::Column::Id.eq(3_i64))
        .await
        .unwrap();
    let one = Condition::any().add(post::Column::Id.eq(1_i64));
    let restored = audit::restore::<post::Entity>(db, one).await.unwrap();
    assert_eq!(restored.rows_affected, 1);
    assert_eq!(ids(db, audit::find_visible::<post::Entity>()).await, [1]);
}

pub async fn restore_clears_the_deletion(db: &DatabaseConnection) {
    seed(db, &[1]).await;
    let removed = audit::soft_delete::<post::Entity>(db, post::Column::Id.eq(1_i64));
    within_actor(actor("admin", "43"), removed).await.unwrap();
    let restored = audit::restore::<post::Entity>(db, post::Column::Id.eq(1_i64));
    assert_eq!(
        within_actor(actor("admin", "45"), restored)
            .await
            .unwrap()
            .rows_affected,
        1
    );

    let row = stored_post(db, 1).await;
    assert_eq!(
        (row.deleted_at, row.deleted_by_id, row.deleted_by_type),
        (None, None, None)
    );
    assert_eq!((row.updated_by_id, row.created_by_id), (45, 42));
    let again = audit::restore::<post::Entity>(db, post::Column::Id.eq(1_i64))
        .await
        .unwrap();
    assert_eq!(again.rows_affected, 0);
}

pub async fn queries_split_visible_and_deleted_rows(db: &DatabaseConnection) {
    seed(db, &[1, 2, 3]).await;
    audit::soft_delete::<post::Entity>(db, post::Column::Id.eq(2_i64))
        .await
        .unwrap();
    assert_eq!(ids(db, audit::find_visible::<post::Entity>()).await, [1, 3]);
    assert_eq!(ids(db, audit::find_deleted::<post::Entity>()).await, [2]);

    // `ctx.db()?` 给出的是 `Arc<DatabaseConnection>`，审计批量函数直接收它的引用。
    let shared = std::sync::Arc::new(db.clone());
    let removed = audit::force_delete::<post::Entity>(&shared, post::Column::Id.is_in([2_i64, 3]))
        .await
        .unwrap();
    assert_eq!(removed.rows_affected, 2);
    assert_eq!(ids(db, post::Entity::find()).await, [1]);
}

pub async fn batch_writes_stamp_the_current_actor(db: &DatabaseConnection) {
    let mut forged = post::draft(2, "second");
    forged.created_by_id = Set(7);
    let drafts = [post::draft(1, "first"), forged];
    let inserted = within_actor(actor("admin", "42"), async {
        audit::insert_many_stamped(drafts)?
            .exec_without_returning(db)
            .await
    })
    .await
    .unwrap();
    assert_eq!(inserted, 2);
    for id in [1, 2] {
        let row = stored_post(db, id).await;
        assert_eq!((row.created_by_id, row.updated_by_id), (42, 42));
        assert_eq!(
            (row.created_by_type.as_str(), row.deleted_at),
            ("admin", None)
        );
    }

    let renamed = within_actor(actor("admin", "43"), async {
        let update = post::Entity::update_many()
            .col_expr(post::Column::Title, Expr::val("renamed"))
            .filter(post::Column::Id.eq(2_i64));
        audit::update_many_stamped(update)?.exec(db).await
    })
    .await
    .unwrap();
    assert_eq!(renamed.rows_affected, 1);
    let row = stored_post(db, 2).await;
    assert_eq!(
        (row.title.as_str(), row.created_by_id, row.updated_by_id),
        ("renamed", 42, 43)
    );
    assert!(row.updated_at >= row.created_at);
    assert_eq!(stored_post(db, 1).await.updated_by_id, 42);
}

/// 批量更新语句里调用方写的审计列会改写创建者或删除状态，与盖章重复的 updated_* 在 PostgreSQL 上直接报错。
pub async fn batch_updates_reject_audit_column_assignments(db: &DatabaseConnection) {
    seed(db, &[1]).await;
    audit::soft_delete::<post::Entity>(db, post::Column::Id.eq(1_i64))
        .await
        .unwrap();
    let before = stored_post(db, 1).await;
    let forged = [
        post::ActiveModel {
            title: Set("forged".to_owned()),
            created_by_id: Set(7),
            ..Default::default()
        },
        post::ActiveModel {
            title: Set("forged".to_owned()),
            deleted_at: Set(None),
            ..Default::default()
        },
        post::ActiveModel {
            title: Set("forged".to_owned()),
            updated_at: Set(audit::now()),
            ..Default::default()
        },
    ];
    let updates = forged
        .into_iter()
        .map(|model| post::Entity::update_many().set(model))
        .chain([post::Entity::update_many().col_expr(post::Column::DeletedByType, Expr::val("x"))]);
    for update in updates {
        let written = within_actor(actor("admin", "43"), async {
            audit::update_many_stamped(update.filter(post::Column::Id.eq(1_i64)))?
                .exec(db)
                .await
        });
        let result = written.await;
        assert!(matches!(result, Err(DbErr::Custom(_))), "{result:?}");
        assert_eq!(stored_post(db, 1).await, before);
    }
}
