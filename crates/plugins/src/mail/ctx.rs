#[cfg(feature = "mail-imap")]
use crate::mail::imap::ImapClient;
#[cfg(feature = "mail-pop3")]
use crate::mail::pop3::Pop3Client;
use crate::mail::Mailer;
use kxed_core::{AppCtx, AppErr};

/// 从任何带 `AppCtx` 的上下文取绑定当前作用域的 [`Mailer`]（以及按 feature 启用的 IMAP/POP3 客户端）；未注册 `MailPlugin` 时返回 500、code `state_not_registered`。
pub trait AppCtxMail {
    fn mailer(&self) -> Result<Mailer, AppErr>;

    #[cfg(feature = "mail-imap")]
    #[cfg_attr(docsrs, doc(cfg(feature = "mail-imap")))]
    fn imap(&self) -> Result<ImapClient, AppErr>;

    #[cfg(feature = "mail-pop3")]
    #[cfg_attr(docsrs, doc(cfg(feature = "mail-pop3")))]
    fn pop3(&self) -> Result<Pop3Client, AppErr>;
}

impl<C: AsRef<AppCtx> + ?Sized> AppCtxMail for C {
    #[track_caller]
    fn mailer(&self) -> Result<Mailer, AppErr> {
        let ctx = self.as_ref();
        Ok(ctx.require_state::<Mailer>()?.scoped(ctx))
    }

    #[cfg(feature = "mail-imap")]
    #[track_caller]
    fn imap(&self) -> Result<ImapClient, AppErr> {
        let ctx = self.as_ref();
        Ok(ctx.require_state::<ImapClient>()?.scoped(ctx))
    }

    #[cfg(feature = "mail-pop3")]
    #[track_caller]
    fn pop3(&self) -> Result<Pop3Client, AppErr> {
        let ctx = self.as_ref();
        Ok(ctx.require_state::<Pop3Client>()?.scoped(ctx))
    }
}
