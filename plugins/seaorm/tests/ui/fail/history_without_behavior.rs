use kxed_plugin_seaorm::sea_orm::{self, entity::prelude::*};

#[kxed_plugin_seaorm::audit(history, behavior = false)]
#[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
#[sea_orm(table_name = "customers")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {}

fn main() {}
