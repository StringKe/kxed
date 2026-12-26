//! 请求/回合作用域内的身份、账户概况、租户与成员角色读缓存（含并发 in-flight 合并）。
//! 任意身份、租户、成员、凭据或会话写操作立即清空缓存并递增代际号；无作用域时直接透传底层存储。

use crate::identity::error::IdentityError;
use crate::identity::model::{TenantRecord, User};
use crate::identity::store::SharedIdentityStore;
use crate::identity::types::UserAccountSummary;
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;
use tokio::sync::watch;

type UserKey = (usize, i64);
type TenantKey = (usize, String);
type RoleKey = (usize, String, i64);

pub(crate) struct IdentityTurnCache {
    generation: u64,
    users: HashMap<UserKey, Option<User>>,
    users_in_flight: HashSet<UserKey>,
    summaries: HashMap<UserKey, UserAccountSummary>,
    summaries_in_flight: HashSet<UserKey>,
    tenants: HashMap<TenantKey, Option<TenantRecord>>,
    tenants_in_flight: HashSet<TenantKey>,
    roles: HashMap<RoleKey, Option<String>>,
    roles_in_flight: HashSet<RoleKey>,
    signal_tx: watch::Sender<u64>,
    signal_rx: watch::Receiver<u64>,
}

impl IdentityTurnCache {
    pub(crate) fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.users.clear();
        self.summaries.clear();
        self.tenants.clear();
        self.roles.clear();
        self.signal_tx.send_modify(|v| *v = v.wrapping_add(1));
    }
}

impl Default for IdentityTurnCache {
    fn default() -> Self {
        let (signal_tx, signal_rx) = watch::channel(0u64);
        Self {
            generation: 0,
            users: HashMap::new(),
            users_in_flight: HashSet::new(),
            summaries: HashMap::new(),
            summaries_in_flight: HashSet::new(),
            tenants: HashMap::new(),
            tenants_in_flight: HashSet::new(),
            roles: HashMap::new(),
            roles_in_flight: HashSet::new(),
            signal_tx,
            signal_rx,
        }
    }
}

fn store_key(store: &SharedIdentityStore) -> usize {
    Arc::as_ptr(store) as *const () as usize
}

/// 若当前任务已在回合缓存作用域内则直接复用，否则为本次调用开启临时作用域并在结束时释放。
#[cfg(feature = "livecell-fly")]
pub(crate) fn ensure_scope<F: Future>(future: F) -> impl Future<Output = F::Output> {
    if crate::auth::turn_caches::is_scoped() {
        futures_util::future::Either::Left(future)
    } else {
        futures_util::future::Either::Right(crate::auth::turn_caches::scope(future))
    }
}

enum SlotAction<V> {
    Hit(V),
    Wait(watch::Receiver<u64>),
    Fetch(u64),
}

struct InFlightGuard<K: Eq + std::hash::Hash, F: FnOnce(&mut IdentityTurnCache, &K)> {
    cache: Arc<Mutex<IdentityTurnCache>>,
    key: Option<K>,
    remove: Option<F>,
}

impl<K: Eq + std::hash::Hash, F: FnOnce(&mut IdentityTurnCache, &K)> InFlightGuard<K, F> {
    fn new(cache: Arc<Mutex<IdentityTurnCache>>, key: K, remove: F) -> Self {
        Self {
            cache,
            key: Some(key),
            remove: Some(remove),
        }
    }

    fn disarm(&mut self) {
        self.key = None;
        self.remove = None;
    }
}

impl<K: Eq + std::hash::Hash, F: FnOnce(&mut IdentityTurnCache, &K)> Drop for InFlightGuard<K, F> {
    fn drop(&mut self) {
        if let (Some(key), Some(remove)) = (self.key.take(), self.remove.take()) {
            let mut guard = self.cache.lock();
            remove(&mut guard, &key);
            guard.signal_tx.send_modify(|v| *v = v.wrapping_add(1));
        }
    }
}

pub(crate) async fn load_user(
    store: &SharedIdentityStore,
    user_id: i64,
) -> Result<Option<User>, IdentityError> {
    let Some(cache) = crate::auth::turn_caches::current_identity() else {
        return store.find_user_by_id(user_id).await;
    };
    let key = (store_key(store), user_id);
    loop {
        let action = {
            let mut guard = cache.lock();
            if let Some(found) = guard.users.get(&key) {
                SlotAction::Hit(found.clone())
            } else if guard.users_in_flight.contains(&key) {
                let mut rx = guard.signal_rx.clone();
                rx.borrow_and_update();
                SlotAction::Wait(rx)
            } else {
                guard.users_in_flight.insert(key);
                SlotAction::Fetch(guard.generation)
            }
        };
        match action {
            SlotAction::Hit(value) => return Ok(value),
            SlotAction::Wait(mut rx) => {
                let _ = rx.changed().await;
            }
            SlotAction::Fetch(started_gen) => {
                let mut inflight = InFlightGuard::new(Arc::clone(&cache), key, |c, k| {
                    c.users_in_flight.remove(k);
                });
                let fetched = store.find_user_by_id(user_id).await?;
                let mut guard = cache.lock();
                if guard.generation == started_gen {
                    guard.users.insert(key, fetched.clone());
                }
                guard.users_in_flight.remove(&key);
                inflight.disarm();
                guard.signal_tx.send_modify(|v| *v = v.wrapping_add(1));
                return Ok(fetched);
            }
        }
    }
}

