#[kxed_plugins::seaorm::tenant]
#[derive(DeriveEntityModel)]
#[sea_orm(table_name = "orders")]
pub struct Model {
    pub id: i64,
    pub team_id: i64,
}

fn main() {}
