//! 重建期间对进行中的重建目标双写。目标的错误只影响重建本身，不决定主索引的结算。

use super::apply::Round;
use super::SyncRelay;
use crate::search::sync::progress::{self, ImportState};
use crate::search::{IndexOperation, IndexWriter, OperationOutcome, SearchError};

pub(super) enum Mirror {
    Written,
    /// 目标整体不可达或有条目回 `Unavailable`：这一批按不可达退避，保证目标不漏写，也不消耗尝试次数。
    Unavailable,
    TimedOut,
}

impl<E: IndexWriter> SyncRelay<E> {
    /// 主索引写入成功或不可达后调用。目标拒绝写入时放弃该重建：进度改为 failed、双写停止，`reindex` 不会切换到漏写的索引，主索引照常结算。
    pub(super) async fn mirror(
        &self,
        round: &Round<'_>,
        index: &str,
        targets: &mut Vec<String>,
        ops: &[IndexOperation],
    ) -> Result<Mirror, SearchError> {
        let mut position = 0;
        while position < targets.len() {
            let written = self
                .bounded_write(round.deadline, &targets[position], ops.to_vec())
                .await;
            let reason = match written {
                None => return Ok(Mirror::TimedOut),
                Some(Err(SearchError::Unavailable)) => return Ok(Mirror::Unavailable),
                Some(Err(error)) => error.to_string(),
                Some(Ok(outcomes)) if outcomes.contains(&OperationOutcome::Unavailable) => {
                    return Ok(Mirror::Unavailable);
                }
                Some(Ok(outcomes)) => match rejection(outcomes) {
                    None => {
                        position += 1;
                        continue;
                    }
                    Some(reason) => reason,
                },
            };
            let db = &**round.db;
            let failed = ImportState::Failed.as_str();
            let abandoned = match progress::abandon(db, &targets[position]).await {
                Ok(abandoned) => abandoned,
                Err(error) => match progress::stage(db, &targets[position]).await {
                    Ok(Some(stage)) if stage == failed => true,
                    _ => return Err(error),
                },
            };
            if !abandoned {
                // 切换中的目标即将服务别名，不能放弃；这一批按不可达退避，切换后经别名重写得到真实结果。
                // 已被他人放弃或已切换完成的目标只移出双写，放弃由改动进度的那一方记录。
                let stage = progress::stage(db, &targets[position]).await?;
                if stage.as_deref() == Some(progress::SWITCHING) {
                    return Ok(Mirror::Unavailable);
                }
                targets.remove(position);
                continue;
            }
            let target = targets.remove(position);
            tracing::error!(
                index,
                target = %target,
                reason = %reason,
                "search rebuild target rejected a write; the rebuild is abandoned"
            );
            metrics::counter!(
                "kxed_search_sync_rebuild_abandon_total",
                "index" => index.to_owned()
            )
            .increment(1);
        }
        Ok(Mirror::Written)
    }
}

fn rejection(outcomes: Vec<OperationOutcome>) -> Option<String> {
    outcomes.into_iter().find_map(|outcome| match outcome {
        OperationOutcome::Applied | OperationOutcome::Ignored | OperationOutcome::Unavailable => {
            None
        }
        OperationOutcome::Retryable(reason) | OperationOutcome::Failed(reason) => Some(reason),
    })
}
