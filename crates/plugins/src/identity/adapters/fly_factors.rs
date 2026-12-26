//! Fly 后台账号适配器的密码登录、TOTP、档案更新与自助注册内部实现。

use super::fly::FlyIdentityAdapter;
use super::fly_tokens::{extract_profile_fields, map_identity_to_account_err};
use crate::identity::compat::{AuditActorStamp, UtcTimestamp, is_constant_time_str_eq};
use crate::identity::error::IdentityError;
use crate::identity::hooks::RiskCtx;
use crate::identity::model::{
    CredentialStatus, CredentialType, IdentityStatus, IdentityType, RequiredAction, UserKind,
};
use crate::identity::store::is_tenant_active;
use crate::identity::types::{
    AutoPasswordLoginRequest, IssueSessionOptions, LoginOutcome, RegisterRequest,
};
use kxed_core::{ExposeSecret, SecretString};
use kxed_livecell::fly::account::{
    AccountError, AccountLogin, AccountPrincipal, AccountTenant, DEFAULT_TENANT,
    DEFAULT_TENANT_NAME, NewAccount, PendingTotp, account_id, is_valid_account_name,
};
use kxed_livecell::sdui::Viewer;
use std::net::IpAddr;

impl FlyIdentityAdapter {
    pub(super) async fn verify_user_password(
        &self,
        user_id: i64,
        raw_pwd: &str,
    ) -> Result<bool, AccountError> {
        let creds = self
            .handle
            .store()
            .list_credentials_by_user(
                user_id,
                Some(CredentialType::Password),
                Some(CredentialStatus::Active),
            )
            .await
            .map_err(map_identity_to_account_err)?;
        let secret = SecretString::from(raw_pwd.to_owned());
        self.handle
            .password
            .verify_password_or_dummy(
                &secret,
                creds.first().and_then(|c| c.secret_hash.as_deref()),
            )
            .map(|o| o.matched)
            .map_err(map_identity_to_account_err)
    }

    pub(super) async fn fly_login(
        &self,
        identifier: &str,
        password: &str,
        source: Option<IpAddr>,
    ) -> Result<AccountLogin, AccountError> {
        let req = AutoPasswordLoginRequest {
            realm_id: self.realm_id.clone(),
            identifier: identifier.to_owned(),
            scope_override: None,
            password: SecretString::from(password.to_owned()),
            session: IssueSessionOptions::default(),
            risk: RiskCtx {
                realm_id: self.realm_id.clone(),
                client_ip: source,
                ..RiskCtx::default()
            },
        };
        match self
            .handle
            .login_with_password_auto(req)
            .await
            .map_err(map_identity_to_account_err)?
        {
            LoginOutcome::Authenticated(issued) => {
                Ok(AccountLogin::Authenticated(AccountPrincipal {
                    subject: issued.user.id.to_string(),
                    security_stamp: issued.user.security_stamp,
                }))
            }
            LoginOutcome::Challenge {
                user_id,
                required_actions,
                ..
            } => {
                let user = self
                    .handle
                    .store()
                    .find_user_by_id(user_id)
                    .await
                    .map_err(map_identity_to_account_err)?
                    .ok_or(AccountError::InvalidCredentials)?;
                let principal = AccountPrincipal {
                    subject: user.id.to_string(),
                    security_stamp: user.security_stamp,
                };
                if required_actions.contains(&RequiredAction::VerifyTotp) {
                    return Ok(AccountLogin::Challenge(principal));
                }
                let handled_by_fly_compliance = !required_actions.is_empty()
                    && required_actions.iter().all(|action| {
                        matches!(
                            action,
                            RequiredAction::RotatePassword | RequiredAction::EnrollTotp
                        )
                    });
                if handled_by_fly_compliance {
                    Ok(AccountLogin::Authenticated(principal))
                } else {
                    Err(AccountError::Denied)
                }
            }
        }
    }

    pub(super) async fn fly_challenge(
        &self,
        principal: &AccountPrincipal,
        code: &str,
    ) -> Result<AccountPrincipal, AccountError> {
        let user_id = account_id(&principal.subject).ok_or(AccountError::Denied)?;
        let user = self
            .handle
            .store()
            .find_user_by_id(user_id)
            .await
            .map_err(map_identity_to_account_err)?
            .ok_or(AccountError::Denied)?;
        if !user.is_operable()
            || user.realm_id != self.realm_id
            || !is_constant_time_str_eq(&user.security_stamp, &principal.security_stamp)
        {
            return Err(AccountError::Denied);
        }
        self.handle
            .verify_totp_or_recovery_for_user(user_id, code)
            .await
            .map_err(map_totp_err)?;
        Ok(AccountPrincipal {
            subject: user.id.to_string(),
            security_stamp: user.security_stamp,
        })
    }

