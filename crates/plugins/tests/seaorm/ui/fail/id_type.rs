#[kxed_plugins::seaorm::audit(id = u64)]
#[derive(DeriveEntityModel)]
#[sea_orm(table_name = "posts")]
pub struct Model {
    pub id: i64,
}

fn main() {}
