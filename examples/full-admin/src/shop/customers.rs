//! 客户。消费总额与订单数由订单表聚合，已取消的订单不计入。

use super::entity::{customer, order};
use super::{iso, now, split_list, yuan, Shop};
use kxed::plugins::livecell::fly::ResourceError;
use kxed::plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder,
};
use kxed::serde_json::{json, Value};
use std::collections::BTreeMap;

pub const LEVELS: [(&str, &str); 4] = [
    ("normal", "普通会员"),
    ("silver", "白银会员"),
    ("gold", "黄金会员"),
    ("platinum", "铂金会员"),
];
pub const TAGS: [&str; 6] = ["复购", "大客户", "价格敏感", "新客", "企业采购", "爱评价"];

pub fn level_label(level: &str) -> &'static str {
    LEVELS
        .iter()
        .find(|(key, _)| *key == level)
        .map_or("普通会员", |(_, label)| label)
}

pub struct CustomerDraft {
    pub name: String,
    pub phone: String,
    pub level: String,
    pub tags: Vec<String>,
    pub region: String,
    pub note: String,
}

#[derive(Default, Clone, Copy)]
struct Spending {
    total: i64,
    orders: i64,
}

fn row(model: &customer::Model, spending: Spending) -> Value {
    json!({
        "id": model.id,
        "name": model.name,
        "phone": model.phone,
        "level": model.level,
        "level_label": level_label(&model.level),
        "tags": split_list(&model.tags),
        "region": model.region.split('/').map(str::to_owned).collect::<Vec<_>>(),
        "region_text": model.region.replace('/', " "),
        "note": model.note,
        "total_spent": yuan(spending.total),
        "orders": spending.orders,
        "created_at": iso(&model.created_at),
    })
}

impl Shop {
    async fn spending(&self) -> Result<BTreeMap<i64, Spending>, ResourceError> {
        let orders = order::Entity::find()
            .filter(order::Column::Status.ne("cancelled"))
            .all(self.db())
            .await?;
        let mut spending: BTreeMap<i64, Spending> = BTreeMap::new();
        for order in orders {
            let entry = spending.entry(order.customer_id).or_default();
            entry.total += super::orders::payable(&order);
            entry.orders += 1;
        }
        Ok(spending)
    }

    pub async fn customer_rows(&self) -> Result<Vec<Value>, ResourceError> {
        let spending = self.spending().await?;
        let customers = customer::Entity::find()
            .order_by_desc(customer::Column::Id)
            .all(self.db())
            .await?;
        Ok(customers
            .iter()
            .map(|model| row(model, spending.get(&model.id).copied().unwrap_or_default()))
            .collect())
    }

    pub async fn customer(&self, id: i64) -> Result<Option<Value>, ResourceError> {
        let Some(model) = customer::Entity::find_by_id(id).one(self.db()).await? else {
            return Ok(None);
        };
        let spending = self.spending().await?;
        let mut record = row(&model, spending.get(&id).copied().unwrap_or_default());
        let orders = self.order_rows().await?;
        record["recent_orders"] = orders
            .into_iter()
            .filter(|order| order["customer_id"] == id)
            .take(10)
            .collect();
        Ok(Some(record))
    }

    pub async fn create_customer(&self, draft: &CustomerDraft) -> Result<i64, ResourceError> {
        check(draft)?;
        let created = customer::ActiveModel {
            name: Set(draft.name.clone()),
            phone: Set(draft.phone.clone()),
            level: Set(draft.level.clone()),
            tags: Set(draft.tags.join(",")),
            region: Set(draft.region.clone()),
            note: Set(draft.note.clone()),
            created_at: Set(now()),
            ..Default::default()
        }
        .insert(self.db())
        .await?;
        Ok(created.id)
    }

    pub async fn update_customer(
        &self,
        id: i64,
        draft: &CustomerDraft,
    ) -> Result<(), ResourceError> {
        check(draft)?;
        let Some(model) = customer::Entity::find_by_id(id).one(self.db()).await? else {
            return Err(ResourceError::not_found("客户不存在"));
        };
        let mut active: customer::ActiveModel = model.into();
        active.name = Set(draft.name.clone());
        active.phone = Set(draft.phone.clone());
        active.level = Set(draft.level.clone());
        active.tags = Set(draft.tags.join(","));
        active.region = Set(draft.region.clone());
        active.note = Set(draft.note.clone());
        active.update(self.db()).await?;
        Ok(())
    }

    /// 下过单的客户保留，订单要能追溯到下单人。
    pub async fn delete_customer(&self, id: i64) -> Result<(), ResourceError> {
        let orders = order::Entity::find()
            .filter(order::Column::CustomerId.eq(id))
            .count(self.db())
            .await?;
        if orders > 0 {
            return Err(ResourceError::conflict(format!(
                "这位客户有 {orders} 笔订单，不能删除"
            )));
        }
        let deleted = customer::Entity::delete_by_id(id).exec(self.db()).await?;
        if deleted.rows_affected == 0 {
            return Err(ResourceError::not_found("客户不存在"));
        }
        Ok(())
    }

    pub async fn customer_options(&self) -> Result<Vec<(i64, String)>, ResourceError> {
        let customers = customer::Entity::find()
            .order_by_asc(customer::Column::Name)
            .all(self.db())
            .await?;
        Ok(customers
            .into_iter()
            .map(|c| (c.id, format!("{} {}", c.name, c.phone)))
            .collect())
    }
}

fn check(draft: &CustomerDraft) -> Result<(), ResourceError> {
    if !LEVELS.iter().any(|(key, _)| *key == draft.level) {
        return Err(ResourceError::invalid("请选择会员等级").on_field("level"));
    }
    if draft.tags.iter().any(|tag| !TAGS.contains(&tag.as_str())) {
        return Err(ResourceError::invalid("标签只能从列表中选择").on_field("tags"));
    }
    Ok(())
}
