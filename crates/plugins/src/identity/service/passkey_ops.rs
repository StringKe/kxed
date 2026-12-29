//! Passkey（WebAuthn / FIDO2）服务编排：按 Realm 独立 RP ID、可发现凭据登录、`sign_count` 防克隆与最后方式防锁死。

use super::IdentityService;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::config::PasskeyRealmConfig;
use crate::identity::error::IdentityError;
use crate::identity::factors::{
    PasskeyAccount, PasskeyFactor, PasskeyFinishLoginInput, PasskeyFinishRegisterInput,
    PasskeyLoginCheck, PasskeyRegistrationCheck, PasskeyStartOutput, PasskeyVerifier,
};
use crate::identity::model::{
    CredentialStatus, CredentialType, IdentityStatus, PasskeyMeta, UserCredential,
};
use crate::identity::types::{IssueSessionOptions, IssuedSession};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

impl IdentityService {
    fn passkey_context(
        &self,
        realm_id: &str,
    ) -> Result<(PasskeyRealmConfig, &dyn PasskeyVerifier), IdentityError> {
        let verifier = self
            .passkey_verifier
            .as_deref()
            .ok_or_else(|| IdentityError::FeatureDisabled("passkey_verifier".to_owned()))?;
        let rp = self
            .config
            .policy
            .realm_config(realm_id)
            .passkey
            .ok_or_else(|| IdentityError::FeatureDisabled("passkey_realm_config".to_owned()))?;
        Ok((rp, verifier))
    }

    /// 发起 Passkey 注册（按 Realm 独立 `rp_id` 并强制每主体上限 32）。
    pub async fn start_passkey_register(
        &self,
        user_id: i64,
    ) -> Result<PasskeyStartOutput, IdentityError> {
        let user = self
            .store
            .find_user_by_id(user_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("user not found".to_owned()))?;
        if !user.is_operable() {
            return Err(IdentityError::Forbidden("user is not active".to_owned()));
        }
        let (rp, verifier) = self.passkey_context(&user.realm_id)?;
        let existing = self
            .store
            .list_credentials_by_user(
                user_id,
                Some(CredentialType::Passkey),
                Some(CredentialStatus::Active),
            )
            .await?;
        self.passkey.ensure_below_limit(existing.len())?;
        let identities = self
            .store
            .list_identities_by_user(user_id, Some(IdentityStatus::Active))
            .await?;
        let name = identities
            .into_iter()
            .find(|row| row.is_primary)
            .and_then(|row| row.identifier_raw)
            .unwrap_or(user.public_id);
        let account = PasskeyAccount {
            user_id,
            name,
            existing_credential_ids: existing
                .iter()
                .filter_map(|cred| passkey_meta(cred).ok())
                .filter_map(|meta| {
                    PasskeyFactor::decode_credential_id(&meta.credential_id_b64).ok()
                })
                .collect(),
        };
        let ceremony = verifier.start_registration(&rp, &account)?;
        self.passkey
            .store_challenge(&user.realm_id, Some(user_id), ceremony)
    }

    /// 完成 Passkey 注册：核销挑战、交验证器核对，再把它给出的凭据写入 `<p>_user_credentials`。
    pub async fn finish_passkey_register(
        &self,
        user_id: i64,
        input: PasskeyFinishRegisterInput,
        actor: &AuditActorStamp,
    ) -> Result<UserCredential, IdentityError> {
        let user = self
            .store
            .find_user_by_id(user_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("user not found".to_owned()))?;
        let (rp, verifier) = self.passkey_context(&user.realm_id)?;
        let challenge =
            self.passkey
                .consume_challenge(&input.challenge_id, &user.realm_id, Some(user_id))?;
        let verified = verifier.finish_registration(
            &rp,
            &PasskeyRegistrationCheck {
                user_id,
                state_json: &challenge.state_json,
                credential: &input.credential,
            },
        )?;
        let lookup_hash = PasskeyFactor::lookup_hash_from_bytes(&verified.credential_id);
        let meta = PasskeyMeta {
            credential_id_b64: URL_SAFE_NO_PAD.encode(&verified.credential_id),
            passkey_json: verified.passkey_json,
            transports: verified.transports,
            sign_count: verified.sign_count,
            aaguid: None,
        };
        let now = UtcTimestamp::now();
        let cred = UserCredential {
            id: kxed_utils::id::next_id_i64(),
            user_id,
            credential_type: CredentialType::Passkey,
            label: Some(input.label),
            key_prefix: Some(lookup_hash[..12].to_owned()),
            secret_hash: None,
            secret_enc: None,
            public_data_json: serde_json::to_string(&meta).ok(),
            status: CredentialStatus::Active,
            is_must_rotate: false,
            active_singleton_key: None,
            lookup_hash: Some(lookup_hash),
            last_used_at: None,
            expires_at: None,
            revoked_at: None,
            created_at: now,
            created_by_id: actor.actor_id,
            created_by_type: actor.actor_type.clone(),
            updated_at: now,
            updated_by_id: actor.actor_id,
            updated_by_type: actor.actor_type.clone(),
            deleted_at: None,
            deleted_by_id: None,
            deleted_by_type: None,
        };
        self.store.insert_credential(cred).await
    }

