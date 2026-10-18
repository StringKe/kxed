use crate::{runtime_error_of, LivecellRuntime};
use kxed_core::{AppCtx, AppErr, Uid};
use kxed_livecell::{Effect, Language, LiveNotice, Locale, Viewer, WarnWindow};
use serde::Serialize;
use std::sync::Arc;

/// 从任何带 `AppCtx` 的上下文取 [`Livecell`]：`#[on]` 订阅里 `publish` 刷新页面，handler、Task 与命令里 `notify` 给用户弹通知；没有安装 `LivecellPlugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxLivecell {
    fn livecell(&self) -> Result<Livecell, AppErr>;

    /// `FlyAccountPlugin` 发布的账户句柄：管理面 `admin()`、成员角色与 session 复查；没有注册时 500、code `state_not_registered`。
    #[cfg(feature = "fly")]
    #[cfg_attr(docsrs, doc(cfg(feature = "fly")))]
    fn fly_accounts(&self) -> Result<Arc<crate::FlyAccounts>, AppErr>;

    /// `FlyAccountPlugin::seaorm` 发布的 Fly 账户表两步登录存取，交给它自己按账户所属 guard 取的 `two_factor_login(ctx)?` 的 `verify`。
    #[cfg(feature = "fly-seaorm")]
    #[cfg_attr(docsrs, doc(cfg(feature = "fly-seaorm")))]
    fn fly_two_factor(&self) -> Result<Arc<crate::FlyTwoFactor>, AppErr>;

    /// `livecell.uploads` 写进对象存储的上传：核对 token 后下发附件或内联显示。
    #[cfg(feature = "object-store")]
    #[cfg_attr(docsrs, doc(cfg(feature = "object-store")))]
    fn livecell_uploads(&self) -> Result<Arc<crate::ObjectStoreUploads>, AppErr>;
}

/// `ctx.livecell()?` 的值：handler、Task、订阅与命令用到的 Livecell 投递，错误都已是 `AppErr`，寻址与 `ctx.push`、`ctx.broadcast` 一致。
/// 返回值都只数本进程，N>1 时其余进程各自投递、不计入。组件与 plugin 要返回 `RuntimeError` 的完整面时取 `LivecellRuntime`。
#[derive(Clone)]
pub struct Livecell(Arc<LivecellRuntime>);

impl Livecell {
    /// 给一个登录用户的全部 Livecell 会话弹一条不落库的即时通知：`notify(identity.uid(), ("success", "Export ready"))`，富通知传 SDUI 的 `&Notification`。
    /// 返回本进程写入的会话数。`to` 是裸连接 uid 时与 `ctx.push` 一样按无人在线返回 0，并写一条限频的 warn。
    pub async fn notify(
        &self,
        to: impl Into<Uid>,
        notice: impl Into<LiveNotice>,
    ) -> Result<usize, AppErr> {
        let Some(to) = recipient(&to.into()) else {
            if let Some(suppressed) = bare_uid_warnings().admit() {
                tracing::warn!(target: "kxed::livecell", suppressed, "livecell notify was given a uid without a guard; build it with Identity::uid() or Uid::of(&guard, subject)");
            }
            return Ok(0);
        };
        self.0
            .notify_viewer(&to, notice)
            .await
            .map_err(runtime_error_of)
    }

    /// 把一个 effect 推给订阅 `topic` 的全部 page，返回本进程投递到的 page 数；与 `ctx.broadcast(topic, event)` 同样按 topic 寻址。
    pub async fn broadcast(&self, topic: &str, effect: Effect) -> Result<usize, AppErr> {
        self.0.push(topic, effect).await.map_err(runtime_error_of)
    }

    /// 把一个 effect 推给本集群此刻打开的全部 page，不按 topic 也不按用户筛选，例如全站公告。
    pub fn broadcast_all(&self, effect: Effect) -> Result<usize, AppErr> {
        self.0.broadcast(effect).map_err(runtime_error_of)
    }

    /// 给订阅 `topic` 的每个 page 发一条消息，page 在自己的页锁内执行 `LiveComponent::info` 再重渲染；返回本进程排队的 page 数。
    pub async fn publish(
        &self,
        topic: &str,
        name: impl Into<String>,
        payload: impl Serialize,
    ) -> Result<usize, AppErr> {
        self.0
            .publish(topic, name, payload)
            .await
            .map_err(runtime_error_of)
    }

    /// 页面之外的界面语言：`locale` 按可协商集合收窄后带上应用目录，与页面内取文案同一份。
    pub fn language(&self, locale: Locale) -> Language {
        self.0.language(locale)
    }
}

/// 句柄每次 `ctx.livecell()` 新建，窗口必须是进程级的才能合并批量任务里重复的误用。
fn bare_uid_warnings() -> &'static WarnWindow {
    static WARNINGS: std::sync::LazyLock<WarnWindow> = std::sync::LazyLock::new(Default::default);
    &WARNINGS
}

fn recipient(uid: &Uid) -> Option<Viewer> {
    let (guard, subject) = uid.guard_and_subject()?;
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
        for bare in ["7", ":7", "user:", "User:7"] {
            assert!(recipient(&Uid::from(bare)).is_none(), "{bare}");
        }
    }
}
