//! 匿名游客（`guest`）惰性建号、IP 限流防灌库、原地转正（`user_id` 不变）与定时分批清理过期游客。

use super::IdentityService;
use crate::identity::compat::{AuditActorStamp, UtcTimestamp};
use crate::identity::error::IdentityError;
use crate::identity::events::IdentityEvent;
use crate::identity::hooks::{AuthActionKind, RiskCtx, RiskDecision};
use crate::identity::model::{
    CredentialStatus, CredentialType, IdentityStatus, IdentityType, RequiredAction, SessionKind,
    User, UserCredential, UserIdentity, UserKind,
};
use crate::identity::normalize::{normalize_identifier, validate_locale_tag};
use crate::identity::types::{IssueSessionOptions, IssuedSession};
use kxed_core::SecretString;
use std::net::IpAddr;
use std::time::Duration;

impl IdentityService {
    /// 惰性创建匿名游客主体与高熵随机令牌会话（受 IP 每分钟限流保护，不用明文 `user_id` 作令牌）。
    pub async fn create_guest_session(
        &self,
        realm_id: &str,
        client_ip: Option<IpAddr>,
        preferred_locale: Option<&str>,
        risk: &RiskCtx,
    ) -> Result<IssuedSession, IdentityError> {
        let sess_policy = self.session_policy_for_realm(realm_id);
        if !sess_policy.guest.enabled {
            return Err(IdentityError::FeatureDisabled("guest".to_owned()));
        }
        self.rate_limiter
            .check_guest_creation(client_ip, sess_policy.guest.max_creations_per_ip_per_min)?;
        match self
            .hooks
            .before_auth_action(AuthActionKind::GuestCreate, risk)
            .await?
        {
            RiskDecision::Allow => {}
            RiskDecision::Deny { reason } => return Err(IdentityError::Forbidden(reason)),
            RiskDecision::RequireActions(actions) => {
                return Err(IdentityError::RequiredActionsPending {
                    actions: actions.iter().map(RequiredAction::code).collect(),
                });
            }
        }
        let locale = preferred_locale.map(validate_locale_tag).transpose()?;
        let now = UtcTimestamp::now();
        let user = self
            .insert_user_with_public_id_retry(
                kxed_utils::id::next_id_i64(),
                realm_id,
                UserKind::Guest,
                locale,
                None,
                &AuditActorStamp::system(),
                now,
            )
            .await?;
        let issued = self
            .issue_session(
                &user,
                IssueSessionOptions {
                    session_kind: Some(SessionKind::Web),
                    client_ip: client_ip.map(|ip| ip.to_string()),
                    amr: vec!["guest".to_owned()],
                    ..IssueSessionOptions::default()
                },
            )
            .await?;
        self.metrics.record_guest_created(realm_id);
        Ok(issued)
    }

