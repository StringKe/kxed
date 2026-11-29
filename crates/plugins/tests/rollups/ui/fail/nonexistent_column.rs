use kxed_plugins::rollups::RollupKey;

mod demo {
    use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "demo")]
    pub struct Model {
        #[sea_orm(primary_key)]
        pub id: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, RollupKey)]
#[rollup(entity = demo::Entity)]
struct NonExistentColumnKey {
    #[rollup(column = "DoesNotExist")]
    id: i64,
}

fn main() {}
