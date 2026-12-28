//! 强类型 SeaORM 预聚合契约：`RollupKey`、`RollupSlice`、`RollupMeasures`、`RollupSpec`、`RollupSource` 与 `RollupSourceSpec`。

use crate::rollups::clock::{UtcDay, sub_duration};
use crate::rollups::error::RollupError;
use crate::rollups::snapshot::SnapshotCtx;
use async_trait::async_trait;
use kxed_utils::algo::chunk_by_count;
use sea_orm::prelude::{DateTimeUtc, Expr};
use sea_orm::{
    ColumnTrait, Condition, DbErr, EntityName, EntityTrait, IdenStatic, QueryFilter, QueryResult,
    Value,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
use std::hash::Hash;
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Duration;

/// 单个片批次默认最多拼入 200 个片条件，避免过长 OR/IN 语句。
pub const DEFAULT_SLICE_CHUNK_SIZE: usize = 200;
/// 按天重算单次调用 `recompute` 默认片批大小。
pub const DEFAULT_SLICES_PER_CALL: usize = 500;

/// 汇总表唯一键契约，由 `#[derive(RollupKey)]` 编译期绑定 SeaORM `EntityTrait` 与 `Entity::Column`。
pub trait RollupKey: Clone + Ord + Send + Sync + 'static {
    type Entity: EntityTrait;

    const COLUMNS: &'static [<Self::Entity as EntityTrait>::Column];

    fn table_name() -> &'static str {
        Self::Entity::default().table_name()
    }

    fn to_column_values(&self) -> Vec<(<Self::Entity as EntityTrait>::Column, Value)>;

    fn from_query_result(row: &QueryResult) -> Result<Self, DbErr>;

    fn estimated_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
    }
}

/// 汇总表切片契约，由 `#[derive(RollupSlice)]` 自动生成类型安全 SeaQuery `Condition` 与日期列提取。
pub trait RollupSlice:
    Clone + Eq + Hash + Serialize + DeserializeOwned + Send + Sync + 'static
{
    type Entity: EntityTrait;

    const COLUMNS: &'static [<Self::Entity as EntityTrait>::Column];
    const DAY_COLUMN: Option<<Self::Entity as EntityTrait>::Column> = None;

    fn to_condition(&self) -> Condition;

    /// 将多片按 `chunks(200)` 自动分批，每批生成独立 `Condition::any()` 供查询复用。
    fn batch_conditions(slices: &[Self]) -> Vec<Condition> {
        chunk_by_count(slices, DEFAULT_SLICE_CHUNK_SIZE)
            .into_iter()
            .map(Self::condition_for_batch)
            .collect()
    }

    /// 将单个批次内的全部片合并为一条 `Condition`；空批次返回永假条件。
    fn condition_for_batch(slices: &[Self]) -> Condition {
        if slices.is_empty() {
            return Condition::all().add(Expr::val(false));
        }
        let mut any = Condition::any();
        for slice in slices {
            any = any.add(slice.to_condition());
        }
        any
    }

    fn day(&self) -> Option<UtcDay> {
        None
    }
}

/// 汇总表指标列契约，由 `#[derive(RollupMeasures)]` 生成默认零值、差异比对与列值映射。
pub trait RollupMeasures: Clone + PartialEq + Send + Sync + 'static {
    type Entity: EntityTrait;

    const COLUMNS: &'static [<Self::Entity as EntityTrait>::Column];

    fn zero() -> Self;

    fn to_column_values(&self) -> Vec<(<Self::Entity as EntityTrait>::Column, Value)>;

    fn from_query_result(row: &QueryResult) -> Result<Self, DbErr>;

    fn estimated_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
    }
}

/// 汇总行对 `(Key, Measures)` 的轻量载体。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RollupRow<K, M> {
    pub key: K,
    pub measures: M,
}

impl<K, M> RollupRow<K, M> {
    pub fn new(key: K, measures: M) -> Self {
        Self { key, measures }
    }
}

/// 写入护栏监视的单张来源表规则。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WatchedTableRule {
    pub rollup: String,
    pub table: String,
    /// 来源表的游标列；`None` 表示只靠打标的来源，任何影响汇总的写入都要同事务打标。
    pub cursor_column: Option<String>,
    pub watched_columns: Vec<String>,
}