    /// 游客原地转正：绑定首个身份并将 `kind` 原地升级为 `member`（`user_id` 永不改变，业务记录不断链）。
    #[allow(clippy::too_many_arguments)]
    pub async fn upgrade_guest_in_place(
        &self,
        guest_user_id: i64,
        identity_type: IdentityType,
        identifier: &str,
        scope_override: Option<&str>,
        password: Option<SecretString>,
        verified_source: Option<&str>,
        actor: &AuditActorStamp,
    ) -> Result<(User, UserIdentity), IdentityError> {
        let mut user = self
            .store
            .find_user_by_id(guest_user_id)
            .await?
            .ok_or_else(|| IdentityError::NotFound("guest user not found".to_owned()))?;
        if user.kind != UserKind::Guest || !user.is_operable() {
            return Err(IdentityError::Conflict(
                "user is not an active guest".to_owned(),
            ));
        }
        let sess_policy = self.session_policy_for_realm(&user.realm_id);
        if !sess_policy.guest.allow_upgrade_in_place {
            return Err(IdentityError::FeatureDisabled(
                "guest_upgrade_in_place".to_owned(),
            ));
        }
        let rule = self
            .config
            .policy
            .rule_for_realm(&user.realm_id, &identity_type)
            .filter(|r| r.enabled)
            .ok_or_else(|| IdentityError::FeatureDisabled(identity_type.as_db_str()))?;
        let norm = normalize_identifier(&identity_type, identifier)?;
        let scope_key = rule.scope.resolve(&user.realm_id, scope_override);
        self.enforce_re_registration_policy(&scope_key, &identity_type, &norm.key)
            .await?;
        if self
            .store
            .find_identity_by_key(&scope_key, &identity_type, &norm.key)
            .await?
            .is_some()
        {
            return Err(IdentityError::IdentityAlreadyBound);
        }

        let now = UtcTimestamp::now();
        let identity = UserIdentity {
            id: kxed_utils::id::next_id_i64(),
            user_id: user.id,
            scope_key,
            identity_type: identity_type.clone(),
            identifier_key: Some(norm.key),
            identifier_raw: Some(norm.raw),
            erased_hash: None,
            erased_lock_hash: None,
            is_primary: true,
            verified_at: verified_source.map(|_| now),
            verified_source: verified_source.map(str::to_owned),
            status: IdentityStatus::Active,
            unbound_at: None,
            active_slot_key: rule
                .single_active_per_user
                .then(|| UserIdentity::make_active_slot_key(user.id, &identity_type)),
            meta_json: None,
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
        let inserted = self.store.insert_identity(identity).await?;
        if let Some(pwd) = password {
            let hash = self.password.hash_password(&pwd)?;
            self.store
                .insert_credential(UserCredential {
                    id: kxed_utils::id::next_id_i64(),
                    user_id: user.id,
                    credential_type: CredentialType::Password,
                    label: None,
                    key_prefix: None,
                    secret_hash: Some(hash),
                    secret_enc: None,
                    public_data_json: None,
                    status: CredentialStatus::Active,
                    is_must_rotate: false,
                    active_singleton_key: UserCredential::make_singleton_key(
                        user.id,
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
                })
                .await?;
        }
        user.kind = UserKind::Member;
        user.updated_at = now;
        user.updated_by_id = actor.actor_id;
        user.updated_by_type = actor.actor_type.clone();
        let upgraded = self.store.update_user(user).await?;
        self.metrics.record_guest_upgraded(&upgraded.realm_id);
        self.events.emit(&IdentityEvent::GuestUpgraded {
            realm_id: upgraded.realm_id.clone(),
            user_id: upgraded.id,
            identity_type,
            occurred_at: now,
        });
        Ok((upgraded, inserted))
    }

    /// 分批清理该 Realm 下超过其 `expire_cleanup_days` 未转正且无活跃会话的过期游客主体；`expire_cleanup_days == 0` 时跳过清理。
    pub async fn purge_expired_guests(
        &self,
        realm_id: &str,
        batch_size: u64,
    ) -> Result<u64, IdentityError> {
        let days = self
            .session_policy_for_realm(realm_id)
            .guest
            .expire_cleanup_days;
        if days == 0 {
            return Ok(0);
        }
        let cutoff = UtcTimestamp::now().checked_sub(Duration::from_secs(days * 86_400));
        self.store
            .purge_expired_guests(realm_id, cutoff, batch_size)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn insert_user_with_public_id_retry(
        &self,
        user_id: i64,
        realm_id: &str,
        kind: UserKind,
        preferred_locale: Option<String>,
        timezone: Option<String>,
        actor: &AuditActorStamp,
        now: UtcTimestamp,
    ) -> Result<User, IdentityError> {
        let stamp = crate::identity::compat::generate_security_stamp()
            .map_err(IdentityError::unavailable)?;
        for _ in 0..8 {
            let public_id = self.public_id_gen.next_public_id(realm_id, kind)?;
            let user = build_active_user(
                user_id,
                realm_id,
                public_id,
                kind,
                stamp.clone(),
                preferred_locale.clone(),
                timezone.clone(),
                actor,
                now,
            );
            match self.store.insert_user(user).await {
                Ok(inserted) => return Ok(inserted),
                Err(IdentityError::Conflict(_)) => continue,
                Err(err) => return Err(err),
            }
        }
        Err(IdentityError::Conflict(
            "failed to allocate unique public_id after retries".to_owned(),
        ))
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_active_user(
    id: i64,
    realm_id: &str,
    public_id: String,
    kind: UserKind,
    security_stamp: String,
    preferred_locale: Option<String>,
    timezone: Option<String>,
    actor: &AuditActorStamp,
    now: UtcTimestamp,
) -> User {
    User {
        id,
        realm_id: realm_id.to_owned(),
        public_id,
        kind,
        status: crate::identity::model::UserStatus::Active,
        status_reason: None,
        merged_into_user_id: None,
        security_stamp,
        revoked_before_at: None,
        preferred_locale,
        timezone,
        erased_at: None,
        lock_version: 0,
        created_at: now,
        created_by_id: actor.actor_id,
        created_by_type: actor.actor_type.clone(),
        updated_at: now,
        updated_by_id: actor.actor_id,
        updated_by_type: actor.actor_type.clone(),
        deleted_at: None,
        deleted_by_id: None,
        deleted_by_type: None,
    }
}
