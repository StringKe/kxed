pub mod account;
mod audit;
mod bulk;
mod columns;
mod crud;
mod cursor;
mod error;
mod filter_funnel;
pub mod filter_helpers;
mod filter_pushdown;
mod filter_stage;
mod filter_values;
mod foreign_keys;
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub mod fuzz_entry;
mod has_many;
mod key;
mod lock;
mod many_to_many;
mod paginate;
mod query;
mod scope;
#[cfg(test)]
mod tests;
mod trash;

pub use account::{AccountTables, AccountTablesError};
pub use bulk::BulkWrite;
pub use columns::{ColumnRule, SearchMatchMode};
pub use error::{StoreError, StoreResult};
pub use filter_funnel::{FunnelCtx, FunnelOutcome, NarrowIds, QueryFunnel};
pub use filter_helpers::{
    DEFAULT_IN_CHUNK_SIZE, contains_if_some, date_range_unix_secs, date_range_utc, eq_if_some,
    exists_subquery, in_subquery, in_values_chunked, not_exists_subquery, number_range,
    prefix_if_some, require_at_most_one_group,
};
pub use filter_stage::FilterStage;
pub use filter_values::{escape_like, like_contains_pattern, like_prefix_pattern};
pub use has_many::HasMany;
pub use key::{RecordKey, record_key};
pub use many_to_many::ManyToMany;
pub use paginate::paginate_select;
pub use scope::DataScope;
pub use sea_orm;

use crate::fly::ResourceError;
use crate::sdui::{
    ComponentFuture, FilterKeySet, Record, SharedRecordSource, SortDirection, TableQuery, Viewer,
    record_loader,
};
use audit::Audit;
use sea_orm::{
    ColumnTrait, Condition, DatabaseConnection, DatabaseTransaction, DbErr, EntityTrait,
    PrimaryKeyToColumn, PrimaryKeyTrait, TransactionTrait,
};
use serde::Serialize;
use serde_json::Value;
use std::{collections::BTreeMap, future::Future, sync::Arc};
use tokio::sync::OnceCell;

pub type EntityKey<E> = <<E as EntityTrait>::PrimaryKey as PrimaryKeyTrait>::ValueType;
type ScopeFuture<E> = ComponentFuture<'static, Result<DataScope<E>, ResourceError>>;
type ScopeResolver<E> = Arc<dyn Fn(Viewer) -> ScopeFuture<E> + Send + Sync>;
type Projection<E> = Arc<dyn Fn(&<E as EntityTrait>::Model) -> Value + Send + Sync>;
type CustomFilter = Arc<dyn Fn(&Viewer, &Value) -> StoreResult<Option<Condition>> + Send + Sync>;
type PageEnricher<E> = Arc<
    dyn Fn(
            DatabaseConnection,
            Viewer,
            Vec<<E as EntityTrait>::Model>,
            Vec<Record>,
        ) -> ComponentFuture<'static, StoreResult<Vec<Record>>>
        + Send
        + Sync,
>;

#[derive(Clone)]
pub struct SeaOrmStore<E: EntityTrait> {
    db: DatabaseConnection,
    columns: BTreeMap<String, ColumnRule<E::Column>>,
    custom_filters: BTreeMap<String, CustomFilter>,
    filter_stages: Vec<FilterStage>,
    page_enricher: Option<PageEnricher<E>>,
    version: Option<E::Column>,
    scope: ScopeResolver<E>,
    project: Projection<E>,
    key_field: String,
    default_sort: Option<(E::Column, SortDirection)>,
    audit: Audit<E>,
    deleted_filter: Option<String>,
    tidb: Arc<OnceCell<bool>>,
    strict_indexed_filters: bool,
}

