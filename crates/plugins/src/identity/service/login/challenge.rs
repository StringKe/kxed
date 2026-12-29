use super::CHALLENGE_TTL;
use crate::identity::compat::{UtcTimestamp, is_constant_time_str_eq};
use crate::identity::error::IdentityError;
use crate::identity::model::{
    ChallengeTokenPayload, CredentialStatus, CredentialType, RequiredAction, SessionKind, User,
};
use crate::identity::service::{CHALLENGE_TOKEN_PURPOSE, IdentityService};
use crate::identity::types::{IssueSessionOptions, IssuedSession, LoginOutcome};

impl IdentityService {
    /// 验证码与第三方登录的收尾：账号要属于本 Realm 且可用，两步验证与密码登录一样要过。
    pub(in crate::identity::service) async fn complete_passwordless_login(
        &self,
        realm_id: &str,
        user: &User,
        session_opts: IssueSessionOptions,
        method: String,
    ) -> Result<LoginOutcome, IdentityError> {
        if user.realm_id != realm_id || !user.is_operable() {
            return Err(IdentityError::Unauthenticated(
                "account is inactive".to_owned(),
            ));
        }
        let totp = self
            .store
            .list_credentials_by_user(
                user.id,
                Some(CredentialType::Totp),
                Some(CredentialStatus::Active),
            )
            .await?;
        self.complete_first_factor(user, session_opts, method, Vec::new(), !totp.is_empty())
            .await
    }

    /// 第一步验证通过后的共用收尾：还有必做动作时只发半认证挑战，没有才签发会话。
    pub(super) async fn complete_first_factor(
        &self,
        user: &User,
        mut session_opts: IssueSessionOptions,
        method: String,
        mut required_actions: Vec<RequiredAction>,
        has_totp: bool,
    ) -> Result<LoginOutcome, IdentityError> {
        if has_totp {
            required_actions.push(RequiredAction::VerifyTotp);
        } else if self.runtime_overrides().require_mfa_all == Some(true) {
            required_actions.push(RequiredAction::EnrollTotp);
        }
        if !session_opts.amr.contains(&method) {
            session_opts.amr.push(method);
        }
        if required_actions.is_empty() {
            return self
                .issue_session(user, session_opts)
                .await
                .map(LoginOutcome::Authenticated);
        }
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
        Ok(LoginOutcome::Challenge {
            challenge_token,
            user_id: user.id,
            required_actions,
        })
    }

    /// 校验并解开半认证挑战令牌（AEAD 验签并核对 5 分钟过期、实时 `security_stamp` 与主体活性）。
    pub async fn verify_challenge_token(
        &self,
        challenge_token: &str,
    ) -> Result<(ChallengeTokenPayload, User), IdentityError> {
        let raw_json = self
            .keyring
            .decrypt_secret_with_aad(challenge_token.trim(), CHALLENGE_TOKEN_PURPOSE.as_bytes())
            .map_err(|_| IdentityError::InvalidChallenge)?;
        let payload: ChallengeTokenPayload =
            serde_json::from_str(&raw_json).map_err(|_| IdentityError::InvalidChallenge)?;
        let now = UtcTimestamp::now();
        let issued_at = UtcTimestamp::from_unix_micros(payload.issued_at_micros);
        if now >= issued_at.checked_add(CHALLENGE_TTL) {
            return Err(IdentityError::InvalidChallenge);
        }
        let Some(user) = self.store.find_user_by_id(payload.user_id).await? else {
            return Err(IdentityError::InvalidChallenge);
        };
        if !user.is_operable()
            || !is_constant_time_str_eq(&user.security_stamp, &payload.security_stamp)
        {
            return Err(IdentityError::InvalidChallenge);
        }
        Ok((payload, user))
    }

    /// 完成 TOTP / 恢复码半认证挑战并签发正式会话。
    pub async fn complete_totp_challenge(
        &self,
        challenge_token: &str,
        code: &str,
        client_ip: Option<String>,
    ) -> Result<IssuedSession, IdentityError> {
        let (payload, user) = self.verify_challenge_token(challenge_token).await?;
        self.verify_totp_or_recovery_for_user(user.id, code).await?;
        let mut amr = payload.amr;
        if !amr.iter().any(|m| m == "totp") {
            amr.push("totp".to_owned());
        }
        self.issue_session(
            &user,
            IssueSessionOptions {
                session_kind: Some(payload.session_kind),
                device_id: payload.device_id,
                device_name: payload.device_name,
                tenant_id: payload.tenant_id,
                client_ip,
                user_agent: None,
                amr,
                impersonator_user_id: None,
            },
        )
        .await
    }
}
