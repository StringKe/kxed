use crate::mail::pop3::client::Backend;
use crate::mail::pop3::codec::{
    convert_list_response, convert_uidl_response, ensure_message_size, ensure_msg_num,
    parse_number, run_live_call,
};
use crate::mail::pop3::metrics::Pop3MetricGuard;
use crate::mail::pop3::{Pop3Client, Pop3MessageInfo, Pop3Stat, Pop3UidlEntry};
use crate::mail::MailError;
use bytes::Bytes;
use std::time::Instant;
use tracing::Instrument;

impl Pop3Client {
    /// 执行 `STAT`，返回邮箱当前邮件总封数与总字节数。
    pub async fn stat(&self) -> Result<Pop3Stat, MailError> {
        let started = Instant::now();
        let guard = Pop3MetricGuard::start("stat");
        let res = async {
            let budget = self.attempt_timeout()?;
            match &*self.backend {
                Backend::Fake { fake, .. } => Ok((fake.stat()?, 0)),
                Backend::Live { account, session } => {
                    let mut locked = Self::ensure_live_session(account, session, budget).await?;
                    let rem = budget.saturating_sub(started.elapsed());
                    let client = locked.as_mut().expect("session initialized");
                    let raw = run_live_call(client, rem, "STAT", |c| c.stat()).await;
                    let stat = Self::handle_live_result(&mut locked, raw)?;
                    let count = Self::handle_live_result(
                        &mut locked,
                        parse_number(stat.counter(), "STAT count"),
                    )?;
                    let size = Self::handle_live_result(
                        &mut locked,
                        parse_number(stat.size(), "STAT size"),
                    )?;
                    Ok((
                        Pop3Stat {
                            message_count: count,
                            total_bytes: size,
                        },
                        0,
                    ))
                }
            }
        }
        .instrument(tracing::info_span!("mail.pop_stat"))
        .await;
        Self::record_result("stat", guard, started, res)
    }

    /// 执行 `UIDL`（全部），返回邮箱内全部未删除邮件的序号与唯一 ID。
    pub async fn uidl(&self) -> Result<Vec<Pop3UidlEntry>, MailError> {
        let started = Instant::now();
        let guard = Pop3MetricGuard::start("uidl");
        let res = async {
            let budget = self.attempt_timeout()?;
            match &*self.backend {
                Backend::Fake { fake, .. } => Ok((fake.uidl()?, 0)),
                Backend::Live { account, session } => {
                    let mut locked = Self::ensure_live_session(account, session, budget).await?;
                    let rem = budget.saturating_sub(started.elapsed());
                    let client = locked.as_mut().expect("session initialized");
                    let raw = run_live_call(client, rem, "UIDL", |c| c.uidl(None)).await;
                    let resp = Self::handle_live_result(&mut locked, raw)?;
                    let list = Self::handle_live_result(&mut locked, convert_uidl_response(resp))?;
                    Ok((list, 0))
                }
            }
        }
        .instrument(tracing::info_span!("mail.pop_uidl"))
        .await;
        Self::record_result("uidl", guard, started, res)
    }

    /// 执行 `UIDL <msg_num>`，返回单封邮件的唯一 ID。
    pub async fn uidl_one(&self, msg_num: usize) -> Result<Pop3UidlEntry, MailError> {
        ensure_msg_num(msg_num)?;
        let started = Instant::now();
        let guard = Pop3MetricGuard::start("uidl_one");
        let res = async {
            let budget = self.attempt_timeout()?;
            match &*self.backend {
                Backend::Fake { fake, .. } => Ok((fake.uidl_one(msg_num)?, 0)),
                Backend::Live { account, session } => {
                    let mut locked = Self::ensure_live_session(account, session, budget).await?;
                    let rem = budget.saturating_sub(started.elapsed());
                    let client = locked.as_mut().expect("session initialized");
                    let raw = run_live_call(client, rem, "UIDL", |c| c.uidl(Some(msg_num))).await;
                    let resp = Self::handle_live_result(&mut locked, raw)?;
                    let mut items =
                        Self::handle_live_result(&mut locked, convert_uidl_response(resp))?;
                    let entry = items.pop().ok_or_else(|| MailError::Interrupted {
                        reason: format!("UIDL {msg_num} returned empty response"),
                    })?;
                    Ok((entry, 0))
                }
            }
        }
        .instrument(tracing::info_span!("mail.pop_uidl_one"))
        .await;
        Self::record_result("uidl_one", guard, started, res)
    }

