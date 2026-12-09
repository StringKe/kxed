use crate::seaorm::found::RouteBinding;
use crate::seaorm::paginate::keyset;
use kxed_core::{AppCtx, AppErr, Collection, Cursor, FieldViolation, StatusCode};
use kxed_runtime::procedure::{
    admit_many, Caller, FilterValue, ListInput, SortDirection, MAX_PER_PAGE,
};
use sea_orm::sea_query::{Expr, ExprTrait, LikeExpr};
use sea_orm::{
    ColumnTrait, Condition, EntityTrait, Order, PaginatorTrait, QueryFilter, QueryOrder, Select,
};
use std::str::FromStr;

/// 列表允许的排序、搜索、筛选与分组列，缺省全拒：不在清单里的列返回 422，而不是被忽略。
/// 回收站、父节点、分组与 `after` 游标缺省不允许，要显式开启；回收站与父节点还要写出对应槽的 procedure，带这两个开关的请求先过那个槽的 role 与 permission，列表槽自己的要求不能替代它。每页条数不超过 `max_per_page`。
#[derive(Clone, Copy, Debug)]
pub struct ListSpec {
    sort: &'static [&'static str],
    search: &'static [&'static str],
    filter: &'static [&'static str],
    group: &'static [&'static str],
    cursor: &'static [&'static str],
    parent: Option<(&'static str, &'static str)>,
    trashed: Option<&'static str>,
    max_per_page: u32,
}

impl Default for ListSpec {
    fn default() -> Self {
        Self::new()
    }
}

impl ListSpec {
    pub const fn new() -> Self {
        Self {
            sort: &[],
            search: &[],
            filter: &[],
            group: &[],
            cursor: &[],
            parent: None,
            trashed: None,
            max_per_page: MAX_PER_PAGE,
        }
    }

    pub const fn sort(self, columns: &'static [&'static str]) -> Self {
        Self {
            sort: columns,
            ..self
        }
    }

    pub const fn search(self, columns: &'static [&'static str]) -> Self {
        Self {
            search: columns,
            ..self
        }
    }

    pub const fn filter(self, columns: &'static [&'static str]) -> Self {
        Self {
            filter: columns,
            ..self
        }
    }

    /// 允许 `group` 的列。分组列排在 `sort` 之前升序排列，同组的行相邻；响应仍是平铺的 `Collection`，分组的呈现归页面。
    pub const fn group(self, columns: &'static [&'static str]) -> Self {
        Self {
            group: columns,
            ..self
        }
    }

    /// 开启 `after` 游标翻页：按这些列升序，最后一列必须唯一（通常是主键），复用 `seaorm::paginate::keyset`（支持整数、浮点、布尔、文本、UUID 与时间列）。
    /// `after` 是空串取第一页；游标模式不接受 `sort` 与 `group`，响应是 `PageMeta::Cursor`。
    pub const fn after(self, columns: &'static [&'static str]) -> Self {
        Self {
            cursor: columns,
            ..self
        }
    }

    /// 树形列表按 `column` 等于 input 的 `parent` 取子行；带 `parent` 的请求先要过 `slot` 这个 procedure 的 role 与 permission，写取子行槽的 procedure 名字。
    pub const fn parent(self, column: &'static str, slot: &'static str) -> Self {
        Self {
            parent: Some((column, slot)),
            ..self
        }
    }

    /// 允许 `trashed`：取 `#[audit]` 实体的软删除行；带 `trashed` 的请求先要过 `slot` 的 role 与 permission，写 Fly 回收站的恢复槽（`restore`）的 procedure 名字。
    pub const fn with_trashed(self, slot: &'static str) -> Self {
        Self {
            trashed: Some(slot),
            ..self
        }
    }

    pub const fn max_per_page(self, max: u32) -> Self {
        Self {
            max_per_page: max,
            ..self
        }
    }

    pub fn sortable(&self) -> &'static [&'static str] {
        self.sort
    }
}

/// `ctx.list::<E>(&input, &SPEC)`：按实体的 `#[tenant]` 与 `#[audit]` 收窄后分页，返回 `Collection<E::Model>`。
pub trait AppCtxList {
    fn list<E>(
        &self,
        input: &ListInput,
        spec: &ListSpec,
    ) -> impl std::future::Future<Output = Result<Collection<E::Model>, AppErr>> + Send
    where
        E: RouteBinding,
        E::Model: Send + Sync,
        E::Column: FromStr;
}

impl AppCtxList for AppCtx {
    async fn list<E>(
        &self,
        input: &ListInput,
        spec: &ListSpec,
    ) -> Result<Collection<E::Model>, AppErr>
    where
        E: RouteBinding,
        E::Model: Send + Sync,
        E::Column: FromStr,
    {
        gated(self, input, spec).await?;
        let per_page = input.per_page_within(spec.max_per_page);
        let db = E::binding_connection(self)?;
        if let Some(after) = input.after.as_deref() {
            let query = scoped::<E>(self, input, spec)?;
            let columns: Vec<E::Column> = spec
                .cursor
                .iter()
                .map(|column| allowed::<E>(spec.cursor, column, "after"))
                .collect::<Result<_, _>>()?;
            let boundary = if after.is_empty() {
                None
            } else {
                let cursor = Cursor::parse(after)?;
                Some(keyset::boundary_or::<E>(&cursor, &columns, || {
                    rejected("after", "cursor does not match the list columns")
                })?)
            };
            let (rows, next) = keyset::fetch_page::<E, _>(
                query,
                &*db,
                &columns,
                boundary,
                u64::from(per_page),
                false,
            )
            .await?;
            return Ok(Collection::from_cursor(rows, next, per_page));
        }
        let query = scoped::<E>(self, input, spec)?;
        let pages = query.paginate(&*db, u64::from(per_page));
        let total = pages.num_items().await?;
        let page = input.page_number();
        let data = pages.fetch_page(u64::from(page) - 1).await?;
        Ok(Collection::from_list(data, total, page, per_page))
    }
}

