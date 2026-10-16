use crate::LivecellRuntime;
use kxed_core::{AppCtx, AppErr};
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文取 [`LivecellRuntime`]，`#[on]` 订阅里用它 `publish` 刷新页面；没有安装 `LivecellPlugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxLivecell {
    fn livecell(&self) -> Result<Arc<LivecellRuntime>, AppErr>;

    /// `FlyAccountPlugin` 发布的账户句柄：管理面 `admin()`、成员角色与 session 复查；没有注册时 500、code `state_not_registered`。
    #[cfg(feature = "fly")]
    #[cfg_attr(docsrs, doc(cfg(feature = "fly")))]
    fn fly_accounts(&self) -> Result<Arc<crate::FlyAccounts>, AppErr>;

    /// `FlyAccountPlugin::seaorm` 发布的 Fly 账户表两步登录存取，交给 `ctx.two_factor_login()?` 的 `verify`。
    #[cfg(feature = "fly-seaorm")]
    #[cfg_attr(docsrs, doc(cfg(feature = "fly-seaorm")))]
    fn fly_two_factor(&self) -> Result<Arc<crate::FlyTwoFactor>, AppErr>;

    /// `livecell.uploads` 写进对象存储的上传：核对 token 后下发附件或内联显示。
    #[cfg(feature = "object-store")]
    #[cfg_attr(docsrs, doc(cfg(feature = "object-store")))]
    fn livecell_uploads(&self) -> Result<Arc<crate::ObjectStoreUploads>, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxLivecell for C {
    #[track_caller]
    fn livecell(&self) -> Result<Arc<LivecellRuntime>, AppErr> {
        self.as_ref().require_state::<LivecellRuntime>()
    }

    #[cfg(feature = "fly")]
    #[track_caller]
    fn fly_accounts(&self) -> Result<Arc<crate::FlyAccounts>, AppErr> {
        self.as_ref().require_state::<crate::FlyAccounts>()
    }

    #[cfg(feature = "fly-seaorm")]
    #[track_caller]
    fn fly_two_factor(&self) -> Result<Arc<crate::FlyTwoFactor>, AppErr> {
        self.as_ref().require_state::<crate::FlyTwoFactor>()
    }

    #[cfg(feature = "object-store")]
    #[track_caller]
    fn livecell_uploads(&self) -> Result<Arc<crate::ObjectStoreUploads>, AppErr> {
        self.as_ref().require_state::<crate::ObjectStoreUploads>()
    }
}
