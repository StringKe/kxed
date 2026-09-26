use super::graph::blocked::BlockedChildren;
use super::graph::candidates::Placements;
use super::graph::links::{GraphKey, TaskKey};
use super::{SqlTaskStore, StoredTask, TaskClaim, TaskStoreError};
use crate::storage::lease_millis;
use sea_orm::sea_query::{Cond, Expr, ExprTrait};
use sea_orm::DatabaseTransaction;
use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

mod candidate;
mod lease;
mod window;

pub(in crate::storage::sql) use candidate::{decode_all, decode_rows};
pub(in crate::storage::sql) use window::{window_keys, WindowKey, WINDOW};

/// root 锁只在 emit、seal 与结算的短事务里持有；被它跳过的图在本次调用内短退避重领，
/// 否则触发领取的提示已被这次空领取消费，图要等到下一次存储轮询。
const CONTENDED_RETRIES: u32 = 3;
const CONTENDED_BACKOFF: Duration = Duration::from_millis(2);

/// 每页的窗口读取成本基本固定，与行数关系不大；队头被并发领取者锁住时逐页翻倍，
/// 穿过这些行的页数随行数对数增长，而不是按首页大小线性增长。
const GROWN_WINDOW: usize = 64;

pub(in crate::storage::sql) struct PreparedClaim {
    declarations: Cond,
    limit: usize,
    owner: [u8; 16],
    duration: i64,
}

pub(in crate::storage::sql) struct ClaimCandidate {
    pub record: StoredTask,
    pub incarnation: [u8; 16],
    pub generation: i64,
}

impl SqlTaskStore {
    pub(super) async fn claim_records(
        &self,
        request: TaskClaim,
    ) -> Result<Vec<StoredTask>, TaskStoreError> {
        request.validate()?;
        let duration = lease_millis(request.lease_for)?;
        let declarations =
            request
                .declarations
                .into_iter()
                .fold(Cond::any(), |condition, declaration| {
                    condition.add(
                        Cond::all()
                            .add(Expr::col("kind").eq(i64::from(declaration.kind)))
                            .add(Expr::col("identity").eq(declaration.identity))
                            .add(Expr::col("version").eq(i64::from(declaration.version))),
                    )
                });
        // 空轮询只付一次无锁读，不为空集开事务、设锁等待再提交。
        if !self.has_candidate(&declarations).await? {
            return Ok(Vec::new());
        }
        let claim = PreparedClaim {
            declarations,
            limit: request.limit,
            owner: request.owner,
            duration,
        };
        let mut claimed = match self.driver.group() {
            Some(group) => self.grouped_claim(group, claim).await?,
            None => self.claim_skipping_locked(claim).await?,
        };
        claimed.sort_by_key(|record| (record.admission.due_unix_millis, record.admission.id));
        Ok(claimed)
    }

    /// 已持有 SQLite 写锁的 group commit 事务内领取，候选读取与租约写入之间没有其他写者。
    pub(in crate::storage::sql) async fn claim_on(
        &self,
        transaction: &DatabaseTransaction,
        claim: &PreparedClaim,
    ) -> Result<Vec<StoredTask>, TaskStoreError> {
        self.claim_pages(transaction, claim)
            .await
            .map(|(leased, _)| leased)
    }

