//! Spoke 退出时结束 Hub 会话：Spoke 只清自己的 Cookie 时，Hub 会话还在，Hub 登录页会把用户静默签回。

use super::StatelessSsoRuntime;
use super::claims::extract_cookie;
use kxed_core::auth::BoxFuture;
use kxed_core::http::HeaderMap;
use std::sync::Arc;
// 非 mesh 构建里只有 `tests/sso_hub_logout.rs` 调用下面两个方法，cfg 必须与该测试模块一致。
#[cfg(any(
    feature = "mesh",
    all(test, feature = "livecell-fly-seaorm", feature = "seaorm-sqlite")
))]
use {
    super::{mesh_revocation::SsoRevokedEvent, now_unix},
    crate::auth::RevokeScope,
    kxed_core::AppErr,
};

/// 把原始票据交给 Hub 结束会话；`Ok(false)` 表示票据不带会话 ID，Hub 无从定位。
#[derive(Clone)]
pub(crate) struct HubSessionEnder(
    pub(crate) Arc<dyn Fn(String) -> BoxFuture<'static, Result<bool, String>> + Send + Sync>,
);

/// Spoke 退出时 Hub 会话的去向。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HubLogout {
    /// 请求不带 SSO 票据，Hub 侧没有要结束的会话。
    NoTicket,
    Ended,
    /// 没有接 Mesh、Hub 失联或票据不带会话 ID：Hub 会话仍然有效。
    NotEnded,
}

impl StatelessSsoRuntime {
    #[cfg(any(
        feature = "mesh",
        all(test, feature = "livecell-fly-seaorm", feature = "seaorm-sqlite")
    ))]
    pub(crate) fn install_hub_session_ender(&self, ender: HubSessionEnder) {
        if let Ok(mut slot) = self.hub_session_ender.write() {
            *slot = Some(ender);
        }
    }

    /// Hub 自己有本地会话库；Spoke 没有，它的会话只能请 Hub 结束。
    pub(crate) fn is_hub(&self) -> bool {
        self.local_sessions.is_some()
    }

    pub(crate) async fn end_hub_session(&self, headers: &HeaderMap) -> HubLogout {
        let Some(ticket) = extract_cookie(headers, &self.cookie_name) else {
            return HubLogout::NoTicket;
        };
        let ender = self
            .hub_session_ender
            .read()
            .ok()
            .and_then(|slot| slot.clone());
        let Some(ender) = ender else {
            tracing::warn!(
                target: "kxed::livecell::sso",
                "spoke sign-out cannot end the Hub session: Mesh revocation is not wired"
            );
            return HubLogout::NotEnded;
        };
        match (ender.0)(ticket).await {
            Ok(true) => HubLogout::Ended,
            Ok(false) => {
                tracing::warn!(
                    target: "kxed::livecell::sso",
                    "spoke sign-out cannot end the Hub session: the ticket carries no session id"
                );
                HubLogout::NotEnded
            }
            Err(error) => {
                tracing::warn!(
                    target: "kxed::livecell::sso",
                    %error,
                    "spoke sign-out cannot end the Hub session: Hub is unreachable"
                );
                HubLogout::NotEnded
            }
        }
    }

    /// Hub 侧处理 Spoke 的退出：验签后只撤销票据所属的那一条会话，再推送给其他 Spoke。
    /// 不查吊销状态：已结束的会话再结束一次仍回 `true`，Spoke 重试是幂等的。
    #[cfg(any(
        feature = "mesh",
        all(test, feature = "livecell-fly-seaorm", feature = "seaorm-sqlite")
    ))]
    pub(crate) async fn end_session_from_ticket(&self, ticket: &str) -> Result<bool, AppErr> {
        let now = now_unix().ok_or_else(|| AppErr::internal("system clock is before 1970"))?;
        let claims = self.unseal(ticket, now).ok_or_else(AppErr::unauthorized)?;
        let Some(session_id) = claims.session_id.clone() else {
            return Ok(false);
        };
        let sessions = self
            .local_sessions
            .as_ref()
            .ok_or_else(|| AppErr::internal("only the SSO Hub can end SSO sessions"))?;
        sessions
            .revoke(&claims.user_id, RevokeScope::Session(session_id.clone()))
            .await
            .map_err(|_| AppErr::authentication_unavailable())?;
        self.evict_session(&claims.user_id, &session_id);
        let ttl = i64::try_from(self.max_lifetime().as_secs()).unwrap_or(i64::MAX);
        self.broadcast_revoked(SsoRevokedEvent::SessionRevoked {
            user_id: claims.user_id,
            session_id,
            exp: now.saturating_add(ttl),
        });
        Ok(true)
    }
}
