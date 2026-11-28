use super::{lock, BatchFault, FaultEngine, KeyFault, Write};
use kxed_plugins::search::{
    IndexOperation, IndexSchema, IndexWriter, OperationOutcome, SearchError,
};
use serde_json::Value;

/// 卡住的写入 future 被丢弃时计数。
struct Abandoned<'a>(&'a FaultEngine);

impl Drop for Abandoned<'_> {
    fn drop(&mut self) {
        lock(&self.0.inner.hangs).1 += 1;
    }
}

impl IndexWriter for FaultEngine {
    async fn ensure_index(&self, schema: &IndexSchema) -> Result<(), SearchError> {
        self.hold(&self.inner.ensure_hold).await?;
        lock(&self.inner.ensured).push(schema.index().to_owned());
        self.inner.memory.ensure_index(schema).await
    }

    async fn upsert(
        &self,
        index: &str,
        key: &str,
        version: u64,
        document: Value,
    ) -> Result<OperationOutcome, SearchError> {
        let op = IndexOperation::Upsert {
            key: key.to_owned(),
            version,
            document,
        };
        Ok(self.upsert_batch(index, vec![op]).await?.remove(0))
    }

    async fn delete(
        &self,
        index: &str,
        key: &str,
        version: u64,
    ) -> Result<OperationOutcome, SearchError> {
        let op = IndexOperation::Delete {
            key: key.to_owned(),
            version,
        };
        Ok(self.upsert_batch(index, vec![op]).await?.remove(0))
    }

    async fn upsert_batch(
        &self,
        index: &str,
        ops: Vec<IndexOperation>,
    ) -> Result<Vec<OperationOutcome>, SearchError> {
        let fault = lock(&self.inner.batch_faults).pop_front();
        match fault {
            Some(BatchFault::Unavailable) => return Err(SearchError::Unavailable),
            Some(BatchFault::Hang) => {
                lock(&self.inner.hangs).0 += 1;
                let _abandoned = Abandoned(self);
                std::future::pending::<()>().await
            }
            Some(BatchFault::Pause | BatchFault::PauseUnavailable) => {
                self.inner.entered.notify_one();
                self.inner.resume.notified().await;
                if fault == Some(BatchFault::PauseUnavailable) {
                    return Err(SearchError::Unavailable);
                }
            }
            None => {}
        }
        if lock(&self.inner.unreachable).contains(index) {
            return Err(SearchError::Unavailable);
        }
        let missing_unavailable = *lock(&self.inner.missing_unavailable);
        if missing_unavailable && self.inner.memory.flush(index).await.is_err() {
            return Err(SearchError::Unavailable);
        }
        lock(&self.inner.batch_sizes).push(ops.len());
        if lock(&self.inner.rejected).contains(index) {
            let rejected = OperationOutcome::Failed("scripted index rejection".to_owned());
            return Ok(vec![rejected; ops.len()]);
        }
        let mut outcomes = Vec::with_capacity(ops.len());
        for op in ops {
            let (key, version, delete) = match &op {
                IndexOperation::Upsert { key, version, .. } => (key.clone(), *version, false),
                IndexOperation::Delete { key, version } => (key.clone(), *version, true),
            };
            let outcome = match self.key_fault(&key) {
                Some(KeyFault::Retryable) => {
                    OperationOutcome::Retryable("scripted retryable".to_owned())
                }
                Some(KeyFault::Failed) => OperationOutcome::Failed("scripted failure".to_owned()),
                Some(KeyFault::Unavailable) => OperationOutcome::Unavailable,
                None => {
                    let op = self.arrival_order(op);
                    let written = self.inner.memory.upsert_batch(index, vec![op]).await?;
                    let outcome = written.into_iter().next().expect("one outcome per op");
                    lock(&self.inner.writes).push(Write {
                        index: index.to_owned(),
                        key,
                        version,
                        delete,
                        outcome: outcome.clone(),
                    });
                    outcome
                }
            };
            outcomes.push(outcome);
        }
        Ok(outcomes)
    }

    async fn flush(&self, index: &str) -> Result<(), SearchError> {
        self.hold(&self.inner.flush_hold).await?;
        self.inner.memory.flush(index).await
    }

    /// 模拟切换生效后回包丢失；开启 `echo_target` 时模拟引擎在重试时将当前别名目标作为返回值回显。
    async fn swap_alias(&self, alias: &str, physical: &str) -> Result<Option<String>, SearchError> {
        self.hold(&self.inner.swap_hold).await?;
        if *lock(&self.inner.unsupported_swap) {
            return Err(SearchError::Unsupported("scripted swap".to_owned()));
        }
        let before = self.inner.memory.alias_target(alias).await?;
        let swapped = self.inner.memory.swap_alias(alias, physical).await?;
        if std::mem::take(&mut *lock(&self.inner.lose_swap_reply)) {
            return Err(SearchError::Unavailable);
        }
        Ok(if *lock(&self.inner.echo_target) {
            before
        } else {
            swapped
        })
    }

    async fn alias_target(&self, alias: &str) -> Result<Option<String>, SearchError> {
        self.inner.memory.alias_target(alias).await
    }

    async fn drop_index(&self, index: &str) -> Result<(), SearchError> {
        self.hold(&self.inner.drop_hold).await?;
        lock(&self.inner.drops).push(index.to_owned());
        self.inner.memory.drop_index(index).await
    }
}

impl FaultEngine {
    /// 无外部版本时内存引擎按到达顺序生效：版本号换成递增的到达序号，后到的写入总是覆盖先到的。
    fn arrival_order(&self, op: IndexOperation) -> IndexOperation {
        if !*lock(&self.inner.unversioned) {
            return op;
        }
        let version = {
            let mut arrivals = lock(&self.inner.arrivals);
            *arrivals += 1;
            *arrivals
        };
        match op {
            IndexOperation::Upsert { key, document, .. } => IndexOperation::Upsert {
                key,
                version,
                document,
            },
            IndexOperation::Delete { key, .. } => IndexOperation::Delete { key, version },
        }
    }
}
