//! 会话签发、单次 `JOIN` 鉴权、半程滑动续期（硬锁 `absolute_expires_at`）、单机互斥、模拟登录与 30s 跨源换票。

use super::IdentityService;
use crate::identity::compat::{generate_opaque_token, hash_token, UtcTimestamp};
use crate::identity::config::OverflowPolicy;
use crate::identity::error::IdentityError;
use crate::identity::events::IdentityEvent;
use crate::identity::model::{SessionKind, SessionWithUser, User, UserKind, UserSession};
use crate::identity::store::is_tenant_active;
use crate::identity::types::{IssueSessionOptions, IssuedSession};
use std::time::Duration;

impl IdentityService {
    /// 为活跃主体签发高熵随机令牌会话：强制校验并发上限（reject/evict_oldest/replace_all）、单机互斥与 `device_id`。
    pub async fn issue_session(
        &self,
        user: &User,
        options: IssueSessionOptions,
    ) -> Result<IssuedSession, IdentityError> {
        if !user.is_operable() {
            return Err(IdentityError::Unauthenticated(
                "user is not active".to_owned(),
            ));
        }
        if let Some(imp_id) = options.impersonator_user_id {
            let imp = self.store.find_user_by_id(imp_id).await?.ok_or_else(|| {
                IdentityError::Unauthenticated("impersonator not found".to_owned())
            })?;
            if !imp.is_operable() {
                return Err(IdentityError::Unauthenticated(
                    "impersonator is not active".to_owned(),
                ));
            }
        }
        if let Some(ref tid) = options.tenant_id {
            if let Some(tenant) = self.store.find_tenant(tid).await? {
                if !is_tenant_active(&tenant) {
                    return Err(IdentityError::TenantSuspended);
                }
            }
        }

        let policy = self.session_policy_for_realm(&user.realm_id);
        let kind = options.session_kind.unwrap_or(SessionKind::Web);
        let (idle_ttl, abs_ttl, max_concurrent, overflow, single_exclusive, bind_device) =
            if user.kind == UserKind::Guest {
                (
                    Duration::from_secs(policy.guest.idle_ttl_secs),
                    Duration::from_secs(policy.guest.absolute_ttl_secs),
                    Some(1usize),
                    OverflowPolicy::ReplaceAll,
                    false,
                    false,
                )
            } else {
                match kind {
                    SessionKind::AppDevice => (
                        policy.app_device.idle_ttl(),
                        policy.app_device.absolute_ttl(),
                        policy.app_device.max_concurrent,
                        policy.app_device.overflow_policy,
                        policy.app_device.single_device_exclusive,
                        policy.app_device.bind_device_id,
                    ),
                    SessionKind::Web | SessionKind::Refresh => (
                        policy.web.idle_ttl(),
                        policy.web.absolute_ttl(),
                        policy.web.max_concurrent,
                        policy.web.overflow_policy,
                        policy.web.single_device_exclusive,
                        false,
                    ),
                }
            };

        if bind_device
            && options
                .device_id
                .as_deref()
                .is_none_or(|d| d.trim().is_empty())
        {
            return Err(IdentityError::invalid_input(
                "device_id",
                "device_id is required for app_device session",
            ));
        }

        let now = UtcTimestamp::now();
        if single_exclusive {
            let revoked = self
                .store
                .revoke_user_sessions(user.id, Some(kind), None, "replaced", now)
                .await?;
            if revoked > 0 {
                self.metrics
                    .record_session_revoked(&user.realm_id, "replaced", revoked);
                self.events.emit(&IdentityEvent::SessionRevoked {
                    realm_id: user.realm_id.clone(),
                    user_id: user.id,
                    session_id: None,
                    reason: "replaced".to_owned(),
                    occurred_at: now,
                });
            }
        } else if let Some(limit) = max_concurrent {
            let active = self
                .store
                .list_active_sessions_by_user(user.id, now)
                .await?;
            let same_kind: Vec<_> = active
                .into_iter()
                .filter(|s| s.session_kind == kind)
                .collect();
            if same_kind.len() >= limit {
                match overflow {
                    OverflowPolicy::Reject => {
                        return Err(IdentityError::Conflict(
                            "max concurrent session limit reached".to_owned(),
                        ));
                    }
                    OverflowPolicy::EvictOldest => {
                        let evict_count = same_kind.len() - limit + 1;
                        for old in same_kind.iter().take(evict_count) {
                            let _ = self.store.revoke_session(old.id, "replaced", now).await?;
                            self.events.emit(&IdentityEvent::SessionRevoked {
                                realm_id: user.realm_id.clone(),
                                user_id: user.id,
                                session_id: Some(old.id),
                                reason: "replaced".to_owned(),
                                occurred_at: now,
                            });
                        }
                    }
                    OverflowPolicy::ReplaceAll => {
                        let _ = self
                            .store
                            .revoke_user_sessions(user.id, Some(kind), None, "replaced", now)
                            .await?;
                    }
                }
            }
        }

        let (raw_token, token_hash) =
            generate_opaque_token(None).map_err(IdentityError::unavailable)?;
        let active_single_device_key = single_exclusive
            .then(|| UserSession::make_single_device_key(&user.realm_id, kind, user.id));
        let session = UserSession {
            id: kxed_utils::id::next_id_i64(),
            user_id: user.id,
            realm_id: user.realm_id.clone(),
            session_kind: kind,
            token_hash,
            device_id: options.device_id.map(|d| d.trim().to_owned()),
            device_name: options.device_name,
            impersonator_user_id: options.impersonator_user_id,
            tenant_id: options.tenant_id,
            amr: options.amr,
            active_single_device_key,
            last_seen_ip: options.client_ip,
            last_seen_at: now,
            expires_at: now.checked_add(idle_ttl),
            absolute_expires_at: now.checked_add(abs_ttl),
            revoked_at: None,
            revoked_reason: None,
            created_at: now,
        };
        let inserted = self.store.insert_session(session).await?;
        self.metrics
            .record_session_issued(&user.realm_id, kind.as_str());
        self.events.emit(&IdentityEvent::SessionIssued {
            realm_id: user.realm_id.clone(),
            user_id: user.id,
            session_id: inserted.id,
            session_kind: kind,
            impersonator_user_id: inserted.impersonator_user_id,
            occurred_at: now,
        });
        Ok(IssuedSession {
            raw_token,
            session: inserted,
            user: user.clone(),
        })
    }

