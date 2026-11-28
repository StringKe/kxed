#[kxed_plugins::seaorm::tenant(column = "tenant_id", column = "owner_id")]
#[derive(DeriveEntityModel)]
#[sea_orm(table_name = "orders")]
pub struct Model {
    pub id: i64,
    pub tenant_id: i64,
}

fn main() {}
