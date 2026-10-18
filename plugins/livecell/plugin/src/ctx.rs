use crate::{runtime_error_of, LivecellRuntime};
use kxed_core::{AppCtx, AppErr, Uid};
use kxed_livecell::{RuntimeError, Viewer};
use std::ops::Deref;
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文取 [`Livecell`]：`#[on]` 订阅里 `publish` 刷新页面，handler、Task 与命令里 `notify` 给用户弹通知；没有安装 `LivecellPlugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxLivecell {
    fn livecell(&self) -> Result<Livecell, AppErr>;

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

/// `ctx.livecell()?` 的值：解引用到本进程的 [`LivecellRuntime`]，另把会话通知收成返回 `AppErr` 的 [`Livecell::notify`]。
#[derive(Clone)]
pub struct Livecell(Arc<LivecellRuntime>);

impl Livecell {
    /// 给一个登录用户的全部 Livecell 会话弹一条不落库的即时通知，`to` 是 `Identity::uid()` 或 `Uid::of(&guard, subject)`：
    /// `ctx.livecell()?.notify(identity.uid(), "success", "Export ready").await?`。返回本进程写入的会话数，N>1 时其余进程各自写入、不计入。
    /// `to` 不是 `<guard>:<subject>` 时返回 400，其余错误按 [`runtime_error_of`] 映射。
    pub async fn notify(
        &self,
        to: impl Into<Uid>,
        level: impl Into<String>,
        message: impl Into<String>,
    ) -> Result<usize, AppErr> {
        let to = recipient(&to.into()).ok_or(RuntimeError::InvalidNotification);
        let to = to.map_err(runtime_error_of)?;
        self.0
            .notify(&to, level, message)
            .await
            .map_err(runtime_error_of)
    }
}

impl Deref for Livecell {
    type Target = LivecellRuntime;

    fn deref(&self) -> &LivecellRuntime {
        &self.0
    }
}

/// `Uid::of` 写出的 `<guard>:<subject>`；guard 名不含 `:`，按第一个 `:` 拆分没有歧义。
fn recipient(uid: &Uid) -> Option<Viewer> {
    let (guard, subject) = std::str::from_utf8(&uid.0).ok()?.split_once(':')?;
    if guard.is_empty() || subject.is_empty() {
        return None;
    }
    Some(Viewer::authenticated(subject.to_string()).with_guard(guard.to_string()))
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxLivecell for C {
    #[track_caller]
    fn livecell(&self) -> Result<Livecell, AppErr> {
        self.as_ref()
            .require_state::<LivecellRuntime>()
            .map(Livecell)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guarded_uid_addresses_its_guard_and_subject() {
        let viewer = recipient(&Uid::from("user:7")).expect("a guarded uid");
        assert_eq!(
            (viewer.guard(), viewer.subject()),
            (Some("user"), Some("7"))
        );
        let with_colon = recipient(&Uid::from("user:a:b")).expect("subject keeps its colon");
        assert_eq!(with_colon.subject(), Some("a:b"));
        for bare in ["7", ":7", "user:"] {
            assert!(recipient(&Uid::from(bare)).is_none(), "{bare}");
        }
    }
}
