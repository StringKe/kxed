use crate::state_machine::store::{
    CommitRequest, CommitResult, CreateResult, HistoryQuery, MachineRecord, StateMachineStore,
    StoreError, StoreFuture, TransitionRecord,
};
use parking_lot::RwLock;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

type EntityKey = (String, String);

#[derive(Default)]
struct Inner {
    records: HashMap<EntityKey, MachineRecord>,
    history: HashMap<EntityKey, VecDeque<TransitionRecord>>,
    idempotency: HashMap<(String, String, String), TransitionRecord>,
}

/// 进程内内存状态机存储适配器，支持完整 CAS、幂等重放与有界历史审计。
#[derive(Clone)]
pub struct MemoryStateMachineStore {
    inner: Arc<RwLock<Inner>>,
    max_history_per_entity: usize,
}

impl std::fmt::Debug for MemoryStateMachineStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MemoryStateMachineStore")
            .field("max_history_per_entity", &self.max_history_per_entity)
            .finish()
    }
}

impl Default for MemoryStateMachineStore {
    fn default() -> Self {
        Self::new(256)
    }
}

impl MemoryStateMachineStore {
    /// 按单实体最大历史条数构造内存存储适配器。
    pub fn new(max_history_per_entity: usize) -> Self {
        Self {
            inner: Arc::new(RwLock::new(Inner::default())),
            max_history_per_entity: max_history_per_entity.max(1),
        }
    }
}

impl StateMachineStore for MemoryStateMachineStore {
    fn load<'a>(
        &'a self,
        machine: &'a str,
        entity_id: &'a str,
    ) -> StoreFuture<'a, Result<Option<MachineRecord>, StoreError>> {
        let key = (machine.to_owned(), entity_id.to_owned());
        let record = self.inner.read().records.get(&key).cloned();
        Box::pin(async move { Ok(record) })
    }

    fn create_if_absent<'a>(
        &'a self,
        record: &'a MachineRecord,
    ) -> StoreFuture<'a, Result<CreateResult, StoreError>> {
        let key = (record.machine.clone(), record.entity_id.clone());
        let mut guard = self.inner.write();
        let result = if let Some(existing) = guard.records.get(&key) {
            CreateResult::AlreadyExists(existing.clone())
        } else {
            guard.records.insert(key, record.clone());
            CreateResult::Created(record.clone())
        };
        Box::pin(async move { Ok(result) })
    }

    fn compare_and_swap<'a>(
        &'a self,
        request: &'a CommitRequest,
    ) -> StoreFuture<'a, Result<CommitResult, StoreError>> {
        let key = (
            request.next_record.machine.clone(),
            request.next_record.entity_id.clone(),
        );
        let mut guard = self.inner.write();
        if let Some(idem_key) = &request.transition.idempotency_key {
            let lookup = (key.0.clone(), key.1.clone(), idem_key.clone());
            if let Some(existing) = guard.idempotency.get(&lookup).cloned() {
                return Box::pin(async move { Ok(CommitResult::IdempotentReplay(existing)) });
            }
        }
        let Some(current) = guard.records.get(&key) else {
            return Box::pin(async { Ok(CommitResult::NotFound) });
        };
        if current.version != request.expected_version {
            let actual = current.version;
            return Box::pin(async move { Ok(CommitResult::VersionConflict { actual }) });
        }
        guard
            .records
            .insert(key.clone(), request.next_record.clone());
        let entries = guard.history.entry(key.clone()).or_default();
        entries.push_front(request.transition.clone());
        while entries.len() > self.max_history_per_entity {
            entries.pop_back();
        }
        if let Some(idem_key) = &request.transition.idempotency_key {
            guard
                .idempotency
                .insert((key.0, key.1, idem_key.clone()), request.transition.clone());
        }
        let committed = request.next_record.clone();
        Box::pin(async move { Ok(CommitResult::Committed(committed)) })
    }

    fn history<'a>(
        &'a self,
        query: &'a HistoryQuery,
    ) -> StoreFuture<'a, Result<Vec<TransitionRecord>, StoreError>> {
        let key = (query.machine.clone(), query.entity_id.clone());
        let guard = self.inner.read();
        let records = guard
            .history
            .get(&key)
            .map(|entries| {
                entries
                    .iter()
                    .filter(|entry| {
                        query
                            .before_version
                            .is_none_or(|before| entry.version < before)
                    })
                    .take(query.limit)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        Box::pin(async move { Ok(records) })
    }

    fn find_by_idempotency<'a>(
        &'a self,
        machine: &'a str,
        entity_id: &'a str,
        key: &'a str,
    ) -> StoreFuture<'a, Result<Option<TransitionRecord>, StoreError>> {
        let lookup = (machine.to_owned(), entity_id.to_owned(), key.to_owned());
        let found = self.inner.read().idempotency.get(&lookup).cloned();
        Box::pin(async move { Ok(found) })
    }
}
