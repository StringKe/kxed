use super::conflict::{unavailable, unsupported, Clause, SINGLE_READ_BACK};
use super::{TenantInsert, TenantInsertMany, TenantKey, TenantScoped};
use kxed_core::StatusCode;
use sea_orm::entity::prelude::*;
use sea_orm::{ActiveValue::Set, DbBackend, QueryTrait};

fn keyed_title(sql: &str) -> bool {
    sql.contains("ON DUPLICATE KEY UPDATE `title` = (CASE WHEN (")
        && sql.contains("`tenant_id` = VALUES(`tenant_id`)")
        && sql.contains(") THEN VALUES(`title`) ELSE `title` END)")
}

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "posts")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: i64,
    pub tenant_id: i64,
    pub title: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}

impl TenantScoped for Entity {
    const TENANT: Column = Column::TenantId;
    const KEY: TenantKey = TenantKey::BigInt;
}

fn draft(id: i64) -> ActiveModel {
    ActiveModel {
        id: Set(id),
        tenant_id: Set(1),
        title: Set("draft".to_owned()),
    }
}

/// 四个执行方法都经 `statement` 取语句：MySql 后端上逐列按租户取值，与连接是否支持 RETURNING 无关。
#[test]
fn mysql_upserts_keep_the_tenant_condition() {
    let single = TenantInsert::new(Entity::insert(draft(3)), 1i64.into())
        .on_conflict_update([Column::Id], [Column::Title])
        .unwrap();
    let (statement, _) = single.statement(DbBackend::MySql);
    let sql = statement.build(DbBackend::MySql).to_string();
    assert!(keyed_title(&sql), "{sql}");

    let many = TenantInsertMany::new(
        Entity::insert_many([draft(3), draft(4)]),
        1i64.into(),
        false,
    )
    .on_conflict_update([Column::Id], [Column::Title])
    .unwrap();
    let sql = many
        .statement(DbBackend::MySql)
        .build(DbBackend::MySql)
        .to_string();
    assert!(keyed_title(&sql), "{sql}");
}

/// MySql 后端带冲突处理时不看连接是否支持 RETURNING 一律拒绝，与 SeaORM 的 `BackendNotSupported` 同码。
#[test]
fn mysql_returning_with_a_conflict_clause_is_unsupported() {
    assert!(unavailable(DbBackend::MySql, true, Clause::Update));
    assert!(unavailable(DbBackend::MySql, true, Clause::Nothing));
    assert!(unavailable(DbBackend::MySql, false, Clause::Absent));
    assert!(!unavailable(DbBackend::MySql, true, Clause::Absent));
    assert!(!unavailable(DbBackend::Postgres, true, Clause::Update));
    assert!(unavailable(DbBackend::Sqlite, false, Clause::Update));

    let error = unsupported::<Entity>(DbBackend::MySql, SINGLE_READ_BACK);
    assert_eq!(error.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(error.code(), Some("database_backend_unsupported"));
}
