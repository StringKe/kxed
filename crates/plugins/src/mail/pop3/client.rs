use crate::mail::pop3::codec::{ensure_message_size, map_pop3_error};
use crate::mail::pop3::metrics::{error_outcome, Pop3MetricGuard};
use crate::mail::pop3::transport::{connect_session, LivePop3Client};
use crate::mail::pop3::{Pop3AccountConfig, Pop3Config, Pop3Fake, Pop3FetchedMail, Pop3UidlEntry};
use crate::mail::{InboundMail, InboundMailLimits, MailError};
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_core::AppCtx;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, MutexGuard};
use tracing::Instrument;

pub(crate) enum Backend {
    Live {
        account: Box<Pop3AccountConfig>,
        session: Box<Mutex<Option<LivePop3Client>>>,
    },
    Fake {
        fake: Pop3Fake,
        operation_timeout: Duration,
        max_message_bytes: usize,
        max_fetch_batch: usize,
    },
}

/// 异步 POP3 邮件接收客户端句柄。`clone` 共享同一个会话锁或 `Pop3Fake`；
/// 通过 `ctx.pop3()?` 获得的句柄自动继承 `AppCtx::deadline()`，支持单账号配置与动态多账号连接。
#[derive(Clone)]
pub struct Pop3Client {
    pub(crate) backend: Arc<Backend>,
    deadline: Option<Instant>,
}

impl Pop3Client {
    /// 按 [`Pop3Config`] 构造延迟建连的 POP3 客户端。
    pub fn new(config: &Pop3Config) -> PluginResult<Self> {
        let account = Pop3AccountConfig::try_from(config)
            .map_err(|error| PluginError::config(error.to_string()))?;
        Self::from_account(&account).map_err(|error| PluginError::config(error.to_string()))
    }

    /// 按动态账号配置构造延迟建连的 POP3 客户端。
    pub fn from_account(account: &Pop3AccountConfig) -> Result<Self, MailError> {
        account.validate()?;
        Ok(Self {
            backend: Arc::new(Backend::Live {
                account: Box::new(account.clone()),
                session: Box::new(Mutex::new(None)),
            }),
            deadline: None,
        })
    }

    /// 按动态账号配置立即建立 TCP/TLS 连接并完成认证（支持多账号与 `USER/PASS`、`AUTH XOAUTH2`）。
    pub async fn connect(account: &Pop3AccountConfig) -> Result<Self, MailError> {
        let span = tracing::info_span!("mail.pop_connect");
        async move {
            let started = Instant::now();
            let guard = Pop3MetricGuard::start("connect");
            match connect_session(account, account.connect_timeout).await {
                Ok(client) => {
                    guard.finish("ok", started.elapsed(), 0);
                    Ok(Self {
                        backend: Arc::new(Backend::Live {
                            account: Box::new(account.clone()),
                            session: Box::new(Mutex::new(Some(client))),
                        }),
                        deadline: None,
                    })
                }
                Err(error) => {
                    guard.finish(error_outcome(&error), started.elapsed(), 0);
                    Err(error)
                }
            }
        }
        .instrument(span)
        .await
    }

    /// 以缺省配置构造直连 [`Pop3Fake`] 的客户端，供单元测试直接调用。
    pub fn fake(fake: &Pop3Fake) -> Self {
        Self::from_fake(fake.clone(), &Pop3Config::default())
            .expect("default Pop3Config is always valid")
    }

    pub(crate) fn from_fake(fake: Pop3Fake, config: &Pop3Config) -> PluginResult<Self> {
        let _ = Pop3AccountConfig::try_from(config)
            .map_err(|error| PluginError::config(error.to_string()))?;
        Ok(Self {
            backend: Arc::new(Backend::Fake {
                fake,
                operation_timeout: config.operation_timeout,
                max_message_bytes: config.max_message_bytes,
                max_fetch_batch: config.max_fetch_batch,
            }),
            deadline: None,
        })
    }

    pub(crate) fn scoped(&self, ctx: &AppCtx) -> Self {
        Self {
            backend: self.backend.clone(),
            deadline: ctx.deadline(),
        }
    }

    pub(crate) fn is_fake(&self) -> bool {
        matches!(&*self.backend, Backend::Fake { .. })
    }

    /// 拉取单封邮件并按 `max_message_bytes` 限制解析为共享 [`InboundMail`]。
    pub async fn retrieve(&self, msg_num: usize) -> Result<InboundMail, MailError> {
        let raw = self.retrieve_raw(msg_num).await?;
        let limits = InboundMailLimits::default().with_max_message_bytes(self.max_message_bytes());
        InboundMail::parse_with_limits(&raw, &limits)
    }

