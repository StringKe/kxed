use super::SyncRelay;
use crate::search::{IndexSchema, IndexWriter, SearchError};
use std::sync::PoisonError;
use std::time::Duration;

impl<E: IndexWriter> SyncRelay<E> {
    pub(in crate::search::sync) async fn prepare(
        &self,
        schema: &IndexSchema,
    ) -> Result<(), SearchError> {
        let ready = self
            .prepared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(schema.index());
        if ready {
            return Ok(());
        }
        self.search.engine().ensure_index(schema).await?;
        self.search.mark_prepared(schema.index());
        self.prepared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(schema.index().to_owned());
        Ok(())
    }

    /// 索引被外部删除或端点换了实例时写入表现为不可达，丢掉缓存让下一轮重新 ensure。
    pub(in crate::search::sync) fn unprepare(&self, index: &str) {
        self.prepared
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(index);
    }

    /// 按索引计连续不可达次数：缺失的 collection 或表只让该索引不可达，健康索引的成功不能清零它的退避。
    pub(super) fn unavailable_backoff(&self, index: &str) -> Duration {
        let failures = {
            let mut counts = self
                .unavailable
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let count = counts.entry(index.to_owned()).or_default();
            *count = count.saturating_add(1);
            *count
        };
        self.settings().backoff(failures)
    }

    pub(super) fn reachable(&self, index: &str) {
        self.unavailable
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(index);
    }
}
