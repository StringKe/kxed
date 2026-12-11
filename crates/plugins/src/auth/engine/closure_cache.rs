//! HTTP 请求作用域内的 Cedar 实体闭包缓存，消除单次请求内重复 `inspect` / `plan_filter` 导致的重复查库。
//! 任意实体、边、策略或同步快照写入时立即清空当前请求缓存；无请求作用域时自动退化为透传。

use crate::auth::engine::store::{EntityStore, StoredEntity};
use kxed_core::auth::{AuthzError, EntityUid};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::sync::Arc;

#[derive(Default)]
struct ClosureRequestCache {
    stores: HashMap<usize, HashMap<EntityUid, StoredEntity>>,
}

tokio::task_local! {
    static CACHE: Arc<Mutex<ClosureRequestCache>>;
}

/// 在当前异步任务上开启请求级闭包缓存作用域，随请求 future 结束自动释放。
pub(crate) async fn scope<F: Future>(future: F) -> F::Output {
    CACHE
        .scope(Arc::new(Mutex::new(ClosureRequestCache::default())), future)
        .await
}

/// 实体、边、策略或同步快照发生变更时立即清空当前请求闭包缓存。
pub(crate) fn invalidate() {
    let _ = CACHE.try_with(|cache| {
        cache.lock().stores.clear();
    });
}

fn store_key(store: &Arc<dyn EntityStore>) -> usize {
    Arc::as_ptr(store) as *const () as usize
}

/// 优先从请求级闭包缓存读取，缺失的根节点或其未缓存祖先再回源 `EntityStore::load_closure`。
pub(crate) async fn load_closure(
    store: &Arc<dyn EntityStore>,
    roots: &[EntityUid],
    now_us: i64,
) -> Result<Vec<StoredEntity>, AuthzError> {
    let Ok(cache) = CACHE.try_with(Arc::clone) else {
        return store.load_closure(roots, now_us).await;
    };

    let key = store_key(store);
    let (cached_result, missing) = {
        let guard = cache.lock();
        if let Some(entries) = guard.stores.get(&key) {
            collect_or_find_missing(entries, roots)
        } else {
            (Vec::new(), dedup_roots(roots))
        }
    };

    if missing.is_empty() {
        return Ok(cached_result);
    }

    let fetched = store.load_closure(&missing, now_us).await?;
    let mut guard = cache.lock();
    let entries = guard.stores.entry(key).or_default();
    for entity in fetched {
        entries.insert(entity.uid.clone(), entity);
    }
    let (resolved, _) = collect_or_find_missing(entries, roots);
    Ok(resolved)
}

fn dedup_roots(roots: &[EntityUid]) -> Vec<EntityUid> {
    let mut seen = HashSet::with_capacity(roots.len());
    let mut out = Vec::with_capacity(roots.len());
    for root in roots {
        if seen.insert(root.clone()) {
            out.push(root.clone());
        }
    }
    out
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
