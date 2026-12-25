use super::CHALLENGE_TTL;
use crate::identity::compat::{UtcTimestamp, is_constant_time_str_eq};
use crate::identity::error::IdentityError;
use crate::identity::model::{ChallengeTokenPayload, User};
use crate::identity::service::{CHALLENGE_TOKEN_PURPOSE, IdentityService};
use crate::identity::types::{IssueSessionOptions, IssuedSession};

impl IdentityService {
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