    pub(super) async fn fly_update_profile(
        &self,
        viewer: &Viewer,
        display_name: &str,
    ) -> Result<(), AccountError> {
        let user_id = self.guard.account_id_of(viewer)?;
        if !is_valid_account_name(display_name) {
            return Err(AccountError::InvalidName);
        }
        let rows = self
            .handle
            .store()
            .list_identities_by_user(user_id, Some(IdentityStatus::Active))
            .await
            .map_err(map_identity_to_account_err)?;
        let mut target = rows
            .iter()
            .find(|r| r.is_primary)
            .or_else(|| rows.first())
            .cloned()
            .ok_or(AccountError::NotFound)?;
        let mut meta = target
            .meta_json
            .as_deref()
            .and_then(|s| {
                serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(s).ok()
            })
            .unwrap_or_default();
        meta.insert(
            "display_name".to_owned(),
            serde_json::Value::String(display_name.to_owned()),
        );
        target.meta_json = serde_json::to_string(&meta).ok();
        target.updated_at = UtcTimestamp::now();
        self.handle
            .store()
            .update_identity(target)
            .await
            .map_err(map_identity_to_account_err)?;
        crate::auth::invalidate_turn_auth_caches();
        Ok(())
    }

    pub(super) async fn fly_begin_forced_totp(
        &self,
        viewer: &Viewer,
    ) -> Result<PendingTotp, AccountError> {
        let user_id = self.guard.account_id_of(viewer)?;
        let summary = self
            .handle
            .account_summary(user_id)
            .await
            .map_err(map_identity_to_account_err)?;
        let (primary, _, _) = extract_profile_fields(&summary.user, &summary.identities);
        let actor = AuditActorStamp::new(Some(user_id), Some("employee"));
        let out = self
            .handle
            .begin_totp_enrollment(user_id, &primary, &actor)
            .await
            .map_err(map_identity_to_account_err)?;
        Ok(PendingTotp {
            secret: out.secret_base32.expose_secret().to_owned(),
            uri: out.otpauth_uri,
            recovery_codes: out.recovery_codes,
        })
    }

    pub(super) async fn fly_disable_totp(
        &self,
        viewer: &Viewer,
        password: &str,
        code: &str,
    ) -> Result<(), AccountError> {
        let user_id = self.guard.account_id_of(viewer)?;
        if !self.verify_user_password(user_id, password).await? {
            return Err(AccountError::InvalidCredentials);
        }
        self.handle
            .verify_totp_or_recovery_for_user(user_id, code)
            .await
            .map_err(map_totp_err)?;
        let actor = AuditActorStamp::new(Some(user_id), Some("employee"));
        self.handle
            .reset_totp(user_id, None, &actor)
            .await
            .map_err(map_identity_to_account_err)
    }

    pub(super) async fn fly_register(
        &self,
        account: NewAccount<'_>,
        source: Option<IpAddr>,
    ) -> Result<AccountPrincipal, AccountError> {
        if !is_valid_account_name(account.username) || !is_valid_account_name(account.display_name)
        {
            return Err(AccountError::InvalidName);
        }
        let req = RegisterRequest {
            realm_id: self.realm_id.clone(),
            kind: UserKind::Staff,
            identity_type: IdentityType::Username,
            identifier: account.username.to_owned(),
            scope_override: None,
            password: Some(SecretString::from(account.password.to_owned())),
            display_name: Some(account.display_name.to_owned()),
            preferred_locale: None,
            timezone: None,
            verified: true,
            verified_source: Some("fly_register".to_owned()),
            is_must_rotate_password: false,
            risk: RiskCtx {
                realm_id: self.realm_id.clone(),
                client_ip: source,
                ..RiskCtx::default()
            },
            actor: AuditActorStamp::system(),
        };
        let (user, _) = self
            .handle
            .register(req)
            .await
            .map_err(map_identity_to_account_err)?;
        Ok(AccountPrincipal {
            subject: user.id.to_string(),
            security_stamp: user.security_stamp,
        })
    }

    pub(super) async fn fly_tenants(
        &self,
        viewer: &Viewer,
    ) -> Result<Vec<AccountTenant>, AccountError> {
        let user_id = self.guard.account_id_of(viewer)?;
        let Some(ref tenancy) = self.tenancy else {
            return Ok(vec![AccountTenant {
                id: DEFAULT_TENANT.to_owned(),
                name: DEFAULT_TENANT_NAME.to_owned(),
            }]);
        };
        let list = tenancy
            .user_tenants(user_id)
            .await
            .map_err(map_identity_to_account_err)?;
        Ok(list
            .into_iter()
            .filter(is_tenant_active)
            .map(|t| AccountTenant {
                id: t.id,
                name: t.name,
            })
            .collect())
    }

    pub(super) async fn fly_select_tenant(
        &self,
        viewer: &Viewer,
        tenant: &str,
    ) -> Result<(), AccountError> {
        let user_id = self.guard.account_id_of(viewer)?;
        let Some(ref tenancy) = self.tenancy else {
            return if tenant == DEFAULT_TENANT {
                Ok(())
            } else {
                Err(AccountError::NotMember)
            };
        };
        let active = tenancy
            .find_tenant(tenant)
            .await
            .map_err(map_identity_to_account_err)?
            .is_some_and(|t| is_tenant_active(&t));
        let member = tenancy
            .find_role(tenant, user_id)
            .await
            .map_err(map_identity_to_account_err)?
            .is_some();
        if active && member {
            Ok(())
        } else {
            Err(AccountError::NotMember)
        }
    }
}

pub(super) fn map_totp_err(err: IdentityError) -> AccountError {
    match err {
        IdentityError::InvalidChallenge => AccountError::InvalidCredentials,
        other => map_identity_to_account_err(other),
    }
}
