//! 商品的新建、编辑、删除与批量改状态，写入规格时的校验与唯一约束转换。

use super::{ProductDraft, STATUSES};
use crate::shop::entity::{product, sku, stock_move};
use crate::shop::{failed, now, Shop};
use kxed::plugins::livecell::fly::ResourceError;
use kxed::plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ColumnTrait, EntityTrait, QueryFilter, TransactionTrait,
};
use kxed::serde_json::Value;

impl Shop {
    pub async fn create_product(
        &self,
        draft: &ProductDraft,
        actor: &str,
    ) -> Result<i64, ResourceError> {
        check(draft)?;
        let txn = self.db().begin().await?;
        let at = now();
        let created = product::ActiveModel {
            code: Set(draft.code.clone()),
            name: Set(draft.name.clone()),
            category_id: Set(draft.category_id),
            status: Set(draft.status.clone()),
            description: Set(draft.description.clone()),
            image: Set(draft.image.clone()),
            attributes: Set(Value::Object(draft.attributes.clone()).to_string()),
            tags: Set(draft.tags.join(",")),
            low_stock: Set(draft.low_stock),
            created_at: Set(at),
            updated_at: Set(at),
            ..Default::default()
        }
        .insert(&txn)
        .await
        .map_err(|error| unique(error, "code", "商品编码已被使用"))?;
        for line in &draft.skus {
            let sku = sku::ActiveModel {
                product_id: Set(created.id),
                code: Set(line.code.clone()),
                spec: Set(line.spec.clone()),
                price: Set(line.price),
                stock: Set(line.stock),
                ..Default::default()
            }
            .insert(&txn)
            .await
            .map_err(|error| unique(error, "skus", "规格编码已被使用"))?;
            if line.stock > 0 {
                opening(sku.id, line.stock, &created.code, actor)
                    .insert(&txn)
                    .await?;
            }
        }
        txn.commit().await?;
        Ok(created.id)
    }

    /// 编辑只改价格与规格名；库存只经入库出库流水变化，表单里的库存不写回。
    pub async fn update_product(&self, id: i64, draft: &ProductDraft) -> Result<(), ResourceError> {
        let txn = self.db().begin().await?;
        let Some(model) = product::Entity::find_by_id(id).one(&txn).await? else {
            return Err(ResourceError::not_found("商品不存在"));
        };
        let existing = sku::Entity::find()
            .filter(sku::Column::ProductId.eq(id))
            .all(&txn)
            .await?;
        check(&with_saved_codes(draft, &existing))?;
        let mut active: product::ActiveModel = model.clone().into();
        active.name = Set(draft.name.clone());
        active.category_id = Set(draft.category_id);
        active.status = Set(draft.status.clone());
        active.description = Set(draft.description.clone());
        active.image = Set(draft.image.clone());
        active.attributes = Set(Value::Object(draft.attributes.clone()).to_string());
        active.tags = Set(draft.tags.join(","));
        active.low_stock = Set(draft.low_stock);
        active.updated_at = Set(now());
        active.update(&txn).await?;
        for line in &draft.skus {
            match line
                .id
                .and_then(|id| existing.iter().find(|sku| sku.id == id))
            {
                Some(found) => {
                    let mut active: sku::ActiveModel = found.clone().into();
                    active.spec = Set(line.spec.clone());
                    active.price = Set(line.price);
                    active.update(&txn).await?;
                }
                None => {
                    let sku = sku::ActiveModel {
                        product_id: Set(id),
                        code: Set(line.code.clone()),
                        spec: Set(line.spec.clone()),
                        price: Set(line.price),
                        stock: Set(line.stock),
                        ..Default::default()
                    }
                    .insert(&txn)
                    .await
                    .map_err(|error| unique(error, "skus", "规格编码已被使用"))?;
                    if line.stock > 0 {
                        opening(sku.id, line.stock, &model.code, "店员")
                            .insert(&txn)
                            .await?;
                    }
                }
            }
        }
        txn.commit().await?;
        Ok(())
    }

