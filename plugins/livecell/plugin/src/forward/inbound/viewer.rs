//! owner 侧对转发来的已认证 viewer 复核：mesh 头里的 guard、subject、tenant 与认证记录 ID
//! 是接入进程写的，owner 按自己的 auth store 重新确认它们属于同一条有效记录。

use crate::forward::InboundFailure;
use kxed_core::plugin::AppState;
#[cfg(feature = "auth")]
use kxed_livecell::RuntimeError;
use kxed_livecell::Viewer;
#[cfg(feature = "auth")]
use kxed_plugin_auth::AuthError;

#[derive(Default)]
pub(crate) struct ViewerCheck {
    #[cfg(feature = "auth")]
    guards: Option<std::sync::Arc<kxed_plugin_auth::AuthGuards>>,
}

impl ViewerCheck {
    pub(crate) fn from_state(state: &AppState) -> Self {
        let _ = state;
        Self {
            #[cfg(feature = "auth")]
            guards: state.get::<kxed_plugin_auth::AuthGuards>(),
        }
    }

    /// 匿名 viewer、没有 AuthPlugin 的进程与只接受 JWT 的 guard 没有记录可查，放行；
    /// 后者依赖 Fabric 的 PSK 准入保证 mesh 头来自集群成员。
    pub(crate) async fn verify(&self, viewer: &Viewer) -> Result<(), InboundFailure> {
        #[cfg(feature = "auth")]
        if let (Some(guards), Some(subject), Some(guard)) =
            (&self.guards, viewer.subject(), viewer.guard())
        {
            return verify_record(guards, guard, subject, viewer).await;
        }
        let _ = viewer;
        Ok(())
    }
}

#[cfg(feature = "auth")]
async fn verify_record(
    guards: &kxed_plugin_auth::AuthGuards,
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
            }))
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