pub(crate) async fn load_account_summary<F, Fut>(
    store: &SharedIdentityStore,
    user_id: i64,
    loader: F,
) -> Result<UserAccountSummary, IdentityError>
where
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<UserAccountSummary, IdentityError>>,
{
    let Some(cache) = crate::auth::turn_caches::current_identity() else {
        return loader().await;
    };
    let key = (store_key(store), user_id);
    let mut loader = Some(loader);
    loop {
        let action = {
            let mut guard = cache.lock();
            if let Some(found) = guard.summaries.get(&key) {
                SlotAction::Hit(found.clone())
            } else if guard.summaries_in_flight.contains(&key) {
                let mut rx = guard.signal_rx.clone();
                rx.borrow_and_update();
                SlotAction::Wait(rx)
            } else {
                guard.summaries_in_flight.insert(key);
                SlotAction::Fetch(guard.generation)
            }
        };
        match action {
            SlotAction::Hit(value) => return Ok(value),
            SlotAction::Wait(mut rx) => {
                let _ = rx.changed().await;
            }
            SlotAction::Fetch(started_gen) => {
                let mut inflight = InFlightGuard::new(Arc::clone(&cache), key, |c, k| {
                    c.summaries_in_flight.remove(k);
                });
                let Some(load_fn) = loader.take() else {
                    unreachable!("account summary loader called at most once");
                };
                let fetched = load_fn().await?;
                let mut guard = cache.lock();
                if guard.generation == started_gen {
                    guard.users.insert(key, Some(fetched.user.clone()));
                    guard.summaries.insert(key, fetched.clone());
                }
                guard.summaries_in_flight.remove(&key);
                inflight.disarm();
                guard.signal_tx.send_modify(|v| *v = v.wrapping_add(1));
                return Ok(fetched);
            }
        }
    }
}

pub(crate) async fn load_tenant(
    store: &SharedIdentityStore,
    tenant_id: &str,
) -> Result<Option<TenantRecord>, IdentityError> {
    let Some(cache) = crate::auth::turn_caches::current_identity() else {
        return store.find_tenant(tenant_id).await;
    };
    let key = (store_key(store), tenant_id.to_owned());
    loop {
        let action = {
            let mut guard = cache.lock();
            if let Some(found) = guard.tenants.get(&key) {
                SlotAction::Hit(found.clone())
            } else if guard.tenants_in_flight.contains(&key) {
                let mut rx = guard.signal_rx.clone();
                rx.borrow_and_update();
                SlotAction::Wait(rx)
            } else {
                guard.tenants_in_flight.insert(key.clone());
                SlotAction::Fetch(guard.generation)
            }
        };
        match action {
            SlotAction::Hit(value) => return Ok(value),
            SlotAction::Wait(mut rx) => {
                let _ = rx.changed().await;
            }
            SlotAction::Fetch(started_gen) => {
                let mut inflight = InFlightGuard::new(Arc::clone(&cache), key.clone(), |c, k| {
                    c.tenants_in_flight.remove(k);
                });
                let fetched = store.find_tenant(tenant_id).await?;
                let mut guard = cache.lock();
                if guard.generation == started_gen {
                    guard.tenants.insert(key.clone(), fetched.clone());
                }
                guard.tenants_in_flight.remove(&key);
                inflight.disarm();
                guard.signal_tx.send_modify(|v| *v = v.wrapping_add(1));
                return Ok(fetched);
            }
        }
    }
}

pub(crate) async fn load_role(
    store: &SharedIdentityStore,
    tenant_id: &str,
    user_id: i64,
) -> Result<Option<String>, IdentityError> {
    let Some(cache) = crate::auth::turn_caches::current_identity() else {
        return Ok(store
            .find_active_membership(tenant_id, user_id)
            .await?
            .map(|m| m.role));
    };
    let key = (store_key(store), tenant_id.to_owned(), user_id);
    loop {
        let action = {
            let mut guard = cache.lock();
            if let Some(found) = guard.roles.get(&key) {
                SlotAction::Hit(found.clone())
            } else if guard.roles_in_flight.contains(&key) {
                let mut rx = guard.signal_rx.clone();
                rx.borrow_and_update();
                SlotAction::Wait(rx)
            } else {
                guard.roles_in_flight.insert(key.clone());
                SlotAction::Fetch(guard.generation)
            }
        };
        match action {
            SlotAction::Hit(value) => return Ok(value),
            SlotAction::Wait(mut rx) => {
                let _ = rx.changed().await;
            }
            SlotAction::Fetch(started_gen) => {
                let mut inflight = InFlightGuard::new(Arc::clone(&cache), key.clone(), |c, k| {
                    c.roles_in_flight.remove(k);
                });
                let fetched = store
                    .find_active_membership(tenant_id, user_id)
                    .await?
                    .map(|m| m.role);
                let mut guard = cache.lock();
                if guard.generation == started_gen {
                    guard.roles.insert(key.clone(), fetched.clone());
                }
                guard.roles_in_flight.remove(&key);
                inflight.disarm();
                guard.signal_tx.send_modify(|v| *v = v.wrapping_add(1));
                return Ok(fetched);
            }
        }
    }
}