    /// 执行 `LIST`（全部），返回邮箱内全部未删除邮件的序号与字节大小。
    pub async fn list(&self) -> Result<Vec<Pop3MessageInfo>, MailError> {
        let started = Instant::now();
        let guard = Pop3MetricGuard::start("list");
        let res = async {
            let budget = self.attempt_timeout()?;
            match &*self.backend {
                Backend::Fake { fake, .. } => Ok((fake.list()?, 0)),
                Backend::Live { account, session } => {
                    let mut locked = Self::ensure_live_session(account, session, budget).await?;
                    let rem = budget.saturating_sub(started.elapsed());
                    let client = locked.as_mut().expect("session initialized");
                    let raw = run_live_call(client, rem, "LIST", |c| c.list(None)).await;
                    let resp = Self::handle_live_result(&mut locked, raw)?;
                    let list = Self::handle_live_result(&mut locked, convert_list_response(resp))?;
                    Ok((list, 0))
                }
            }
        }
        .instrument(tracing::info_span!("mail.pop_list"))
        .await;
        Self::record_result("list", guard, started, res)
    }

    /// 执行 `LIST <msg_num>`，返回单封邮件的字节大小。
    pub async fn list_one(&self, msg_num: usize) -> Result<Pop3MessageInfo, MailError> {
        ensure_msg_num(msg_num)?;
        let started = Instant::now();
        let guard = Pop3MetricGuard::start("list_one");
        let res = async {
            let budget = self.attempt_timeout()?;
            match &*self.backend {
                Backend::Fake { fake, .. } => Ok((fake.list_one(msg_num)?, 0)),
                Backend::Live { account, session } => {
                    let mut locked = Self::ensure_live_session(account, session, budget).await?;
                    let rem = budget.saturating_sub(started.elapsed());
                    let client = locked.as_mut().expect("session initialized");
                    let raw = run_live_call(client, rem, "LIST", |c| c.list(Some(msg_num))).await;
                    let resp = Self::handle_live_result(&mut locked, raw)?;
                    let mut items =
                        Self::handle_live_result(&mut locked, convert_list_response(resp))?;
                    let entry = items.pop().ok_or_else(|| MailError::Interrupted {
                        reason: format!("LIST {msg_num} returned empty response"),
                    })?;
                    Ok((entry, 0))
                }
            }
        }
        .instrument(tracing::info_span!("mail.pop_list_one"))
        .await;
        Self::record_result("list_one", guard, started, res)
    }

    /// 执行 `TOP <msg_num> <lines>`，仅拉取邮件头与前 `lines` 行正文。
    pub async fn top(&self, msg_num: usize, lines: usize) -> Result<Bytes, MailError> {
        ensure_msg_num(msg_num)?;
        let started = Instant::now();
        let guard = Pop3MetricGuard::start("top");
        let res = async {
            let budget = self.attempt_timeout()?;
            match &*self.backend {
                Backend::Fake { fake, .. } => {
                    let bytes = fake.top(msg_num, lines)?;
                    let len = bytes.len();
                    Ok((bytes, len))
                }
                Backend::Live { account, session } => {
                    let mut locked = Self::ensure_live_session(account, session, budget).await?;
                    let rem = budget.saturating_sub(started.elapsed());
                    let client = locked.as_mut().expect("session initialized");
                    let raw = run_live_call(client, rem, "TOP", |c| c.top(msg_num, lines)).await;
                    let bytes = Self::handle_live_result(&mut locked, raw)?;
                    let len = bytes.len();
                    Ok((bytes, len))
                }
            }
        }
        .instrument(tracing::info_span!("mail.pop_top"))
        .await;
        Self::record_result("top", guard, started, res)
    }

