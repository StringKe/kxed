//! 从框架已认证请求主体（`RequestContext` + `AuthPlugin` / `SessionPlugin`）解析 OIDC 会话与本地登出。

use super::IdentityOidcSubjects;
use crate::auth::provider::{AuthenticatedSubject, OAuthProviderError, SubjectClaims};
use crate::auth::{
    AuthError, AuthGuards, AuthKind, AuthSessionInfo, RevokeScope, StoredAuthSession,
};
use crate::identity::compat::{is_constant_time_str_eq, UtcTimestamp};
use crate::identity::error::IdentityError;
use crate::identity::model::{IdentityType, UserIdentity};
use crate::identity::store::is_tenant_active;
use axum::http::Extensions;
use kxed_core::RequestContext;
use serde_json::Value;
use std::collections::BTreeMap;

impl IdentityOidcSubjects {
    /// 当请求未携带 `CurrentIdentity` 或 `kxed_sid` 时，回落解析 `AuthPlugin` / `SessionPlugin` 认证主体。
    pub(super) async fn resolve_framework_session(
        &self,
        extensions: &Extensions,
    ) -> Result<Option<AuthenticatedSubject>, OAuthProviderError> {
        let Some(req_ctx) = extensions.get::<RequestContext>() else {
            return Ok(None);
        };
        let unavailable = match self.auth_guard.as_deref() {
            Some(guard) => req_ctx.is_identity_unavailable_of(guard),
            None => req_ctx.is_identity_unavailable(),
        };
        if unavailable {
            return Err(OAuthProviderError::storage_unavailable(
                "auth session store unavailable",
            ));
        }
        let identity = match self.auth_guard.as_deref() {
            Some(guard) => req_ctx.identity_of(guard),
            None => req_ctx.identity(),
        };
        let Some(identity) = identity else {
            return Ok(None);
        };
        if !identity.is_cookie_session() {
            return Ok(None);
        }
        let Some(sid) = identity.auth_session() else {
            return Ok(None);
        };
        let Some(auth_guards) = req_ctx.app_state().get::<AuthGuards>() else {
            return Ok(None);
        };
        let Some(auth_sessions) = auth_guards.get(identity.guard().as_str()) else {
            return Ok(None);
        };
        let record = load_framework_record(auth_sessions, sid, extensions).await?;
        let Some(record) = record else {
            return Ok(None);
        };
        if record.info.kind != AuthKind::Session
            || record.principal.subject != identity.subject()
            || record.info.tenant.as_deref() != identity.tenant()
        {
            return Ok(None);
        }
        let Ok(user_id) = identity.subject().trim().parse::<i64>() else {
            return Ok(None);
        };
        let summary = match self.handle.account_summary(user_id).await {
            Ok(summary) => summary,
            Err(IdentityError::NotFound(_)) => return Ok(None),
            Err(err) => return Err(map_identity_to_oauth_err(err)),
        };
        if summary.user.realm_id != self.realm_id || !summary.user.is_operable() {
            return Ok(None);
        }
        let Some(stamp) = record.principal.security_stamp.as_deref() else {
            return Ok(None);
        };
        if !is_constant_time_str_eq(&summary.user.security_stamp, stamp) {
            return Ok(None);
        }
        if is_revoked_by_watermark(&record.info, summary.user.revoked_before_at) {
            return Ok(None);
        }
        if let Some(operator) = record.principal.impersonator() {
            if !self
                .is_impersonator_valid(
                    &operator.subject,
                    operator.security_stamp.as_deref(),
                    &record.info,
                )
                .await?
            {
                return Ok(None);
            }
        }
        let tenant = record
            .info
            .tenant
            .clone()
            .or_else(|| identity.tenant().map(str::to_owned));
        if let Some(ref tid) = tenant {
            if !self.is_tenant_permitted(user_id, tid).await? {
                return Ok(None);
            }
        }
        let reauthenticated = consume_fly_reauth(req_ctx, extensions, &record.info.id).await;
        let mut auth_sub =
            AuthenticatedSubject::new(summary.user.id.to_string(), record.info.created_at)
                .with_sid(record.info.id)
                .with_amr(record.info.amr)
                .with_requires_reauth(summary.is_must_rotate_password)
                .with_reauthenticated(reauthenticated);
        if let Some(tid) = tenant {
            auth_sub = auth_sub.with_tenant(tid);
        }
        Ok(Some(auth_sub))
    }

    async fn is_impersonator_valid(
        &self,
        subject: &str,
        stamp: Option<&str>,
        session_info: &AuthSessionInfo,
    ) -> Result<bool, OAuthProviderError> {
        let Ok(op_id) = subject.trim().parse::<i64>() else {
            return Ok(false);
        };
        let Some(op) = self
            .handle
            .store()
            .find_user_by_id(op_id)
            .await
            .map_err(map_identity_to_oauth_err)?
        else {
            return Ok(false);
        };
        if op.realm_id != self.realm_id || !op.is_operable() {
            return Ok(false);
        }
        let Some(expected_stamp) = stamp else {
            return Ok(false);
        };
        if !is_constant_time_str_eq(&op.security_stamp, expected_stamp) {
            return Ok(false);
        }
        Ok(!is_revoked_by_watermark(session_info, op.revoked_before_at))
    }

