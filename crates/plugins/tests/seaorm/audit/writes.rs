use crate::entities::{actor, note, post, stored_post, ticket};
use kxed_plugins::seaorm::audit::{self, DateTimeUtc, Uuid, now, within_actor};
use kxed_plugins::seaorm::sea_orm::sea_query::{Expr, Query};
use kxed_plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection, DbErr,
    EntityTrait, IntoActiveModel, PaginatorTrait,
};

const MEMBER_UUID: &str = "8a0b5a4e-2d1c-4e39-9f5a-1c2b3d4e5f60";

pub async fn insert_stamps_the_current_actor(db: &DatabaseConnection) {
    let mut draft = post::draft(1, "first");
    draft.created_by_id = Set(7);
    draft.created_by_type = Set("forged".to_owned());
    draft.deleted_at = Set(Some(DateTimeUtc::UNIX_EPOCH));
    draft.deleted_by_id = Set(Some(7));
    let inserted = within_actor(actor("admin", "42"), draft.insert(db))
        .await
        .unwrap();

    let stored = stored_post(db, 1).await;
    assert_eq!(stored, inserted);
    assert_eq!(
        (stored.created_by_id, stored.created_by_type.as_str()),
        (42, "admin")
    );
    assert_eq!(
        (stored.updated_by_id, stored.updated_by_type.as_str()),
        (42, "admin")
    );
    assert_eq!(stored.created_at, stored.updated_at);
    assert_eq!(stored.created_at.nanosecond() % 1_000, 0);
    assert_eq!(stored.deleted_at, None);
    assert_eq!(stored.deleted_by_id, None);
    assert_eq!(stored.deleted_by_type, None);
}

pub async fn update_writes_only_the_updated_columns(db: &DatabaseConnection) {
    let created = within_actor(actor("admin", "42"), post::draft(1, "first").insert(db))
        .await
        .unwrap();
    let mut change = created.clone().into_active_model();
    change.title = Set("second".to_owned());
    change.created_at = Set(DateTimeUtc::UNIX_EPOCH);
    change.created_by_id = Set(7);
    change.created_by_type = Set("forged".to_owned());
    change.deleted_at = Set(Some(DateTimeUtc::UNIX_EPOCH));
    change.deleted_by_id = Set(Some(7));
    let updated = within_actor(actor("admin", "43"), change.update(db))
        .await
        .unwrap();

    let stored = stored_post(db, 1).await;
    assert_eq!(stored, updated);
    assert_eq!(stored.title, "second");
    assert_eq!(stored.created_at, created.created_at);
    assert_eq!(
        (stored.created_by_id, stored.created_by_type.as_str()),
        (42, "admin")
    );
    assert_eq!(
        (stored.updated_by_id, stored.updated_by_type.as_str()),
        (43, "admin")
    );
    assert!(stored.updated_at >= created.updated_at);
    assert_eq!(stored.deleted_at, None);
    assert_eq!(stored.deleted_by_id, None);
}

pub async fn active_model_delete_is_rejected(db: &DatabaseConnection) {
    let created = post::draft(1, "first").insert(db).await.unwrap();
    let error = created.into_active_model().delete(db).await.unwrap_err();
    assert!(
        matches!(&error, DbErr::Custom(message) if message.contains("kxed_audit_posts") && message.contains("soft_delete")),
        "{error}"
    );
    let note = note::draft(1).insert(db).await.unwrap();
    let error = note.into_active_model().delete(db).await.unwrap_err();
    assert!(matches!(error, DbErr::Custom(_)), "{error}");
    assert_eq!(post::Entity::find().count(db).await.unwrap(), 1);
    assert_eq!(note::Entity::find().count(db).await.unwrap(), 1);
}

pub async fn actor_ids_follow_the_entity_id_type(db: &DatabaseConnection) {
    let ticket = within_actor(actor("member", MEMBER_UUID), ticket::draft(1).insert(db))
        .await
        .unwrap();
    assert_eq!(ticket.created_by_id, Uuid::parse_str(MEMBER_UUID).unwrap());
    assert_eq!(ticket.created_by_type, "member");
    let note = within_actor(actor("member", "alice"), note::draft(1).insert(db))
        .await
        .unwrap();
    assert_eq!(
        (note.created_by_id.as_str(), note.updated_by_id.as_str()),
        ("alice", "alice")
    );

    let system = post::draft(1, "system").insert(db).await.unwrap();
    assert_eq!(
        (system.created_by_id, system.created_by_type.as_str()),
        (0, "system")
    );
    let system = ticket::draft(2).insert(db).await.unwrap();
    assert_eq!(
        (system.created_by_id, system.created_by_type.as_str()),
        (Uuid::nil(), "system")
    );
    let system = note::draft(2).insert(db).await.unwrap();
    assert_eq!(
        (
            system.created_by_id.as_str(),
            system.created_by_type.as_str()
        ),
        ("", "system")
    );
    let stored = ticket::Entity::find_by_id(1)
        .one(db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored, ticket);
}

pub async fn unconvertible_actors_fail_the_write(db: &DatabaseConnection) {
    let error = within_actor(actor("member", "alice"), post::draft(1, "first").insert(db))
        .await
        .unwrap_err();
    assert!(
        matches!(&error, DbErr::Custom(message) if message.contains("BigInt")),
        "{error}"
    );
    let error = within_actor(actor("member", "42"), ticket::draft(1).insert(db))
        .await
        .unwrap_err();
    assert!(
        matches!(&error, DbErr::Custom(message) if message.contains("Uuid")),
        "{error}"
    );
    assert_eq!(post::Entity::find().count(db).await.unwrap(), 0);
    assert_eq!(ticket::Entity::find().count(db).await.unwrap(), 0);

    let created = within_actor(actor("admin", "42"), post::draft(1, "first").insert(db))
        .await
        .unwrap();
    let mut change = created.clone().into_active_model();
    change.title = Set("second".to_owned());
    let alice = actor("member", "alice");
    assert!(
        within_actor(alice.clone(), change.update(db))
            .await
            .is_err()
    );
    let removed = audit::soft_delete::<post::Entity>(db, post::Column::Id.eq(1_i64));
    assert!(within_actor(alice, removed).await.is_err());
    assert_eq!(stored_post(db, 1).await, created);
}

/// 绕过实体直接写入的行取 `audit::columns` 的默认值：数据库时钟与零值 id、空类型。
pub async fn raw_rows_take_the_column_defaults(db: &DatabaseConnection) {
    for table in ["kxed_audit_posts", "kxed_audit_tickets"] {
        let statement = Query::insert()
            .into_table(table)
            .columns(["id", "title"])
            .values_panic([Expr::val(1_i64), Expr::val("raw")])
            .to_owned();
        db.execute(&statement).await.unwrap();
    }
    let stored = stored_post(db, 1).await;
    assert_eq!(
        (stored.created_by_id, stored.created_by_type.as_str()),
        (0, "")
    );
    assert_eq!(
        (stored.updated_by_id, stored.updated_by_type.as_str()),
        (0, "")
    );
    assert_eq!(stored.created_at, stored.updated_at);
    assert_eq!(stored.deleted_at, None);
    assert!((now() - stored.created_at).whole_seconds().abs() < 60);
    let ticket = ticket::Entity::find_by_id(1)
        .one(db)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (ticket.created_by_id, ticket.updated_by_id),
        (Uuid::nil(), Uuid::nil())
    );
}
