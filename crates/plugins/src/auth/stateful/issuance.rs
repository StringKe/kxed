use super::{AuthError, AuthSessions, RevokeScope, StoredAuthSession};

/// 签发写入可能已经提交、记录却没有交到调用方手里（返回错误，或 future 在中途被丢弃）时撤销它：无人持有的记录不能占用账户的会话名额，绑定过的 cookie 也不能停在已登录池里。
pub(super) struct Issuance {
    sessions: AuthSessions,
    subject: String,
    id: String,
    written: bool,
    #[cfg(feature = "auth-session")]
    cookie: Option<crate::session::Session>,
    armed: bool,
}

impl Issuance {
    pub(super) fn new(sessions: &AuthSessions, record: &StoredAuthSession) -> Self {
        Self {
            sessions: sessions.clone(),
            subject: record.principal.subject.clone(),
            id: record.info.id.clone(),
            written: false,
            #[cfg(feature = "auth-session")]
            cookie: None,
            armed: true,
        }
    }

    #[cfg(feature = "auth-session")]
    pub(super) fn with_cookie(mut self, session: &crate::session::Session) -> Self {
        self.cookie = Some(session.clone());
        self
    }

    /// 之后的写入可能已经落到存储，撤销时要按 id 撤销记录。
    pub(super) fn writing(&mut self) {
        self.written = true;
    }

    /// 撤回在独立 task 中执行：调用方等待期间被丢弃时撤回照常完成，Drop 不必再兜底。
    pub(super) async fn settle<T>(mut self, result: &Result<T, AuthError>) {
        if result.is_ok() {
            self.armed = false;
            return;
        }
        let withdrawal = tokio::spawn(self.withdrawal().run());
        self.armed = false;
        if let Err(error) = withdrawal.await {
            if error.is_panic() {
                std::panic::resume_unwind(error.into_panic());
            }
        }
    }

    fn withdrawal(&self) -> Withdrawal {
        Withdrawal {
            sessions: self.sessions.clone(),
            revoke: self
                .written
                .then(|| (self.subject.clone(), self.id.clone())),
            #[cfg(feature = "auth-session")]
            cookie: self.cookie.clone(),
        }
    }
}

impl Drop for Issuance {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(self.withdrawal().run());
        }
    }
}

struct Withdrawal {
    sessions: AuthSessions,
    revoke: Option<(String, String)>,
    #[cfg(feature = "auth-session")]
    cookie: Option<crate::session::Session>,
}

impl Withdrawal {
    /// 两步的失败已经在产生 `AuthError` 时计数并限频写 warn；撤销做不完的记录按自身期限过期。
    async fn run(self) {
        if let Some((subject, id)) = self.revoke {
            let _ = self
                .sessions
                .revoke_records(&subject, RevokeScope::Session(id))
                .await;
        }
        #[cfg(feature = "auth-session")]
        if let Some(session) = self.cookie {
            let _ = self.sessions.clear(&session).await;
        }
    }
}
