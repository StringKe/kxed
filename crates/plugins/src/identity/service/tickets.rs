//! 主动登出、30 秒一次性跨源换票（`SessionTicket`）与近期安全复验（`RecentAuth`）。

use super::IdentityService;
use crate::identity::compat::{UtcTimestamp, generate_opaque_token, hash_token};
use crate::identity::error::IdentityError;
use crate::identity::events::IdentityEvent;
use crate::identity::model::{SessionTicket, UserSession};
use crate::identity::types::{IssueSessionOptions, IssuedSession};
use kxed_core::SecretString;
use std::time::Duration;

impl IdentityService {
    /// 主动登出单条会话（仅吊销当前 `session_id`，不破坏同浏览器其他 Realm/Guard 会话）。
    pub async fn logout_session(
        &self,
        session_id: i64,
        user_id: i64,
        realm_id: &str,
    ) -> Result<bool, IdentityError> {
        let now = UtcTimestamp::now();
        let revoked = self.store.revoke_session(session_id, "logout", now).await?;
        if revoked {
            self.metrics.record_session_revoked(realm_id, "logout", 1);
            self.events.emit(&IdentityEvent::SessionRevoked {
                realm_id: realm_id.to_owned(),
                user_id,
                session_id: Some(session_id),
                reason: "logout".to_owned(),
                occurred_at: now,
            });
        }
        Ok(revoked)
    }

    /// 签发一次性跨源换票（供 iframe / WebView / 跨子域免密跳转，单次消费绑定 `audience`）。
    /// 有效期取 `session_ticket_ttl_secs`，默认 30 秒。
    pub fn issue_session_ticket(
        &self,
        session: &UserSession,
        audience: &str,
    ) -> Result<(SecretString, UtcTimestamp), IdentityError> {
        let trimmed_aud = audience.trim();
        if trimmed_aud.is_empty() || trimmed_aud.len() > 128 {
            return Err(IdentityError::invalid_input(
                "audience",
                "ticket audience must be 1..=128 bytes",
            ));
        }
        let policy = self.session_policy_for_realm(&session.realm_id);
        let now = UtcTimestamp::now();
        let expires_at = now.checked_add(Duration::from_secs(policy.session_ticket_ttl_secs));
        let (raw, ticket_hash) =
            generate_opaque_token(Some("kxt_")).map_err(IdentityError::unavailable)?;
        let ticket = SessionTicket {
            ticket_hash: ticket_hash.clone(),
            user_id: session.user_id,
            realm_id: session.realm_id.clone(),
            source_session_id: session.id,
            audience: trimmed_aud.to_owned(),
            tenant_id: session.tenant_id.clone(),
            amr: session.amr.clone(),
            expires_at,
            consumed: false,
        };
        let mut guard = self.tickets.lock();
        guard.retain(|_, t| t.expires_at > now && !t.consumed);
        guard.insert(ticket_hash, ticket);
        Ok((raw, expires_at))
    }

    /// 一次性原子消费跨源换票并为目标域签发新会话（严格校验 `audience` 与主体活性）。
    pub async fn exchange_session_ticket(
        &self,
        raw_ticket: &str,
        expected_audience: &str,
        options: IssueSessionOptions,
    ) -> Result<IssuedSession, IdentityError> {
        let ticket_hash = hash_token(raw_ticket.trim());
        let now = UtcTimestamp::now();
        let removed = self.tickets.lock().remove(&ticket_hash);
        let Some(ticket) = removed else {
            return Err(IdentityError::InvalidChallenge);
        };
        if now >= ticket.expires_at || ticket.audience != expected_audience.trim() {
            return Err(IdentityError::InvalidChallenge);
        }
        let user = self
            .store
            .find_user_by_id(ticket.user_id)
            .await?
            .ok_or(IdentityError::InvalidChallenge)?;
        let mut opts = options;
        if opts.tenant_id.is_none() {
            opts.tenant_id = ticket.tenant_id;
        }
        if opts.amr.is_empty() {
            opts.amr = ticket.amr;
        }
        self.issue_session(&user, opts).await
    }

    /// 标记指定会话已完成近期敏感操作复验（Recent Auth）。
    pub fn mark_recent_auth(&self, session_id: i64) {
        self.recent_auth
            .lock()
            .insert(session_id, UtcTimestamp::now());
    }

    /// 校验指定会话是否仍处于近期安全复验窗口内。
    pub fn require_recent_auth(
        &self,
        session_id: i64,
        realm_id: &str,
    ) -> Result<(), IdentityError> {
        let ttl = Duration::from_secs(self.session_policy_for_realm(realm_id).recent_auth_ttl_secs);
        let now = UtcTimestamp::now();
        let valid = self
            .recent_auth
            .lock()
            .get(&session_id)
            .is_some_and(|at| now < at.checked_add(ttl));
        if valid {
            Ok(())
        } else {
            Err(IdentityError::RecentAuthRequired)
        }
    }
}