    async fn is_tenant_permitted(
        &self,
        user_id: i64,
        tenant_id: &str,
    ) -> Result<bool, OAuthProviderError> {
        let enforce_tables = self.handle.config().enable_tenancy_tables || self.tenancy.is_some();
        if !enforce_tables {
            return Ok(true);
        }
        let Some(tenant) = self
            .handle
            .store()
            .find_tenant(tenant_id)
            .await
            .map_err(map_identity_to_oauth_err)?
        else {
            return Ok(false);
        };
        if tenant.realm_id != self.realm_id || !is_tenant_active(&tenant) {
            return Ok(false);
        }
        let member = self
            .handle
            .store()
            .find_active_membership(tenant_id, user_id)
            .await
            .map_err(map_identity_to_oauth_err)?;
        Ok(member.is_some())
    }

    /// RP-Initiated Logout 同步清理框架 `AuthPlugin` / `SessionPlugin` 会话。
    pub(super) async fn end_framework_session(
        &self,
        extensions: &Extensions,
        subject: &str,
        sid: Option<&str>,
    ) {
        let Some(req_ctx) = extensions.get::<RequestContext>() else {
            return;
        };
        let Some(auth_guards) = req_ctx.app_state().get::<AuthGuards>() else {
            return;
        };
        let guard_name = self
            .auth_guard
            .as_deref()
            .map(str::to_owned)
            .or_else(|| req_ctx.identity().map(|id| id.guard().as_str().to_owned()))
            .unwrap_or_else(|| auth_guards.default_guard().as_str().to_owned());
        let Some(auth_sessions) = auth_guards.get(&guard_name) else {
            return;
        };
        #[cfg(feature = "auth-session")]
        if let Some(raw_session) = extensions.get::<crate::session::tower_sessions::Session>() {
            let sess = crate::session::Session::from(raw_session.clone());
            let _ = auth_sessions.logout(&sess).await;
            return;
        }
        if let Some(session_id) = sid {
            let _ = auth_sessions
                .revoke(subject, RevokeScope::Session(session_id.to_owned()))
                .await;
        }
    }
}

async fn load_framework_record(
    auth_sessions: &crate::auth::AuthSessions,
    sid: &str,
    extensions: &Extensions,
) -> Result<Option<StoredAuthSession>, OAuthProviderError> {
    #[cfg(feature = "auth-session")]
    let res = {
        let sess = extensions
            .get::<crate::session::tower_sessions::Session>()
            .cloned()
            .map(crate::session::Session::from);
        auth_sessions
            .session_record_for_request(sid, sess.as_ref())
            .await
    };
    #[cfg(not(feature = "auth-session"))]
    let res = {
        let _ = extensions;
        auth_sessions.valid_record(sid, false).await
    };
    match res {
        Ok(record) => Ok(record),
        Err(AuthError::Unavailable | AuthError::Capacity) => Err(
            OAuthProviderError::storage_unavailable("auth session store unavailable"),
        ),
        Err(AuthError::Invalid | AuthError::Unauthorized) => Ok(None),
    }
}

fn is_revoked_by_watermark(info: &AuthSessionInfo, watermark: Option<UtcTimestamp>) -> bool {
    let Some(watermark) = watermark else {
        return false;
    };
    if info.created_at_ms > 0 {
        let watermark_ms = watermark.as_unix_micros().div_euclid(1_000);
        info.created_at_ms < watermark_ms
    } else {
        info.created_at <= watermark.as_unix_secs()
    }
}

async fn consume_fly_reauth(req_ctx: &RequestContext, extensions: &Extensions, sid: &str) -> bool {
    #[cfg(all(feature = "livecell-fly", feature = "auth-session"))]
    {
        if let (Some(accounts), Some(raw_session)) = (
            req_ctx.app_state().get::<crate::livecell::FlyAccounts>(),
            extensions.get::<crate::session::tower_sessions::Session>(),
        ) {
            let sess = crate::session::Session::from(raw_session.clone());
            return accounts.take_reauth_completed(&sess, sid).await.is_some();
        }
    }
    let _ = (req_ctx, extensions, sid);
    false
}

pub(super) fn populate_identity_claims(claims: &mut SubjectClaims, identities: &[UserIdentity]) {
    for row in identities {
        let verified = row.verified_at.is_some();
        match row.identity_type {
            IdentityType::Username if claims.preferred_username.is_none() => {
                claims.preferred_username = row.identifier_raw.clone();
            }
            IdentityType::Email
                if claims.email.is_none() || (claims.email_verified == Some(false) && verified) =>
            {
                claims.email = row.identifier_raw.clone();
                claims.email_verified = Some(verified);
            }
            IdentityType::Phone
                if claims.phone_number.is_none()
                    || (claims.phone_number_verified == Some(false) && verified) =>
            {
                claims.phone_number = row.identifier_raw.clone();
                claims.phone_number_verified = Some(verified);
            }
            _ => {}
        }
    }
}

pub(super) fn user_revocation_extra(u: &crate::identity::model::User) -> BTreeMap<String, Value> {
    BTreeMap::from([
        ("realm_id".into(), Value::String(u.realm_id.clone())),
        ("public_id".into(), Value::String(u.public_id.clone())),
        ("kind".into(), Value::String(u.kind.as_str().into())),
        ("status".into(), Value::String(u.status.as_str().into())),
    ])
}

pub(super) fn map_identity_to_oauth_err(err: IdentityError) -> OAuthProviderError {
    if err.is_unavailable() {
        OAuthProviderError::storage_unavailable(err.to_string())
    } else {
        OAuthProviderError::internal(err.to_string())
    }
}
