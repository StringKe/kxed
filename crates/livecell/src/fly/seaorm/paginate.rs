//! 服务端分页便捷助手：对任意 `Select<E>` 直接下推 `COUNT(*)` 与 `LIMIT/OFFSET`，避免业务 `.all()` 全量拉回内存切片。

use super::{EntityKey, SeaOrmStore, StoreResult};
use crate::sdui::{Record, RecordPage, TableQuery, Viewer, MAX_PER_PAGE};
use sea_orm::{
    ConnectionTrait, EntityTrait, IntoActiveModel, PaginatorTrait, QuerySelect, Select,
    TryIntoModel,
};
use serde::{de::DeserializeOwned, Serialize};

pub(crate) fn pagination_bounds(page: u32, per_page: u32) -> (u64, u64, u64) {
    let page = u64::from(page.max(1));
    let per_page = u64::from(per_page.clamp(1, MAX_PER_PAGE));
    let offset = (page - 1).saturating_mul(per_page);
    (page, per_page, offset)
}

/// 对任意 SeaORM `Select<E>` 下推 `COUNT(*)` + `OFFSET/LIMIT` 返回 `(models, total)`。
/// `page` 最小为 1，`per_page` 钳制在 `1..=MAX_PER_PAGE`；越过总数的页直接返回空列表，避免大 OFFSET 扫描。
pub async fn paginate_select<E, C>(
    db: &C,
    select: Select<E>,
    page: u32,
    per_page: u32,
) -> StoreResult<(Vec<E::Model>, u64)>
where
    E: EntityTrait,
    E::Model: Sync,
    C: ConnectionTrait,
{
    let (_, per_page, offset) = pagination_bounds(page, per_page);
    let total = select.clone().count(db).await?;
    if offset >= total {
        return Ok((Vec::new(), total));
    }
    let models = select.offset(offset).limit(per_page).all(db).await?;
    Ok((models, total))
}

impl<E: EntityTrait> SeaOrmStore<E> {
    /// 对自定义 `Select<E>` 下推 `COUNT(*)` + `OFFSET/LIMIT` 并经闭包投影为 `RecordPage`，无需全量 `.all()` 内存分页。
    /// 不自动套用 `scope` 或 `audit`，调用方须在传入的 `select` 中自行附加租户与权限过滤。
    pub async fn paginate_query<C, P>(
        db: &C,
        select: Select<E>,
        query: &TableQuery,
        mut project: P,
    ) -> StoreResult<RecordPage>
    where
        E::Model: Sync,
        C: ConnectionTrait,
        P: FnMut(&E::Model) -> StoreResult<Record>,
    {
        let (models, total) = paginate_select(db, select, query.page(), query.per_page()).await?;
        let mut records = Vec::with_capacity(models.len());
        for model in &models {
            records.push(project(model)?);
        }
        Ok(RecordPage::new(records).with_total(total))
    }
}

impl<E: EntityTrait> SeaOrmStore<E>
where
    E::Model: DeserializeOwned + Serialize + IntoActiveModel<E::ActiveModel> + Sync,
    E::ActiveModel: TryIntoModel<E::Model>,
    EntityKey<E>: Serialize,
{
    /// 按页码与每页条数直接走服务端分页查询，等价于构造 `TableQuery` 后调用 [`Self::list`]。
    pub async fn list_page(
        &self,
        viewer: &Viewer,
        page: u32,
        per_page: u32,
    ) -> StoreResult<RecordPage> {
        let query = TableQuery::default()
            .with_per_page(per_page.clamp(1, MAX_PER_PAGE))
            .with_page(page.max(1));
        self.list(viewer, &query).await
    }
}

#[cfg(test)]
mod tests {
    use super::pagination_bounds;
    use crate::sdui::{TableQuery, MAX_PER_PAGE};

    proptest::proptest! {
        #[test]
        fn table_query_pagination_bounds_clamp_page_per_page_and_offset(
            page in proptest::num::u32::ANY,
            per_page in proptest::num::u32::ANY,
            total in 0u64..=10_000,
        ) {
            let query = TableQuery::default().with_per_page(per_page).with_page(page);
            let (norm_page, norm_per_page, offset) = pagination_bounds(query.page(), query.per_page());
            proptest::prop_assert!(norm_page >= 1);
            proptest::prop_assert!((1..=u64::from(MAX_PER_PAGE)).contains(&norm_per_page));
            proptest::prop_assert_eq!(offset, (norm_page - 1).saturating_mul(norm_per_page));
            if total == 0 {
                proptest::prop_assert!(offset >= total);
            }
            if norm_page == 1 && total > 0 {
                proptest::prop_assert!(offset < total);
            }
        }
    }
}