    /// 已有库存流水的商品只能下架，不能删除，否则流水与订单明细会失去对应的规格。
    pub async fn delete_product(&self, id: i64) -> Result<(), ResourceError> {
        let skus: Vec<i64> = sku::Entity::find()
            .filter(sku::Column::ProductId.eq(id))
            .all(self.db())
            .await?
            .into_iter()
            .map(|sku| sku.id)
            .collect();
        let moved = stock_move::Entity::find()
            .filter(stock_move::Column::SkuId.is_in(skus.clone()))
            .one(self.db())
            .await?;
        if moved.is_some() {
            return Err(ResourceError::conflict(
                "这件商品已有库存流水，只能下架，不能删除",
            ));
        }
        let txn = self.db().begin().await?;
        sku::Entity::delete_many()
            .filter(sku::Column::ProductId.eq(id))
            .exec(&txn)
            .await?;
        let deleted = product::Entity::delete_by_id(id).exec(&txn).await?;
        txn.commit().await?;
        if deleted.rows_affected == 0 {
            return Err(ResourceError::not_found("商品不存在"));
        }
        Ok(())
    }

    pub async fn set_status(&self, ids: &[i64], status: &str) -> Result<u64, ResourceError> {
        if !STATUSES.iter().any(|(key, _)| *key == status) {
            return Err(failed("商品状态不正确"));
        }
        let changed = product::Entity::update_many()
            .set(product::ActiveModel {
                status: Set(status.to_owned()),
                updated_at: Set(now()),
                ..Default::default()
            })
            .filter(product::Column::Id.is_in(ids.to_vec()))
            .exec(self.db())
            .await?;
        Ok(changed.rows_affected)
    }

    pub async fn set_low_stock(&self, id: i64, low_stock: i64) -> Result<(), ResourceError> {
        if low_stock < 0 {
            return Err(failed("预警线不能小于 0"));
        }
        product::Entity::update_many()
            .set(product::ActiveModel {
                low_stock: Set(low_stock),
                updated_at: Set(now()),
                ..Default::default()
            })
            .filter(product::Column::Id.eq(id))
            .exec(self.db())
            .await?;
        Ok(())
    }
}

fn opening(sku: i64, quantity: i64, reference: &str, actor: &str) -> stock_move::ActiveModel {
    stock_move::ActiveModel {
        sku_id: Set(sku),
        kind: Set("in".to_owned()),
        quantity: Set(quantity),
        balance: Set(quantity),
        reason: Set("新品入库".to_owned()),
        reference: Set(reference.to_owned()),
        actor: Set(actor.to_owned()),
        at: Set(now()),
        ..Default::default()
    }
}

/// 已有规格的编码在编辑表单里禁用，不进提交面；查重前按 id 补回库里的编码。
fn with_saved_codes(draft: &ProductDraft, existing: &[sku::Model]) -> ProductDraft {
    let mut draft = draft.clone();
    for line in &mut draft.skus {
        if let Some(saved) = line
            .id
            .and_then(|id| existing.iter().find(|sku| sku.id == id))
        {
            line.code = saved.code.clone();
        }
    }
    draft
}

fn check(draft: &ProductDraft) -> Result<(), ResourceError> {
    if draft.skus.is_empty() {
        return Err(failed("至少要有一个规格").on_field("skus"));
    }
    if draft.skus.iter().any(|sku| sku.price <= 0) {
        return Err(failed("规格售价必须大于 0").on_field("skus"));
    }
    if draft.skus.iter().any(|sku| sku.code.trim().is_empty()) {
        return Err(failed("规格编码不能为空").on_field("skus"));
    }
    let mut codes: Vec<&str> = draft.skus.iter().map(|sku| sku.code.as_str()).collect();
    codes.sort_unstable();
    if codes.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(failed("同一商品的规格编码不能重复").on_field("skus"));
    }
    Ok(())
}

fn unique(
    error: kxed::plugins::seaorm::sea_orm::DbErr,
    field: &str,
    message: &str,
) -> ResourceError {
    use kxed::plugins::seaorm::sea_orm::SqlErr;
    match error.sql_err() {
        Some(SqlErr::UniqueConstraintViolation(_)) => {
            ResourceError::conflict(message.to_owned()).on_field(field)
        }
        _ => error.into(),
    }
}