impl<E: EntityTrait> SeaOrmStore<E> {
    pub fn new<F, Fut, P>(
        db: DatabaseConnection,
        columns: impl IntoIterator<Item = ColumnRule<E::Column>>,
        scope: F,
        project: P,
    ) -> Result<Self, ResourceError>
    where
        F: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<DataScope<E>, ResourceError>> + Send + 'static,
        P: Fn(&E::Model) -> Value + Send + Sync + 'static,
    {
        let mut rules = BTreeMap::new();
        let mut version = None;
        for rule in columns {
            if rule.update && E::PrimaryKey::from_column(rule.column).is_some() {
                return Err(ResourceError::failed(
                    "Primary key columns cannot be updated",
                ));
            }
            if rule.version
                && (rule.create || rule.update || version.replace(rule.column).is_some())
            {
                return Err(ResourceError::failed(
                    "A store takes one lock version column and it cannot be writable",
                ));
            }
            if rules
                .insert(rule.column.json_key().to_string(), rule)
                .is_some()
            {
                return Err(ResourceError::failed("Duplicate column rule"));
            }
        }
        Ok(Self {
            db,
            version,
            columns: rules,
            custom_filters: BTreeMap::new(),
            filter_stages: Vec::new(),
            page_enricher: None,
            scope: Arc::new(move |viewer| Box::pin(scope(viewer))),
            project: Arc::new(project),
            key_field: "id".to_string(),
            default_sort: None,
            audit: Audit::detect(),
            deleted_filter: None,
            tidb: Arc::new(OnceCell::new()),
            strict_indexed_filters: false,
        })
    }

    /// 关联 store 与所属 store 共用连接，也共用一次后端检测。
    fn related<R, F, Fut, P>(
        &self,
        columns: impl IntoIterator<Item = ColumnRule<R::Column>>,
        scope: F,
        project: P,
    ) -> Result<SeaOrmStore<R>, ResourceError>
    where
        R: EntityTrait,
        F: Fn(Viewer) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<DataScope<R>, ResourceError>> + Send + 'static,
        P: Fn(&R::Model) -> Value + Send + Sync + 'static,
    {
        let mut related = SeaOrmStore::new(self.db.clone(), columns, scope, project)?;
        related.tidb = self.tidb.clone();
        Ok(related)
    }

    pub fn with_key_field(mut self, field: impl Into<String>) -> Self {
        self.key_field = field.into();
        self
    }

    /// 配置查询未指定排序时的默认排序列与方向；同时作用于页码、Simple 与游标分页并驱动主键 tie-breaker 同向。
    pub fn with_default_sort(mut self, column: E::Column, direction: SortDirection) -> Self {
        self.default_sort = Some((column, direction));
        self
    }

    pub fn with_default_sort_asc(self, column: E::Column) -> Self {
        self.with_default_sort(column, SortDirection::Ascending)
    }

    pub fn with_default_sort_desc(self, column: E::Column) -> Self {
        self.with_default_sort(column, SortDirection::Descending)
    }

    /// 挂载可跨列表复用的业务域筛选漏斗单元：同步条件与异步收窄按注册顺序执行，外层始终与 `DataScope` 取 `AND`。
    pub fn with_filter_stage(mut self, stage: FilterStage) -> Self {
        self.filter_stages.push(stage);
        self
    }

    /// 注册跨多个业务筛选键的联合 SQL 条件映射（支持 `FilterKeySet` 自动展开区间键）；
    /// `keys` 声明由本回调接管的筛选键集合，其余未声明键仍按白名单 fail-closed 拒绝；返回 `Ok(None)` 时不附加条件。
    pub fn with_query_filter<F>(self, keys: impl FilterKeySet, builder: F) -> Self
    where
        F: Fn(&Viewer, &TableQuery) -> StoreResult<Option<Condition>> + Send + Sync + 'static,
    {
        self.with_filter_stage(FilterStage::keys(keys).with_sync(builder))
    }

    /// 注册异步多表漏斗查询阶段（支持 `FilterKeySet` 自动展开区间键）：
    /// 返回 `FunnelOutcome::Empty` 时立即短路返回空页，不执行后续阶段与主表 `COUNT(*)`；外层仍与权限 `DataScope` 取 `AND`。
    pub fn with_async_query_filter<F, Fut>(self, keys: impl FilterKeySet, builder: F) -> Self
    where
        F: Fn(DatabaseConnection, Viewer, TableQuery) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = StoreResult<FunnelOutcome>> + Send + 'static,
    {
        self.with_filter_stage(
            FilterStage::keys(keys)
                .with_async(move |ctx, viewer, query| builder(ctx.db().clone(), viewer, query)),
        )
    }

