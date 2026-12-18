//! SeaORM 链式候选集收窄上下文、漏斗结果与多阶段短路编排管线。

use super::filter_helpers::{
    collect_dedup_bounded, extract_i64, extract_string, in_column_ref_chunked, intersect_values,
};
use super::filter_stage::FilterStage;
use super::StoreResult;
use crate::sdui::{TableQuery, Viewer};
use sea_orm::{
    sea_query::DynIden, ColumnTrait, Condition, DatabaseConnection, EntityTrait, QueryFilter,
    Select, Value as SeaValue,
};
use std::{future::Future, sync::Arc};

/// 异步漏斗阶段的轻量执行上下文：持有连接池句柄与前序阶段收窄后的主表候选键集合。
#[derive(Clone, Debug)]
pub struct FunnelCtx {
    db: DatabaseConnection,
    narrowed: Option<Arc<[SeaValue]>>,
}

impl FunnelCtx {
    pub fn new(db: DatabaseConnection) -> Self {
        Self { db, narrowed: None }
    }

    pub fn db(&self) -> &DatabaseConnection {
        &self.db
    }

    /// 返回前序阶段已收窄的主表候选键值；尚未产生候选集时返回 `None`。
    pub fn narrowed_ids(&self) -> Option<&[SeaValue]> {
        self.narrowed.as_deref()
    }

    /// 将前序收窄集读取为 `Vec<i64>`；尚未收窄或包含非整数键时返回 `None`。
    pub fn narrowed_i64(&self) -> Option<Vec<i64>> {
        self.narrowed_ids()?.iter().map(extract_i64).collect()
    }

    /// 将前序收窄集读取为 `Vec<String>`；尚未收窄或包含非字符串键时返回 `None`。
    pub fn narrowed_strings(&self) -> Option<Vec<String>> {
        self.narrowed_ids()?.iter().map(extract_string).collect()
    }
}

/// 已去重且受上限保护的候选主表键集合，供连续漏斗阶段自动取交集并统一分片下推。
#[derive(Clone, Debug)]
pub struct NarrowIds {
    column: (DynIden, DynIden),
    values: Arc<[SeaValue]>,
    chunk_size: usize,
}

impl NarrowIds {
    pub fn values(&self) -> &[SeaValue] {
        &self.values
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}

/// 漏斗查询单阶段的结果：跳过、附加条件、收窄主表候选键或立即短路为空结果集。
#[derive(Clone, Debug)]
pub enum FunnelOutcome {
    /// 未填写本阶段条件，不附加任何 SQL 条件。
    Pass,
    /// 将该条件以 `AND` 并入主查询。
    Filter(Condition),
    /// 返回受上限保护的主表候选键集合；连续同列阶段自动取交集并在管线末端统一分片 `IN` 下推。
    Narrow(NarrowIds),
    /// 前置筛选已确认无匹配记录，立即短路返回空页，跳过后续阶段与 `COUNT(*)`。
    Empty,
}

impl FunnelOutcome {
    pub fn from_option(condition: Option<Condition>) -> Self {
        condition.map_or(Self::Pass, Self::Filter)
    }

    /// 给定前置步骤查出的主键/外键集合：为空时返回 [`Self::Empty`] 短路，否则生成参数化分片 `IN` 条件。
    pub fn from_in_values<C, V>(
        column: C,
        values: impl IntoIterator<Item = V>,
        chunk_size: usize,
    ) -> Self
    where
        C: ColumnTrait + Copy,
        V: Into<SeaValue>,
    {
        let items: Vec<SeaValue> = values.into_iter().map(Into::into).collect();
        in_column_ref_chunked(&column.as_column_ref(), &items, chunk_size)
            .map_or(Self::Empty, Self::Filter)
    }

    /// 去重并校验上限后生成分片 `IN` 条件：为空短路返回 `Empty`，超 `max_ids` 返回防爆仓错误。
    pub fn from_in_values_bounded<C, T, I>(
        column: C,
        values: I,
        max_ids: usize,
        chunk_size: usize,
    ) -> StoreResult<Self>
    where
        C: ColumnTrait + Copy,
        T: Into<SeaValue>,
        I: IntoIterator<Item = T>,
    {
        let items = collect_dedup_bounded(values, max_ids)?;
        Ok(
            in_column_ref_chunked(&column.as_column_ref(), &items, chunk_size)
                .map_or(Self::Empty, Self::Filter),
        )
    }

