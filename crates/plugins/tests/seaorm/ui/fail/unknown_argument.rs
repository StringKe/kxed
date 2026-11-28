#[kxed_plugins::seaorm::audit(soft_delete = false)]
#[derive(DeriveEntityModel)]
#[sea_orm(table_name = "posts")]
pub struct Model {
    pub id: i64,
}

fn main() {}
