//! 密码登录（含单框多标识自动解析、`DUMMY_HASH` 防枚举、自动哈希升级、分层限流）与半认证挑战。

mod challenge;

use super::{CHALLENGE_TOKEN_PURPOSE, IdentityService};
use crate::identity::compat::UtcTimestamp;
use crate::identity::error::IdentityError;
use crate::identity::events::IdentityEvent;
use crate::identity::hooks::{AuthActionKind, RiskDecision};
use crate::identity::model::{
    ChallengeTokenPayload, CredentialStatus, CredentialType, IdentityStatus, IdentityType,
    RequiredAction, SessionKind, User,
};
use crate::identity::normalize::normalize_identifier;
use crate::identity::types::{
    AutoPasswordLoginRequest, IssueSessionOptions, LoginOutcome, PasswordLoginRequest,
};
use kxed_core::SecretString;
use std::net::IpAddr;
use std::time::Duration;

pub(super) const CHALLENGE_TTL: Duration = Duration::from_secs(300);

impl IdentityService {
    /// 密码登录：含规范化、三维分层限流、`DUMMY_HASH` 防枚举、自动哈希升级与半认证合规挑战。
    pub async fn login_with_password(
        &self,
        req: PasswordLoginRequest,
    ) -> Result<LoginOutcome, IdentityError> {
        let rule = self
            .config
            .policy
            .rule_for_realm(&req.realm_id, &req.identity_type)
            .filter(|r| r.enabled)
            .ok_or_else(|| IdentityError::FeatureDisabled(req.identity_type.as_db_str()))?;
        let norm = normalize_identifier(&req.identity_type, &req.identifier)?;
        let scope_key = rule
            .scope
            .resolve(&req.realm_id, req.scope_override.as_deref());
        let scope_id_key = format!("{scope_key}|{}|{}", req.identity_type, norm.key);
        self.rate_limiter
            .check_login_attempt(req.risk.client_ip, &scope_id_key, None)?;

        let risk_actions = self.check_login_risk(&req.risk).await?;

        let found_identity = self
            .store
            .find_identity_by_key(&scope_key, &req.identity_type, &norm.key)
            .await?;
        let Some(identity) = found_identity.filter(|i| i.status == IdentityStatus::Active) else {
            return self.dummy_fail_login(&req.realm_id, &req.password, "not_found", None);
        };
        if identity.identity_type.requires_ownership_verification()
            && identity.verified_at.is_none()
        {
            return self.dummy_fail_login(
                &req.realm_id,
                &req.password,
                "unverified_identity",
                None,
            );
        }
        self.rate_limiter
            .check_login_attempt(None, &scope_id_key, Some(identity.user_id))?;

        let Some(user) = self.store.find_user_by_id(identity.user_id).await? else {
            return self.dummy_fail_login(&req.realm_id, &req.password, "not_found", None);
        };
        if user.realm_id != req.realm_id || !user.is_operable() {
            return self.dummy_fail_login(
                &req.realm_id,
                &req.password,
                "inactive_user",
                Some("account is inactive"),
            );
        }

        self.verify_and_complete_password_login(
            &req.realm_id,
            user,
            Some(req.identity_type),
            &req.password,
            req.session,
            risk_actions,
            req.risk.client_ip,
        )
        .await
    }

    /// 单输入框密码登录：按本 Realm 策略已启用标识的确定顺序解析，失败统一走单次 `DUMMY_HASH` 与同错误码防枚举。
    pub async fn login_with_password_auto(
        &self,
        req: AutoPasswordLoginRequest,
    ) -> Result<LoginOutcome, IdentityError> {
        let enabled_types = self.config.policy.enabled_login_identifiers(&req.realm_id);
        if enabled_types.is_empty() {
            return Err(IdentityError::FeatureDisabled("password_login".to_owned()));
        }

        let mut candidates = Vec::with_capacity(enabled_types.len());
        for id_type in enabled_types {
            let Some(rule) = self.config.policy.rule_for_realm(&req.realm_id, &id_type) else {
                continue;
            };
            if !rule.enabled {
                continue;
            }
            if let Ok(norm) = normalize_identifier(&id_type, &req.identifier) {
                let scope_key = rule
                    .scope
                    .resolve(&req.realm_id, req.scope_override.as_deref());
                candidates.push((id_type, scope_key, norm.key));
            }
        }

        let pre_rate_key = candidates
            .first()
            .map(|(t, scope, key)| format!("{scope}|{t}|{key}"))
            .unwrap_or_else(|| {
                format!(
                    "realm:{}|auto|{}",
                    req.realm_id,
                    req.identifier.trim().to_ascii_lowercase()
                )
            });
        self.rate_limiter
            .check_login_attempt(req.risk.client_ip, &pre_rate_key, None)?;

        let risk_actions = self.check_login_risk(&req.risk).await?;

        let mut matched: Option<(IdentityType, String, User)> = None;
        for (id_type, scope_key, key) in candidates {
            let found = self
                .store
                .find_identity_by_key(&scope_key, &id_type, &key)
                .await?;
            let Some(identity) = found.filter(|i| {
                i.status == IdentityStatus::Active
                    && (!i.identity_type.requires_ownership_verification()
                        || i.verified_at.is_some())
            }) else {
                continue;
            };
            let Some(user) = self.store.find_user_by_id(identity.user_id).await? else {
                continue;
            };
            if user.realm_id != req.realm_id {
                continue;
            }
            let scope_id_key = format!("{scope_key}|{id_type}|{key}");
            matched = Some((id_type, scope_id_key, user));
            break;
        }

        let Some((id_type, scope_id_key, user)) = matched else {
            return self.dummy_fail_login(&req.realm_id, &req.password, "not_found", None);
        };
        self.rate_limiter
            .check_login_attempt(None, &scope_id_key, Some(user.id))?;
        if !user.is_operable() {
            return self.dummy_fail_login(&req.realm_id, &req.password, "inactive_user", None);
        }

        self.verify_and_complete_password_login(
            &req.realm_id,
            user,
            Some(id_type),
            &req.password,
            req.session,
            risk_actions,
            req.risk.client_ip,
        )
        .await
    }