    /// 注册复合或虚拟筛选键的自定义 SQL 条件映射（如多列计算态、`JSON_CONTAINS`），优先于单列规则执行；返回 `Ok(None)` 时忽略本次筛选。
    pub fn with_custom_filter<F>(mut self, key: impl Into<String>, builder: F) -> Self
    where
        F: Fn(&Value) -> StoreResult<Option<Condition>> + Send + Sync + 'static,
    {
        self.custom_filters
            .insert(key.into(), Arc::new(move |_, value| builder(value)));
        self
    }

    /// 同 [`Self::with_custom_filter`]，额外传入当前 `Viewer` 以按登录者上下文编译筛选条件。
    pub fn with_custom_filter_for<F>(mut self, key: impl Into<String>, builder: F) -> Self
    where
        F: Fn(&Viewer, &Value) -> StoreResult<Option<Condition>> + Send + Sync + 'static,
    {
        self.custom_filters.insert(key.into(), Arc::new(builder));
        self
    }

    /// 注册分页后批量关联富化钩子：仅在当前页非空时运行一次，传入连接、viewer、本页模型与已投影记录，便于批量回填外键名称并保留分页元数据。
    pub fn with_page_enricher<F, Fut>(mut self, enricher: F) -> Self
    where
        F: Fn(DatabaseConnection, Viewer, Vec<E::Model>, Vec<Record>) -> Fut
            + Send
            + Sync
            + 'static,
        Fut: Future<Output = StoreResult<Vec<Record>>> + Send + 'static,
    {
        self.page_enricher = Some(Arc::new(move |db, viewer, models, records| {
            Box::pin(enricher(db, viewer, models, records))
        }));
        self
    }

    /// 大表声明期门禁：要求所有可筛选/可搜索列均已标记 `.indexed()`，且禁止 `Contains` 前导通配。
    pub fn with_strict_indexed_filters(mut self) -> Result<Self, ResourceError> {
        for (name, rule) in &self.columns {
            if (rule.filter || rule.search) && !rule.indexed {
                return Err(ResourceError::failed(format!(
                    "Column `{name}` enables filter or search without .indexed()"
                )));
            }
            if rule.filter && rule.filter_caps.allows_contains() {
                return Err(ResourceError::failed(format!(
                    "Column `{name}` enables Contains filter under strict indexed filters"
                )));
            }
            if rule.search && rule.search_match == SearchMatchMode::Contains {
                return Err(ResourceError::failed(format!(
                    "Column `{name}` enables leading-wildcard search under strict indexed filters"
                )));
            }
        }
        self.strict_indexed_filters = true;
        Ok(self)
    }

    /// sqlx 在 BEGIN 回复前被取消时不计事务深度，连接带着服务器端事务回池：MySQL 之后的读停在先前快照，写不提交。
    /// 独立任务让 BEGIN 总能完成，调用方已离开时事务随任务结束排队回滚。
    async fn begin(&self) -> Result<DatabaseTransaction, DbErr> {
        let db = self.db.clone();
        match tokio::spawn(async move { db.begin().await }).await {
            Ok(begun) => begun,
            Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
            Err(error) => Err(DbErr::Custom(error.to_string())),
        }
    }

    pub fn records(&self, viewer: &Viewer) -> SharedRecordSource
    where
        E::Model: serde::de::DeserializeOwned
            + Serialize
            + sea_orm::IntoActiveModel<E::ActiveModel>
            + Sync,
        E::ActiveModel: sea_orm::TryIntoModel<E::Model>,
        EntityKey<E>: Serialize,
    {
        let store = self.clone();
        let viewer = viewer.clone();
        record_loader(move |query: TableQuery| {
            let store = store.clone();
            let viewer = viewer.clone();
            async move {
                store
                    .list(&viewer, &query)
                    .await
                    .map_err(|error| ResourceError::from(error).into())
            }
        })
    }
}
