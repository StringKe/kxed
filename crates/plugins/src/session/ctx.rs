use crate::session::{SessionReader, SessionStoreScope};
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// 从任意持有 [`AppCtx`] 的上下文中获取 [`crate::session::SessionPlugin`] 发布的应用级状态；未注册插件时返回 500 `state_not_registered`。
/// HTTP 请求内的当前会话请直接提取 [`crate::session::Session`]。
pub trait AppCtxSession {
    /// 获取会话存储的拓扑作用域与集群降级状态。
    fn session_scope(&self) -> Result<Arc<SessionStoreScope>, AppErr>;

    /// 获取按 [`crate::session::SessionKey`] 读取与清理底层会话记录的句柄，供长连接鉴权复核与运维逻辑使用。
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
