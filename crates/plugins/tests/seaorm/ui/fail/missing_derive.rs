#[kxed_plugins::seaorm::audit]
#[sea_orm(table_name = "posts")]
pub struct Model {
    pub id: i64,
}

fn main() {}
