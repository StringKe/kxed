use super::graph::blocked::BlockedChildren;
use super::graph::candidates::Placements;
use super::graph::links::{GraphKey, TaskKey};
use super::{SqlTaskStore, StoredTask, TaskClaim, TaskStoreError};
use crate::storage::{lease_millis, ClaimedTasks, RESUME_BUDGET};
use sea_orm::sea_query::Cond;
use sea_orm::DatabaseTransaction;
use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

mod candidate;
mod lease;
mod quarantine;
#[cfg(all(test, feature = "storage-sqlite"))]
mod tests;
mod window;

pub(in crate::storage::sql) use candidate::{decode_all, decode_rows};
pub(in crate::storage::sql) use quarantine::Quarantine;
pub(in crate::storage::sql) use window::{window_keys, WindowKey, WINDOW};

/// 图行锁只在其他领取者与写图行的 emit、seal、阶段推进短事务里持有；被它跳过的图在本次调用内短退避重领，
/// 仍被锁住时以 `ClaimedTasks::contended` 交给 dispatcher 按存储退避再领：触发领取的提示已被这次空领取消费。
const CONTENDED_RETRIES: u32 = 3;
const CONTENDED_BACKOFF: Duration = Duration::from_millis(2);

/// 整窗加锁的数据库在一个事务内翻页，图行锁与 child 行锁持有到提交；慢库下翻页累计耗时会让同图的其他领取者与结算一直被挡。
/// 单个领取事务翻页超过这个预算就提交已领到的租约，余下的页由新事务接着翻。
const PAGING_BUDGET: Duration = Duration::from_millis(250);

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

struct Admitted {
    candidates: Vec<ClaimCandidate>,
    skipped: Vec<GraphKey>,
    contended: bool,
    /// 本批有 child 经图行锁放行，图行锁持有到事务提交。
    rooted: bool,
}

#[derive(Default)]
struct Pass {
    leased: Vec<StoredTask>,
    contended: bool,
    /// 未领满且还有后续页时提前提交，把图行锁交还给其他领取者；余额由新事务从这里接着翻页。
    resume: Option<Cursor>,
}

/// 续领沿用上一事务的翻页位置与已确认挡住的图，不从首页重读已判定过的候选。
struct Cursor {
    size: usize,
    after: Option<WindowKey>,
    blocked: BlockedChildren,
}

impl SqlTaskStore {
    pub(super) async fn claim_records(
        &self,
        request: TaskClaim,
    ) -> Result<ClaimedTasks, TaskStoreError> {
        request.validate()?;
        let duration = lease_millis(request.lease_for)?;
        let declarations = self.unexcluded(self.without_quarantined(
            super::condition::declared(request.declarations),
            request.lease_for,
        ));
        let mut claimed = ClaimedTasks::default();
        // 空轮询只付一次无锁读，不为空集开事务、设锁等待再提交。
        if !self.has_candidate(&declarations).await? {
            return Ok(claimed);
        }
        let claim = PreparedClaim {
            declarations,
            limit: request.limit,
            owner: request.owner,
            duration,
        };
        match self.driver.group().filter(|group| group.claims()) {
            Some(group) => claimed.tasks = self.grouped_claim(group, claim).await?,
            None => claimed = self.claim_skipping_locked(claim).await?,
        }
        self.settle_exclusive(&mut claimed, request.lease_for).await;
        claimed.tasks.sort_by_key(|record| {
            let admission = &record.admission;
            (
                std::cmp::Reverse(admission.priority),
                admission.due_unix_millis,
                admission.id,
            )
        });
        Ok(claimed)
    }

    /// 已持有 SQLite 写锁的 group commit 事务内领取，候选读取与租约写入之间没有其他写者。
    pub(in crate::storage::sql) async fn claim_on(
        &self,
        transaction: &DatabaseTransaction,
        claim: &PreparedClaim,
    ) -> Result<Vec<StoredTask>, TaskStoreError> {
        self.claim_pages(transaction, claim, None, None)
            .await
            .map(|pass| pass.leased)
    }