    /// 鉴权热路径：单次 `JOIN` 核对四项活性、模拟操作人双向活性、撤销水位、`device_id`、租户活性，并执行半程滑动续期。
    pub async fn authenticate_session(
        &self,
        raw_token: &str,
        expected_realm: Option<&str>,
        presented_device_id: Option<&str>,
        client_ip: Option<&str>,
    ) -> Result<SessionWithUser, IdentityError> {
        let trimmed = raw_token.trim();
        if trimmed.is_empty() || trimmed.len() < 32 {
            return Err(IdentityError::Unauthenticated(
                "invalid session token".to_owned(),
            ));
        }
        let token_hash = hash_token(trimmed);
        let loaded = if let Some(ref cache) = self.session_cache {
            if let Some(hit) = cache.get(&token_hash) {
                self.metrics.record_session_cache(true);
                Some(hit)
            } else {
                self.metrics.record_session_cache(false);
                let fetched = self
                    .store
                    .find_session_with_user_by_token_hash(&token_hash)
                    .await?;
                if let Some(ref item) = fetched {
                    cache.insert(token_hash.clone(), item.clone());
                }
                fetched
            }
        } else {
            self.store
                .find_session_with_user_by_token_hash(&token_hash)
                .await?
        };
        let Some(mut pair) = loaded else {
            return Err(IdentityError::Unauthenticated(
                "session not found".to_owned(),
            ));
        };
        let now = UtcTimestamp::now();
        if expected_realm.is_some_and(|r| pair.session.realm_id != r || pair.user.realm_id != r) {
            return Err(IdentityError::Unauthenticated(
                "session realm mismatch".to_owned(),
            ));
        }
        // 严格四项活性核验：主体未软删且 active、模拟操作人同样 active、未撤销、未超空闲与绝对上限。
        if !pair.user.is_operable() {
            return Err(IdentityError::Unauthenticated(
                "user account is inactive, erased or merged".to_owned(),
            ));
        }
        if pair.session.impersonator_user_id.is_some() {
            let imp_ok = pair.impersonator.as_ref().is_some_and(User::is_operable);
            if !imp_ok {
                return Err(IdentityError::Unauthenticated(
                    "impersonator account is no longer active".to_owned(),
                ));
            }
            if let Some(ref imp) = pair.impersonator {
                if imp
                    .revoked_before_at
                    .is_some_and(|w| pair.session.created_at <= w)
                {
                    return Err(IdentityError::Unauthenticated(
                        "impersonator sessions revoked".to_owned(),
                    ));
                }
            }
        }
        if pair.session.revoked_at.is_some() {
            return Err(IdentityError::Unauthenticated("session revoked".to_owned()));
        }
        if pair
            .user
            .revoked_before_at
            .is_some_and(|watermark| pair.session.created_at <= watermark)
        {
            return Err(IdentityError::Unauthenticated(
                "session invalidated by revocation watermark".to_owned(),
            ));
        }
        if now >= pair.session.expires_at || now >= pair.session.absolute_expires_at {
            return Err(IdentityError::AuthenticationExpired);
        }
        if let Some(ref bound_device) = pair.session.device_id {
            let matches = presented_device_id.is_some_and(|got| got.trim() == bound_device);
            if !matches {
                return Err(IdentityError::Unauthenticated(
                    "device_id mismatch".to_owned(),
                ));
            }
        }
        if let Some(ref tid) = pair.session.tenant_id {
            if let Some(tenant) = self.store.find_tenant(tid).await? {
                if !is_tenant_active(&tenant) {
                    return Err(IdentityError::TenantSuspended);
                }
            }
        }

        // 半程滑动续期（绝不越过 `absolute_expires_at`）+ `last_seen_at` 节流更新。
        let policy = self.session_policy_for_realm(&pair.user.realm_id);
        let (idle_secs, renew_pct, throttle_secs) = match pair.session.session_kind {
            SessionKind::AppDevice => (
                policy.app_device.idle_ttl_secs,
                policy.app_device.sliding_renew_percent,
                policy.web.last_seen_throttle_secs,
            ),
            _ => (
                policy.web.idle_ttl_secs,
                policy.web.sliding_renew_percent,
                policy.web.last_seen_throttle_secs,
            ),
        };
        let remaining_micros = pair
            .session
            .expires_at
            .as_unix_micros()
            .saturating_sub(now.as_unix_micros());
        let renew_threshold_micros = (idle_secs as i64)
            .saturating_mul(1_000_000)
            .saturating_mul(i64::from(renew_pct))
            / 100;
        let seen_elapsed_micros = now
            .as_unix_micros()
            .saturating_sub(pair.session.last_seen_at.as_unix_micros());
        let should_renew = remaining_micros <= renew_threshold_micros;
        let should_touch = seen_elapsed_micros >= (throttle_secs as i64) * 1_000_000;
        if should_renew || should_touch {
            let candidate_exp = if should_renew {
                now.checked_add(Duration::from_secs(idle_secs))
                    .min(pair.session.absolute_expires_at)
            } else {
                pair.session.expires_at
            };
            if self
                .store
                .touch_and_renew_session(pair.session.id, candidate_exp, now, client_ip)
                .await?
            {
                pair.session.expires_at = candidate_exp;
                pair.session.last_seen_at = now;
                if let Some(cache) = &self.session_cache {
                    cache.insert(token_hash, pair.clone());
                }
            }
        }
        Ok(pair)
    }
}
