//! 主动登出、30 秒一次性跨源换票（`SessionTicket`）与近期安全复验（`RecentAuth`）。

use super::IdentityService;
use crate::identity::compat::{UtcTimestamp, generate_opaque_token, hash_token};
use crate::identity::error::IdentityError;
use crate::identity::events::IdentityEvent;
use crate::identity::factors::OtpPurpose;
use crate::identity::model::{
    CredentialStatus, CredentialType, IdentityStatus, IdentityType, SessionTicket, UserIdentity,
    UserSession,
};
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

    /// 一次性原子消费跨源换票并为目标域签发新会话（严格校验 `audience`、主体活性与来源会话）。
    /// 来源会话已登出、过期或被撤销水位淘汰时拒绝：否则吊销前签的票据还能换出新会话。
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
        let source = self
            .store
            .find_session_by_id(ticket.source_session_id)
            .await?
            .ok_or(IdentityError::InvalidChallenge)?;
        if source.revoked_at.is_some()
            || now >= source.expires_at
            || now >= source.absolute_expires_at
            || user
                .revoked_before_at
                .is_some_and(|watermark| source.created_at < watermark)
        {
            return Err(IdentityError::InvalidChallenge);
        }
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
    /// 顺手清掉过期记录；各 Realm 的有效期不同，按最长的算。
    pub fn mark_recent_auth(&self, session_id: i64) {
        let policy = &self.config.policy;
        let longest = policy
            .realms
            .values()
            .filter_map(|realm| realm.sessions.as_ref())
            .map(|sessions| sessions.recent_auth_ttl_secs)
            .fold(policy.sessions.recent_auth_ttl_secs, u64::max);
        let now = UtcTimestamp::now();
        let mut guard = self.recent_auth.lock();
        guard.retain(|_, at| now < at.checked_add(Duration::from_secs(longest)));
        guard.insert(session_id, now);
    }

    /// 账号有确认手段（密码、两步验证、可收验证码的手机或邮箱）时要求近期验证。
    /// 一样都没有的放行：否则只用第三方登录的账号和游客永远绑不上第一种。
    pub(crate) async fn require_recent_auth_if_confirmable(
        &self,
        session: &UserSession,
    ) -> Result<(), IdentityError> {
        let Err(required) = self.require_recent_auth(session.id, &session.realm_id) else {
            return Ok(());
        };
        if self.has_password_or_totp(session.user_id).await?
            || (self.otp.config().enabled
                && !self.verified_contacts(session.user_id).await?.is_empty())
        {
            return Err(required);
        }
        Ok(())
    }

    async fn has_password_or_totp(&self, user_id: i64) -> Result<bool, IdentityError> {
        let creds = self
            .store
            .list_credentials_by_user(user_id, None, Some(CredentialStatus::Active))
            .await?;
        Ok(creds.iter().any(|c| {
            matches!(
                c.credential_type,
                CredentialType::Password | CredentialType::Totp
            )
        }))
    }

    /// 能用来确认本人的手机与邮箱：未验证的标识可能是填错的或别人的，不算。
    async fn verified_contacts(&self, user_id: i64) -> Result<Vec<UserIdentity>, IdentityError> {
        let mut rows = self
            .store
            .list_identities_by_user(user_id, Some(IdentityStatus::Active))
            .await?;
        rows.retain(|row| {
            row.verified_at.is_some()
                && matches!(row.identity_type, IdentityType::Phone | IdentityType::Email)
        });
        Ok(rows)
    }

    /// 核销发到本人已验证手机或邮箱的 `RecentAuth` 验证码；设过密码或两步验证的账号不能改用验证码绕过。
    /// 输错计入账户退避：单个验证码的次数上限会随重新发码清零，挡不住反复发码来猜。
    pub(crate) async fn verify_recent_auth_otp(
        &self,
        user_id: i64,
        identity_id: i64,
        code: &str,
    ) -> Result<(), IdentityError> {
        if self.has_password_or_totp(user_id).await? {
            return Err(IdentityError::Forbidden(
                "account must confirm with password or totp_code".to_owned(),
            ));
        }
        let target = self
            .verified_contacts(user_id)
            .await?
            .iter()
            .filter(|row| row.id == identity_id)
            .find_map(|row| {
                let key = row.identifier_key.as_deref()?;
                Some(format!("{}|{}|{key}", row.scope_key, row.identity_type))
            })
            .ok_or_else(|| {
                IdentityError::NotFound("verified phone or email not found".to_owned())
            })?;
        self.rate_limiter
            .check_login_attempt(None, "otp", Some(user_id))?;
        let verified = self
            .otp
            .verify_and_consume(OtpPurpose::RecentAuth, &target, code)
            .await;
        match verified {
            Ok(_) => self.rate_limiter.clear_user_failures(user_id),
            Err(IdentityError::InvalidChallenge | IdentityError::RateLimited { .. }) => {
                self.rate_limiter.record_user_failure(user_id);
            }
            Err(_) => {}
        }
        verified.map(drop)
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
