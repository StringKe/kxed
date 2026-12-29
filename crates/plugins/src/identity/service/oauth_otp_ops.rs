//! OTP / 魔法链接与 OAuth / OIDC / Telegram 服务编排（含防抢号未验证邮箱清旧密码踢全会话与 Login CSRF）。

use super::IdentityService;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp, generate_security_stamp};
use crate::identity::error::IdentityError;
#[cfg(feature = "auth-oauth")]
use crate::identity::factors::TelegramVerifyInput;
use crate::identity::factors::{
    OAuthCallbackInput, OAuthProviderProfile, OAuthVerification, OtpChallengeResult, OtpPurpose,
};
use crate::identity::hooks::{AuthActionKind, RiskCtx, RiskDecision};
use crate::identity::model::{
    CredentialStatus, IdentityStatus, IdentityType, User, UserIdentity, UserKind,
};
use crate::identity::normalize::normalize_identifier;
use crate::identity::types::{
    BindIdentityRequest, IssueSessionOptions, LoginOutcome, RegisterRequest,
};

impl IdentityService {
    /// 发送一次性验证码或魔法链接（经风控前置钩子拦截）。
    #[allow(clippy::too_many_arguments)]
    pub async fn send_otp(
        &self,
        purpose: OtpPurpose,
        realm_id: &str,
        identity_type: &IdentityType,
        identifier: &str,
        scope_override: Option<&str>,
        is_magic_link: bool,
        risk: &RiskCtx,
    ) -> Result<OtpChallengeResult, IdentityError> {
        match self
            .hooks
            .before_auth_action(AuthActionKind::SendOtp, risk)
            .await?
        {
            RiskDecision::Allow => {}
            RiskDecision::Deny { reason } => return Err(IdentityError::Forbidden(reason)),
            RiskDecision::RequireActions(_) => {
                return Err(IdentityError::Forbidden("step-up required".to_owned()));
            }
        }
        let rule = self
            .config
            .policy
            .rule_for_realm(realm_id, identity_type)
            .filter(|r| r.enabled)
            .ok_or_else(|| IdentityError::FeatureDisabled(identity_type.as_db_str()))?;
        let norm = normalize_identifier(identity_type, identifier)?;
        let scope_key = rule.scope.resolve(realm_id, scope_override);
        let target = format!("{scope_key}|{}|{}", identity_type.as_db_str(), norm.key);
        self.otp.issue(purpose, &target, None, is_magic_link).await
    }

    /// OTP 无密码登录（支持「登录即注册」）。已有账号的标识必须已验证；开了两步验证的返回 [`LoginOutcome::Challenge`]。
    #[allow(clippy::too_many_arguments)]
    pub async fn login_or_register_with_otp(
        &self,
        realm_id: &str,
        identity_type: IdentityType,
        identifier: &str,
        scope_override: Option<String>,
        code: &str,
        allow_auto_register: bool,
        session_opts: IssueSessionOptions,
        risk: RiskCtx,
    ) -> Result<LoginOutcome, IdentityError> {
        let rule = self
            .config
            .policy
            .rule_for_realm(realm_id, &identity_type)
            .filter(|r| r.enabled)
            .ok_or_else(|| IdentityError::FeatureDisabled(identity_type.as_db_str()))?;
        let norm = normalize_identifier(&identity_type, identifier)?;
        let scope_key = rule.scope.resolve(realm_id, scope_override.as_deref());
        let target = format!("{scope_key}|{}|{}", identity_type.as_db_str(), norm.key);
        let _ = self
            .otp
            .verify_and_consume(OtpPurpose::Login, &target, code)
            .await?;

        let user = if let Some(id_row) = self
            .store
            .find_identity_by_key(&scope_key, &identity_type, &norm.key)
            .await?
        {
            self.user_of_verified_identity(&id_row).await?
        } else if allow_auto_register {
            let (u, _) = self
                .register(RegisterRequest {
                    realm_id: realm_id.to_owned(),
                    kind: UserKind::Member,
                    identity_type: identity_type.clone(),
                    identifier: norm.raw,
                    scope_override,
                    password: None,
                    display_name: None,
                    preferred_locale: None,
                    timezone: None,
                    verified: true,
                    verified_source: Some("otp".to_owned()),
                    is_must_rotate_password: false,
                    risk,
                    actor: AuditActorStamp::system(),
                })
                .await?;
            u
        } else {
            return Err(IdentityError::Unauthenticated(
                "account not found".to_owned(),
            ));
        };
        let amr_tag = format!("otp_{}", identity_type.as_db_str());
        self.complete_passwordless_login(realm_id, &user, session_opts, amr_tag)
            .await
    }

