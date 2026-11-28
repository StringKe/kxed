mod composite;
mod crud;
mod cursor;
mod locking;
mod revocation;

pub(super) use composite::composite_owner;
pub(super) use crud::crud_and_association;
pub(super) use cursor::cursor_pagination;
pub(super) use locking::parent_lock;
pub(super) use revocation::revoke_and_race;

use super::{relation_models::*, *};
use crate::fly::seaorm::HasMany;
use crate::fly::ResourceErrorKind;
use crate::sdui::TableQuery;
use sea_orm::{ActiveModelTrait, ColumnTrait, Condition, EntityTrait, QueryFilter, Set};

fn items(
    owner: &SeaOrmStore<note::Entity>,
    admitted: Arc<AtomicBool>,
) -> HasMany<note::Entity, item::Entity> {
    owner
        .has_many::<item::Entity, _, _, _>(
            [(note::Column::Id, item::Column::NoteId)],
            [
                ColumnRule::new(item::Column::Title).writable().searchable(),
                ColumnRule::new(item::Column::NoteId).writable(),
            ],
            move |viewer| {
                let admitted = admitted.clone();
                async move {
                    if !admitted.load(Ordering::SeqCst) {
                        return Err(ResourceError::denied("Related access revoked"));
                    }
                    Ok(DataScope::tenant(
                        item::Column::TenantId,
                        viewer.tenant().unwrap(),
                    ))
                }
            },
            |record| json!({"title":record.title}),
        )
        .unwrap()
}

async fn owner(store: &SeaOrmStore<note::Entity>, tenant: &str, title: &str) -> i64 {
    store
        .create(&viewer(tenant), &json!({"displayName":title, "score":0}))
        .await
        .unwrap()
        .0
}

async fn free_item(db: &DatabaseConnection, tenant: &str, title: &str) -> item::Model {
    item::ActiveModel {
        tenant_id: Set(tenant.to_string()),
        title: Set(title.to_string()),
        note_id: Set(None),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap()
}
