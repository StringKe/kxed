//! 可跨列表复用的业务域筛选漏斗单元：统一声明接管键集合与同步/异步筛选实现。

use super::filter_funnel::{FunnelCtx, FunnelOutcome};
use super::StoreResult;
use crate::sdui::{ComponentFuture, FilterKeySet, TableQuery, Viewer};
use sea_orm::Condition;
use std::{collections::BTreeSet, future::Future, sync::Arc};

type SyncStageFn =
    Arc<dyn Fn(&Viewer, &TableQuery) -> StoreResult<Option<Condition>> + Send + Sync>;
pub(super) type AsyncStageFn = Arc<
    dyn Fn(FunnelCtx, Viewer, TableQuery) -> ComponentFuture<'static, StoreResult<FunnelOutcome>>
        + Send
        + Sync,
>;

/// 可跨列表复用的业务域筛选漏斗单元：统一声明接管键集合与同步/异步筛选逻辑。
#[derive(Clone)]
pub struct FilterStage {
    keys: BTreeSet<String>,
    sync_filters: Vec<SyncStageFn>,
    async_filters: Vec<AsyncStageFn>,
}

impl FilterStage {
    pub fn keys(keys: impl FilterKeySet) -> Self {
        Self {
            keys: keys.expand_keys().into_iter().collect(),
            sync_filters: Vec::new(),
            async_filters: Vec::new(),
        }
    }

    /// 追加更多筛选键（支持混合挂载单键、日期区间键、数值区间键、批量键或字符串集合）。
    pub fn with_key(mut self, keys: impl FilterKeySet) -> Self {
        self.keys.extend(keys.expand_keys());
        self
    }

    /// 挂载同步 SQL 条件构建器（如单表条件、`EXISTS`/`IN` 子查询或互斥分组校验）。
    pub fn with_sync<F>(mut self, builder: F) -> Self
    where
        F: Fn(&Viewer, &TableQuery) -> StoreResult<Option<Condition>> + Send + Sync + 'static,
    {
        self.sync_filters.push(Arc::new(builder));
        self
    }

    /// 挂载异步漏斗阶段：接收 [`FunnelCtx`] 读取连接与前序收窄集，返回 [`FunnelOutcome`]。
    pub fn with_async<F, Fut>(mut self, builder: F) -> Self
    where
        F: Fn(FunnelCtx, Viewer, TableQuery) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = StoreResult<FunnelOutcome>> + Send + 'static,
    {
        self.async_filters.push(Arc::new(move |ctx, viewer, query| {
            Box::pin(builder(ctx, viewer, query))
        }));
        self
    }

    pub fn handled_keys(&self) -> &BTreeSet<String> {
        &self.keys
    }

    pub fn is_triggered(&self, query: &TableQuery) -> bool {
        self.keys.iter().any(|key| query.filter(key).is_some())
    }

    pub(super) fn run_sync(
        &self,
        viewer: &Viewer,
        query: &TableQuery,
    ) -> StoreResult<Vec<Condition>> {
        let mut out = Vec::new();
        for filter in &self.sync_filters {
            if let Some(cond) = filter(viewer, query)? {
                out.push(cond);
            }
        }
        Ok(out)
    }

    pub(super) fn async_filters(&self) -> &[AsyncStageFn] {
        &self.async_filters
    }
}