/// `trashed` 与 `parent` 各自要过声明里那个槽 procedure 的 role 与 permission（不看记录绑定），其余开关缺省拒绝。
async fn gated(ctx: &AppCtx, input: &ListInput, spec: &ListSpec) -> Result<(), AppErr> {
    if input.trashed {
        let slot = spec
            .trashed
            .ok_or_else(|| rejected("trashed", "this list does not open the trash"))?;
        slot_admits(ctx, slot).await?;
    }
    if input.parent.is_some() {
        let (_, slot) = spec
            .parent
            .ok_or_else(|| rejected("parent", "this list has no parent column"))?;
        slot_admits(ctx, slot).await?;
    }
    Ok(())
}

async fn slot_admits(ctx: &AppCtx, slot: &'static str) -> Result<(), AppErr> {
    match admit_many(ctx, Caller::in_process(), slot, Vec::new()).await {
        Ok(admitted) if admitted.first() == Some(&true) => Ok(()),
        Ok(_) => Err(AppErr::forbidden()),
        Err(error) if error.status() == StatusCode::NOT_FOUND => Err(AppErr::internal(format!(
            "ListSpec names procedure {slot}, which is not registered"
        ))),
        Err(error) => Err(error),
    }
}

fn scoped<E>(ctx: &AppCtx, input: &ListInput, spec: &ListSpec) -> Result<Select<E>, AppErr>
where
    E: RouteBinding,
    E::Column: FromStr,
{
    if input.after.is_some() {
        refuse(
            spec.cursor.is_empty(),
            "after",
            "cursor pagination is not open on this list; use page",
        )?;
        refuse(
            !input.sort.is_empty() || input.group.is_some(),
            "after",
            "cursor pagination orders by its own columns; drop sort and group",
        )?;
    }
    let mut query = if input.trashed {
        E::list_query_with_trashed(ctx)?
    } else {
        E::list_query(ctx)?
    };
    if let Some(parent) = &input.parent {
        let (column, _) = spec
            .parent
            .ok_or_else(|| rejected("parent", "this list has no parent column"))?;
        query = query.filter(column_of::<E>(column, "parent")?.eq(parent.as_str()));
    }
    if let Some(search) = input.search.as_deref().filter(|text| !text.is_empty()) {
        refuse(
            spec.search.is_empty(),
            "search",
            "this list has no searchable column",
        )?;
        let mut any = Condition::any();
        for column in spec.search {
            any = any.add(like(column_of::<E>(column, "search")?, search));
        }
        query = query.filter(any);
    }
    for (column, text) in &input.col_search {
        let column = allowed::<E>(spec.search, column, "col_search")?;
        query = query.filter(like(column, text));
    }
    for (column, value) in &input.filters {
        let column = allowed::<E>(spec.filter, column, "filters")?;
        query = query.filter(match value {
            FilterValue::Bool(flag) => column.eq(*flag),
            FilterValue::Number(number) => column.eq(*number),
            FilterValue::Text(text) => column.eq(text.as_str()),
            FilterValue::Many(values) => column.is_in(values.iter().map(String::as_str)),
        });
    }
    if let Some(group) = &input.group {
        query = query.order_by_asc(allowed::<E>(spec.group, group, "group")?);
    }
    for key in &input.sort {
        let column = allowed::<E>(spec.sort, &key.column, "sort")?;
        let order = match key.direction {
            SortDirection::Asc => Order::Asc,
            SortDirection::Desc => Order::Desc,
        };
        query = query.order_by(column, order);
    }
    Ok(query)
}

fn like<C: ColumnTrait>(column: C, text: &str) -> sea_orm::sea_query::SimpleExpr {
    let escaped = text
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    Expr::col(column).like(LikeExpr::new(format!("%{escaped}%")).escape('\\'))
}

fn allowed<E: EntityTrait>(listed: &[&str], column: &str, field: &str) -> Result<E::Column, AppErr>
where
    E::Column: FromStr,
{
    if !listed.contains(&column) {
        return Err(rejected(
            field,
            &format!("`{column}` is not listed for {field}"),
        ));
    }
    column_of::<E>(column, field)
}

fn column_of<E: EntityTrait>(column: &str, field: &str) -> Result<E::Column, AppErr>
where
    E::Column: FromStr,
{
    E::Column::from_str(column).map_err(|_| {
        AppErr::wiring(format!(
            "ListSpec names `{column}` for {field}, which is not a column of the entity"
        ))
    })
}

fn refuse(condition: bool, field: &str, message: &str) -> Result<(), AppErr> {
    if condition {
        Err(rejected(field, message))
    } else {
        Ok(())
    }
}

fn rejected(field: &str, message: &str) -> AppErr {
    AppErr::new(StatusCode::UNPROCESSABLE_ENTITY, message.to_owned())
        .with_code(kxed_core::VALIDATION_FAILED)
        .with_violation(FieldViolation::new(
            field,
            "not_allowed",
            message.to_owned(),
        ))
}
