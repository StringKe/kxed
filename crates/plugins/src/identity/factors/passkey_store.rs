//! 将四表内核 `<p>_user_credentials(credential_type = 'passkey')` 适配为 `crate::auth::passkey::PasskeyStore`。

#[cfg(feature = "auth-passkey")]
use super::PasskeyFactor;
#[cfg(feature = "auth-passkey")]
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
#[cfg(feature = "auth-passkey")]
use crate::identity::error::IdentityError;
#[cfg(feature = "auth-passkey")]
use crate::identity::model::{CredentialStatus, CredentialType, PasskeyMeta, UserCredential};
use crate::identity::store::SharedIdentityStore;

/// 基于四表内核的 Passkey 存储适配器（无缝驱动 Fly `{base}/passkeys` 与独立 JSON API）。
#[derive(Clone)]
pub struct IdentityPasskeyStore {
    store: SharedIdentityStore,
}

impl IdentityPasskeyStore {
    pub fn new(store: SharedIdentityStore) -> Self {
        Self { store }
    }

    pub fn store(&self) -> &SharedIdentityStore {
        &self.store
    }
}

#[cfg(feature = "auth-passkey")]
impl crate::auth::passkey::PasskeyStore for IdentityPasskeyStore {
    fn list_by_subject<'a>(
        &'a self,
        subject: &'a str,
    ) -> kxed_core::auth::BoxFuture<
        'a,
        Result<
            Vec<crate::auth::passkey::PasskeyCredential>,
            crate::auth::passkey::PasskeyStoreError,
        >,
    > {
        Box::pin(async move {
            let user_id = parse_subject_id(subject)?;
            let rows = self
                .store
                .list_credentials_by_user(
                    user_id,
                    Some(CredentialType::Passkey),
                    Some(CredentialStatus::Active),
                )
                .await
                .map_err(map_passkey_err)?;
            rows.into_iter().map(cred_to_passkey).collect()
        })
    }

    fn find_by_credential_id<'a>(
        &'a self,
        credential_id: &'a [u8],
    ) -> kxed_core::auth::BoxFuture<
        'a,
        Result<
            Option<crate::auth::passkey::PasskeyCredential>,
            crate::auth::passkey::PasskeyStoreError,
        >,
    > {
        Box::pin(async move {
            let hash = PasskeyFactor::lookup_hash_from_bytes(credential_id);
            let Some(cred) = self
                .store
                .find_credential_by_lookup(CredentialType::Passkey, &hash)
                .await
                .map_err(map_passkey_err)?
            else {
                return Ok(None);
            };
            if cred.status != CredentialStatus::Active || cred.deleted_at.is_some() {
                return Ok(None);
            }
            Ok(Some(cred_to_passkey(cred)?))
        })
    }

    fn save<'a>(
        &'a self,
        credential: crate::auth::passkey::PasskeyCredential,
    ) -> kxed_core::auth::BoxFuture<'a, Result<(), crate::auth::passkey::PasskeyStoreError>> {
        Box::pin(async move {
            use base64::Engine;
            let user_id = parse_subject_id(&credential.subject)?;
            let lookup_hash = PasskeyFactor::lookup_hash_from_bytes(&credential.credential_id);
            let meta = PasskeyMeta {
                credential_id_b64: base64::engine::general_purpose::URL_SAFE_NO_PAD
                    .encode(&credential.credential_id),
                passkey_json: credential.passkey_json,
                transports: credential.transports,
                sign_count: credential.sign_count,
                aaguid: None,
            };
            let meta_json = serde_json::to_string(&meta)
                .map_err(|_| crate::auth::passkey::PasskeyStoreError::InvalidInput)?;
            let now = UtcTimestamp::from_unix_secs(credential.created_at);
            let actor = AuditActorStamp::from_current_scope();
            let row = UserCredential {
                id: credential.id,
                user_id,
                credential_type: CredentialType::Passkey,
                label: Some(credential.name),
                key_prefix: Some(lookup_hash[..12].to_owned()),
                secret_hash: None,
                secret_enc: None,
                public_data_json: Some(meta_json),
                status: CredentialStatus::Active,
                is_must_rotate: false,
                active_singleton_key: None,
                lookup_hash: Some(lookup_hash),
                last_used_at: credential.last_used_at.map(UtcTimestamp::from_unix_secs),
                expires_at: None,
                revoked_at: None,
                created_at: now,
                created_by_id: actor.actor_id,
                created_by_type: actor.actor_type.clone(),
                updated_at: now,
                updated_by_id: actor.actor_id,
                updated_by_type: actor.actor_type,
                deleted_at: None,
                deleted_by_id: None,
                deleted_by_type: None,
            };
            self.store
                .insert_credential(row)
                .await
                .map(drop)
                .map_err(|err| match err {
                    IdentityError::Conflict(_) => {
                        crate::auth::passkey::PasskeyStoreError::DuplicateCredential
                    }
                    other => map_passkey_err(other),
                })
        })
    }

    fn touch_used<'a>(
        &'a self,
        id: i64,
        sign_count: u32,
        passkey_json: &'a str,
        last_used_at: i64,
    ) -> kxed_core::auth::BoxFuture<'a, Result<(), crate::auth::passkey::PasskeyStoreError>> {
        Box::pin(async move {
            let Some(mut cred) = self
                .store
                .find_credential_by_id(id)
                .await
                .map_err(map_passkey_err)?
            else {
                return Err(crate::auth::passkey::PasskeyStoreError::NotFound);
            };
            let mut meta: PasskeyMeta = cred
                .public_data_json
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())
                .ok_or(crate::auth::passkey::PasskeyStoreError::CorruptRecord)?;
            PasskeyFactor::verify_sign_count(meta.sign_count, sign_count)
                .map_err(|_| crate::auth::passkey::PasskeyStoreError::InvalidInput)?;
            meta.sign_count = sign_count;
            meta.passkey_json = passkey_json.to_owned();
            cred.public_data_json = serde_json::to_string(&meta).ok();
            cred.last_used_at = Some(UtcTimestamp::from_unix_secs(last_used_at));
            cred.updated_at = UtcTimestamp::now();
            self.store
                .update_credential(cred)
                .await
                .map(drop)
                .map_err(map_passkey_err)
        })
    }

    fn delete<'a>(
        &'a self,
        id: i64,
        subject: &'a str,
    ) -> kxed_core::auth::BoxFuture<'a, Result<bool, crate::auth::passkey::PasskeyStoreError>> {
        Box::pin(async move {
            let user_id = parse_subject_id(subject)?;
            let Some(mut cred) = self
                .store
                .find_credential_by_id(id)
                .await
                .map_err(map_passkey_err)?
            else {
                return Ok(false);
            };
            if cred.user_id != user_id
                || cred.credential_type != CredentialType::Passkey
                || cred.status != CredentialStatus::Active
            {
                return Ok(false);
            }
            let now = UtcTimestamp::now();
            cred.status = CredentialStatus::Revoked;
            cred.revoked_at = Some(now);
            cred.lookup_hash = None;
            cred.updated_at = now;
            self.store
                .update_credential(cred)
                .await
                .map_err(map_passkey_err)?;
            Ok(true)
        })
    }
}

