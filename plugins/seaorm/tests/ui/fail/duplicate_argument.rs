mod ids {
    #[kxed_plugin_seaorm::audit(id = i64, id = Uuid)]
    #[derive(DeriveEntityModel)]
    #[sea_orm(table_name = "posts")]
    pub struct Model {
        pub id: i64,
    }
}

mod behaviors {
    #[kxed_plugin_seaorm::audit(behavior = true, behavior = false)]
    #[derive(DeriveEntityModel)]
    #[sea_orm(table_name = "notes")]
    pub struct Model {
        pub id: i64,
    }
}

fn main() {}
