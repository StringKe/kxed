use crate::db::accounts::{tenant, user};
use kxed::plugins::seaorm::audit::DateTimeUtc;
use kxed::plugins::seaorm::sea_orm::{self, entity::prelude::*};
use kxed::serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
#[sea_orm(table_name = "fly_orders")]
pub struct Model {
    #[sea_orm(primary_key)]
    pub id: i64,
    pub tenant_id: String,
    pub reference: String,
    pub title: String,
    pub amount: i64,
    pub shipped_at: Option<DateTimeUtc>,
    /// 业务上的下单人，决定谁能改删；`created_by_*` 等 9 个审计列由 `SeaOrmStore::with_audit` 写入，删除是软删除。
    pub created_by: i64,
    pub created_at: DateTimeUtc,
    pub created_by_id: i64,
    pub created_by_type: String,
    pub updated_at: DateTimeUtc,
    pub updated_by_id: i64,
    pub updated_by_type: String,
    pub deleted_at: Option<DateTimeUtc>,
    pub deleted_by_id: Option<i64>,
    pub deleted_by_type: Option<String>,
}

#[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
pub enum Relation {
    #[sea_orm(
        belongs_to = "tenant::Entity",
        from = "Column::TenantId",
        to = "tenant::Column::Id"
    )]
    Tenant,
    #[sea_orm(
        belongs_to = "user::Entity",
        from = "Column::CreatedBy",
        to = "user::Column::Id"
    )]
    Creator,
}

impl Related<user::Entity> for Entity {
    fn to() -> RelationDef {
        Relation::Creator.def()
    }
}

impl ActiveModelBehavior for ActiveModel {}

impl kxed::auth::AccessResource for Model {
    const ENTITY_TYPE: &'static str = "Order";
    const TABLE_NAME: Option<&'static str> = Some("fly_orders");

    fn resource_id(&self) -> String {
        self.id.to_string()
    }

    fn resource_attrs(&self) -> std::collections::BTreeMap<String, kxed::auth::AttrValue> {
        let mut attrs = std::collections::BTreeMap::new();
        attrs.insert(
            "tenant_id".to_owned(),
            kxed::auth::AttrValue::String(self.tenant_id.clone()),
        );
        attrs.insert(
            "created_by".to_owned(),
            kxed::auth::AttrValue::Int(self.created_by),
        );
        attrs
    }
}
