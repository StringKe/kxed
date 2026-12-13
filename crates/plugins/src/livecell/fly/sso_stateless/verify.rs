//! 票据验签与吊销判定：签名、过期、应用钩子、Hub 吊销结论与 Hub 本地会话依次把关。

use super::claims::{self, extract_cookie};
use super::mesh_revocation::RevocationVerdict;
use super::{now_unix, StatelessSsoClaims, StatelessSsoRuntime};
use crate::auth::{
    AuthKind, StatelessCookieOutcome, StatelessCookieVerifier, VerifiedStatelessCookie,
};
use axum::http::{HeaderMap, HeaderValue};
use std::future::Future;
use std::pin::Pin;

/// 一张票据的验签结果；`Unavailable` 是验签通过但拿不到吊销结论，不能当作吊销处理。
pub(crate) enum TicketCheck {
    Valid(Box<StatelessSsoClaims>),
    Rejected,
    Unavailable,
}

impl StatelessSsoRuntime {
    pub(crate) async fn revocation_verdict(
        &self,
        claims: &StatelessSsoClaims,
    ) -> RevocationVerdict {
        if let Some(hook) = &self.revocation_check {
            if (hook.0)(claims).await {
                self.evict_user(&claims.user_id);
                self.revoke_synced_roles(&claims.user_id).await;
                return RevocationVerdict::Revoked;
            }
        }
        let mesh_hook = self
            .mesh_revocation_check
            .read()
            .ok()
            .and_then(|slot| slot.clone());
        if let Some(hook) = mesh_hook {
            match (hook.0)(claims).await {
                RevocationVerdict::Active => {}
                RevocationVerdict::Revoked => {
                    self.evict_matching(claims);
                    return RevocationVerdict::Revoked;
                }
                RevocationVerdict::Unavailable => return RevocationVerdict::Unavailable,
            }
        }
        if let Some(auth) = &self.local_sessions {
            let active = if let Some(sid) = claims.session_id.as_deref() {
                matches!(
                    auth.session_in_store(sid).await,
                    Ok(Some(rec))
                        if rec.kind == AuthKind::Session
                            && rec.subject == claims.user_id
                            && rec.tenant.as_deref() == claims.tenant.as_deref()
                )
            } else {
                matches!(
                    auth.sessions(&claims.user_id).await,
                    Ok(list)
                        if list.iter().any(|rec| {
                            rec.kind == AuthKind::Session
                                && rec.subject == claims.user_id
                                && rec.tenant.as_deref() == claims.tenant.as_deref()
                        })
                )
            };
            if !active {
                self.evict_matching(claims);
                return RevocationVerdict::Revoked;
            }
        }
        RevocationVerdict::Active
    }

    pub(crate) async fn is_revoked_or_inactive(&self, claims: &StatelessSsoClaims) -> bool {
        self.revocation_verdict(claims).await != RevocationVerdict::Active
    }

    pub(crate) async fn check_ticket(&self, token: &str) -> TicketCheck {
        let Some(now) = now_unix() else {
            return TicketCheck::Rejected;
        };
        let Some(claims) = self.unseal(token, now) else {
            return TicketCheck::Rejected;
        };
        match self.revocation_verdict(&claims).await {
            RevocationVerdict::Active => {}
            RevocationVerdict::Revoked => return TicketCheck::Rejected,
            RevocationVerdict::Unavailable => return TicketCheck::Unavailable,
        }
        self.remember(&claims, now);
        self.sync_roles_to_entity_store(&claims).await;
        TicketCheck::Valid(Box::new(claims))
    }

    pub(crate) async fn verify_token(&self, token: &str) -> Option<StatelessSsoClaims> {
        match self.check_ticket(token).await {
            TicketCheck::Valid(claims) => Some(*claims),
            TicketCheck::Rejected | TicketCheck::Unavailable => None,
        }
    }

    pub(crate) async fn verify_headers(&self, headers: &HeaderMap) -> Option<StatelessSsoClaims> {
        self.verify_token(&self.ticket(headers)?).await
    }

    pub(crate) fn ticket(&self, headers: &HeaderMap) -> Option<String> {
        extract_cookie(headers, &self.cookie_name)
    }

    pub(crate) fn cached_claims(
        &self,
        user_id: &str,
        tenant: Option<&str>,
    ) -> Option<StatelessSsoClaims> {
        let now = now_unix()?;
        let guard = self.verified.read().ok()?;
        let claims = guard.get(user_id)?;
        if claims.exp <= now || claims.tenant.as_deref() != tenant {
            return None;
        }
        Some(claims.clone())
    }

    pub(crate) async fn is_claims_valid(&self, user_id: &str, tenant: Option<&str>) -> bool {
        let Some(claims) = self.cached_claims(user_id, tenant) else {
            return false;
        };
        !self.is_revoked_or_inactive(&claims).await
    }

    pub(crate) async fn revalidate_identity(&self, identity: &kxed_core::Identity) -> Option<bool> {
        if identity.is_expired_at(kxed_core::clock::now()) {
            return Some(false);
        }
        if identity.scheme() != "sso" || identity.guard() != &self.guard {
            return Some(true);
        }
        if self.revocation_check.is_none() && self.local_sessions.is_none() {
            return Some(true);
        }
        let claims = self
            .cached_claims(identity.subject(), identity.tenant())
            .unwrap_or_else(|| claims::claims_from_identity(identity));
        Some(!self.is_revoked_or_inactive(&claims).await)
    }
}

impl StatelessCookieVerifier for StatelessSsoRuntime {
    fn verify<'a>(
        &'a self,
        headers: &'a HeaderMap,
    ) -> Pin<Box<dyn Future<Output = StatelessCookieOutcome> + Send + 'a>> {
        Box::pin(async move {
            let Some(token) = extract_cookie(headers, &self.cookie_name) else {
                return StatelessCookieOutcome::Absent;
            };
            let claims = match self.check_ticket(&token).await {
                TicketCheck::Valid(claims) => claims,
                TicketCheck::Rejected => return StatelessCookieOutcome::Absent,
                TicketCheck::Unavailable => {
                    return StatelessCookieOutcome::Unavailable(self.guard.clone())
                }
            };
            let principal_type = self
                .principal_type
                .clone()
                .or_else(|| claims.principal_type.clone());
            let Some(identity) = claims.to_identity(self.guard.clone()) else {
                return StatelessCookieOutcome::Absent;
            };
            StatelessCookieOutcome::Verified(VerifiedStatelessCookie {
                identity,
                principal_type,
            })
        })
    }

    fn revalidate<'a>(
        &'a self,
        identity: &'a kxed_core::Identity,
    ) -> Pin<Box<dyn Future<Output = Option<bool>> + Send + 'a>> {
        Box::pin(async move { self.revalidate_identity(identity).await })
    }

    fn clear_cookie_header(&self, headers: &HeaderMap) -> Option<HeaderValue> {
        extract_cookie(headers, &self.cookie_name)?;
        StatelessSsoRuntime::clear_cookie_header(self)
    }
}