#[cfg(feature = "auth-passkey")]
fn parse_subject_id(subject: &str) -> Result<i64, crate::auth::passkey::PasskeyStoreError> {
    subject
        .trim()
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or(crate::auth::passkey::PasskeyStoreError::InvalidInput)
}

#[cfg(feature = "auth-passkey")]
fn map_passkey_err(err: IdentityError) -> crate::auth::passkey::PasskeyStoreError {
    match err {
        IdentityError::NotFound(_) => crate::auth::passkey::PasskeyStoreError::NotFound,
        IdentityError::Conflict(_) => crate::auth::passkey::PasskeyStoreError::DuplicateCredential,
        IdentityError::InvalidInput { .. } => crate::auth::passkey::PasskeyStoreError::InvalidInput,
        other => crate::auth::passkey::PasskeyStoreError::unavailable(other.to_string()),
    }
}

#[cfg(feature = "auth-passkey")]
fn cred_to_passkey(
    cred: UserCredential,
) -> Result<crate::auth::passkey::PasskeyCredential, crate::auth::passkey::PasskeyStoreError> {
    use base64::Engine;
    let meta: PasskeyMeta = cred
        .public_data_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .ok_or(crate::auth::passkey::PasskeyStoreError::CorruptRecord)?;
    let credential_id = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(&meta.credential_id_b64)
        .or_else(|_| base64::engine::general_purpose::STANDARD.decode(&meta.credential_id_b64))
        .map_err(|_| crate::auth::passkey::PasskeyStoreError::CorruptRecord)?;
    Ok(crate::auth::passkey::PasskeyCredential {
        id: cred.id,
        subject: cred.user_id.to_string(),
        credential_id,
        passkey_json: meta.passkey_json,
        name: cred.label.unwrap_or_else(|| "Passkey".to_owned()),
        transports: meta.transports,
        sign_count: meta.sign_count,
        created_at: cred.created_at.as_unix_secs(),
        last_used_at: cred.last_used_at.map(UtcTimestamp::as_unix_secs),
    })
}
