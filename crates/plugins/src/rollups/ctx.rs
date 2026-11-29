use crate::rollups::cutoff::ReportCutoff;
use crate::rollups::error::RollupError;
use crate::rollups::handle::Rollups;
use crate::rollups::model::RollupSpec;
use kxed_core::AppCtx;
use sea_orm::DatabaseTransaction;
use std::future::Future;
use std::sync::Arc;

/// 从任意持有 [`AppCtx`] 的上下文访问预聚合引擎：获取 [`Rollups`] 句柄、同事务强类型打标与读取 [`ReportCutoff`] 水位线。
pub trait AppCtxRollups {
    /// 返回已注册的 [`Rollups`] 运行时句柄；未注册 [`RollupsPlugin`](crate::rollups::RollupsPlugin) 时返回 `RollupError::NotRegistered`。
    fn rollups(&self) -> Result<Arc<Rollups>, RollupError>;

    /// 与业务写入在同一事务内为强类型汇总表 `R` 写入待重算切片标记。
    fn rollup_mark<'a, R: RollupSpec>(
        &'a self,
        txn: &'a DatabaseTransaction,
        slice: &'a R::Slice,
    ) -> impl Future<Output = Result<(), RollupError>> + Send + 'a;

    /// 单次查账本获取当前请求或任务的水位线与报表缓存句柄。
    fn report_cutoff(&self) -> impl Future<Output = Result<ReportCutoff, RollupError>> + Send;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxRollups for C {
    #[track_caller]
    fn rollups(&self) -> Result<Arc<Rollups>, RollupError> {
        self.as_ref()
            .state::<Rollups>()
            .ok_or(RollupError::NotRegistered)
    }

    #[track_caller]
    fn rollup_mark<'a, R: RollupSpec>(
        &'a self,
        txn: &'a DatabaseTransaction,
        slice: &'a R::Slice,
    ) -> impl Future<Output = Result<(), RollupError>> + Send + 'a {
        let handle = self.rollups();
        async move { handle?.mark_within::<R>(txn, slice).await }
    }

    #[track_caller]
    fn report_cutoff(&self) -> impl Future<Output = Result<ReportCutoff, RollupError>> + Send {
        let handle = self.rollups();
        async move { handle?.report_cutoff().await }
    }
}
