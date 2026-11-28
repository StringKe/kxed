use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

#[kxed_plugins::seaorm::audit(history, behavior = false)]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "customers")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

fn main() {}
