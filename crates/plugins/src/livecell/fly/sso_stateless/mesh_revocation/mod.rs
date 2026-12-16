//! 无状态 SSO 跨应用退出与吊销校验（方案 D：Mesh RPC 短缓存 + Hub Push 即时驱逐 + fail-closed）。
#![cfg_attr(not(feature = "mesh"), allow(dead_code))]

mod in_flight;
#[cfg(feature = "mesh")]
pub(crate) mod wire;

use super::{now_unix, StatelessSsoClaims};
use crate::livecell::fly::sso_revocation::{FlySsoRevocationConfig, SsoUnavailablePolicy};
use kxed_core::auth::BoxFuture;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, RwLock};
use tokio::sync::watch;

pub(crate) const MESH_METHOD_SSO_CHECK_REVOCATION: &str = "kxed.sso.check_revocation";
pub(crate) const MESH_TOPIC_SSO_REVOKED: &str = "kxed.sso.revoked";
pub(crate) const MESH_METHOD_SSO_END_SESSION: &str = "kxed.sso.end_session";

/// Spoke 退出时上送的原始 SSO 票据；Hub 验签后只结束票据里的会话。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SsoEndSessionRequest {
    pub ticket: String,
}

/// `ended = false` 表示票据不带会话 ID，Hub 无从定位要结束的会话。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SsoEndSessionResponse {
    pub ended: bool,
}

const MAX_ACTIVE_CACHE_ENTRIES: usize = 8_192;
const MAX_REVOKED_ENTRIES: usize = 8_192;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SsoCheckRevocationRequest {
    pub user_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tenant: Option<String>,
    pub issued_at: i64,
    pub exp: i64,
}

impl SsoCheckRevocationRequest {
    pub(crate) fn from_claims(claims: &StatelessSsoClaims) -> Self {
        Self {
            user_id: claims.user_id.clone(),
            session_id: claims.session_id.clone(),
            tenant: claims.tenant.clone(),
            issued_at: claims.issued_at,
            exp: claims.exp,
        }
    }

    pub(crate) fn into_claims(self) -> StatelessSsoClaims {
        let mut claims = StatelessSsoClaims::new(self.user_id, self.issued_at, self.exp);
        if let Some(sid) = self.session_id {
            claims = claims.with_session_id(sid);
        }
        if let Some(tenant) = self.tenant {
            claims = claims.with_tenant(tenant);
        }
        claims
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SsoCheckRevocationResponse {
    pub revoked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum SsoRevokedEvent {
    SessionRevoked {
        user_id: String,
        session_id: String,
        exp: i64,
    },
    UserRevokedBefore {
        user_id: String,
        revoked_before: i64,
    },
}

/// 吊销结论。`Unavailable` 只在 `fail_closed` 下出现：Hub 失联时拒绝放行，但这不是吊销，调用方不能据此清 Cookie 或跳登录。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RevocationVerdict {
    Active,
    Revoked,
    Unavailable,
}

impl RevocationVerdict {
    fn of(revoked: bool) -> Self {
        if revoked {
            Self::Revoked
        } else {
            Self::Active
        }
    }
}

type VerdictFn = dyn Fn(&StatelessSsoClaims) -> BoxFuture<'static, RevocationVerdict> + Send + Sync;

/// Spoke 经 Mesh 向 Hub 查询吊销结论的钩子。
#[derive(Clone)]
pub(crate) struct MeshRevocationHook(pub(crate) Arc<VerdictFn>);

type CacheKey = (String, Option<String>, i64);

#[derive(Default)]
struct CacheState {
    active: HashMap<CacheKey, i64>,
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
        if self.cache_ttl_secs > 0 {
            let key = cache_key(claims);
            if let Some(&valid_until) = state.active.get(&key) {
                if now < valid_until {
                    return Some(false);
                }
            }
        }
        None
    }

    fn record_remote(&self, claims: &StatelessSsoClaims, revoked: bool, now: i64) {
        let Ok(mut state) = self.state.write() else {
            return;
        };
        if revoked {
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
            state.active.remove(&cache_key(claims));
        } else if self.cache_ttl_secs > 0 {
            if state.active.len() >= MAX_ACTIVE_CACHE_ENTRIES {
                state.active.retain(|_, valid_until| *valid_until > now);
            }
            if state.active.len() >= MAX_ACTIVE_CACHE_ENTRIES {
                state.active.clear();
            }
            let valid_until = now.saturating_add(self.cache_ttl_secs).min(claims.exp);
            if valid_until > now {
                state.active.insert(cache_key(claims), valid_until);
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
        Fut: Future<Output = Result<bool, String>>,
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
            Ok(revoked) => {
                let now = now_unix().unwrap_or(now);
                self.record_remote(claims, revoked, now);
                RevocationVerdict::of(revoked)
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