    /// 按窗口逐页领取；窗口内的候选被图配额或其他领取者挡住时继续读下一页，直到领满或候选读完。
    async fn claim_pages(
        &self,
        transaction: &DatabaseTransaction,
        claim: &PreparedClaim,
    ) -> Result<(Vec<StoredTask>, bool), TaskStoreError> {
        let mut size = claim.limit * WINDOW;
        let eligible = self.claimable().add(claim.declarations.clone());
        let mut leased = Vec::new();
        let mut contended = false;
        let mut after: Option<WindowKey> = None;
        let mut blocked = BlockedChildren::default();
        loop {
            let unblocked = self.unblocked_children(&blocked);
            let window = self
                .candidate_window(
                    transaction,
                    &claim.declarations,
                    after.as_ref(),
                    unblocked.as_ref(),
                    size,
                )
                .await?;
            let Some(last) = window.last().cloned() else {
                break;
            };
            let (mut keys, placements) = self
                .admissible_window(transaction, &window, &mut blocked)
                .await?;
            // 锁住的候选被图拒绝时同页其余键仍要尝试，否则短窗口会在排在后面的就绪任务之前结束领取。
            while !keys.is_empty() && leased.len() < claim.limit {
                let remaining = claim.limit - leased.len();
                let candidates = self
                    .driver
                    .candidates(self, transaction, eligible.clone(), &keys, remaining)
                    .await?;
                let picked = candidates.iter().map(task_key).collect::<HashSet<_>>();
                let (admitted, skipped, busy) = self
                    .admit_candidates(transaction, candidates, &placements, &mut blocked)
                    .await?;
                contended |= busy;
                let rejected = admitted.len() < picked.len();
                leased.extend(
                    self.lease_candidates(transaction, admitted, claim.owner, claim.duration)
                        .await?,
                );
                if !rejected {
                    break;
                }
                keys.retain(|key| {
                    let task = (key.id.clone(), key.incarnation.clone());
                    !picked.contains(&task)
                        && placements.get(&task).is_none_or(|placement| {
                            !skipped.contains(&(placement.root, placement.incarnation))
                        })
                });
            }
            if window.len() < size || leased.len() >= claim.limit {
                break;
            }
            after = Some(last);
            if self.driver.locks_whole_window() {
                size = size.max((size * 2).min(GROWN_WINDOW));
            }
        }
        Ok((leased, contended))
    }

    async fn claim_skipping_locked(
        &self,
        mut claim: PreparedClaim,
    ) -> Result<Vec<StoredTask>, TaskStoreError> {
        let limit = claim.limit;
        let mut claimed = Vec::new();
        for attempt in 0..=CONTENDED_RETRIES {
            if attempt > 0 {
                tokio::time::sleep(CONTENDED_BACKOFF * (1 << (attempt - 1))).await;
            }
            claim.limit = limit - claimed.len();
            let (batch, contended) = match self.claim_once(&claim).await {
                Ok(outcome) => outcome,
                // 已提交的租约必须交给调用方执行，不能因为后续重领失败而丢到过期。
                Err(_) if !claimed.is_empty() => break,
                Err(error) => return Err(error),
            };
            claimed.extend(batch);
            if !contended || claimed.len() >= limit {
                break;
            }
        }
        Ok(claimed)
    }

    async fn claim_once(
        &self,
        claim: &PreparedClaim,
    ) -> Result<(Vec<StoredTask>, bool), TaskStoreError> {
        let transaction = self.begin_with(self.driver.claim_isolation()).await?;
        let result = self.claim_pages(&transaction, claim).await;
        match result {
            Ok(claimed) => {
                transaction
                    .commit()
                    .await
                    .map_err(crate::storage::backend::unavailable)?;
                Ok(claimed)
            }
            Err(error) => {
                let _ = transaction.rollback().await;
                Err(error)
            }
        }
    }

    async fn admit_candidates(
        &self,
        transaction: &DatabaseTransaction,
        candidates: Vec<ClaimCandidate>,
        placements: &Placements,
        blocked: &mut BlockedChildren,
    ) -> Result<(Vec<ClaimCandidate>, Vec<GraphKey>, bool), TaskStoreError> {
        let mut admitted = Vec::with_capacity(candidates.len());
        let mut graphs = BTreeMap::new();
        for candidate in candidates {
            match placements.get(&task_key(&candidate)) {
                Some(placement) => graphs
                    .entry((placement.root, placement.incarnation))
                    .or_insert_with(Vec::new)
                    .push((placement.ordinal, candidate)),
                None => admitted.push(candidate),
            }
        }
        if graphs.is_empty() {
            return Ok((admitted, Vec::new(), false));
        }
        let (children, skipped, contended) = self.admit_graph_children(transaction, graphs).await?;
        // 没拿到锁的 root 在本次领取的后续页整图排除，否则每页都会再挑到它的 child 并被跳过；重领在新事务里重新尝试。
        for root in &skipped {
            blocked.update(*root, Some(0));
        }
        admitted.extend(children);
        Ok((admitted, skipped, contended))
    }
}

fn task_key(candidate: &ClaimCandidate) -> TaskKey {
    (
        candidate.record.admission.id.to_string(),
        const_hex::encode(candidate.incarnation),
    )
}
