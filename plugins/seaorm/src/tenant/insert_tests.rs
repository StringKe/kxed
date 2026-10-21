use super::{TenantInsert, TenantInsertMany, TenantKey, TenantScoped};
use sea_orm::entity::prelude::*;
use sea_orm::{ActiveValue::Set, DbBackend, QueryTrait};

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
    assert!(
        sql.contains("ON DUPLICATE KEY UPDATE") && sql.contains("CASE"),
        "{sql}"
    );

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
    assert!(
        sql.contains("ON DUPLICATE KEY UPDATE") && sql.contains("CASE"),
        "{sql}"
    );
}
