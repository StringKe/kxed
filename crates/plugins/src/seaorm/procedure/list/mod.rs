mod allowlist;
mod filter_spec;
mod query;
mod rules;
#[cfg(all(test, feature = "seaorm-sqlite"))]
mod tests;
mod values;

pub use filter_spec::{FilterColumnSpec, FilterSpecKind};

use crate::seaorm::found::RouteBinding;
use crate::seaorm::paginate::keyset;
use allowlist::{allowed, rejected};
use kxed_core::{AppCtx, AppErr, Collection, Cursor, StatusCode};
use kxed_runtime::procedure::{
    Caller, ListInput, MAX_FILTER_RULES, MAX_PER_PAGE, SortDirection, admit_many,
};
use sea_orm::PaginatorTrait;
use std::str::FromStr;

/// 列表允许的排序、搜索、筛选与分组列，缺省全拒：不在清单里的列返回 422，而不是被忽略。
/// 回收站、父节点、分组与 `after` 游标缺省不允许，要显式开启；回收站与父节点还要写出对应槽的 procedure。
#[derive(Clone, Copy, Debug)]
pub struct ListSpec {
    pub(super) sort: &'static [&'static str],
    pub(super) default_sort: Option<(&'static str, SortDirection)>,
    pub(super) search: &'static [&'static str],
    pub(super) search_prefix: &'static [&'static str],
    pub(super) filter: &'static [&'static str],
    pub(super) filter_specs: &'static [FilterColumnSpec],
    pub(super) group: &'static [&'static str],
    pub(super) cursor: &'static [&'static str],
    pub(super) after_descending: bool,
    pub(super) parent: Option<(&'static str, &'static str)>,
    pub(super) trashed: Option<&'static str>,
    pub(super) max_per_page: u32,
    pub(super) allow_filter_or: bool,
    pub(super) max_filter_rules: usize,
    pub(super) strict_index: bool,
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
            default_sort: None,
            search: &[],
            search_prefix: &[],
            filter: &[],
            filter_specs: &[],
            group: &[],
            cursor: &[],
            after_descending: false,
            parent: None,
            trashed: None,
            max_per_page: MAX_PER_PAGE,
            allow_filter_or: false,
            max_filter_rules: MAX_FILTER_RULES,
            strict_index: false,
        }
    }

    pub const fn sort(self, columns: &'static [&'static str]) -> Self {
        Self {
            sort: columns,
            ..self
        }
    }

    /// 无显式 `input.sort` 时页码分页使用的默认排序；空列名保持当前设置不变。
    pub const fn default_sort(mut self, column: &'static str, direction: SortDirection) -> Self {
        if !column.is_empty() {
            self.default_sort = Some((column, direction));
        }
        self
    }

    /// 无显式 `input.sort` 时默认按指定列升序排列。
    pub const fn default_sort_asc(self, column: &'static str) -> Self {
        self.default_sort(column, SortDirection::Asc)
    }

    /// 无显式 `input.sort` 时默认按指定列降序排列（如 `created_at`）。
    pub const fn default_sort_desc(self, column: &'static str) -> Self {
        self.default_sort(column, SortDirection::Desc)
    }

    pub const fn search(self, columns: &'static [&'static str]) -> Self {
        Self {
            search: columns,
            ..self
        }
    }

    /// 全局搜索改用前缀 `LIKE 'escaped%'`，避免前导通配符使 B-Tree 索引失效。
    pub const fn search_prefix(self, columns: &'static [&'static str]) -> Self {
        Self {
            search_prefix: columns,
            ..self
        }
    }

    pub const fn filter(self, columns: &'static [&'static str]) -> Self {
        Self {
            filter: columns,
            ..self
        }
    }

    pub const fn filter_specs(self, specs: &'static [FilterColumnSpec]) -> Self {
        Self {
            filter_specs: specs,
            ..self
        }
    }

    /// 允许 `group` 的列。分组列排在 `sort` 之前升序排列，同组的行相邻；响应仍是平铺的 `Collection`。
    pub const fn group(self, columns: &'static [&'static str]) -> Self {
        Self {
            group: columns,
            ..self
        }
    }

    /// 开启 `after` 游标翻页：按这些列升序，最后一列必须唯一（通常是主键），复用 `seaorm::paginate::keyset`。
    /// `after` 是空串取第一页；游标模式不接受 `sort` 与 `group`，响应是 `PageMeta::Cursor`。
    pub const fn after(self, columns: &'static [&'static str]) -> Self {
        Self {
            cursor: columns,
            after_descending: false,
            ..self
        }
    }

    /// 开启倒序 `after` 游标翻页（如 `&["created_at", "id"]`），走纯倒序 keyset 扫描无 `IS NULL` 表达式开销。
    pub const fn after_desc(mut self, columns: &'static [&'static str]) -> Self {
        self.cursor = columns;
        self.after_descending = true;
        self
    }

    /// 树形列表按 `column` 等于 input 的 `parent` 取子行；带 `parent` 的请求先要过 `slot` 这个 procedure 的 role 与 permission。
    pub const fn parent(self, column: &'static str, slot: &'static str) -> Self {
        Self {
            parent: Some((column, slot)),
            ..self
        }
    }

    /// 允许 `trashed`：取 `#[audit]` 实体的软删除行；带 `trashed` 的请求先要过 `slot` 的 role 与 permission。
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

    pub const fn allow_filter_or(self) -> Self {
        Self {
            allow_filter_or: true,
            ..self
        }
    }

    pub const fn with_max_filter_rules(self, max: usize) -> Self {
        Self {
            max_filter_rules: max,
            ..self
        }
    }

    pub const fn strict_index(self) -> Self {
        Self {
            strict_index: true,
            ..self
        }
    }

    /// 编译期断言全索引安全：禁止旧版 `search`/`filter`、`OR` 组合、无索引列与 `Contains`。
    pub const fn assert_indexed(mut self) -> Self {
        self.strict_index = true;
        assert!(
            self.search.is_empty(),
            "assert_indexed ListSpec must use search_prefix instead of search"
        );
        assert!(
            self.filter.is_empty(),
            "assert_indexed ListSpec must use filter_specs instead of filter"
        );
        assert!(
            !self.allow_filter_or,
            "assert_indexed ListSpec forbids OR filter combination"
        );
        let mut index = 0;
        while index < self.filter_specs.len() {
            let spec = &self.filter_specs[index];
            assert!(
                spec.indexed,
                "assert_indexed ListSpec requires .indexed() on every filter column"
            );
            assert!(
                !spec.allows_contains(),
                "assert_indexed ListSpec forbids Contains filters"
            );
            index += 1;
        }
        self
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
            let query = query::scoped::<E>(self, input, spec)?;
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
                spec.after_descending,
            )
            .await?;
            return Ok(Collection::from_cursor(rows, next, per_page));
        }
        let query = query::scoped::<E>(self, input, spec)?;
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