    /// 按 `UIDL` 过滤掉 `seen_uids` 中已读邮件，检查 `LIST` 大小未超 `max_message_bytes` 后批量拉取并解析。
    pub async fn fetch_new_since(
        &self,
        seen_uids: &HashSet<String>,
    ) -> Result<Vec<Pop3FetchedMail>, MailError> {
        let max_bytes = self.max_message_bytes();
        let limits = InboundMailLimits::default().with_max_message_bytes(max_bytes);
        let candidates: Vec<Pop3UidlEntry> = self
            .uidl()
            .await?
            .into_iter()
            .filter(|entry| !seen_uids.contains(&entry.uid))
            .take(self.max_fetch_batch())
            .collect();
        if candidates.is_empty() {
            return Ok(Vec::new());
        }
        let sizes: HashMap<usize, usize> = self
            .list()
            .await?
            .into_iter()
            .map(|info| (info.number, info.size))
            .collect();
        for entry in &candidates {
            if let Some(&size) = sizes.get(&entry.number) {
                ensure_message_size(entry.number, size, max_bytes)?;
            }
        }
        let mut out = Vec::with_capacity(candidates.len());
        for entry in candidates {
            let raw = self.retrieve_raw(entry.number).await?;
            let size = sizes.get(&entry.number).copied().unwrap_or(raw.len());
            let mail = InboundMail::parse_with_limits(&raw, &limits)?;
            out.push(Pop3FetchedMail {
                number: entry.number,
                uid: entry.uid,
                size,
                mail,
            });
        }
        Ok(out)
    }

    /// 执行 `QUIT` 提交当前会话的删除标记并关闭连接；若尚未建连则为空操作。
    pub async fn quit(&self) -> Result<(), MailError> {
        let span = tracing::info_span!("mail.pop_quit");
        async move {
            let started = Instant::now();
            let guard = Pop3MetricGuard::start("quit");
            let result = self.quit_inner().await;
            Self::record_result("quit", guard, started, result.map(|()| ((), 0)))
        }
        .instrument(span)
        .await
    }

    async fn quit_inner(&self) -> Result<(), MailError> {
        let budget = self.attempt_timeout()?;
        match &*self.backend {
            Backend::Fake { fake, .. } => fake.quit(),
            Backend::Live { session, .. } => {
                let mut locked = session.lock().await;
                if let Some(mut client) = locked.take() {
                    tokio::time::timeout(budget, client.quit())
                        .await
                        .map_err(|_| MailError::Timeout {
                            reason: "pop3 QUIT timed out".to_owned(),
                        })?
                        .map_err(|error| map_pop3_error(error).0)?;
                }
                Ok(())
            }
        }
    }

    pub(crate) async fn ensure_live_session<'a>(
        account: &Pop3AccountConfig,
        session: &'a Mutex<Option<LivePop3Client>>,
        total_budget: Duration,
    ) -> Result<MutexGuard<'a, Option<LivePop3Client>>, MailError> {
        let mut locked = session.lock().await;
        if locked.is_none() {
            let connect_budget = total_budget.min(account.connect_timeout);
            *locked = Some(connect_session(account, connect_budget).await?);
        }
        Ok(locked)
    }

    pub(crate) fn handle_live_result<T>(
        locked: &mut Option<LivePop3Client>,
        result: Result<T, (MailError, bool)>,
    ) -> Result<T, MailError> {
        match result {
            Ok(value) => Ok(value),
            Err((error, drop_session)) => {
                if drop_session {
                    *locked = None;
                }
                Err(error)
            }
        }
    }

    pub(crate) fn record_result<T>(
        op: &'static str,
        guard: Pop3MetricGuard,
        started: Instant,
        result: Result<(T, usize), MailError>,
    ) -> Result<T, MailError> {
        match result {
            Ok((value, bytes)) => {
                guard.finish("ok", started.elapsed(), bytes);
                Ok(value)
            }
            Err(error) => {
                let outcome = error_outcome(&error);
                tracing::warn!(op, error = %error, reason = outcome, "pop3 operation failed");
                guard.finish(outcome, started.elapsed(), 0);
                Err(error)
            }
        }
    }

    pub(crate) fn attempt_timeout(&self) -> Result<Duration, MailError> {
        let requested = match &*self.backend {
            Backend::Live { account, .. } => account.operation_timeout,
            Backend::Fake {
                operation_timeout, ..
            } => *operation_timeout,
        };
        let Some(deadline) = self.deadline else {
            return Ok(requested);
        };
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(MailError::DeadlineExceeded);
        }
        Ok(requested.min(remaining))
    }

    pub(crate) fn max_message_bytes(&self) -> usize {
        match &*self.backend {
            Backend::Live { account, .. } => account.max_message_bytes,
            Backend::Fake {
                max_message_bytes, ..
            } => *max_message_bytes,
        }
    }

    pub(crate) fn max_fetch_batch(&self) -> usize {
        match &*self.backend {
            Backend::Live { account, .. } => account.max_fetch_batch,
            Backend::Fake {
                max_fetch_batch, ..
            } => *max_fetch_batch,
        }
    }
}

impl fmt::Debug for Pop3Client {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Pop3Client")
            .field("fake", &self.is_fake())
            .field("max_message_bytes", &self.max_message_bytes())
            .field("max_fetch_batch", &self.max_fetch_batch())
            .finish_non_exhaustive()
    }
}
