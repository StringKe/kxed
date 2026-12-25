//! 服务端分页便捷助手：对任意 `Select<E>` 直接下推 `COUNT(*)` 与 `LIMIT/OFFSET`，避免业务 `.all()` 全量拉回内存切片。

use super::{EntityKey, SeaOrmStore, StoreResult};
use crate::sdui::{MAX_PER_PAGE, Record, RecordPage, TableQuery, Viewer};
use sea_orm::{
    ConnectionTrait, EntityTrait, IntoActiveModel, PaginatorTrait, QuerySelect, Select,
    TryIntoModel,
    sea_query::{Expr, SelectStatement},
};
use serde::{Serialize, de::DeserializeOwned};

/// 对无 `DISTINCT` / `GROUP BY` / `LIMIT` 的查询直接构造扁平 `SELECT COUNT(*)`，避免子查询全列投影阻碍覆盖索引。
pub(super) async fn count_rows<C: ConnectionTrait>(
    db: &C,
    mut query: SelectStatement,
) -> StoreResult<u64> {
    query
        .clear_selects()
        .clear_order_by()
        .reset_limit()
        .reset_offset()
        .expr(Expr::cust("COUNT(*) AS num_items"));
    let Some(row) = db.query_one(&query).await? else {
        return Ok(0);
    };
    Ok(row.try_get::<i64>("", "num_items")? as u64)
}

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
    /// 对自定义 `Select<E>` 下推分页并经闭包投影为 `RecordPage`，无需全量 `.all()` 内存分页；
    /// `PaginationMode::Simple` 跳过 `COUNT(*)` 改用 `LIMIT + 1` 判定 `has_more`。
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
        let (models, total, has_more) = if query.is_simple_pagination() {
            let (_, per_page, offset) = pagination_bounds(query.page(), query.per_page());
            let mut models = select.offset(offset).limit(per_page + 1).all(db).await?;
            let more = models.len() as u64 > per_page;
            models.truncate(per_page as usize);
            (models, None, Some(more))
        } else {
            let (models, total) =
                paginate_select(db, select, query.page(), query.per_page()).await?;
            (models, Some(total), None)
        };
        let mut records = Vec::with_capacity(models.len());
        for model in &models {
            records.push(project(model)?);
        }
        let mut page = RecordPage::new(records);
        if let Some(total) = total {
            page = page.with_total(total);
        }
        if let Some(more) = has_more {
            page = page.with_more(more);
        }
        Ok(page)
    }

    /// 异步批量投影版本的 [`Self::paginate_query`]：分页拉出当前页模型后一次性回调（空页跳过），便于批量 `IN` 查询富化外键并自动保留 `total`/`has_more`。
    pub async fn paginate_query_async<C, F, Fut>(
        db: &C,
        select: Select<E>,
        query: &TableQuery,
        project_page: F,
    ) -> StoreResult<RecordPage>
    where
        E::Model: Sync,
        C: ConnectionTrait,
        F: FnOnce(Vec<E::Model>) -> Fut,
        Fut: std::future::Future<Output = StoreResult<Vec<Record>>>,
    {
        let (models, total, has_more) = if query.is_simple_pagination() {
            let (_, per_page, offset) = pagination_bounds(query.page(), query.per_page());
            let mut models = select.offset(offset).limit(per_page + 1).all(db).await?;
            let more = models.len() as u64 > per_page;
            models.truncate(per_page as usize);
            (models, None, Some(more))
        } else {
            let (models, total) =
                paginate_select(db, select, query.page(), query.per_page()).await?;
            (models, Some(total), None)
        };
        let records = if models.is_empty() {
            Vec::new()
        } else {
            project_page(models).await?
        };
        let mut page = RecordPage::new(records);
        if let Some(total) = total {
            page = page.with_total(total);
        }
        if let Some(more) = has_more {
            page = page.with_more(more);
        }
        Ok(page)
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
    use crate::sdui::{MAX_PER_PAGE, TableQuery};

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