    /// 先检查 `LIST <msg_num>` 大小不超过 `max_message_bytes`，再执行 `RETR` 拉取原始邮件字节。
    pub async fn retrieve_raw(&self, msg_num: usize) -> Result<Bytes, MailError> {
        ensure_msg_num(msg_num)?;
        let max_bytes = self.max_message_bytes();
        let started = Instant::now();
        let guard = Pop3MetricGuard::start("retrieve");
        let res = async {
            let budget = self.attempt_timeout()?;
            match &*self.backend {
                Backend::Fake { fake, .. } => {
                    let info = fake.list_one(msg_num)?;
                    ensure_message_size(msg_num, info.size, max_bytes)?;
                    let raw = fake.retrieve_raw(msg_num)?;
                    ensure_message_size(msg_num, raw.len(), max_bytes)?;
                    let len = raw.len();
                    Ok((raw, len))
                }
                Backend::Live { account, session } => {
                    let mut locked = Self::ensure_live_session(account, session, budget).await?;
                    let rem = budget.saturating_sub(started.elapsed());
                    let client = locked.as_mut().expect("session initialized");
                    let list_raw =
                        run_live_call(client, rem, "LIST", |c| c.list(Some(msg_num))).await;
                    let resp = Self::handle_live_result(&mut locked, list_raw)?;
                    let info = Self::handle_live_result(&mut locked, convert_list_response(resp))?
                        .pop()
                        .ok_or_else(|| MailError::Interrupted {
                            reason: format!("LIST {msg_num} returned empty response"),
                        })?;
                    ensure_message_size(msg_num, info.size, max_bytes)?;
                    let rem = budget.saturating_sub(started.elapsed());
                    let client = locked.as_mut().expect("session initialized");
                    let retr_raw = run_live_call(client, rem, "RETR", |c| c.retr(msg_num)).await;
                    let raw = Self::handle_live_result(&mut locked, retr_raw)?;
                    ensure_message_size(msg_num, raw.len(), max_bytes)?;
                    let len = raw.len();
                    Ok((raw, len))
                }
            }
        }
        .instrument(tracing::info_span!("mail.pop_retrieve"))
        .await;
        Self::record_result("retrieve", guard, started, res)
    }

    /// 执行 `DELE <msg_num>`，在当前会话将邮件标记为待删除（需 `quit()` 提交，或 `reset()` 撤销）。
    pub async fn delete(&self, msg_num: usize) -> Result<(), MailError> {
        ensure_msg_num(msg_num)?;
        let started = Instant::now();
        let guard = Pop3MetricGuard::start("delete");
        let res = async {
            let budget = self.attempt_timeout()?;
            match &*self.backend {
                Backend::Fake { fake, .. } => Ok((fake.delete(msg_num)?, 0)),
                Backend::Live { account, session } => {
                    let mut locked = Self::ensure_live_session(account, session, budget).await?;
                    let rem = budget.saturating_sub(started.elapsed());
                    let client = locked.as_mut().expect("session initialized");
                    let raw = run_live_call(client, rem, "DELE", |c| c.dele(msg_num)).await;
                    let _ = Self::handle_live_result(&mut locked, raw)?;
                    Ok(((), 0))
                }
            }
        }
        .instrument(tracing::info_span!("mail.pop_delete"))
        .await;
        Self::record_result("delete", guard, started, res)
    }

    /// 执行 `RSET`，撤销当前会话中全部 `DELE` 删除标记。
    pub async fn reset(&self) -> Result<(), MailError> {
        let started = Instant::now();
        let guard = Pop3MetricGuard::start("reset");
        let res = async {
            let budget = self.attempt_timeout()?;
            match &*self.backend {
                Backend::Fake { fake, .. } => Ok((fake.reset()?, 0)),
                Backend::Live { account, session } => {
                    let mut locked = Self::ensure_live_session(account, session, budget).await?;
                    let rem = budget.saturating_sub(started.elapsed());
                    let client = locked.as_mut().expect("session initialized");
                    let raw = run_live_call(client, rem, "RSET", |c| c.rset()).await;
                    let _ = Self::handle_live_result(&mut locked, raw)?;
                    Ok(((), 0))
                }
            }
        }
        .instrument(tracing::info_span!("mail.pop_reset"))
        .await;
        Self::record_result("reset", guard, started, res)
    }

    /// 执行 `NOOP` 连通性保活检查。
    pub async fn noop(&self) -> Result<(), MailError> {
        let started = Instant::now();
        let guard = Pop3MetricGuard::start("noop");
        let res = async {
            let budget = self.attempt_timeout()?;
            match &*self.backend {
                Backend::Fake { fake, .. } => Ok((fake.noop()?, 0)),
                Backend::Live { account, session } => {
                    let mut locked = Self::ensure_live_session(account, session, budget).await?;
                    let rem = budget.saturating_sub(started.elapsed());
                    let client = locked.as_mut().expect("session initialized");
                    let raw = run_live_call(client, rem, "NOOP", |c| c.noop()).await;
                    Self::handle_live_result(&mut locked, raw)?;
                    Ok(((), 0))
                }
            }
        }
        .instrument(tracing::info_span!("mail.pop_noop"))
        .await;
        Self::record_result("noop", guard, started, res)
    }
}
