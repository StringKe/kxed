use crate::mail::Mailer;
use kxed_core::{AppCtx, AppErr};

/// 从任何带 `AppCtx` 的上下文取绑定当前作用域的 [`Mailer`]；未注册 `MailPlugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxMail {
    fn mailer(&self) -> Result<Mailer, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxMail for C {
    #[track_caller]
    fn mailer(&self) -> Result<Mailer, AppErr> {
        let ctx = self.as_ref();
        Ok(ctx.require_state::<Mailer>()?.scoped(ctx))
    }
}