    /// 未验证的标识可能是别人填的：凭它登录会让本人进到别人预先建好的账号。
    async fn user_of_verified_identity(
        &self,
        identity: &UserIdentity,
    ) -> Result<User, IdentityError> {
        if identity.status != IdentityStatus::Active {
            return Err(IdentityError::Unauthenticated(
                "identity unbound".to_owned(),
            ));
        }
        if identity.verified_at.is_none() {
            return Err(IdentityError::Unauthenticated(
                "identity is not verified".to_owned(),
            ));
        }
        self.store
            .find_user_by_id(identity.user_id)
            .await?
            .ok_or_else(|| IdentityError::Unauthenticated("user not found".to_owned()))
    }

    /// OAuth / OIDC 回调登录：先核销 `state` 与 Login CSRF Cookie，再由注册的 `OAuthVerifier` 用授权码换取身份。
    /// 开了两步验证的返回 [`LoginOutcome::Challenge`]。
    pub async fn complete_oauth_login(
        &self,
        expected_provider: &str,
        input: OAuthCallbackInput,
        session_opts: IssueSessionOptions,
        risk: RiskCtx,
    ) -> Result<LoginOutcome, IdentityError> {
        let verifier = self
            .oauth_verifier
            .as_ref()
            .ok_or_else(|| IdentityError::FeatureDisabled("oauth_verifier".to_owned()))?;
        let authorization = self.oauth.consume_state(
            expected_provider,
            &input.state,
            input.csrf_cookie_value.as_deref(),
        )?;
        let callback = OAuthVerification::new(input.code, input.state, authorization)?;
        let profile = verifier.verify(&callback).await?;
        let authorization = callback.authorization;
        self.login_with_verified_external_profile(
            &authorization.realm_id,
            authorization.scope_override,
            profile,
            session_opts,
            risk,
        )
        .await
    }

    /// Telegram Login Widget / Mini App `initData` 验签登录闭环。
    #[cfg(feature = "auth-oauth")]
    pub async fn login_with_telegram(
        &self,
        realm_id: &str,
        scope_override: Option<String>,
        input: &TelegramVerifyInput,
        session_opts: IssueSessionOptions,
        risk: RiskCtx,
    ) -> Result<LoginOutcome, IdentityError> {
        let profile = self.oauth.verify_telegram(input)?;
        self.login_with_verified_external_profile(
            realm_id,
            scope_override,
            profile,
            session_opts,
            risk,
        )
        .await
    }

