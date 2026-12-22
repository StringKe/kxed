//! 注册新主体（含 `Settings` 热策略覆盖、3 档删后再注册检查、并发唯一冲突兜底与 `public_id` 碰撞重试）。

use super::IdentityService;
use crate::identity::compat::{generate_security_stamp, UtcTimestamp};
use crate::identity::config::ReRegistrationPolicy;
use crate::identity::error::IdentityError;
use crate::identity::events::IdentityEvent;
use crate::identity::hooks::{AuthActionKind, RiskDecision};
use crate::identity::model::{
    CredentialStatus, CredentialType, IdentityStatus, IdentityType, RequiredAction, User,
    UserCredential, UserIdentity,
};
use crate::identity::normalize::{
    normalize_identifier, validate_iana_timezone, validate_locale_tag,
};
use crate::identity::types::RegisterRequest;
use std::time::Duration;

impl IdentityService {
    /// 注册新主体：支持 3 档删后再注册策略、风控钩子、`Settings` 热覆盖与并发唯一冲突回退检查。
    pub async fn register(
        &self,
        req: RegisterRequest,
    ) -> Result<(User, UserIdentity), IdentityError> {
        self.register_inner(req, true).await
    }

    /// 管理员/运维后台开户：绕过公开自助注册与邀请码开关，其余密码强度、标识唯一锁与 3 档删号策略严格保持一致。
    pub async fn register_by_admin(
        &self,
        req: RegisterRequest,
    ) -> Result<(User, UserIdentity), IdentityError> {
        self.register_inner(req, false).await
    }

    async fn register_inner(
        &self,
        req: RegisterRequest,
        enforce_public_signup: bool,
    ) -> Result<(User, UserIdentity), IdentityError> {
        if enforce_public_signup {
            let overrides = self.runtime_overrides();
            let self_reg_enabled = overrides
                .self_registration_enabled
                .unwrap_or(self.config.policy.self_registration_enabled);
            if !self_reg_enabled {
                return Err(IdentityError::FeatureDisabled(
                    "self_registration".to_owned(),
                ));
            }
            if overrides
                .registration_blocked_realms
                .contains(&req.realm_id)
            {
                return Err(IdentityError::FeatureDisabled(format!(
                    "registration_realm_{}",
                    req.realm_id
                )));
            }
            if overrides
                .invite_only
                .unwrap_or(self.config.policy.invite_only)
            {
                return Err(IdentityError::FeatureDisabled("invite_only".to_owned()));
            }
        }
        let rule = self
            .config
            .policy
            .rule_for_realm(&req.realm_id, &req.identity_type)
            .filter(|r| r.enabled)
            .ok_or_else(|| IdentityError::FeatureDisabled(req.identity_type.as_db_str()))?
            .clone();
        if rule.require_verify_on_signup && !req.verified {
            return Err(IdentityError::invalid_input(
                "verified",
                "identity verification is required on signup",
            ));
        }

        let norm = normalize_identifier(&req.identity_type, &req.identifier)?;
        let scope_key = rule
            .scope
            .resolve(&req.realm_id, req.scope_override.as_deref());
        let scope_id_key = format!("{scope_key}|{}|{}", req.identity_type, norm.key);
        self.rate_limiter
            .check_login_attempt(req.risk.client_ip, &scope_id_key, None)?;
        match self
            .hooks
            .before_auth_action(AuthActionKind::Register, &req.risk)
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

        let locale = req
            .preferred_locale
            .as_deref()
            .map(validate_locale_tag)
            .transpose()?;
        let timezone = req
            .timezone
            .as_deref()
            .map(validate_iana_timezone)
            .transpose()?;
        let pwd_hash = req
            .password
            .as_ref()
            .map(|p| self.password.hash_password(p))
            .transpose()?;

        self.enforce_re_registration_policy(&scope_key, &req.identity_type, &norm.key)
            .await?;
        if self
            .store
            .find_identity_by_key(&scope_key, &req.identity_type, &norm.key)
            .await?
            .is_some()
        {
            return Err(IdentityError::IdentityAlreadyBound);
        }

        let now = UtcTimestamp::now();
        let user_id = kxed_utils::id::next_id_i64();
        let stamp = generate_security_stamp().map_err(IdentityError::unavailable)?;
        let slot_key = rule
            .single_active_per_user
            .then(|| UserIdentity::make_active_slot_key(user_id, &req.identity_type));
        let identity = UserIdentity {
            id: kxed_utils::id::next_id_i64(),
            user_id,
            scope_key: scope_key.clone(),
            identity_type: req.identity_type.clone(),
            identifier_key: Some(norm.key.clone()),
            identifier_raw: Some(norm.raw.clone()),
            erased_hash: None,
            erased_lock_hash: None,
            is_primary: true,
            verified_at: req.verified.then_some(now),
            verified_source: req.verified.then(|| req.verified_source.clone()).flatten(),
            status: IdentityStatus::Active,
            unbound_at: None,
            active_slot_key: slot_key,
            meta_json: req
                .display_name
                .as_deref()
                .map(|d| serde_json::json!({ "display_name": d }).to_string()),
            created_at: now,
            created_by_id: req.actor.actor_id,
            created_by_type: req.actor.actor_type.clone(),
            updated_at: now,
            updated_by_id: req.actor.actor_id,
            updated_by_type: req.actor.actor_type.clone(),
            deleted_at: None,
            deleted_by_id: None,
            deleted_by_type: None,
        };
        let credential = pwd_hash.map(|hash| UserCredential {
            id: kxed_utils::id::next_id_i64(),
            user_id,
            credential_type: CredentialType::Password,
            label: None,
            key_prefix: None,
            secret_hash: Some(hash),
            secret_enc: None,
            public_data_json: None,
            status: CredentialStatus::Active,
            is_must_rotate: req.is_must_rotate_password,
            active_singleton_key: UserCredential::make_singleton_key(
                user_id,
                CredentialType::Password,
            ),
            lookup_hash: None,
            last_used_at: None,
            expires_at: None,
            revoked_at: None,
            created_at: now,
            created_by_id: req.actor.actor_id,
            created_by_type: req.actor.actor_type.clone(),
            updated_at: now,
            updated_by_id: req.actor.actor_id,
            updated_by_type: req.actor.actor_type.clone(),
            deleted_at: None,
            deleted_by_id: None,
            deleted_by_type: None,
        });

        // 单事务原子落库 users + user_identities + 可选初始密码，仅 public_id 冲突时重试，唯一锁冲突零孤儿行。
        let mut atomic_out = None;
        for _ in 0..8 {
            let public_id = self.public_id_gen.next_public_id(&req.realm_id, req.kind)?;
            let user_candidate = super::guest::build_active_user(
                user_id,
                &req.realm_id,
                public_id,
                req.kind,
                stamp.clone(),
                locale.clone(),
                timezone.clone(),
                &req.actor,
                now,
            );
            match self
                .store
                .register_account_atomic(user_candidate, identity.clone(), credential.clone())
                .await
            {
                Ok(pair) => {
                    atomic_out = Some(pair);
                    break;
                }
                Err(IdentityError::Conflict(msg)) if msg.contains("uk_users_realm_public_id") => {
                    continue;
                }
                Err(err) => return Err(err),
            }
        }
        let (user, inserted_identity) = atomic_out.ok_or_else(|| {
            IdentityError::Conflict("failed to allocate unique public_id after retries".to_owned())
        })?;

        self.events.emit(&IdentityEvent::UserCreated {
            realm_id: user.realm_id.clone(),
            user_id: user.id,
            public_id: user.public_id.clone(),
            kind: user.kind,
            occurred_at: now,
        });
        self.record_auth_event(
            &user.realm_id,
            Some(user.id),
            None,
            "register",
            Some(&req.identity_type),
            Some(&norm.raw),
            None,
            req.risk.client_ip.map(|ip| ip.to_string()).as_deref(),
            req.risk.user_agent.as_deref(),
        )
        .await;
        Ok((user, inserted_identity))
    }

