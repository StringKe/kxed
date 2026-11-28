use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*, DatabaseConnection};

#[kxed_plugins::seaorm::tenant]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "orders")]
pub struct Model {
    #[sea_orm(primary_key, auto_increment = false)]
    pub id: i64,
    pub tenant_id: String,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

impl ActiveModelBehavior for ActiveModel {}

fn create(db: &DatabaseConnection, model: ActiveModel) {
    let _ = model.insert(db);
}

fn main() {}
