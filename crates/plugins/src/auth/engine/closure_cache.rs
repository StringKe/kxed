//! HTTP 请求作用域内的 Cedar 实体闭包缓存（含 in-flight 合并与负缓存）与授权决策审计去重。
//! 任意实体、边、策略或同步快照写入时立即清空当前请求缓存；无请求作用域时自动退化为透传。

use crate::auth::engine::store::{EntityStore, StoredEntity};
use kxed_core::auth::{AuthzError, EntityUid};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet, VecDeque};
#[cfg(test)]
use std::future::Future;
use std::sync::Arc;
use tokio::sync::watch;

#[derive(Hash, PartialEq, Eq)]
struct DecisionDedupKey {
    principal: EntityUid,
    action: String,
    resource: EntityUid,
    allowed: bool,
}

#[derive(Default)]
struct StoreCache {
    entries: HashMap<EntityUid, StoredEntity>,
    in_flight: HashSet<EntityUid>,
}

pub(crate) struct ClosureRequestCache {
    generation: u64,
    stores: HashMap<usize, StoreCache>,
    decisions: HashSet<DecisionDedupKey>,
    signal_tx: watch::Sender<u64>,
    signal_rx: watch::Receiver<u64>,
}

impl ClosureRequestCache {
    pub(crate) fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.stores.clear();
        self.decisions.clear();
        self.signal_tx.send_modify(|v| *v = v.wrapping_add(1));
    }
}

impl Default for ClosureRequestCache {
    fn default() -> Self {
        let (signal_tx, signal_rx) = watch::channel(0u64);
        Self {
            generation: 0,
            stores: HashMap::new(),
            decisions: HashSet::new(),
            signal_tx,
            signal_rx,
        }
    }
}

struct InFlightGuard {
    cache: Arc<Mutex<ClosureRequestCache>>,
    store_key: usize,
    uids: Vec<EntityUid>,
    armed: bool,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let mut guard = self.cache.lock();
        if let Some(store_cache) = guard.stores.get_mut(&self.store_key) {
            for uid in &self.uids {
                store_cache.in_flight.remove(uid);
            }
        }
        guard.signal_tx.send_modify(|v| *v = v.wrapping_add(1));
    }
}

/// 在当前异步任务上开启请求级闭包缓存与决策审计去重作用域，随请求 future 结束自动释放。
#[cfg(test)]
pub(crate) fn scope<F: Future>(future: F) -> impl Future<Output = F::Output> {
    crate::auth::turn_caches::scope_with(
        |caches| {
            caches.closure = Arc::new(Mutex::new(ClosureRequestCache::default()));
        },
        future,
    )
}

/// 实体、边、策略或同步快照发生变更时立即清空当前请求缓存与决策去重集合。
pub(crate) fn invalidate() {
    if let Some(cache) = crate::auth::turn_caches::current_closure() {
        cache.lock().invalidate();
    }
}

/// 请求作用域内对相同 `(principal, action, resource, allowed)` 去重，仅首次返回 `true`；
/// 无请求作用域时始终返回 `true`（保持独立调用与单元测试的全量审计语义）。
pub(crate) fn should_record_decision(
    principal: &EntityUid,
    action: &str,
    resource: &EntityUid,
    allowed: bool,
) -> bool {
    let Some(cache) = crate::auth::turn_caches::current_closure() else {
        return true;
    };
    let mut guard = cache.lock();
    guard.decisions.insert(DecisionDedupKey {
        principal: principal.clone(),
        action: action.to_owned(),
        resource: resource.clone(),
        allowed,
    })
}

fn store_key(store: &Arc<dyn EntityStore>) -> usize {
    Arc::as_ptr(store) as *const () as usize
}

/// 优先从请求级闭包缓存读取，并发缺失通过 in-flight 合并去重，仅首次回源 `EntityStore::load_closure`。
pub(crate) async fn load_closure(
    store: &Arc<dyn EntityStore>,
    roots: &[EntityUid],
    now_us: i64,
) -> Result<Vec<StoredEntity>, AuthzError> {
    if roots.is_empty() {
        return Ok(Vec::new());
    }
    let Some(cache) = crate::auth::turn_caches::current_closure() else {
        return store.load_closure(roots, now_us).await;
    };

    let key = store_key(store);
    loop {
        let next_action = {
            let mut guard = cache.lock();
            let started_gen = guard.generation;
            let store_cache = guard.stores.entry(key).or_default();
            let (cached_result, missing) = collect_or_find_missing(&store_cache.entries, roots);
            if missing.is_empty() {
                return Ok(cached_result);
            }

            let mut to_fetch = Vec::new();
            for uid in missing {
                if !store_cache.in_flight.contains(&uid) {
                    store_cache.in_flight.insert(uid.clone());
                    to_fetch.push(uid);
                }
            }

            if to_fetch.is_empty() {
                let mut rx = guard.signal_rx.clone();
                rx.borrow_and_update();
                NextAction::Wait(rx)
            } else {
                NextAction::Fetch {
                    started_gen,
                    uids: to_fetch,
                }
            }
        };

        match next_action {
            NextAction::Wait(mut rx) => {
                let _ = rx.changed().await;
            }
            NextAction::Fetch { started_gen, uids } => {
                let mut in_flight_guard = InFlightGuard {
                    cache: Arc::clone(&cache),
                    store_key: key,
                    uids: uids.clone(),
                    armed: true,
                };
                let fetched = store.load_closure(&uids, now_us).await?;
                let mut guard = cache.lock();
                if guard.generation == started_gen {
                    let store_cache = guard.stores.entry(key).or_default();
                    for entity in fetched {
                        store_cache.entries.insert(entity.uid.clone(), entity);
                    }
                    // 对未返回结果的缺失根实体写入空实体负缓存，避免重复穿透底层存储。
                    for uid in &uids {
                        store_cache
                            .entries
                            .entry(uid.clone())
                            .or_insert_with(|| StoredEntity::new(uid.clone()));
                    }
                }
                if let Some(store_cache) = guard.stores.get_mut(&key) {
                    for uid in &uids {
                        store_cache.in_flight.remove(uid);
                    }
                }
                in_flight_guard.armed = false;
                guard.signal_tx.send_modify(|v| *v = v.wrapping_add(1));
            }
        }
    }
}

enum NextAction {
    Wait(watch::Receiver<u64>),
    Fetch {
        started_gen: u64,
        uids: Vec<EntityUid>,
    },
}

fn collect_or_find_missing(
    entries: &HashMap<EntityUid, StoredEntity>,
    roots: &[EntityUid],
) -> (Vec<StoredEntity>, Vec<EntityUid>) {
    let mut visited = HashSet::with_capacity(roots.len().saturating_mul(2));
    let mut queue: VecDeque<EntityUid> = VecDeque::with_capacity(roots.len());
    for root in roots {
        if visited.insert(root.clone()) {
            queue.push_back(root.clone());
        }
    }

    let mut result = Vec::with_capacity(visited.len());
    let mut missing = Vec::new();
    while let Some(uid) = queue.pop_front() {
        if let Some(entity) = entries.get(&uid) {
            for parent in &entity.parents {
                if visited.insert(parent.clone()) {
                    queue.push_back(parent.clone());
                }
            }
            result.push(entity.clone());
        } else {
            missing.push(uid);
        }
    }
    (result, missing)
}
