//! 无状态 SSO 跨应用退出与吊销校验（方案 D：Mesh RPC 短缓存 + Hub Push 即时驱逐 + fail-closed）。
#![cfg_attr(not(feature = "mesh"), allow(dead_code))]

mod in_flight;
mod protocol;
#[cfg(feature = "mesh")]
pub(crate) mod wire;

pub(crate) use protocol::{
    RevocationVerdict, SsoCheckRevocationRequest, SsoCheckRevocationResponse, SsoRevokedEvent,
};
#[cfg(feature = "mesh")]
pub(crate) use protocol::{
    SsoEndSessionRequest, SsoEndSessionResponse, MESH_METHOD_SSO_CHECK_REVOCATION,
    MESH_METHOD_SSO_END_SESSION, MESH_TOPIC_SSO_REVOKED,
};

use super::{now_unix, StatelessSsoClaims};
use crate::livecell::fly::sso_revocation::{FlySsoRevocationConfig, SsoUnavailablePolicy};
use kxed_core::auth::BoxFuture;
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, RwLock};
use tokio::sync::watch;

const MAX_ACTIVE_CACHE_ENTRIES: usize = 8_192;
const MAX_REVOKED_ENTRIES: usize = 8_192;

type VerdictFn = dyn Fn(&StatelessSsoClaims) -> BoxFuture<'static, RevocationVerdict> + Send + Sync;

/// Spoke 经 Mesh 向 Hub 查询吊销结论的钩子。
#[derive(Clone)]
pub(crate) struct MeshRevocationHook(pub(crate) Arc<VerdictFn>);

type CacheKey = (String, Option<String>, i64);

#[derive(Default)]
struct CacheState {
    active: HashMap<CacheKey, i64>,
    revoked_tickets: HashMap<CacheKey, i64>,
    revoked_sessions: HashMap<(String, String), i64>,
    revoked_before: HashMap<String, i64>,
    in_flight: HashMap<CacheKey, watch::Receiver<Option<RevocationVerdict>>>,
}

/// Spoke 侧吊销缓存：热路径 0ms 读内存，未命中经 single-flight 合并为单次 RPC，收到 Push 立即驱逐。
pub(crate) struct SpokeRevocationCache {
    cache_ttl_secs: i64,
    on_hub_unavailable: SsoUnavailablePolicy,
    state: RwLock<CacheState>,
}

impl SpokeRevocationCache {
    pub(crate) fn new(config: &FlySsoRevocationConfig) -> Self {
        Self {
            cache_ttl_secs: i64::try_from(config.cache_ttl_secs).unwrap_or(15),
            on_hub_unavailable: config.on_hub_unavailable,
            state: RwLock::new(CacheState::default()),
        }
    }

    /// 处理 Hub 主动推送的吊销事件，立即驱逐本地 active 缓存并写入本地吊销表。
    pub(crate) fn apply_push(&self, event: SsoRevokedEvent) {
        let now = now_unix().unwrap_or(0);
        let Ok(mut state) = self.state.write() else {
            return;
        };
        match event {
            SsoRevokedEvent::SessionRevoked {
                user_id,
                session_id,
                exp,
            } => {
                if state.revoked_sessions.len() >= MAX_REVOKED_ENTRIES {
                    state.revoked_sessions.retain(|_, expiry| *expiry > now);
                }
                if state.revoked_sessions.len() >= MAX_REVOKED_ENTRIES {
                    state.revoked_sessions.clear();
                }
                let effective_exp = exp.max(now.saturating_add(self.cache_ttl_secs.max(60)));
                state
                    .revoked_sessions
                    .insert((user_id.clone(), session_id.clone()), effective_exp);
                state.active.retain(|(uid, sid, _), _| {
                    !(uid == &user_id && sid.as_deref() == Some(session_id.as_str()))
                });
            }
            SsoRevokedEvent::UserRevokedBefore {
                user_id,
                revoked_before,
            } => {
                let entry = state
                    .revoked_before
                    .entry(user_id.clone())
                    .or_insert(revoked_before);
                if revoked_before > *entry {
                    *entry = revoked_before;
                }
                state
                    .active
                    .retain(|(uid, _, iat), _| !(uid == &user_id && *iat <= revoked_before));
            }
        }
    }

    fn check_local(&self, claims: &StatelessSsoClaims, now: i64) -> Option<bool> {
        let state = self.state.read().ok()?;
        if let Some(&water) = state.revoked_before.get(&claims.user_id) {
            if claims.issued_at <= water {
                return Some(true);
            }
        }
        if let Some(sid) = claims.session_id.as_deref() {
            if let Some(&exp) = state
                .revoked_sessions
                .get(&(claims.user_id.clone(), sid.to_owned()))
            {
                if exp > now {
                    return Some(true);
                }
            }
        }
        let key = cache_key(claims);
        if let Some(&until) = state.revoked_tickets.get(&key) {
            if now < until {
                return Some(true);
            }
        }
        if self.cache_ttl_secs > 0 {
            if let Some(&valid_until) = state.active.get(&key) {
                if now < valid_until {
                    return Some(false);
                }
            }
        }
        None
    }

