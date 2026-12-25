use crate::{database, note};
use kxed_plugins::seaorm::audit::DateTimeUtc;
use kxed_plugins::seaorm::audit::{self, Actor, within_actor};
use kxed_plugins::seaorm::sea_orm::sea_query::{ColumnDef, Table};
use kxed_plugins::seaorm::sea_orm::{
    ActiveValue::Set, ConnectionTrait, DatabaseConnection, EntityTrait, PaginatorTrait,
    TransactionTrait,
};
use kxed_plugins::seaorm::testing::{Factory, factory};

mod post {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[kxed_plugins::seaorm::audit]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_dev_data_posts")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}
}

struct NoteFactory;

impl Factory for NoteFactory {
    type Entity = note::Entity;

    fn definition(n: u64) -> note::ActiveModel {
        note::ActiveModel {
            id: Set(i64::try_from(n).unwrap()),
            title: Set(format!("note-{n}")),
            written_at: Set(at("2026-10-13T08:00:00Z")),
        }
    }
}

fn at(stamp: &str) -> DateTimeUtc {
    use time::format_description::well_known::Rfc3339;
    DateTimeUtc::parse(stamp, &Rfc3339).unwrap()
}

struct PostFactory;

impl Factory for PostFactory {
    type Entity = post::Entity;

    fn definition(n: u64) -> post::ActiveModel {
        post::ActiveModel {
            id: Set(i64::try_from(n).unwrap()),
            title: Set(format!("post-{n}")),
            ..Default::default()
        }
    }
}

async fn posts(db: &DatabaseConnection) {
    let dialect = kxed_plugins::seaorm::dialect(db).await.unwrap();
    let mut table = Table::create();
    table
        .table("kxed_dev_data_posts")
        .col(ColumnDef::new("id").big_integer().not_null().primary_key())
        .col(ColumnDef::new("title").string_len(64).not_null());
    for column in audit::columns(dialect, audit::ActorIdKind::BigInt) {
        table.col(column);
    }
    db.execute(&table).await.unwrap();
}

fn id(model: &note::ActiveModel) -> i64 {
    model.id.clone().unwrap()
}

/// 序号在两个 factory 之间共用：各自的行、彼此的行都不重号；`with` 按调用顺序改每一条，`make` 不写库。
#[tokio::test]
async fn sequence_numbers_are_unique_across_factories_and_with_edits_every_row() {
    let db = database().await;
    let notes = factory::<NoteFactory>()
        .count(3)
        .with(|note| note.title = Set("draft".to_owned()))
        .with(|note| note.title = Set(format!("{}!", note.title.clone().unwrap())))
        .make();
    let more = factory::<NoteFactory>().make();
    assert_eq!((notes.len(), more.len()), (3, 1));
    let mut numbers: Vec<i64> = notes.iter().chain(&more).map(id).collect();
    numbers.extend(
        factory::<PostFactory>()
            .count(2)
            .make()
            .iter()
            .map(|post| post.id.clone().unwrap()),
    );
    let mut distinct = numbers.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), 6, "{numbers:?}");
    assert!(
        notes
            .iter()
            .all(|note| note.title == Set("draft!".to_owned()))
    );
    assert_eq!(note::Entity::find().count(&db).await.unwrap(), 0);
}

#[tokio::test]
async fn create_writes_the_rows_and_returns_them() {
    let db = database().await;
    let created = factory::<NoteFactory>().count(4).create(&db).await.unwrap();
    assert_eq!(created.len(), 4);
    let stored = note::Entity::find().all(&db).await.unwrap();
    assert_eq!(stored, created);

    // `create_one` 不看 `count`。
    let one = factory::<NoteFactory>().count(9).create_one(&db).await;
    assert_eq!(one.unwrap().title.split('-').next(), Some("note"));
    assert_eq!(note::Entity::find().count(&db).await.unwrap(), 5);

    // 在事务里造的数据随事务回滚。
    let transaction = db.begin().await.unwrap();
    factory::<NoteFactory>()
        .count(2)
        .create(&transaction)
        .await
        .unwrap();
    transaction.rollback().await.unwrap();
    assert_eq!(note::Entity::find().count(&db).await.unwrap(), 5);
}

/// `create` 逐条经过 `ActiveModelBehavior`：审计实体盖上当前操作者，不落成列默认值。
#[tokio::test]
async fn created_audit_rows_are_stamped_with_the_current_actor() {
    let db = database().await;
    posts(&db).await;
    let admin = Actor::new("admin", "42").unwrap();
    let builder = factory::<PostFactory>().count(2);
    let created = within_actor(admin, builder.create(&db)).await.unwrap();
    assert_eq!(created.len(), 2);
    for post in created {
        assert_eq!((post.created_by_id, post.updated_by_id), (42, 42));
        assert_eq!(post.created_by_type, "admin");
        assert_eq!(post.created_at, post.updated_at);
        assert_eq!(post.deleted_at, None);
    }
}