/// 汇总表来源变更扫描契约。
#[async_trait]
pub trait RollupSource<S: RollupSlice>: Send + Sync {
    fn table_name(&self) -> &str;

    /// 游标列名（如 `updated_at` / `created_at`）；只靠打标的来源返回 `None`，引擎不扫这张表。
    fn cursor_column_name(&self) -> Option<&str>;

    /// 需要写入护栏监督落桶变更的列名集合。
    fn watched_column_names(&self) -> Vec<String>;

    /// 在快照事务中按窗口 `[from_exclusive_or_inclusive, to)` 扫描变动行并映射为切片。
    async fn scan_slices(
        &self,
        snapshot: &SnapshotCtx<'_>,
        window_start: DateTimeUtc,
        window_end: DateTimeUtc,
    ) -> Result<Vec<S>, RollupError>;
}

type RowMapper<M, S> = Arc<dyn Fn(&M) -> Vec<S> + Send + Sync>;

/// 强类型 SeaORM 来源表声明：绑定来源 `EntityTrait`、游标列、可选索引提示、回看窗口、延迟成熟时长与行到切片映射。
pub struct RollupSourceSpec<SrcEntity, S>
where
    SrcEntity: EntityTrait,
    S: RollupSlice,
{
    cursor_column: Option<SrcEntity::Column>,
    index_hint: Option<String>,
    lookback: Duration,
    delayed_by: Duration,
    watched_columns: Vec<SrcEntity::Column>,
    map_row: RowMapper<SrcEntity::Model, S>,
    _marker: PhantomData<SrcEntity>,
}

impl<SrcEntity, S> RollupSourceSpec<SrcEntity, S>
where
    SrcEntity: EntityTrait,
    SrcEntity::Model: Send + Sync,
    S: RollupSlice,
{
    /// 声明单张来源表，默认回看窗口为 2 分钟（同步写场景）。
    pub fn new(
        cursor_column: SrcEntity::Column,
        map_row: impl Fn(&SrcEntity::Model) -> Vec<S> + Send + Sync + 'static,
    ) -> Self {
        Self {
            cursor_column: Some(cursor_column),
            index_hint: None,
            lookback: Duration::from_secs(120),
            delayed_by: Duration::ZERO,
            watched_columns: Vec::new(),
            map_row: Arc::new(map_row),
            _marker: PhantomData,
        }
    }

    /// 绑定单行到单个切片的便捷构造器。
    pub fn one(
        cursor_column: SrcEntity::Column,
        map_row: impl Fn(&SrcEntity::Model) -> Option<S> + Send + Sync + 'static,
    ) -> Self {
        Self::new(cursor_column, move |model| {
            map_row(model).into_iter().collect()
        })
    }

    /// 声明只靠打标的来源表：不扫游标，每个刻度只重算写路径用 `ctx.rollup_mark` 同事务登记的切片；近 `rescan_days` 天内漏打标的切片由夜间重扫补算。
    /// 写入护栏对这张表的 UPDATE 与硬删除都要求同事务打标，`with_watched_columns` 可收窄为只监视落桶与指标列。
    pub fn marked_only() -> Self {
        Self {
            cursor_column: None,
            index_hint: None,
            lookback: Duration::ZERO,
            delayed_by: Duration::ZERO,
            watched_columns: Vec::new(),
            map_row: Arc::new(|_| Vec::new()),
            _marker: PhantomData,
        }
    }

    value_builders! {
        /// 设置 MySQL/TiDB 游标扫描可选索引提示（如 `idx_updated_at`）。
        #[must_use]
        with_index_hint(index: impl Into<String>) => index_hint = Some(index.into());
        /// 设置游标回看窗口（同步写推荐 2m，异步队列写推荐 10m）。
        #[must_use]
        with_lookback(lookback: Duration) => lookback = lookback;
        /// 设置延迟成熟时长（例如事件发生后满 7 天才成熟，期间无新写入）。
        #[must_use]
        with_delayed_by(delayed_by: Duration) => delayed_by = delayed_by;
    }

    /// 登记修改后会影响分片归属的落桶列，供 `WriteGuard` 检查同事务打标。
    #[must_use]
    pub fn with_watched_columns(mut self, columns: &[SrcEntity::Column]) -> Self {
        self.watched_columns.extend_from_slice(columns);
        self
    }

    pub fn index_hint(&self) -> Option<&str> {
        self.index_hint.as_deref()
    }

    pub fn lookback(&self) -> Duration {
        self.lookback
    }

    pub fn delayed_by(&self) -> Duration {
        self.delayed_by
    }
}

