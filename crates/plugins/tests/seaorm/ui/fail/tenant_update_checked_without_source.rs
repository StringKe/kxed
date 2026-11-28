use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*, DatabaseConnection};

#[kxed_plugins::seaorm::tenant(column = "tenant_id")]
#[kxed_plugins::seaorm::lock_version]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "documents")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: i64,
    pub tenant_id: String,
    pub lock_version: i64,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}

fn rename(db: &DatabaseConnection, model: ActiveModel) {
    let _ = model.update_checked(db);
}

fn main() {}
