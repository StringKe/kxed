use kxed_plugins::seaorm::audit::{self, Audited, SqlDialect};
use kxed_plugins::seaorm::sea_orm::sea_query::{
    ColumnDef, Table, TableCreateStatement, TableDropStatement,
};
use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

pub const MAX_TITLE_BYTES: u32 = 200;

#[kxed_plugins::seaorm::audit]
#[kxed_plugins::seaorm::lock_version]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "notes")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub title: String,
    pub lock_version: i64,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

/// 审计列取 `audit::columns`，时刻类型、actor id 类型与默认值和框架内部表一致。
pub(crate) fn create_table(dialect: SqlDialect) -> TableCreateStatement {
    let mut statement = Table::create();
    statement
        .table(Entity.table_name())
        .if_not_exists()
        .col(
            ColumnDef::new("id")
                .big_integer()
                .not_null()
                .auto_increment()
                .primary_key(),
        )
        .col(
            ColumnDef::new("title")
                .string_len(MAX_TITLE_BYTES)
                .not_null(),
        )
        .col(
            ColumnDef::new("lock_version")
                .big_integer()
                .not_null()
                .default(0),
        );
    for column in audit::columns(dialect, <Entity as Audited>::ID.actor_id_kind()) {
        statement.col(column);
    }
    statement
}

pub(crate) fn drop_table() -> TableDropStatement {
    Table::drop().table(Entity.table_name()).to_owned()
}

pub(crate) async fn visible(db: &DatabaseConnection, id: i64) -> Result<Option<Model>, DbErr> {
    audit::find_visible::<Entity>()
        .filter(Column::Id.eq(id))
        .one(db)
        .await
}
