use crate::{SessionReader, SessionStoreScope};
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文取 `SessionPlugin` 发布的句柄；没有安装 `SessionPlugin` 时返回 500、code `state_not_registered`。
/// 请求里的当前 session 仍用 handler 参数 [`crate::Session`]。
pub trait AppCtxSession {
    /// session store 的部署形态：进程内还是全集群共享，以及运行期是否已进入集群。
    fn session_scope(&self) -> Result<Arc<SessionStoreScope>, AppErr>;

    /// 按 [`crate::SessionKey`] 从当前存储读 record，长连接与运维代码确认 session 仍然有效时用。
    fn session_reader(&self) -> Result<Arc<SessionReader>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxSession for C {
    #[track_caller]
    fn session_scope(&self) -> Result<Arc<SessionStoreScope>, AppErr> {
        self.as_ref().require_state::<SessionStoreScope>()
    }

    #[track_caller]
    fn session_reader(&self) -> Result<Arc<SessionReader>, AppErr> {
        self.as_ref().require_state::<SessionReader>()
    }
}
