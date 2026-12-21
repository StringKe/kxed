//! Passkey（WebAuthn / FIDO2）服务编排：按 Realm 独立 RP ID、Discoverable 登录、`sign_count` 防克隆与最后方式防锁死。

use super::IdentityService;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::error::IdentityError;
use crate::identity::factors::{
    PasskeyFactor, PasskeyFinishLoginInput, PasskeyFinishRegisterInput, PasskeyStartLoginOutput,
    PasskeyStartRegisterOutput,
};
use crate::identity::model::{CredentialStatus, CredentialType, PasskeyMeta, UserCredential};
use crate::identity::types::{IssueSessionOptions, IssuedSession};

impl IdentityService {
    /// 发起 Passkey 注册（按 Realm 独立 `rp_id` 并强制每主体上限 32）。
    pub async fn start_passkey_register(
        &self,
        user_id: i64,
        state_json: String,
    ) -> Result<PasskeyStartRegisterOutput, IdentityError> {
        let user = self
            .store
            .find_user_by_id(user_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("user not found".to_owned()))?;
        if !user.is_operable() {
            return Err(IdentityError::Forbidden("user is not active".to_owned()));
        }
        let pk_realm = self
            .config
            .policy
            .realm_config(&user.realm_id)
            .passkey
            .ok_or_else(|| IdentityError::FeatureDisabled("passkey_realm_config".to_owned()))?;
        let existing = self
            .store
            .list_credentials_by_user(
                user_id,
                Some(CredentialType::Passkey),
                Some(CredentialStatus::Active),
            )
            .await?;
        self.passkey.start_register(
            &pk_realm,
            &user.realm_id,
            user_id,
            existing.len(),
            state_json,
        )
    }

    /// 完成 Passkey 注册：原子消费挑战并写入 `<p>_user_credentials(credential_type = 'passkey')`。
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
        let challenge = self
            .passkey
            .consume_challenge(&input.challenge_id, &user.realm_id)?;
        if challenge.user_id != Some(user_id) {
            return Err(IdentityError::InvalidChallenge);
        }
        let lookup_hash = PasskeyFactor::lookup_hash_from_b64(&input.credential_id_b64)?;
        let meta = PasskeyMeta {
            credential_id_b64: input.credential_id_b64,
            passkey_json: input.passkey_json,
            transports: input.transports,
            sign_count: input.sign_count,
            aaguid: input.aaguid,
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

    /// 发起 Passkey 登录（支持 Discoverable 无用户名登录与指定主体登录）。
    pub async fn start_passkey_login(
        &self,
        realm_id: &str,
        user_id: Option<i64>,
    ) -> Result<PasskeyStartLoginOutput, IdentityError> {
        let pk_realm = self
            .config
            .policy
            .realm_config(realm_id)
            .passkey
            .ok_or_else(|| IdentityError::FeatureDisabled("passkey_realm_config".to_owned()))?;
        let mut allow_ids = Vec::new();
        if let Some(uid) = user_id {
            let list = self
                .store
                .list_credentials_by_user(
                    uid,
                    Some(CredentialType::Passkey),
                    Some(CredentialStatus::Active),
                )
                .await?;
            for cred in list {
                if let Some(meta) = cred
                    .public_data_json
                    .as_deref()
                    .and_then(|s| serde_json::from_str::<PasskeyMeta>(s).ok())
                {
                    allow_ids.push(meta.credential_id_b64);
                }
            }
        }
        self.passkey
            .start_login(&pk_realm, realm_id, user_id, allow_ids)
    }

    /// 完成 Passkey 登录：校验挑战、`sign_count` 防克隆递减、主体活性并签发会话。
    pub async fn finish_passkey_login(
        &self,
        realm_id: &str,
        input: PasskeyFinishLoginInput,
        mut session_opts: IssueSessionOptions,
    ) -> Result<IssuedSession, IdentityError> {
        let challenge = self
            .passkey
            .consume_challenge(&input.challenge_id, realm_id)?;
        let lookup_hash = PasskeyFactor::lookup_hash_from_b64(&input.credential_id_b64)?;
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
        if challenge.user_id.is_some_and(|uid| uid != cred.user_id) {
            return Err(IdentityError::Unauthenticated(
                "passkey subject mismatch".to_owned(),
            ));
        }
        let mut meta: PasskeyMeta = cred
            .public_data_json
            .as_deref()
            .and_then(|s| serde_json::from_str(s).ok())
            .ok_or_else(|| IdentityError::Configuration("corrupt passkey meta".to_owned()))?;
        let next_count = PasskeyFactor::verify_sign_count(meta.sign_count, input.new_sign_count)?;
        meta.sign_count = next_count;
        if let Some(updated_json) = input.updated_passkey_json {
            meta.passkey_json = updated_json;
        }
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

    /// 重命名指定 Passkey 标签。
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
