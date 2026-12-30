mod entities;
mod links;
mod ordering;
mod purge;
mod records;
mod trash;

pub(super) use links::{has_many_association, many_to_many_restore};
pub(super) use ordering::{pivot_time_cursor, time_cursor};
pub(super) use purge::unaudited_target_delete;
pub(super) use records::{fail_closed, stamps_and_soft_delete, visibility_and_scope};
pub(super) use trash::{deleted_filter, trash_and_restore};

use super::*;
use crate::fly::seaorm::{HasMany, ManyToMany, StoreError};
use crate::fly::{AuditActorId, AuditStamp, RecordAudit, ResourceErrorKind};
use crate::sdui::RecordPage;
use entities::{label, ledger, ledger_label, ledger_line};
use sea_orm::entity::prelude::DateTimeUtc;
use sea_orm::{
    ActiveModelTrait, ColumnTrait, Condition, EntityTrait, QueryFilter, Set, sea_query::Index,
};

pub(super) async fn create_tables(db: &DatabaseConnection) {
    let schema = Schema::new(db.get_database_backend());
    for statement in [
        schema.create_table_from_entity(ledger::Entity),
        schema.create_table_from_entity(ledger_line::Entity),
        schema.create_table_from_entity(label::Entity),
        schema.create_table_from_entity(ledger_label::Entity),
        schema.create_table_from_entity(purge::plain_label::Entity),
        schema.create_table_from_entity(purge::ledger_plain_label::Entity),
    ] {
        db.execute(&statement).await.unwrap();
    }
    db.execute(
        &Index::create()
            .name("kxed_fly_test_audit_ledger_label_pair")
            .table(ledger_label::Entity)
            .col(ledger_label::Column::LedgerId)
            .col(ledger_label::Column::LabelId)
            .unique()
            .to_owned(),
    )
    .await
    .unwrap();
}

pub(super) async fn drop_tables(db: &DatabaseConnection) {
    for table in [
        Table::drop()
            .table(purge::ledger_plain_label::Entity)
            .if_exists()
            .to_owned(),
        Table::drop()
            .table(purge::plain_label::Entity)
            .if_exists()
            .to_owned(),
    ] {
        db.execute(&table).await.unwrap();
    }
    db.execute(
        &Table::drop()
            .table(ledger_label::Entity)
            .if_exists()
            .to_owned(),
    )
    .await
    .unwrap();
    db.execute(&Table::drop().table(label::Entity).if_exists().to_owned())
        .await
        .unwrap();
    db.execute(
        &Table::drop()
            .table(ledger_line::Entity)
            .if_exists()
            .to_owned(),
    )
    .await
    .unwrap();
    db.execute(&Table::drop().table(ledger::Entity).if_exists().to_owned())
        .await
        .unwrap();
}

struct Recorder;

impl RecordAudit for Recorder {
    fn stamp(&self, viewer: &Viewer) -> Result<AuditStamp, ResourceError> {
        let id = viewer
            .subject()
            .and_then(|subject| subject.parse::<i64>().ok())
            .ok_or_else(|| ResourceError::denied("Actor rejected"))?;
        Ok(AuditStamp {
            actor_type: viewer.guard().unwrap_or("system").into(),
            actor_id: AuditActorId::Int(id),
        })
    }
}

fn recorder() -> Arc<dyn RecordAudit> {
    Arc::new(Recorder)
}

fn actor(subject: &str, tenant: &str) -> Viewer {
    Viewer::authenticated(subject)
        .with_guard("admin")
        .with_tenant(tenant)
}

fn kind<T>(result: Result<T, StoreError>) -> ResourceErrorKind {
    match result {
        Ok(_) => panic!("operation unexpectedly succeeded"),
        Err(error) => ResourceError::from(error).kind(),
    }
}

fn titles(page: &RecordPage) -> Vec<String> {
    page.records()
        .iter()
        .map(|record| record.value()["title"].as_str().unwrap().to_string())
        .collect()
}

