use super::{now, AuthError, AuthKind, AuthPrincipal, AuthSessions, IssuedToken, LoginOptions};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use kxed_core::Identity;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

pub(crate) const PREFIX: &str = "kxt1_";

impl AuthSessions {
    pub async fn issue_token(
        &self,
        principal: AuthPrincipal,
        options: LoginOptions,
    ) -> Result<IssuedToken, AuthError> {
        let mut record = self.prepare(principal, AuthKind::Token, &options)?;
        let mut secret = [0_u8; 32];
        getrandom::fill(&mut secret).map_err(|_| AuthError::Unavailable)?;
        let token = format!(
            "{PREFIX}{}.{}",
            record.info.id,
            URL_SAFE_NO_PAD.encode(secret)
        );
        record.token_hash = Some(digest(&token));
        let session = record.info.clone();
        self.persist(record, options.policy).await?;
        Ok(IssuedToken {
            token: token.into(),
            session,
        })
    }

    pub async fn authenticate_token(&self, token: &str) -> Result<Identity, AuthError> {
        if token.len() != 81 {
            return Err(AuthError::Unauthorized);
        }
        let (id, secret) = token
            .strip_prefix(PREFIX)
            .and_then(|value| value.split_once('.'))
            .ok_or(AuthError::Unauthorized)?;
        if !valid_id(id)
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
        self.validate_record(record, true)
            .await?
            .ok_or(AuthError::Unauthorized)?
            .identity()
    }
}

pub(super) fn random_id() -> Result<String, AuthError> {
    let mut bytes = [0_u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| AuthError::Unavailable)?;
    Ok(hex(&bytes))
}

pub(super) fn valid_id(id: &str) -> bool {
    id.len() == 32
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

pub(crate) fn digest(value: &str) -> String {
    hex(&Sha256::digest(value.as_bytes()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}