#[async_trait]
impl<SrcEntity, S> RollupSource<S> for RollupSourceSpec<SrcEntity, S>
where
    SrcEntity: EntityTrait + 'static,
    SrcEntity::Model: Send + Sync,
    S: RollupSlice,
{
    fn table_name(&self) -> &str {
        SrcEntity::default().table_name()
    }

    fn cursor_column_name(&self) -> Option<&str> {
        self.cursor_column.as_ref().map(IdenStatic::as_str)
    }

    fn watched_column_names(&self) -> Vec<String> {
        self.watched_columns
            .iter()
            .map(|col| col.as_str().to_owned())
            .collect()
    }

    async fn scan_slices(
        &self,
        snapshot: &SnapshotCtx<'_>,
        window_start: DateTimeUtc,
        window_end: DateTimeUtc,
    ) -> Result<Vec<S>, RollupError> {
        let Some(cursor_column) = self.cursor_column else {
            return Ok(Vec::new());
        };
        let lower = sub_duration(sub_duration(window_start, self.lookback), self.delayed_by);
        let upper = sub_duration(window_end, self.delayed_by);
        let rows = SrcEntity::find()
            .filter(cursor_column.gte(lower))
            .filter(cursor_column.lt(upper))
            .all(snapshot.txn())
            .await
            .map_err(|error| RollupError::database("rollup source scan", &error))?;
        let mut slices = Vec::new();
        for model in &rows {
            slices.extend((self.map_row)(model));
        }
        Ok(slices)
    }
}

/// 声明一张增量预聚合汇总表的强类型规范。
#[async_trait]
pub trait RollupSpec: Send + Sync + 'static {
    type Key: RollupKey;
    type Slice: RollupSlice<Entity = <Self::Key as RollupKey>::Entity>;
    type Measures: RollupMeasures<Entity = <Self::Key as RollupKey>::Entity>;

    /// 账本与命令中使用的汇总表唯一名称，默认取 SeaORM 实体表名。
    const NAME: &'static str;
    /// 口径版本号；口径变更时在同一提交递增，引擎自动触发按天全量回填并拒绝旧进程写入。
    const VERSION: i32 = 1;
    /// 按天重算每次交给 `recompute` 的最大片数（默认 500）。
    const SLICES_PER_CALL: usize = DEFAULT_SLICES_PER_CALL;

    /// 声明该汇总表依赖的全部来源表。
    fn sources(&self) -> Vec<Box<dyn RollupSource<Self::Slice>>>;

    /// 在引擎开启的一致快照中重算 `slices` 覆盖的全部汇总格；只读无副作用。
    async fn recompute(
        &self,
        snapshot: &SnapshotCtx<'_>,
        slices: &[Self::Slice],
    ) -> Result<BTreeMap<Self::Key, Self::Measures>, RollupError>;

    /// 返回覆盖一个 UTC 自然日的切片集合，供按天重算、升版本回填与每晚重扫使用。
    async fn day_slices(
        &self,
        snapshot: &SnapshotCtx<'_>,
        day: UtcDay,
    ) -> Result<Vec<Self::Slice>, RollupError>;

    /// 可整天重算的最早 UTC 日期（如受源表清理周期约束，取保留期起点）。
    fn rebuildable_from(&self) -> UtcDay;
}

/// 供宏展开估算单个 SeaORM `Value` 堆与栈内存字节数的内部辅助函数。
#[doc(hidden)]
pub fn estimated_value_bytes(value: &Value) -> usize {
    match value {
        Value::String(Some(text)) => text.len(),
        Value::Bytes(Some(bytes)) => bytes.len(),
        Value::Json(Some(json)) => json.to_string().len(),
        _ => std::mem::size_of::<Value>(),
    }
}