    /// 按窗口逐页领取；窗口内的候选被图配额或其他领取者挡住时继续读下一页，直到领满、候选读完或翻页超出 `budget`。
    async fn claim_pages(
        &self,
        transaction: &DatabaseTransaction,
        claim: &PreparedClaim,
        cursor: Option<Cursor>,
        budget: Option<Duration>,
    ) -> Result<Pass, TaskStoreError> {
        let started = tokio::time::Instant::now();
        let Cursor {
            mut size,
            mut after,
            mut blocked,
        } = cursor.unwrap_or_else(|| Cursor {
            size: claim.limit * WINDOW,
            after: None,
            blocked: BlockedChildren::default(),
        });
        let eligible = self.claimable().add(claim.declarations.clone());
        let mut pass = Pass::default();
        let leased = &mut pass.leased;
        let mut rooted = false;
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
                // 本次读取中被隔离的损坏行与被拒绝的候选一样让出名额，同页后面的键继续尝试。
                let isolated = keys
                    .iter()
                    .any(|key| self.quarantine.holds_task(&window_task(key)));
                let admitted = self
                    .admit_candidates(transaction, candidates, &placements, &mut blocked)
                    .await?;
                pass.contended |= admitted.contended;
                rooted |= admitted.rooted;
                let rejected = isolated || admitted.candidates.len() < picked.len();
                let skipped = admitted.skipped;
                leased.extend(
                    self.lease_candidates(
                        transaction,
                        admitted.candidates,
                        claim.owner,
                        claim.duration,
                    )
                    .await?,
                );
                if !rejected {
                    break;
                }
                keys.retain(|key| {
                    let task = window_task(key);
                    !picked.contains(&task)
                        && !self.quarantine.holds_task(&task)
                        && placements.get(&task).is_none_or(|placement| {
                            !skipped.contains(&(placement.root, placement.incarnation))
                        })
                });
            }
            if window.len() < size || leased.len() >= claim.limit {
                break;
            }
            // 不整窗加锁时每页只推进几十行，图行锁若一直持有到最后一页，同图的其他领取者整轮都被跳过。
            let exhausted = budget.is_some_and(|budget| started.elapsed() >= budget);
            if exhausted || (rooted && !self.driver.locks_whole_window()) {
                pass.resume = Some(Cursor {
                    size,
                    after: Some(last),
                    blocked,
                });
                break;
            }
            after = Some(last);
            if self.driver.locks_whole_window() {
                size = size.max((size * 2).min(GROWN_WINDOW));
            }
        }
        Ok(pass)
    }

    async fn claim_skipping_locked(
        &self,
        mut claim: PreparedClaim,
    ) -> Result<ClaimedTasks, TaskStoreError> {
        let limit = claim.limit;
        let started = tokio::time::Instant::now();
        let mut claimed = Vec::new();
        let mut interrupted = None;
        let mut attempt = 0;
        let mut cursor = None;
        let mut contended = false;
        loop {
            claim.limit = limit - claimed.len();
            let pass = match self.claim_once(&claim, cursor.take()).await {
                Ok(pass) => pass,
                // 已提交的租约必须交给调用方执行，不能因为后续重领失败而丢到过期。
                Err(error) if !claimed.is_empty() => {
                    interrupted = Some(error);
                    break;
                }
                Err(error) => return Err(error),
            };
            contended = pass.contended;
            // 续领的事务至少推进一页，候选页读完或调用方放弃时结束；领到租约后受 `RESUME_BUDGET` 约束。
            claimed.extend(pass.leased);
            if claimed.len() >= limit || (!claimed.is_empty() && started.elapsed() >= RESUME_BUDGET)
            {
                break;
            }
            if pass.resume.is_some() {
                cursor = pass.resume;
                continue;
            }
            if !pass.contended || attempt == CONTENDED_RETRIES {
                break;
            }
            attempt += 1;
            tokio::time::sleep(CONTENDED_BACKOFF * (1 << (attempt - 1))).await;
        }
        Ok(ClaimedTasks {
            contended: contended && claimed.len() < limit,
            tasks: claimed,
            interrupted,
            skipped: Vec::new(),
        })
    }

    async fn claim_once(
        &self,
        claim: &PreparedClaim,
        cursor: Option<Cursor>,
    ) -> Result<Pass, TaskStoreError> {
        let transaction = self.begin_locked_read().await?;
        let result = self
            .claim_pages(&transaction, claim, cursor, Some(PAGING_BUDGET))
            .await;
        match result {
            Ok(claimed) => {
                transaction
                    .commit()
                    .await
                    .map_err(|error| self.acquire_or_unavailable(error))?;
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
    ) -> Result<Admitted, TaskStoreError> {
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
            return Ok(Admitted {
                candidates: admitted,
                skipped: Vec::new(),
                contended: false,
                rooted: false,
            });
        }
        let (children, skipped, contended) = self.admit_graph_children(transaction, graphs).await?;
        // 没拿到图行锁的 root 在本次领取的后续页整图排除，否则每页都会再挑到它的 child 并被跳过；重领在新事务里重新尝试。
        for root in &skipped {
            blocked.update(*root, Some(0));
        }
        let rooted = !children.is_empty();
        admitted.extend(children);
        Ok(Admitted {
            candidates: admitted,
            skipped,
            contended,
            rooted,
        })
    }
}

fn window_task(key: &WindowKey) -> TaskKey {
    (key.id.clone(), key.incarnation.clone())
}

fn task_key(candidate: &ClaimCandidate) -> TaskKey {
    (
        candidate.record.admission.id.to_string(),
        const_hex::encode(candidate.incarnation),
    )
}