    async fn check_login_risk(
        &self,
        risk: &crate::identity::hooks::RiskCtx,
    ) -> Result<Vec<RequiredAction>, IdentityError> {
        match self
            .hooks
            .before_auth_action(AuthActionKind::Login, risk)
            .await?
        {
            RiskDecision::Allow => Ok(Vec::new()),
            RiskDecision::RequireActions(actions) => Ok(actions),
            RiskDecision::Deny { reason } => Err(IdentityError::Forbidden(reason)),
        }
    }

    fn dummy_fail_login(
        &self,
        realm_id: &str,
        password: &SecretString,
        reason: &'static str,
        message: Option<&str>,
    ) -> Result<LoginOutcome, IdentityError> {
        let _ = self.password.verify_password_or_dummy(password, None)?;
        self.metrics
            .record_auth(realm_id, "password", "failed", reason);
        Err(IdentityError::Unauthenticated(
            message.unwrap_or("invalid credentials").to_owned(),
        ))
    }

    #[allow(clippy::too_many_arguments)]
    async fn verify_and_complete_password_login(
        &self,
        realm_id: &str,
        user: User,
        identity_type: Option<IdentityType>,
        password: &SecretString,
        mut session_opts: IssueSessionOptions,
        risk_actions: Vec<RequiredAction>,
        client_ip: Option<IpAddr>,
    ) -> Result<LoginOutcome, IdentityError> {
        let creds = self
            .store
            .list_credentials_by_user(user.id, None, Some(CredentialStatus::Active))
            .await?;
        let pwd_cred = creds
            .iter()
            .find(|c| c.credential_type == CredentialType::Password);
        let verify = self
            .password
            .verify_password_or_dummy(password, pwd_cred.and_then(|c| c.secret_hash.as_deref()))?;
        if !verify.matched {
            self.rate_limiter.record_user_failure(user.id);
            self.metrics
                .record_auth(realm_id, "password", "failed", "bad_password");
            self.events.emit(&IdentityEvent::LoginFailed {
                realm_id: realm_id.to_owned(),
                user_id: Some(user.id),
                identity_type,
                reason: "bad_password".to_owned(),
                client_ip: client_ip.map(|ip| ip.to_string()),
                occurred_at: UtcTimestamp::now(),
            });
            return Err(IdentityError::Unauthenticated(
                "invalid credentials".to_owned(),
            ));
        }
        let has_totp = creds
            .iter()
            .any(|c| c.credential_type == CredentialType::Totp);
        // 开了两步验证的等验证码验对再清零：否则知道密码的人重新登录就能不限次猜码。
        if !has_totp {
            self.rate_limiter.clear_user_failures(user.id);
        }

        if verify.needs_rehash
            && let Some(mut cred) = pwd_cred.cloned()
            && let Ok(upgraded) = self.password.hash_password(password)
        {
            cred.secret_hash = Some(upgraded);
            cred.updated_at = UtcTimestamp::now();
            let _ = self.store.update_credential(cred).await;
        }

        let mut required_actions = risk_actions;
        if pwd_cred.is_some_and(|c| c.is_must_rotate) {
            required_actions.push(RequiredAction::RotatePassword);
        }
        if has_totp {
            required_actions.push(RequiredAction::VerifyTotp);
        } else if self.runtime_overrides().require_mfa_all == Some(true) {
            required_actions.push(RequiredAction::EnrollTotp);
        }

        if !session_opts.amr.iter().any(|m| m == "pwd") {
            session_opts.amr.push("pwd".to_owned());
        }
        if !required_actions.is_empty() {
            let payload = ChallengeTokenPayload {
                user_id: user.id,
                realm_id: user.realm_id.clone(),
                security_stamp: user.security_stamp.clone(),
                session_kind: session_opts.session_kind.unwrap_or(SessionKind::Web),
                device_id: session_opts.device_id,
                device_name: session_opts.device_name,
                tenant_id: session_opts.tenant_id,
                amr: session_opts.amr,
                required_actions: required_actions.clone(),
                issued_at_micros: UtcTimestamp::now().as_unix_micros(),
            };
            let encoded = serde_json::to_string(&payload)
                .map_err(|err| IdentityError::unavailable(err.to_string()))?;
            let challenge_token = self
                .keyring
                .encrypt_secret_with_aad(&encoded, CHALLENGE_TOKEN_PURPOSE.as_bytes())
                .map_err(|err| IdentityError::unavailable(err.to_string()))?;
            return Ok(LoginOutcome::Challenge {
                challenge_token,
                user_id: user.id,
                required_actions,
            });
        }

        let issued = self.issue_session(&user, session_opts).await?;
        self.metrics.record_auth(realm_id, "password", "ok", "none");
        Ok(LoginOutcome::Authenticated(issued))
    }
}