    /// 去重并校验上限后产出链式收窄集合：为空立即短路，超 `max_ids` 返回防爆仓错误，连续同列阶段自动取交集。
    pub fn narrow<C, T, I>(
        column: C,
        values: I,
        max_ids: usize,
        chunk_size: usize,
    ) -> StoreResult<Self>
    where
        C: ColumnTrait + Copy,
        T: Into<SeaValue>,
        I: IntoIterator<Item = T>,
    {
        let items = collect_dedup_bounded(values, max_ids)?;
        if items.is_empty() {
            return Ok(Self::Empty);
        }
        Ok(Self::Narrow(NarrowIds {
            column: column.as_column_ref(),
            values: Arc::from(items),
            chunk_size: chunk_size.max(1),
        }))
    }
}

/// 面向手写 `Select<E>` 与 `SeaOrmStore` 的多阶段漏斗查询编排器：
/// 自动串联同步条件、异步收窄交集与空集短路，末端一次性分片 `IN` 下推主表。
pub struct QueryFunnel<E: EntityTrait> {
    select: Option<Select<E>>,
    narrowed: Option<NarrowIds>,
}

impl<E: EntityTrait> QueryFunnel<E> {
    pub fn new(select: Select<E>) -> Self {
        Self {
            select: Some(select),
            narrowed: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.select.is_none()
    }

    pub fn narrowed_ids(&self) -> Option<&[SeaValue]> {
        self.narrowed.as_ref().map(NarrowIds::values)
    }

    pub fn narrowed_i64(&self) -> Option<Vec<i64>> {
        self.narrowed_ids()?.iter().map(extract_i64).collect()
    }

    pub fn narrowed_strings(&self) -> Option<Vec<String>> {
        self.narrowed_ids()?.iter().map(extract_string).collect()
    }

    pub fn context(&self, db: DatabaseConnection) -> FunnelCtx {
        FunnelCtx {
            db,
            narrowed: self.narrowed.as_ref().map(|n| Arc::clone(&n.values)),
        }
    }

    pub fn filter(mut self, condition: Condition) -> Self {
        if let Some(select) = self.select.take() {
            self.select = Some(select.filter(condition));
        }
        self
    }

    pub fn filter_opt(self, condition: Option<Condition>) -> Self {
        match condition {
            Some(cond) => self.filter(cond),
            None => self,
        }
    }

    pub fn apply(mut self, outcome: FunnelOutcome) -> Self {
        if self.select.is_none() {
            return self;
        }
        match outcome {
            FunnelOutcome::Pass => self,
            FunnelOutcome::Filter(cond) => self.filter(cond),
            FunnelOutcome::Empty => {
                self.select = None;
                self.narrowed = None;
                self
            }
            FunnelOutcome::Narrow(next) => self.apply_narrow(next),
        }
    }

    fn apply_narrow(mut self, next: NarrowIds) -> Self {
        if next.values.is_empty() {
            self.select = None;
            self.narrowed = None;
            return self;
        }
        match self.narrowed.take() {
            Some(prev) if prev.column == next.column => {
                let intersected = intersect_values(&prev.values, &next.values);
                if intersected.is_empty() {
                    self.select = None;
                    self.narrowed = None;
                } else {
                    self.narrowed = Some(NarrowIds {
                        column: prev.column,
                        values: Arc::from(intersected),
                        chunk_size: prev.chunk_size.min(next.chunk_size),
                    });
                }
            }
            Some(prev) => {
                if let Some(cond) =
                    in_column_ref_chunked(&prev.column, &prev.values, prev.chunk_size)
                {
                    self = self.filter(cond);
                }
                self.narrowed = Some(next);
            }
            None => self.narrowed = Some(next),
        }
        self
    }

    /// 执行同步漏斗阶段；若前序已短路则直接跳过。
    pub fn stage_sync<F>(self, step: F) -> StoreResult<Self>
    where
        F: FnOnce() -> StoreResult<Option<Condition>>,
    {
        if self.select.is_none() {
            return Ok(self);
        }
        Ok(self.filter_opt(step()?))
    }

    /// 执行不读取前序收窄集的异步漏斗阶段；若前序已短路则直接跳过。
    pub async fn stage_async<F, Fut>(self, step: F) -> StoreResult<Self>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = StoreResult<FunnelOutcome>>,
    {
        if self.select.is_none() {
            return Ok(self);
        }
        Ok(self.apply(step().await?))
    }

    /// 执行可读取 [`FunnelCtx`] 的异步漏斗阶段；若前序已短路则直接跳过。
    pub async fn stage_with_context<F, Fut>(
        self,
        db: &DatabaseConnection,
        step: F,
    ) -> StoreResult<Self>
    where
        F: FnOnce(FunnelCtx) -> Fut,
        Fut: Future<Output = StoreResult<FunnelOutcome>>,
    {
        if self.select.is_none() {
            return Ok(self);
        }
        let ctx = self.context(db.clone());
        Ok(self.apply(step(ctx).await?))
    }

    /// 按需执行可复用 [`FilterStage`]（同步条件 + 异步阶段）；未命中其声明键或前序已短路时跳过。
    pub async fn apply_stage(
        mut self,
        db: &DatabaseConnection,
        stage: &FilterStage,
        viewer: &Viewer,
        query: &TableQuery,
    ) -> StoreResult<Self> {
        if self.select.is_none() || !stage.is_triggered(query) {
            return Ok(self);
        }
        for cond in stage.run_sync(viewer, query)? {
            self = self.filter(cond);
        }
        self.apply_stage_async_only(db, stage, viewer, query).await
    }

    pub(super) async fn apply_stage_async_only(
        mut self,
        db: &DatabaseConnection,
        stage: &FilterStage,
        viewer: &Viewer,
        query: &TableQuery,
    ) -> StoreResult<Self> {
        if self.select.is_none() || !stage.is_triggered(query) {
            return Ok(self);
        }
        for step in stage.async_filters() {
            if self.select.is_none() {
                break;
            }
            let ctx = self.context(db.clone());
            let outcome = step(ctx, viewer.clone(), query.clone()).await?;
            self = self.apply(outcome);
        }
        Ok(self)
    }

    /// 收尾并统一将最终收窄交集下推主表；返回 `None` 表示漏斗已短路为空页。
    pub fn into_select(mut self) -> Option<Select<E>> {
        let mut select = self.select?;
        if let Some(narrow) = self.narrowed.take() {
            let cond = in_column_ref_chunked(&narrow.column, &narrow.values, narrow.chunk_size)?;
            select = select.filter(cond);
        }
        Some(select)
    }
}