    async fn login_with_verified_external_profile(
        &self,
        realm_id: &str,
        scope_override: Option<String>,
        profile: OAuthProviderProfile,
        session_opts: IssueSessionOptions,
        risk: RiskCtx,
    ) -> Result<LoginOutcome, IdentityError> {
        let rule = self
            .config
            .policy
            .rule_for_realm(realm_id, &profile.identity_type)
            .filter(|r| r.enabled)
            .ok_or_else(|| IdentityError::FeatureDisabled(profile.identity_type.as_db_str()))?;
        let norm_sub = normalize_identifier(&profile.identity_type, &profile.external_sub)?;
        let scope_key = rule.scope.resolve(realm_id, scope_override.as_deref());
        let now = UtcTimestamp::now();

        let user = if let Some(id_row) = self
            .store
            .find_identity_by_key(&scope_key, &profile.identity_type, &norm_sub.key)
            .await?
        {
            self.user_of_verified_identity(&id_row).await?
        } else if let Some(linked) = self
            .try_auto_link_by_trusted_email(realm_id, &scope_override, &profile, now)
            .await?
        {
            linked
        } else {
            let (u, _) = self
                .register(RegisterRequest {
                    realm_id: realm_id.to_owned(),
                    kind: UserKind::Member,
                    identity_type: profile.identity_type.clone(),
                    identifier: norm_sub.raw,
                    scope_override,
                    password: None,
                    display_name: profile.display_name,
                    preferred_locale: None,
                    timezone: None,
                    verified: true,
                    verified_source: Some("oauth_trusted".to_owned()),
                    is_must_rotate_password: false,
                    risk,
                    actor: AuditActorStamp::system(),
                })
                .await?;
            u
        };

        let amr_tag = format!("oauth_{}", profile.identity_type.as_db_str());
        self.complete_passwordless_login(realm_id, &user, session_opts, amr_tag)
            .await
    }

    /// OAuth 未验证邮箱防抢号：命中未验证邮箱时先撤销全部旧凭据、轮换安全戳并踢掉全部旧会话，再安全挂接 OAuth 身份。
    async fn try_auto_link_by_trusted_email(
        &self,
        realm_id: &str,
        scope_override: &Option<String>,
        profile: &OAuthProviderProfile,
        now: UtcTimestamp,
    ) -> Result<Option<User>, IdentityError> {
        let Some(ref raw_email) = profile.trusted_email else {
            return Ok(None);
        };
        let Some(email_rule) = self
            .config
            .policy
            .rule_for_realm(realm_id, &IdentityType::Email)
            .filter(|r| r.enabled && r.auto_link_verified_oauth_email)
        else {
            return Ok(None);
        };
        let norm_email = normalize_identifier(&IdentityType::Email, raw_email)?;
        let email_scope = email_rule.scope.resolve(realm_id, None);
        let Some(mut email_row) = self
            .store
            .find_identity_by_key(&email_scope, &IdentityType::Email, &norm_email.key)
            .await?
        else {
            return Ok(None);
        };
        if email_row.status != IdentityStatus::Active {
            return Ok(None);
        }
        let Some(mut user) = self.store.find_user_by_id(email_row.user_id).await? else {
            return Ok(None);
        };
        if !user.is_operable() || user.realm_id != realm_id {
            return Ok(None);
        }

        if email_row.verified_at.is_none() {
            // 抢注者设的两步验证会把邮箱主人挡在挑战外，Passkey 和 API key 则让抢注者继续进得来。
            let planted = self
                .store
                .list_credentials_by_user(user.id, None, None)
                .await?;
            for mut cred in planted {
                cred.status = CredentialStatus::Revoked;
                cred.secret_hash = None;
                cred.secret_enc = None;
                cred.active_singleton_key = None;
                cred.lookup_hash = None;
                cred.revoked_at = Some(now);
                cred.updated_at = now;
                self.store.update_credential(cred).await?;
            }
            let _ = self
                .store
                .revoke_user_sessions(user.id, None, None, "oauth_takeover_defense", now)
                .await?;
            user.security_stamp = generate_security_stamp().map_err(IdentityError::unavailable)?;
            user.revoked_before_at = Some(now);
            user.updated_at = now;
            user = self.store.update_user(user).await?;

            email_row.verified_at = Some(now);
            email_row.verified_source = Some("oauth_trusted".to_owned());
            email_row.updated_at = now;
            self.store.update_identity(email_row).await?;
        }

        self.bind_identity(BindIdentityRequest {
            user_id: user.id,
            identity_type: profile.identity_type.clone(),
            identifier: profile.external_sub.clone(),
            scope_override: scope_override.clone(),
            verified: true,
            verified_source: Some("oauth_trusted".to_owned()),
            set_primary: false,
            actor: AuditActorStamp::system(),
        })
        .await?;
        Ok(Some(user))
    }
}
