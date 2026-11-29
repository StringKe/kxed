//! 分批重算与内存上限防护：超出 `max_recompute_bytes` 自动对半拆批重试，单片仍超限则跳过告警，防止 OOM。

use crate::rollups::error::RollupError;
use crate::rollups::model::{RollupKey, RollupMeasures, RollupSpec};
use crate::rollups::snapshot::SnapshotCtx;
use kxed_utils::algo::chunk_by_count;
use std::collections::BTreeMap;

/// 内存估算放大倍数：覆盖重算结果、现值副本与 Diff 临时缓冲三份开销。
const MEMORY_SAFETY_FACTOR: usize = 3;

/// 有界重算结果，仅包含成功落入内存预算内的切片及其重算值。
pub(crate) struct RecomputeOutcome<K, M, S> {
    pub(crate) rows: BTreeMap<K, M>,
    pub(crate) succeeded_slices: Vec<S>,
    pub(crate) split_count: usize,
    pub(crate) skipped_slices: usize,
}

/// 在快照上下文中按 `R::SLICES_PER_CALL` 分批重算，并在估算内存越过 `max_recompute_bytes` 时自动二分拆批。
pub(crate) async fn recompute_slices_bounded<R: RollupSpec>(
    spec: &R,
    snapshot: &SnapshotCtx<'_>,
    slices: &[R::Slice],
    max_recompute_bytes: usize,
) -> Result<RecomputeOutcome<R::Key, R::Measures, R::Slice>, RollupError> {
    let mut rows = BTreeMap::new();
    let mut succeeded_slices = Vec::new();
    let mut split_count = 0usize;
    let mut skipped_slices = 0usize;

    let initial_chunk = R::SLICES_PER_CALL.max(1);
    let mut stack: Vec<Vec<R::Slice>> = chunk_by_count(slices, initial_chunk)
        .into_iter()
        .map(|chunk| chunk.to_vec())
        .rev()
        .collect();

    while let Some(batch) = stack.pop() {
        if batch.is_empty() {
            continue;
        }
        let recomputed = spec.recompute(snapshot, &batch).await?;
        let estimated = estimate_map_bytes(&recomputed).saturating_mul(MEMORY_SAFETY_FACTOR);
        if estimated > max_recompute_bytes {
            if batch.len() > 1 {
                split_count = split_count.saturating_add(1);
                tracing::warn!(
                    rollup = R::NAME,
                    slices = batch.len(),
                    estimated_bytes = estimated,
                    limit_bytes = max_recompute_bytes,
                    "rollups recomputed rows split"
                );
                let mid = batch.len() / 2;
                let right = batch[mid..].to_vec();
                let left = batch[..mid].to_vec();
                stack.push(right);
                stack.push(left);
            } else {
                skipped_slices = skipped_slices.saturating_add(1);
                tracing::error!(
                    rollup = R::NAME,
                    estimated_bytes = estimated,
                    limit_bytes = max_recompute_bytes,
                    "rollups slice too large to recompute, skipped"
                );
            }
            continue;
        }
        rows.extend(recomputed);
        succeeded_slices.extend(batch);
    }

    Ok(RecomputeOutcome {
        rows,
        succeeded_slices,
        split_count,
        skipped_slices,
    })
}

/// 估算一批 `(Key, Measures)` 映射在内存中的字节数。
pub(crate) fn estimate_map_bytes<K, M>(map: &BTreeMap<K, M>) -> usize
where
    K: RollupKey,
    M: RollupMeasures,
{
    map.iter().fold(0usize, |acc, (k, m)| {
        acc.saturating_add(k.estimated_bytes())
            .saturating_add(m.estimated_bytes())
    })
}
