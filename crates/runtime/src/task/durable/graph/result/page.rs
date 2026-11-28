use super::GraphExecution;
use crate::task::capacity::ByteLease;
use crate::task::durable::envelope::MAX_ENVELOPE_OVERHEAD;
use crate::task::storage::{
    GraphChildrenQuery, StoredGraphChild, TaskStoreError, MAX_STORE_CLAIM_BATCH,
};

#[derive(Default)]
pub(super) struct Children {
    after: Option<u32>,
    pending: std::vec::IntoIter<StoredGraphChild>,
    memory: Option<ByteLease>,
    ended: bool,
}

impl Children {
    pub(super) async fn next(
        &mut self,
        root: &GraphExecution,
    ) -> Result<Option<StoredGraphChild>, TaskStoreError> {
        if !root.lease.is_live() {
            return Err(TaskStoreError::Unavailable);
        }
        if self.pending.len() == 0 && !self.ended {
            self.memory.take();
            let (limit, memory) = reserve(root)?;
            let query = GraphChildrenQuery {
                root: root.lease.token,
                after: self.after,
                limit,
            };
            let Some(page) = root
                .request(|| root.lease.store.graph_children(query))
                .await?
            else {
                root.lease.revoke();
                return Err(TaskStoreError::Unavailable);
            };
            let first = self.after.map_or(0, |ordinal| u64::from(ordinal) + 1);
            if page.len() > limit
                || page.iter().enumerate().any(|(offset, child)| {
                    u64::from(child.ordinal) != first + offset as u64
                        || !child.task.status.is_terminal()
                        // 注册时已拒绝声明死信的 child，读到 `Dead` 只能是记录被改写。
                        || child.task.status == crate::task::TaskStatus::Dead
                        || child.task.admission.task_type != root.child.declaration
                        || child.task.admission.input.len()
                            > root.child.input_limit + MAX_ENVELOPE_OVERHEAD
                        || child
                            .task
                            .result
                            .as_ref()
                            .is_none_or(|result| result.len() > root.child.result_limit)
                })
            {
                return Err(root.fail(TaskStoreError::CorruptRecord));
            }
            self.ended = page.is_empty();
            self.pending = page.into_iter();
            self.memory = memory;
        }
        let child = self.pending.next();
        if let Some(child) = &child {
            self.after = Some(child.ordinal);
        }
        if self.pending.len() == 0 {
            // root 的基础预算保留当前返回值，额外页预算只覆盖尚未消费的结果。
            self.pending = Vec::new().into_iter();
            self.memory.take();
        }
        Ok(child)
    }
}

fn reserve(root: &GraphExecution) -> Result<(usize, Option<ByteLease>), TaskStoreError> {
    let bytes = root
        .child
        .input_limit
        .checked_add(MAX_ENVELOPE_OVERHEAD)
        .and_then(|bytes| bytes.checked_add(root.child.result_limit))
        .and_then(|bytes| bytes.checked_add(std::mem::size_of::<StoredGraphChild>()))
        .and_then(|bytes| bytes.checked_add(crate::task::MAX_TASK_KEY_BYTES))
        .and_then(|bytes| bytes.checked_add(root.child.declaration.name.len()))
        .ok_or(TaskStoreError::InvalidRecord)?;
    Ok(reserve_page(
        &root.shared.graph_bytes_pool,
        bytes,
        root.definition()?.max_children as usize,
    ))
}

fn reserve_page(
    pool: &crate::task::capacity::BytePool,
    bytes: usize,
    children: usize,
) -> (usize, Option<ByteLease>) {
    let mut extra = children.min(MAX_STORE_CLAIM_BATCH).saturating_sub(1);
    while extra > 0 {
        if let Some(memory) = bytes
            .checked_mul(extra)
            .and_then(|bytes| pool.try_acquire(bytes))
        {
            return (extra + 1, Some(memory));
        }
        extra /= 2;
    }
    // 多个 root 已占满预算时仍可逐项推进，不等待额外内存形成相互阻塞。
    (1, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::capacity::BytePool;

    #[test]
    fn prefetch_respects_shared_capacity_and_keeps_full_pool_progressing() {
        let pool = BytePool::new(8192);
        let occupied = pool.try_acquire(8192).unwrap();
        let (limit, memory) = reserve_page(&pool, 1024, 64);
        assert_eq!(limit, 1);
        assert!(memory.is_none());
        drop(occupied);
        let (limit, memory) = reserve_page(&pool, 1024, 64);
        assert!(limit > 1 && limit <= 9);
        let memory = memory.unwrap();
        assert_eq!(memory.bytes(), (limit - 1) * 1024);
        assert!(pool.try_acquire(8192 - memory.bytes() + 1).is_none());
        drop(memory);
        assert!(pool.try_acquire(8192).is_some());
    }
}