    pub(crate) async fn enforce_re_registration_policy(
        &self,
        scope_key: &str,
        identity_type: &IdentityType,
        identifier_key: &str,
    ) -> Result<(), IdentityError> {
        let candidates = self.candidate_erased_hashes(scope_key, identity_type, identifier_key);
        let erased_rows = self
            .store
            .find_identities_by_erased_hashes(scope_key, identity_type, &candidates)
            .await?;
        if erased_rows.is_empty() {
            return Ok(());
        }
        let policy = self.config.policy.re_registration_policy_for(identity_type);
        let now = UtcTimestamp::now();
        match policy {
            ReRegistrationPolicy::Forbid => Err(IdentityError::IdentityRetired),
            ReRegistrationPolicy::ReopenOriginalAfterCooldown { cooldown_days } => {
                if let Some(row) = erased_rows.iter().find(|r| r.erased_lock_hash.is_some()) {
                    let owner = self.store.find_user_by_id(row.user_id).await?;
                    let erased_at = owner
                        .as_ref()
                        .and_then(|u| u.erased_at.or(u.deleted_at))
                        .unwrap_or(row.updated_at);
                    let unlock_at =
                        erased_at.checked_add(Duration::from_secs(cooldown_days * 86_400));
                    if now < unlock_at {
                        let rem_secs = ((unlock_at.as_unix_micros() - now.as_unix_micros())
                            / 1_000_000)
                            .max(1) as u64;
                        return Err(IdentityError::AccountErasedRecently {
                            retry_after_days: rem_secs.div_ceil(86_400),
                        });
                    }
                    return Err(IdentityError::ReopenRequired);
                }
                Ok(())
            }
            ReRegistrationPolicy::AllowNewAccount { cooldown_days } => {
                let cooldown = Duration::from_secs(cooldown_days * 86_400);
                for mut row in erased_rows {
                    if row.erased_lock_hash.is_none() {
                        continue;
                    }
                    let owner = self.store.find_user_by_id(row.user_id).await?;
                    let erased_at = owner
                        .as_ref()
                        .and_then(|u| u.erased_at.or(u.deleted_at))
                        .unwrap_or(row.updated_at);
                    let unlock_at = erased_at.checked_add(cooldown);
                    if now < unlock_at {
                        let rem_secs = ((unlock_at.as_unix_micros() - now.as_unix_micros())
                            / 1_000_000)
                            .max(1) as u64;
                        return Err(IdentityError::AccountErasedRecently {
                            retry_after_days: rem_secs.div_ceil(86_400),
                        });
                    }
                    row.erased_lock_hash = None;
                    row.updated_at = now;
                    self.store.update_identity(row).await?;
                }
                Ok(())
            }
        }
    }
}
