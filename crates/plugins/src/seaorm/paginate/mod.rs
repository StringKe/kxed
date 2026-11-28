//! `Select` 上的 JSON 列表分页：页码分页数总数，游标分页按排序列做 keyset，响应外壳是 `kxed_core::Collection`。

#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;
mod keyset;

use crate::seaorm::AsConnection;
use kxed_core::{AppErr, Collection, CursorQuery, PageQuery};
use sea_orm::sea_query::SeaRc;
use sea_orm::{
    ConnectionTrait, EntityTrait, IdenStatic, Identity, PaginatorTrait, QuerySelect, Select,
};
use std::future::Future;

/// `Entity::find()` 链的收尾：筛选、权限与租户条件照常写在前面，最后换成一页 [`Collection`]。
/// ```
/// use kxed_core::{AppErr, Collection, CursorQuery, PageQuery};
/// use kxed_plugins::seaorm::sea_orm::{self, entity::prelude::*, DatabaseConnection, QueryOrder};
/// use kxed_plugins::seaorm::PaginateJson;
///
/// #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
/// #[sea_orm(table_name = "notes")]
/// pub struct Model {
///     #[sea_orm(primary_key)]
///     pub id: i64,
///     pub title: String,
/// }
/// #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
/// pub enum Relation {}
/// impl ActiveModelBehavior for ActiveModel {}
///
/// async fn index(db: &DatabaseConnection, page: &PageQuery) -> Result<Collection<Model>, AppErr> {
///     Entity::find().order_by_asc(Column::Id).paginate_json(db, page).await
/// }
/// async fn feed(db: &DatabaseConnection, query: &CursorQuery) -> Result<Collection<Model>, AppErr> {
///     Entity::find().cursor_json_desc(db, query, [Column::Id]).await
/// }
/// ```
pub trait PaginateJson<E: EntityTrait>: Sized {
    /// 页码分页：先数总数，再取 `page.offset()` 起的 `page.per_page()` 条。查询要自带 `order_by`，否则页间顺序不稳定。
    /// 超过最后一页时不查数据，`data` 为空。
    fn paginate_json(
        self,
        db: &impl AsConnection,
        page: &PageQuery,
    ) -> impl Future<Output = Result<Collection<E::Model>, AppErr>> + Send;

    /// 游标分页，按 `by` 升序。`by` 是 1 到 8 列的数组，组合必须唯一且各列非空，通常是排序列加主键；查询自带的 `order_by` 被它替换。
    /// `after` 的列数或列值与 `by` 的字段类型不符时是 400 `invalid_page`。
    fn cursor_json(
        self,
        db: &impl AsConnection,
        query: &CursorQuery,
        by: impl SortColumns<E::Column>,
    ) -> impl Future<Output = Result<Collection<E::Model>, AppErr>> + Send;

    /// 与 [`Self::cursor_json`] 相同，按 `by` 降序，例如最新的在前。
    fn cursor_json_desc(
        self,
        db: &impl AsConnection,
        query: &CursorQuery,
        by: impl SortColumns<E::Column>,
    ) -> impl Future<Output = Result<Collection<E::Model>, AppErr>> + Send;
}

/// 游标分页的排序列：1 到 8 列的数组。没有排序列就没有翻页位置，空数组在编译期被拒绝。
#[diagnostic::on_unimplemented(
    message = "cursor pagination takes an array of 1 to 8 sort columns, got `{Self}`",
    label = "pass the sort columns as an array such as `[Column::CreatedAt, Column::Id]`"
)]
pub trait SortColumns<C>: Send {
    fn into_columns(self) -> Vec<C>;
}

macro_rules! sort_columns {
    ($($n:literal)+) => {$(
        impl<C: Send> SortColumns<C> for [C; $n] {
            fn into_columns(self) -> Vec<C> {
                self.into()
            }
        }
    )+};
}

sort_columns!(1 2 3 4 5 6 7 8);

impl<E> PaginateJson<E> for Select<E>
where
    E: EntityTrait,
    E::Model: Sync + 'static,
{
    async fn paginate_json(
        self,
        db: &impl AsConnection,
        page: &PageQuery,
    ) -> Result<Collection<E::Model>, AppErr> {
        let db = db.as_connection();
        let total = self.clone().count(db).await?;
        let rows = if page.offset() < total {
            self.offset(page.offset())
                .limit(page.per_page())
                .all(db)
                .await?
        } else {
            Vec::new()
        };
        Ok(Collection::paged(rows, total, page))
    }

    async fn cursor_json(
        self,
        db: &impl AsConnection,
        query: &CursorQuery,
        by: impl SortColumns<E::Column>,
    ) -> Result<Collection<E::Model>, AppErr> {
        let columns = by.into_columns();
        keyset_page(self, db.as_connection(), query, columns, false).await
    }

    async fn cursor_json_desc(
        self,
        db: &impl AsConnection,
        query: &CursorQuery,
        by: impl SortColumns<E::Column>,
    ) -> Result<Collection<E::Model>, AppErr> {
        let columns = by.into_columns();
        keyset_page(self, db.as_connection(), query, columns, true).await
    }
}

async fn keyset_page<E, C>(
    select: Select<E>,
    db: &C,
    query: &CursorQuery,
    columns: Vec<E::Column>,
    descending: bool,
) -> Result<Collection<E::Model>, AppErr>
where
    E: EntityTrait,
    E::Model: Sync + 'static,
    C: ConnectionTrait,
{
    let order = identity(&columns);
    let after = query
        .after()
        .map(|cursor| keyset::boundary::<E>(cursor, &columns))
        .transpose()?;
    let mut cursor = select.cursor_by(order);
    if descending {
        cursor.desc();
    }
    if let Some(after) = after {
        cursor.after(after);
    }
    // 多取一条只为判断还有没有下一页，不进响应。
    let mut rows = cursor.first(query.limit() + 1).all(db).await?;
    let limit = usize::try_from(query.limit()).unwrap_or(usize::MAX);
    let more = rows.len() > limit;
    rows.truncate(limit);
    let next = rows
        .last()
        .filter(|_| more)
        .map(|row| keyset::position::<E>(row, &columns));
    Ok(Collection::cursored(rows, next, query))
}

/// SeaORM 的 `Cursor` 要求列与边界值是同一形状：一、二、三列各有专用变体，其余用 `Many`；`SortColumns` 保证至少一列。
fn identity<C: IdenStatic>(columns: &[C]) -> Identity {
    let iden = |column: &C| SeaRc::new(*column);
    match columns {
        [one] => Identity::Unary(iden(one)),
        [one, two] => Identity::Binary(iden(one), iden(two)),
        [one, two, three] => Identity::Ternary(iden(one), iden(two), iden(three)),
        many => Identity::Many(many.iter().map(iden).collect()),
    }
}
