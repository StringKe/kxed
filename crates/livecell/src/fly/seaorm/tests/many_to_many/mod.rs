mod composite;
mod crud;
mod cursor;
mod locking;
mod models;
mod scopes;

pub(super) use composite::composite_keys;
pub(super) use crud::crud_and_pivot;
pub(super) use cursor::cursor_pagination;
pub(super) use locking::{concurrent_writers, single_connection_writes, target_lock};
pub(super) use scopes::scope_and_concurrency;

use super::*;
use crate::fly::seaorm::ManyToMany;
use crate::fly::ResourceErrorKind;
use crate::sdui::{TableGroup, TableQuery, TableSort};
use models::{entry_link, note_tag, tag};
use sea_orm::{sea_query::Index, ColumnTrait, Condition, EntityTrait, QueryFilter};

pub(super) async fn schema(db: &DatabaseConnection) {
    let schema = Schema::new(db.get_database_backend());
    db.execute(&schema.create_table_from_entity(tag::Entity))
        .await
        .unwrap();
    db.execute(&schema.create_table_from_entity(note_tag::Entity))
        .await
        .unwrap();
    db.execute(&schema.create_table_from_entity(entry_link::Entity))
        .await
        .unwrap();
    db.execute(
        &Index::create()
            .name("kxed_fly_test_note_tag_pair")
            .table(note_tag::Entity)
            .col(note_tag::Column::NoteId)
            .col(note_tag::Column::TagId)
            .unique()
            .to_owned(),
    )
    .await
    .unwrap();
}

pub(super) async fn cleanup(db: &DatabaseConnection) {
    db.execute(
        &Table::drop()
            .table(entry_link::Entity)
            .if_exists()
            .to_owned(),
    )
    .await
    .unwrap();
    db.execute(&Table::drop().table(note_tag::Entity).if_exists().to_owned())
        .await
        .unwrap();
    db.execute(&Table::drop().table(tag::Entity).if_exists().to_owned())
        .await
        .unwrap();
}

fn tags(db: &DatabaseConnection) -> SeaOrmStore<tag::Entity> {
    SeaOrmStore::new(
        db.clone(),
        [ColumnRule::new(tag::Column::Name).writable()],
        |viewer| async move {
            Ok(DataScope::tenant(
                tag::Column::TenantId,
                viewer.tenant().unwrap(),
            ))
        },
        |record: &tag::Model| json!({"name":record.name}),
    )
    .unwrap()
}

pub(super) fn relation(
    db: &DatabaseConnection,
    allowed: [Arc<AtomicBool>; 3],
) -> ManyToMany<note::Entity, tag::Entity, note_tag::Entity> {
    let [owner_allowed, target_allowed, pivot_allowed] = allowed;
    notes(db.clone(), owner_allowed)
        .has_many::<note_tag::Entity, _, _, _>(
            [(note::Column::Id, note_tag::Column::NoteId)],
            [
                ColumnRule::new(note_tag::Column::Rank)
                    .writable()
                    .filterable()
                    .sortable()
                    .groupable(),
                ColumnRule::new(note_tag::Column::Label)
                    .writable()
                    .searchable()
                    .filterable()
                    .sortable()
                    .groupable(),
                ColumnRule::new(note_tag::Column::TagId).writable(),
            ],
            move |viewer| {
                let allowed = pivot_allowed.clone();
                async move {
                    if !allowed.load(Ordering::SeqCst) {
                        return Err(ResourceError::denied("Pivot scope revoked"));
                    }
                    Ok(
                        DataScope::tenant(note_tag::Column::TenantId, viewer.tenant().unwrap())
                            .restrict(Condition::all().add(note_tag::Column::Rank.gte(0))),
                    )
                }
            },
            |record| json!({"rank":record.rank, "label":record.label}),
        )
        .unwrap()
        .many_to_many::<tag::Entity, _, _, _>(
            [(tag::Column::Id, note_tag::Column::TagId)],
            [ColumnRule::new(tag::Column::Name)
                .writable()
                .searchable()
                .sortable()
                .filterable()
                .groupable()],
            move |viewer| {
                let allowed = target_allowed.clone();
                async move {
                    if !allowed.load(Ordering::SeqCst) {
                        return Err(ResourceError::denied("Related scope revoked"));
                    }
                    Ok(DataScope::tenant(
                        tag::Column::TenantId,
                        viewer.tenant().unwrap(),
                    ))
                }
            },
            |record| json!({"name":record.name}),
        )
        .unwrap()
}

pub(super) fn admitted() -> [Arc<AtomicBool>; 3] {
    std::array::from_fn(|_| Arc::new(AtomicBool::new(true)))
}

pub(super) async fn owner(db: &DatabaseConnection, viewer: &Viewer, name: &str) -> i64 {
    notes(db.clone(), Arc::new(AtomicBool::new(true)))
        .create(viewer, &json!({"displayName":name, "score":0}))
        .await
        .unwrap()
        .0
}
