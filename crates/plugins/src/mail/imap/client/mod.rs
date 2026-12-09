mod ops;

use crate::mail::imap::account::ImapAccountConfig;
use crate::mail::imap::config::ImapConfig;
use crate::mail::imap::fake::ImapFake;
use crate::mail::imap::metrics::ImapOpMetricGuard;
use crate::mail::imap::transport;
use crate::mail::tls::MailStream;
use crate::mail::MailError;
use async_imap::Session;
use kxed_core::AppCtx;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub(super) enum ImapBackend {
    Real(Arc<ImapAccountConfig>),
    Fake {
        fake: ImapFake,
        account: Arc<ImapAccountConfig>,
    },
}

/// 异步 IMAP4rev1 客户端句柄，支持单账号插件注入、动态多账号建连、继承 `AppCtx::deadline()` 与零网络 `ImapFake`。
#[derive(Clone, Debug)]
pub struct ImapClient {
    pub(super) backend: ImapBackend,
    deadline: Option<Instant>,
}

impl ImapClient {
    /// 按 `[mail.imap]` 配置段构造客户端句柄。
    pub fn from_config(config: &ImapConfig) -> Result<Self, MailError> {
        let account = ImapAccountConfig::try_from(config)?;
        Self::connect(&account)
    }

    /// 按动态多账号配置构造客户端句柄（校验主机、TLS 护栏、凭据与上限，操作时按需建连）。
    pub fn connect(account: &ImapAccountConfig) -> Result<Self, MailError> {
        account.validate()?;
        Ok(Self {
            backend: ImapBackend::Real(Arc::new(account.clone())),
            deadline: None,
        })
    }

    /// 构造基于 [`ImapFake`] 的零网络测试客户端（使用默认限制）。
    pub fn fake(fake: &ImapFake) -> Self {
        let account = ImapAccountConfig::new("127.0.0.1", 993);
        Self {
            backend: ImapBackend::Fake {
                fake: fake.clone(),
                account: Arc::new(account),
            },
            deadline: None,
        }
    }

    pub(crate) fn from_fake(fake: ImapFake, config: &ImapConfig) -> Result<Self, MailError> {
        let account = ImapAccountConfig::try_from(config)?;
        Ok(Self {
            backend: ImapBackend::Fake {
                fake,
                account: Arc::new(account),
            },
            deadline: None,
        })
    }

    /// 绑定当前请求/任务的剩余期限。
    pub fn scoped(&self, ctx: &AppCtx) -> Self {
        let deadline = match (self.deadline, ctx.deadline()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        Self {
            backend: self.backend.clone(),
            deadline,
        }
    }

    /// 当前客户端是否运行在 [`ImapFake`] 测试替身模式。
    pub fn is_fake(&self) -> bool {
        matches!(self.backend, ImapBackend::Fake { .. })
    }

    pub(super) async fn run_op<T, FFake, FReal, Fut>(
        &self,
        op: &'static str,
        on_fake: FFake,
        on_real: FReal,
    ) -> Result<T, MailError>
    where
        FFake: FnOnce(&ImapFake, &ImapAccountConfig) -> Result<T, MailError>,
        FReal: FnOnce(Session<MailStream>, Arc<ImapAccountConfig>) -> Fut,
        Fut: Future<Output = (Session<MailStream>, Result<T, MailError>)>,
    {
        let guard = ImapOpMetricGuard::start(op);
        let budget = match self.apply_deadline(self.account().operation_timeout) {
            Ok(budget) => budget,
            Err(err) => {
                guard.finish_err(&err);
                return Err(err);
            }
        };
        let result = match &self.backend {
            ImapBackend::Fake { fake, account } => on_fake(fake, account),
            ImapBackend::Real(account) => {
                transport::run_session(account, budget, op, on_real).await
            }
        };
        guard.finish_result(result)
    }

    pub(super) fn account(&self) -> &ImapAccountConfig {
        match &self.backend {
            ImapBackend::Real(account) | ImapBackend::Fake { account, .. } => account,
        }
    }

    pub(super) fn apply_deadline(&self, configured: Duration) -> Result<Duration, MailError> {
        let Some(deadline) = self.deadline else {
            return Ok(configured);
        };
        let now = Instant::now();
        if deadline <= now {
            return Err(MailError::DeadlineExceeded);
        }
        Ok(configured.min(deadline.saturating_duration_since(now)))
    }
}