    fn record_remote(
        &self,
        claims: &StatelessSsoClaims,
        revoked: bool,
        session_revoked: bool,
        now: i64,
    ) {
        let Ok(mut state) = self.state.write() else {
            return;
        };
        let key = cache_key(claims);
        if revoked {
            if session_revoked {
                if let Some(sid) = claims.session_id.as_deref() {
                    if state.revoked_sessions.len() >= MAX_REVOKED_ENTRIES {
                        state.revoked_sessions.retain(|_, expiry| *expiry > now);
                    }
                    if state.revoked_sessions.len() >= MAX_REVOKED_ENTRIES {
                        state.revoked_sessions.clear();
                    }
                    state
                        .revoked_sessions
                        .insert((claims.user_id.clone(), sid.to_owned()), claims.exp);
                }
            } else if self.cache_ttl_secs > 0 {
                if state.revoked_tickets.len() >= MAX_REVOKED_ENTRIES {
                    state.revoked_tickets.retain(|_, expiry| *expiry > now);
                }
                if state.revoked_tickets.len() >= MAX_REVOKED_ENTRIES {
                    state.revoked_tickets.clear();
                }
                let until = now.saturating_add(self.cache_ttl_secs).min(claims.exp);
                if until > now {
                    state.revoked_tickets.insert(key.clone(), until);
                }
            }
            state.active.remove(&key);
        } else if self.cache_ttl_secs > 0 {
            if state.active.len() >= MAX_ACTIVE_CACHE_ENTRIES {
                state.active.retain(|_, valid_until| *valid_until > now);
            }
            if state.active.len() >= MAX_ACTIVE_CACHE_ENTRIES {
                state.active.clear();
            }
            let valid_until = now.saturating_add(self.cache_ttl_secs).min(claims.exp);
            if valid_until > now {
                state.active.insert(key, valid_until);
            }
        }
    }

    /// 校验票据是否已吊销：先查本地吊销表与 active 缓存，未命中经 single-flight 调用远程 `fetch`。
    pub(crate) async fn check_with<F, Fut>(
        &self,
        claims: &StatelessSsoClaims,
        fetch: F,
    ) -> RevocationVerdict
    where
        F: FnOnce(SsoCheckRevocationRequest) -> Fut,
        Fut: Future<Output = Result<SsoCheckRevocationResponse, String>>,
    {
        let now = now_unix().unwrap_or(0);
        if let Some(decision) = self.check_local(claims, now) {
            return RevocationVerdict::of(decision);
        }
        let key = cache_key(claims);
        let fallback = match self.on_hub_unavailable {
            SsoUnavailablePolicy::FailClosed => RevocationVerdict::Unavailable,
            SsoUnavailablePolicy::FailOpen => RevocationVerdict::Active,
        };
        let guard = loop {
            let (tx, mut rx) = {
                let Ok(mut state) = self.state.write() else {
                    return fallback;
                };
                if let Some(existing) = state.in_flight.get(&key) {
                    (None, existing.clone())
                } else {
                    let (tx, rx) = watch::channel(None);
                    state.in_flight.insert(key.clone(), rx.clone());
                    (Some(tx), rx)
                }
            };
            if let Some(tx) = tx {
                break in_flight::InFlightGuard::new(&self.state, key, tx);
            }
            while rx.borrow().is_none() {
                if rx.changed().await.is_err() {
                    break;
                }
            }
            // 通道关闭却没有结论说明发起方被取消，条目已被它的守卫摘掉，重新竞争发起。
            let verdict = *rx.borrow();
            if let Some(verdict) = verdict {
                return verdict;
            }
        };
        let req = SsoCheckRevocationRequest::from_claims(claims);
        let outcome = fetch(req).await;
        let verdict = match outcome {
            Ok(resp) => {
                let now = now_unix().unwrap_or(now);
                self.record_remote(claims, resp.revoked, resp.session_revoked, now);
                RevocationVerdict::of(resp.revoked)
            }
            Err(error) => {
                tracing::warn!(
                    target: "kxed::livecell::sso",
                    user_id = %claims.user_id,
                    policy = ?self.on_hub_unavailable,
                    %error,
                    "SSO revocation check against Hub failed"
                );
                fallback
            }
        };
        guard.finish(verdict);
        verdict
    }
}

fn cache_key(claims: &StatelessSsoClaims) -> CacheKey {
    (
        claims.user_id.clone(),
        claims.session_id.clone(),
        claims.issued_at,
    )
}

impl super::StatelessSsoRuntime {
    pub(crate) fn install_mesh_revocation_check(&self, hook: MeshRevocationHook) {
        if let Ok(mut slot) = self.mesh_revocation_check.write() {
            *slot = Some(hook);
        }
    }

    #[cfg(feature = "mesh")]
    pub(crate) fn install_hub_broadcaster(&self, broadcaster: wire::HubRevocationBroadcaster) {
        if let Ok(mut slot) = self.hub_broadcaster.write() {
            *slot = Some(broadcaster);
        }
    }

    pub(crate) fn broadcast_revoked(&self, event: SsoRevokedEvent) {
        #[cfg(feature = "mesh")]
        if let Ok(slot) = self.hub_broadcaster.read() {
            if let Some(broadcaster) = slot.as_ref() {
                broadcaster.broadcast(event);
            }
        }
        #[cfg(not(feature = "mesh"))]
        let _ = event;
    }
}
