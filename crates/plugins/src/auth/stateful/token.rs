use super::{
    now, AuthError, AuthKind, AuthPrincipal, AuthSessions, AuthStore, IssuedToken, LoginOptions,
    UnavailableCause,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use kxed_core::Identity;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

pub(crate) const PREFIX: &str = "kxt2_";
/// `_` 加 32 位 hex 记录 ID、`.` 加 43 位 base64url secret。
const SUFFIX_BYTES: usize = 77;

/// token 形如 `kxt2_<guard>_<id>.<secret>`，guard 名本身可含 `_`，因此按固定长度的尾部切分。
pub(crate) fn token_guard(token: &str) -> Option<&str> {
    let rest = token.strip_prefix(PREFIX)?;
    let split = rest.len().checked_sub(SUFFIX_BYTES)?;
    (split > 0 && rest.as_bytes()[split] == b'_').then(|| &rest[..split])
}

impl AuthSessions {
    /// 为 `principal` 签发有状态 Bearer 令牌并持久化 SHA-256 摘要，成功时触发 `AuthEvent::TokenIssued`。
    pub async fn issue_token(
        &self,
        principal: AuthPrincipal,
        options: LoginOptions,
    ) -> Result<IssuedToken, AuthError> {
        if principal.impersonation.is_some() {
            return Err(AuthError::Invalid);
        }
        let mut record = self.prepare(principal, AuthKind::Token, &options)?;
        if !self.is_principal_valid(&record).await? {
            self.login_failed(Some(&record.principal.subject));
            return Err(AuthError::Unauthorized);
        }
        let mut secret = [0_u8; 32];
        getrandom::fill(&mut secret)
            .map_err(|error| AuthError::unavailable_detailed(UnavailableCause::Entropy, error))?;
        let token = format!(
            "{PREFIX}{}_{}.{}",
            self.guard,
            record.info.id,
            URL_SAFE_NO_PAD.encode(secret)
        );
        record.token_hash = Some(digest(&token));
        let session = record.info.clone();
        let mut issuance = super::issuance::Issuance::new(self, &record);
        issuance.writing();
        let result = self.persist(record, options.policy).await;
        issuance.settle(&result).await;
        result?;
        self.events
            .emit(|actor| crate::auth::AuthEvent::TokenIssued {
                guard: self.guard.clone(),
                subject: session.subject.clone(),
                tenant: session.tenant.clone(),
                device: session.device.clone(),
                actor: self.issuer(actor, &session.subject),
            });
        Ok(IssuedToken {
            token: token.into(),
            session,
        })
    }

    /// 校验有状态 Bearer 令牌格式、常量时间比对摘要、核验账户状态并推进最近活动时间。
    pub async fn authenticate_token(&self, token: &str) -> Result<Identity, AuthError> {
        if token_guard(token) != Some(self.guard.as_str()) {
            return Err(AuthError::Unauthorized);
        }
        let (id, secret) = token[token.len() - SUFFIX_BYTES + 1..]
            .split_once('.')
            .ok_or(AuthError::Unauthorized)?;
        if !is_valid_id(id)
            || URL_SAFE_NO_PAD
                .decode(secret)
                .map_or(true, |bytes| bytes.len() != 32)
        {
            return Err(AuthError::Unauthorized);
        }
        let record = self
            .store
            .load(id, now()?, false)
            .await?
            .ok_or(AuthError::Unauthorized)?;
        let hash = digest(token);
        if record.info.kind != AuthKind::Token
            || record
                .token_hash
                .as_ref()
                .is_none_or(|expected| !bool::from(expected.as_bytes().ct_eq(hash.as_bytes())))
        {
            return Err(AuthError::Unauthorized);
        }
        let record = self
            .validate_record(record, true)
            .await?
            .ok_or(AuthError::Unauthorized)?;
        super::request_cache::record_valid(&self.guard, &record, true);
        record.identity()
    }
}

pub(super) fn random_id() -> Result<String, AuthError> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes)
        .map_err(|error| AuthError::unavailable_detailed(UnavailableCause::Entropy, error))?;
    Ok(const_hex::encode(bytes))
}

pub(super) fn is_valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(crate) fn digest(value: &str) -> String {
    const_hex::encode(Sha256::digest(value.as_bytes()))
}