    /// 发起 Passkey 登录。只支持可发现凭据，发起时不收账号，也不透露任何账号的凭据。
    pub fn start_passkey_login(&self, realm_id: &str) -> Result<PasskeyStartOutput, IdentityError> {
        let (rp, verifier) = self.passkey_context(realm_id)?;
        let ceremony = verifier.start_login(&rp)?;
        self.passkey.store_challenge(realm_id, None, ceremony)
    }

    /// 完成 Passkey 登录：核销挑战、交验证器核对签名，再查 `sign_count` 防克隆与主体活性并签发会话。
    pub async fn finish_passkey_login(
        &self,
        realm_id: &str,
        input: PasskeyFinishLoginInput,
        mut session_opts: IssueSessionOptions,
    ) -> Result<IssuedSession, IdentityError> {
        let (rp, verifier) = self.passkey_context(realm_id)?;
        let challenge = self
            .passkey
            .consume_challenge(&input.challenge_id, realm_id, None)?;
        let lookup_hash = PasskeyFactor::lookup_hash_from_bytes(&input.claimed_credential_id()?);
        let Some(mut cred) = self
            .store
            .find_credential_by_lookup(CredentialType::Passkey, &lookup_hash)
            .await?
        else {
            return Err(IdentityError::Unauthenticated(
                "passkey not found".to_owned(),
            ));
        };
        if cred.status != CredentialStatus::Active || cred.deleted_at.is_some() {
            return Err(IdentityError::Unauthenticated("passkey revoked".to_owned()));
        }
        let mut meta = passkey_meta(&cred)?;
        let verified = verifier.finish_login(
            &rp,
            &PasskeyLoginCheck {
                user_id: cred.user_id,
                state_json: &challenge.state_json,
                credential: &input.credential,
                passkey_json: &meta.passkey_json,
                sign_count: meta.sign_count,
            },
        )?;
        meta.sign_count = PasskeyFactor::verify_sign_count(meta.sign_count, verified.sign_count)?;
        meta.passkey_json = verified.passkey_json;
        let now = UtcTimestamp::now();
        cred.public_data_json = serde_json::to_string(&meta).ok();
        cred.last_used_at = Some(now);
        cred.updated_at = now;
        self.store.update_credential(cred.clone()).await?;

        let user = self
            .store
            .find_user_by_id(cred.user_id)
            .await?
            .ok_or_else(|| IdentityError::Unauthenticated("user not found".to_owned()))?;
        if user.realm_id != realm_id || !user.is_operable() {
            return Err(IdentityError::Unauthenticated("user inactive".to_owned()));
        }
        if !session_opts.amr.iter().any(|m| m == "passkey") {
            session_opts.amr.push("passkey".to_owned());
        }
        self.issue_session(&user, session_opts).await
    }

    pub async fn rename_passkey(
        &self,
        user_id: i64,
        credential_id: i64,
        new_label: &str,
        actor: &AuditActorStamp,
    ) -> Result<UserCredential, IdentityError> {
        let trimmed = new_label.trim();
        if trimmed.is_empty() || trimmed.chars().count() > 64 {
            return Err(IdentityError::invalid_input(
                "label",
                "passkey label must be 1..=64 chars",
            ));
        }
        let Some(mut cred) = self.store.find_credential_by_id(credential_id).await? else {
            return Err(IdentityError::NotFound("passkey not found".to_owned()));
        };
        if cred.user_id != user_id
            || cred.credential_type != CredentialType::Passkey
            || cred.status != CredentialStatus::Active
        {
            return Err(IdentityError::NotFound("passkey not found".to_owned()));
        }
        cred.label = Some(trimmed.to_owned());
        cred.updated_at = UtcTimestamp::now();
        cred.updated_by_id = actor.actor_id;
        cred.updated_by_type = actor.actor_type.clone();
        self.store.update_credential(cred).await
    }

    /// 删除指定 Passkey（防锁死：若用户无密码且只剩最后一把 Passkey，拒绝删除）。
    pub async fn delete_passkey(
        &self,
        user_id: i64,
        credential_id: i64,
        actor: &AuditActorStamp,
    ) -> Result<(), IdentityError> {
        let active_creds = self
            .store
            .list_credentials_by_user(user_id, None, Some(CredentialStatus::Active))
            .await?;
        let has_password = active_creds
            .iter()
            .any(|c| c.credential_type == CredentialType::Password);
        let passkeys: Vec<_> = active_creds
            .into_iter()
            .filter(|c| c.credential_type == CredentialType::Passkey)
            .collect();
        let Some(mut target) = passkeys.iter().find(|c| c.id == credential_id).cloned() else {
            return Err(IdentityError::NotFound("passkey not found".to_owned()));
        };
        if !has_password && passkeys.len() <= 1 {
            return Err(IdentityError::LastIdentityCannotUnbind);
        }
        let now = UtcTimestamp::now();
        target.status = CredentialStatus::Revoked;
        target.revoked_at = Some(now);
        target.lookup_hash = None;
        target.updated_at = now;
        target.updated_by_id = actor.actor_id;
        target.updated_by_type = actor.actor_type.clone();
        self.store.update_credential(target).await?;
        Ok(())
    }
}

fn passkey_meta(cred: &UserCredential) -> Result<PasskeyMeta, IdentityError> {
    cred.public_data_json
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok())
        .ok_or_else(|| IdentityError::Configuration("corrupt passkey meta".to_owned()))
}