fn ledgers(db: &DatabaseConnection) -> SeaOrmStore<ledger::Entity> {
    SeaOrmStore::new(
        db.clone(),
        [
            ColumnRule::new(ledger::Column::Title)
                .writable()
                .filterable()
                .sortable(),
            ColumnRule::new(ledger::Column::CreatedAt)
                .sortable()
                .groupable(),
        ],
        |viewer| async move {
            Ok(
                DataScope::tenant(ledger::Column::TenantId, viewer.tenant().unwrap())
                    .restrict(Condition::all().add(ledger::Column::Title.ne("Restricted"))),
            )
        },
        |record: &ledger::Model| json!({"title":record.title}),
    )
    .unwrap()
}

fn lines(
    owner: &SeaOrmStore<ledger::Entity>,
    audited: bool,
) -> HasMany<ledger::Entity, ledger_line::Entity> {
    let relation = owner
        .has_many::<ledger_line::Entity, _, _, _>(
            [(ledger::Column::Id, ledger_line::Column::LedgerId)],
            [ColumnRule::new(ledger_line::Column::Title).writable()],
            |viewer| async move {
                Ok(DataScope::tenant(
                    ledger_line::Column::TenantId,
                    viewer.tenant().unwrap(),
                ))
            },
            |record| json!({"title":record.title}),
        )
        .unwrap();
    if audited {
        relation.with_audit(recorder()).unwrap()
    } else {
        relation
    }
}

fn labels(
    owner: &SeaOrmStore<ledger::Entity>,
) -> ManyToMany<ledger::Entity, label::Entity, ledger_label::Entity> {
    owner
        .has_many::<ledger_label::Entity, _, _, _>(
            [(ledger::Column::Id, ledger_label::Column::LedgerId)],
            [
                ColumnRule::new(ledger_label::Column::Rank).writable(),
                ColumnRule::new(ledger_label::Column::CreatedAt).sortable(),
            ],
            |viewer| async move {
                Ok(DataScope::tenant(
                    ledger_label::Column::TenantId,
                    viewer.tenant().unwrap(),
                ))
            },
            |record| json!({"rank":record.rank}),
        )
        .unwrap()
        .with_audit(recorder())
        .unwrap()
        .many_to_many::<label::Entity, _, _, _>(
            [(label::Column::Id, ledger_label::Column::LabelId)],
            [
                ColumnRule::new(label::Column::Name).writable(),
                ColumnRule::new(label::Column::CreatedAt).sortable(),
            ],
            |viewer| async move {
                Ok(DataScope::tenant(
                    label::Column::TenantId,
                    viewer.tenant().unwrap(),
                ))
            },
            |record| json!({"name":record.name}),
        )
        .unwrap()
        .with_audit(recorder())
        .unwrap()
}

async fn seed_ledger(db: &DatabaseConnection, tenant: &str, title: &str) -> i64 {
    let now = DateTimeUtc::now_utc();
    ledger::ActiveModel {
        tenant_id: Set(tenant.to_string()),
        title: Set(title.to_string()),
        created_at: Set(now),
        created_by_id: Set(1),
        created_by_type: Set("seed".to_string()),
        updated_at: Set(now),
        updated_by_id: Set(1),
        updated_by_type: Set("seed".to_string()),
        deleted_at: Set(None),
        deleted_by_id: Set(None),
        deleted_by_type: Set(None),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap()
    .id
}

async fn seed_line(db: &DatabaseConnection, tenant: &str, title: &str) -> i64 {
    let now = DateTimeUtc::now_utc();
    ledger_line::ActiveModel {
        tenant_id: Set(tenant.to_string()),
        ledger_id: Set(None),
        title: Set(title.to_string()),
        created_at: Set(now),
        created_by_id: Set(1),
        created_by_type: Set("seed".to_string()),
        updated_at: Set(now),
        updated_by_id: Set(1),
        updated_by_type: Set("seed".to_string()),
        deleted_at: Set(None),
        deleted_by_id: Set(None),
        deleted_by_type: Set(None),
        ..Default::default()
    }
    .insert(db)
    .await
    .unwrap()
    .id
}
