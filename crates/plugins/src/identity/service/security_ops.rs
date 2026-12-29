//! 改密/重置密码、语言/时区偏好更新与一键全 Realm 应急撤权/批量强制改密。

use super::IdentityService;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp, generate_security_stamp};
use crate::identity::error::IdentityError;
use crate::identity::events::IdentityEvent;
use crate::identity::model::{CredentialStatus, CredentialType, User, UserCredential};
use crate::identity::normalize::{validate_iana_timezone, validate_locale_tag};
use kxed_core::SecretString;

impl IdentityService {
    /// 核对已登录本人的当前密码：失败与登录计入同一份账户退避，退避期内不再校验密码。
    /// 验对后由调用方清零：停用两步验证还要核对验证码，在这里清零等于不限猜码次数。
    pub(crate) fn verify_current_password(
        &self,
        user_id: i64,
        password: &SecretString,
        stored_hash: Option<&str>,
    ) -> Result<(), IdentityError> {
        self.rate_limiter
            .check_login_attempt(None, "password", Some(user_id))?;
        if self
            .password
            .verify_password_or_dummy(password, stored_hash)?
            .matched
        {
            return Ok(());
        }
        self.rate_limiter.record_user_failure(user_id);
        Err(IdentityError::Unauthenticated(
            "current password mismatch".to_owned(),
        ))
    }

    /// 密码验对后清零账户失败数。开了两步验证的账号等动态码或恢复码验对才清：否则知道密码的人反复验密码就能不限次猜码。
    pub(crate) async fn clear_failures_after_password(
        &self,
        user_id: i64,
    ) -> Result<(), IdentityError> {
        let totp = self
            .store
            .list_credentials_by_user(
                user_id,
                Some(CredentialType::Totp),
                Some(CredentialStatus::Active),
            )
            .await?;
        if totp.is_empty() {
            self.rate_limiter.clear_user_failures(user_id);
        }
        Ok(())
    }

    /// 修改密码（校验旧密码）或管理员/OTP 重置密码：吊销旧密码、轮换 `security_stamp`、推进 `revoked_before_at` 并强退会话。
    pub async fn change_password(
        &self,
        user_id: i64,
        current_password: Option<&SecretString>,
        new_password: &SecretString,
        keep_session_id: Option<i64>,
        is_must_rotate: bool,
        actor: &AuditActorStamp,
    ) -> Result<User, IdentityError> {
        let mut user = self
            .store
            .find_user_by_id(user_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("user not found".to_owned()))?;
        if !user.is_operable() {
            return Err(IdentityError::Forbidden("user is not active".to_owned()));
        }
        let existing = self
            .store
            .list_credentials_by_user(
                user_id,
                Some(CredentialType::Password),
                Some(CredentialStatus::Active),
            )
            .await?;
        if let Some(cur_pwd) = current_password {
            self.verify_current_password(
                user_id,
                cur_pwd,
                existing.first().and_then(|c| c.secret_hash.as_deref()),
            )?;
            self.clear_failures_after_password(user_id).await?;
        }
        let new_hash = self.password.hash_password(new_password)?;
        let now = UtcTimestamp::now();
        for mut old in existing {
            old.status = CredentialStatus::Revoked;
            old.active_singleton_key = None;
            old.revoked_at = Some(now);
            old.updated_at = now;
            old.updated_by_id = actor.actor_id;
            old.updated_by_type = actor.actor_type.clone();
            self.store.update_credential(old).await?;
        }
        let cred = UserCredential {
            id: kxed_utils::id::next_id_i64(),
            user_id,
            credential_type: CredentialType::Password,
            label: None,
            key_prefix: None,
            secret_hash: Some(new_hash),
            secret_enc: None,
            public_data_json: None,
            status: CredentialStatus::Active,
            is_must_rotate,
            active_singleton_key: UserCredential::make_singleton_key(
                user_id,
                CredentialType::Password,
            ),
            lookup_hash: None,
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
        self.store.insert_credential(cred).await?;

        user.security_stamp = generate_security_stamp().map_err(IdentityError::unavailable)?;
        user.revoked_before_at = Some(now);
        user.updated_at = now;
        user.updated_by_id = actor.actor_id;
        user.updated_by_type = actor.actor_type.clone();
        let updated = self.store.update_user(user).await?;

        let revoked = self
            .store
            .revoke_user_sessions(user_id, None, keep_session_id, "password_changed", now)
            .await?;
        if revoked > 0 {
            self.metrics
                .record_session_revoked(&updated.realm_id, "password_changed", revoked);
        }
        self.events.emit(&IdentityEvent::CredentialChanged {
            realm_id: updated.realm_id.clone(),
            user_id,
            credential_type: CredentialType::Password,
            action: "rotated".to_owned(),
            occurred_at: now,
        });
        self.events.emit(&IdentityEvent::SessionRevoked {
            realm_id: updated.realm_id.clone(),
            user_id,
            session_id: None,
            reason: "password_changed".to_owned(),
            occurred_at: now,
        });
        Ok(updated)
    }

    /// 更新用户显式语言（BCP 47）与 IANA 时区偏好（不轮换安全戳，不影响在线会话）。
    pub async fn update_preferences(
        &self,
        user_id: i64,
        preferred_locale: Option<Option<&str>>,
        timezone: Option<Option<&str>>,
        actor: &AuditActorStamp,
    ) -> Result<User, IdentityError> {
        let mut user = self
            .store
            .find_user_by_id(user_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("user not found".to_owned()))?;
        if !user.is_operable() {
            return Err(IdentityError::Forbidden("user is not active".to_owned()));
        }
        if let Some(opt_loc) = preferred_locale {
            user.preferred_locale = opt_loc.map(validate_locale_tag).transpose()?;
        }
        if let Some(opt_tz) = timezone {
            user.timezone = opt_tz.map(validate_iana_timezone).transpose()?;
        }
        user.updated_at = UtcTimestamp::now();
        user.updated_by_id = actor.actor_id;
        user.updated_by_type = actor.actor_type.clone();
        self.store.update_user(user).await
    }

    /// 应急响应：一键推进全 Realm 撤销水位、轮换安全戳，下线全部活跃会话并吊销全部有效 API key；返回受影响主体数。
    pub async fn emergency_revoke_realm(
        &self,
        realm_id: &str,
        reason: &str,
        actor: &AuditActorStamp,
    ) -> Result<u64, IdentityError> {
        let now = UtcTimestamp::now();
        let affected = self
            .store
            .revoke_realm_all_before(realm_id, now, reason, actor)
            .await?;
        self.events.emit(&IdentityEvent::RealmRevokedAll {
            realm_id: realm_id.to_owned(),
            revoked_before: now,
            reason: reason.to_owned(),
            occurred_at: now,
        });
        Ok(affected)
    }

    /// 应急响应：一键标记某 Realm 下所有活跃密码凭据为下次登录强制改密（`is_must_rotate = true`）。
    pub async fn emergency_force_rotate_passwords(
        &self,
        realm_id: &str,
        actor: &AuditActorStamp,
    ) -> Result<u64, IdentityError> {
        self.store
            .force_rotate_passwords_in_realm(realm_id, actor)
            .await
    }
}
