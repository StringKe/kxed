//! 商品、规格与分类。列表行带上分类名、价格区间、总库存与是否低于预警线，详情另带规格明细。

mod write;

use super::entity::{category, product, sku};
use super::{iso, split_list, yuan, Shop};
use kxed::plugins::livecell::fly::ResourceError;
use kxed::plugins::seaorm::sea_orm::{ColumnTrait, EntityTrait, QueryFilter, QueryOrder};
use kxed::serde_json::{json, Map, Value};
use std::collections::BTreeMap;

pub const STATUSES: [(&str, &str); 3] = [
    ("on_sale", "在售"),
    ("off_shelf", "已下架"),
    ("draft", "草稿"),
];

pub fn status_label(status: &str) -> &'static str {
    STATUSES
        .iter()
        .find(|(key, _)| *key == status)
        .map_or("未知", |(_, label)| label)
}

/// 新建与编辑提交的一件商品。规格的 `id` 为 `None` 时是新增规格。
#[derive(Debug, Clone)]
pub struct ProductDraft {
    pub code: String,
    pub name: String,
    pub category_id: i64,
    pub status: String,
    pub description: String,
    pub image: String,
    pub attributes: Map<String, Value>,
    pub tags: Vec<String>,
    pub low_stock: i64,
    pub skus: Vec<SkuDraft>,
}

#[derive(Debug, Clone)]
pub struct SkuDraft {
    pub id: Option<i64>,
    pub code: String,
    pub spec: String,
    pub price: i64,
    pub stock: i64,
}

fn row(model: &product::Model, categories: &BTreeMap<i64, String>, skus: &[&sku::Model]) -> Value {
    let prices = skus.iter().map(|sku| sku.price);
    let (min, max) = (prices.clone().min().unwrap_or(0), prices.max().unwrap_or(0));
    let stock: i64 = skus.iter().map(|sku| sku.stock).sum();
    let lowest = skus.iter().map(|sku| sku.stock).min();
    let low = lowest.is_some_and(|stock| stock < model.low_stock);
    let low_reason = lowest
        .filter(|_| low)
        .map(|stock| format!("库存 {stock}，低于预警线 {}", model.low_stock))
        .unwrap_or_default();
    let attributes: Value =
        kxed::serde_json::from_str(&model.attributes).unwrap_or_else(|_| json!({}));
    json!({
        "id": model.id,
        "code": model.code,
        "name": model.name,
        "category_id": model.category_id,
        "category": categories.get(&model.category_id).cloned().unwrap_or_default(),
        "status": model.status,
        "status_label": status_label(&model.status),
        "on_sale": model.status == "on_sale",
        "description": model.description,
        "image": model.image,
        "attributes": attributes,
        "tags": split_list(&model.tags),
        "low_stock": model.low_stock,
        "price_min": yuan(min),
        "price_max": yuan(max),
        "price_range": if min == max { format!("¥{:.2}", yuan(min)) } else { format!("¥{:.2} ~ ¥{:.2}", yuan(min), yuan(max)) },
        "stock": stock,
        "sku_count": skus.len(),
        "low": low,
        "low_reason": low_reason,
        "created_at": iso(&model.created_at),
        "updated_at": iso(&model.updated_at),
        "skus": skus.iter().map(|sku| json!({
            "id": sku.id, "sku_id": sku.id, "code": sku.code, "spec": sku.spec, "price": yuan(sku.price), "stock": sku.stock,
            "low": sku.stock < model.low_stock,
        })).collect::<Vec<_>>(),
    })
}

impl Shop {
    pub async fn categories(&self) -> Result<Vec<category::Model>, ResourceError> {
        Ok(category::Entity::find()
            .order_by_asc(category::Column::Sort)
            .all(self.db())
            .await?)
    }

    pub async fn category_names(&self) -> Result<BTreeMap<i64, String>, ResourceError> {
        Ok(self
            .categories()
            .await?
            .into_iter()
            .map(|category| (category.id, category.name))
            .collect())
    }

    /// 商品数几十条，整表读出后由 `MemoryRecords` 在进程内筛选、排序与分页。
    pub async fn product_rows(&self) -> Result<Vec<Value>, ResourceError> {
        let categories = self.category_names().await?;
        let products = product::Entity::find()
            .order_by_desc(product::Column::Id)
            .all(self.db())
            .await?;
        let skus = sku::Entity::find()
            .order_by_asc(sku::Column::Id)
            .all(self.db())
            .await?;
        Ok(products
            .iter()
            .map(|model| {
                let own: Vec<&sku::Model> = skus
                    .iter()
                    .filter(|sku| sku.product_id == model.id)
                    .collect();
                row(model, &categories, &own)
            })
            .collect())
    }

    pub async fn product(&self, id: i64) -> Result<Option<Value>, ResourceError> {
        let Some(model) = product::Entity::find_by_id(id).one(self.db()).await? else {
            return Ok(None);
        };
        let categories = self.category_names().await?;
        let skus = sku::Entity::find()
            .filter(sku::Column::ProductId.eq(id))
            .order_by_asc(sku::Column::Id)
            .all(self.db())
            .await?;
        Ok(Some(row(
            &model,
            &categories,
            &skus.iter().collect::<Vec<_>>(),
        )))
    }
}
