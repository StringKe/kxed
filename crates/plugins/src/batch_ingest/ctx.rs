//! `AppCtx` 扩展 trait，供 HTTP handler、Task、Cron 与 Resident 直接获取具名 [`BatchIngester<T>`]。

use crate::batch_ingest::{BatchIngestError, BatchIngestService, BatchIngester};
use kxed_core::AppCtx;
use std::sync::Arc;

/// 从任意持有 [`AppCtx`] 的上下文访问攒批管道运行时与具名强类型提交句柄。
pub trait AppCtxBatchIngest {
    /// 获取已注册的 [`BatchIngestService`]；未注册 [`crate::batch_ingest::BatchIngestPlugin`] 时返回 `BatchIngestError::NotRegistered`。
    fn batch_ingest(&self) -> Result<Arc<BatchIngestService>, BatchIngestError>;

    /// 按名称获取强类型 [`BatchIngester<T>`]，自动继承当前请求的剩余期限与取消信号。
    fn batch_ingester<T: Clone + Send + 'static>(
        &self,
        name: &str,
    ) -> Result<BatchIngester<T>, BatchIngestError>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxBatchIngest for C {
    #[track_caller]
    fn batch_ingest(&self) -> Result<Arc<BatchIngestService>, BatchIngestError> {
        self.as_ref()
            .state::<BatchIngestService>()
            .ok_or(BatchIngestError::NotRegistered)
    }

    #[track_caller]
    fn batch_ingester<T: Clone + Send + 'static>(
        &self,
        name: &str,
    ) -> Result<BatchIngester<T>, BatchIngestError> {
        let app = self.as_ref();
        self.batch_ingest()?.ingester_in::<T>(app, name)
    }
}
