//! 同一张表、同一个可信租户：`#[kxed::tenant]` 的 `Entity::find(&tenant)` 与 Fly `DataScope::tenant` 读到同一批行。
//! Fly 不依赖 kxed-core，`DataScope` 是它自己的实现，这里对照两边的隔离结论。

use kxed::plugins::livecell::fly::seaorm::{DataScope, SeaOrmStore};
use kxed::plugins::livecell::Viewer;
use kxed::plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectionTrait, Database, QueryOrder, Schema,
};
use kxed::tenant::TenantId;

mod note {
    use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};

    #[kxed::tenant(column = "tenant_id")]
    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "fly_tenant_notes")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub tenant_id: String,
        pub title: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

#[tokio::test]
async fn fly_data_scope_and_tenant_scoped_entities_agree_on_every_tenant() {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    let backend = db.get_database_backend();
    let table = Schema::new(backend).create_table_from_entity(note::Entity);
    db.execute(&table).await.unwrap();
    for (id, tenant) in [(1, "acme"), (2, "globex"), (3, "acme"), (4, "Acme")] {
        let row = note::ActiveModel {
            id: Set(id),
            tenant_id: Set(tenant.to_owned()),
            title: Set(format!("note {id}")),
        };
        ActiveModelTrait::insert(row, &db).await.unwrap();
    }
    let store = SeaOrmStore::<note::Entity>::new(
        db.clone(),
        [],
        |viewer: Viewer| async move {
            let tenant = viewer.tenant().unwrap_or_default().to_owned();
            Ok(DataScope::tenant(note::Column::TenantId, tenant))
        },
        |_: &note::Model| serde_json::Value::Null,
    )
    .unwrap();

    for tenant in ["acme", "globex", "Acme", "initech"] {
        let trusted = TenantId::trusted(tenant).unwrap();
        let scoped: Vec<i64> = note::Entity::find(&trusted)
            .unwrap()
            .order_by_asc(note::Column::Id)
            .all(&db)
            .await
            .unwrap()
            .into_iter()
            .map(|row| row.id)
            .collect();
        let viewer = Viewer::authenticated("7").with_tenant(tenant);
        let mut fly = Vec::new();
        for id in 1..=4 {
            if store
                .find(&viewer, id)
                .await
                .is_ok_and(|found| found.is_some())
            {
                fly.push(id);
            }
        }
        assert_eq!(scoped, fly, "{tenant}");
    }
}
