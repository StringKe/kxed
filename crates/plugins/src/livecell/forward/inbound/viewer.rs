//! owner 侧对转发来的已认证 viewer 复核：mesh 头里的 guard、subject、tenant 与认证记录 ID 由接入进程写入，owner 按自己的 auth store 重新确认它们属于同一条有效记录。

#[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
use crate::auth::AuthError;
use crate::livecell::forward::InboundFailure;
use kxed_core::plugin::AppState;
#[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
use kxed_livecell::RuntimeError;
use kxed_livecell::Viewer;

#[derive(Default)]
pub(crate) struct ViewerCheck {
    #[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
    guards: Option<std::sync::Arc<crate::auth::AuthGuards>>,
}

impl ViewerCheck {
    pub(crate) fn from_state(state: &AppState) -> Self {
        let _ = state;
        Self {
            #[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
            guards: state.get::<crate::auth::AuthGuards>(),
        }
    }

    /// 匿名 viewer、未注册 AuthPlugin 的进程与只接受 JWT 的 guard 没有记录可查，直接放行；后者依赖 Fabric 的 PSK 准入保证 mesh 头来自集群成员。
    pub(crate) async fn verify(&self, viewer: &Viewer) -> Result<(), InboundFailure> {
        #[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
        if let (Some(guards), Some(subject), Some(guard)) =
            (&self.guards, viewer.subject(), viewer.guard())
        {
            return verify_record(guards, guard, subject, viewer).await;
        }
        let _ = viewer;
        Ok(())
    }
}

#[cfg(any(feature = "livecell-auth", all(feature = "livecell", feature = "auth")))]
async fn verify_record(
    guards: &crate::auth::AuthGuards,
    guard: &str,
    subject: &str,
    viewer: &Viewer,
) -> Result<(), InboundFailure> {
    let unauthorized = || InboundFailure::Runtime(RuntimeError::Unauthorized);
    if !guards.is_declared(guard) {
        return Err(unauthorized());
    }
    let Some(sessions) = guards.get(guard) else {
        return Ok(());
    };
    let id = viewer.auth_session().ok_or_else(unauthorized)?;
    let info = match sessions.session(id).await {
        Ok(info) => info.ok_or_else(unauthorized)?,
        Err(AuthError::Invalid | AuthError::Unauthorized) => return Err(unauthorized()),
        Err(_) => {
            return Err(InboundFailure::Runtime(RuntimeError::Busy {
                resource: "authentication",
            }));
        }
    };
    if info.guard.as_str() != guard
        || info.subject != subject
        || info.tenant.as_deref() != viewer.tenant()
        || info.impersonator.as_deref() != viewer.impersonator()
    {
        return Err(unauthorized());
    }
    Ok(())
}
