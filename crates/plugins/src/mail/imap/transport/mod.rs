pub(crate) mod idle;
pub(crate) mod ops;

use crate::mail::imap::account::ImapAccountConfig;
use crate::mail::imap::error::{map_auth_error, map_imap_error};
use crate::mail::tls::{
    connect_implicit_tls, connect_plain, connect_tcp, upgrade_starttls, MailStream,
};
use crate::mail::{MailAuth, MailError, MailTlsMode};
use async_imap::{Authenticator, Client, Session};
use kxed_core::ExposeSecret;
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Xoauth2Authenticator {
    payload: Vec<u8>,
    sent: bool,
}

impl Xoauth2Authenticator {
    fn new(payload: Vec<u8>) -> Self {
        Self {
            payload,
            sent: false,
        }
    }
}

impl Authenticator for Xoauth2Authenticator {
    type Response = Vec<u8>;

    fn process(&mut self, _challenge: &[u8]) -> Self::Response {
        if self.sent {
            Vec::new()
        } else {
            self.sent = true;
            self.payload.clone()
        }
    }
}

pub(crate) async fn open_session(
    account: &ImapAccountConfig,
    budget: Duration,
) -> Result<Session<MailStream>, MailError> {
    let started = Instant::now();
    let connect_timeout = account.connect_timeout.min(budget);
    let client = match account.tls_mode {
        MailTlsMode::Implicit => {
            let stream = connect_implicit_tls(
                &account.host,
                account.port,
                account.tls_config.clone(),
                connect_timeout,
            )
            .await?;
            let mut client = Client::new(stream);
            read_greeting(&mut client, remaining_budget(started, budget)?).await?;
            client
        }
        MailTlsMode::StartTls => {
            let tcp = connect_tcp(&account.host, account.port, connect_timeout).await?;
            let mut plain = Client::new(tcp);
            read_greeting(&mut plain, remaining_budget(started, budget)?).await?;
            tokio::time::timeout(
                remaining_budget(started, budget)?,
                plain.run_command_and_check_ok("STARTTLS", None),
            )
            .await
            .map_err(|_| MailError::Timeout {
                reason: "imap STARTTLS command timed out".to_owned(),
            })?
            .map_err(|err| map_imap_error("starttls", err))?;
            let tls_stream = upgrade_starttls(
                plain.into_inner(),
                &account.host,
                account.tls_config.clone(),
                remaining_budget(started, budget)?,
            )
            .await?;
            Client::new(tls_stream)
        }
        MailTlsMode::None => {
            let stream = connect_plain(
                &account.host,
                account.port,
                account.allow_insecure_plaintext,
                connect_timeout,
            )
            .await?;
            let mut client = Client::new(stream);
            read_greeting(&mut client, remaining_budget(started, budget)?).await?;
            client
        }
    };
    authenticate(client, &account.auth, remaining_budget(started, budget)?).await
}

async fn read_greeting<T>(client: &mut Client<T>, timeout: Duration) -> Result<(), MailError>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + std::fmt::Debug,
{
    let response = tokio::time::timeout(timeout, client.read_response())
        .await
        .map_err(|_| MailError::Timeout {
            reason: "imap server greeting timed out".to_owned(),
        })?
        .map_err(|err| MailError::Unavailable {
            reason: format!("imap server greeting failed: {err}"),
        })?;
    if response.is_none() {
        return Err(MailError::Unavailable {
            reason: "imap server closed connection before greeting".to_owned(),
        });
    }
    Ok(())
}

async fn authenticate(
    client: Client<MailStream>,
    auth: &MailAuth,
    timeout: Duration,
) -> Result<Session<MailStream>, MailError> {
    match auth {
        MailAuth::Password { username, password } => {
            tokio::time::timeout(timeout, client.login(username, password.expose_secret()))
                .await
                .map_err(|_| MailError::Timeout {
                    reason: "imap LOGIN timed out".to_owned(),
                })?
                .map_err(|(err, _)| map_auth_error(err))
        }
        MailAuth::OAuth2 { .. } => {
            let payload = auth
                .xoauth2_sasl_bytes()
                .ok_or_else(|| MailError::InvalidRequest {
                    reason: "imap oauth2 credentials are missing".to_owned(),
                })?;
            tokio::time::timeout(
                timeout,
                client.authenticate("XOAUTH2", Xoauth2Authenticator::new(payload)),
            )
            .await
            .map_err(|_| MailError::Timeout {
                reason: "imap AUTHENTICATE XOAUTH2 timed out".to_owned(),
            })?
            .map_err(|(err, _)| map_auth_error(err))
        }
        MailAuth::None => Err(MailError::InvalidRequest {
            reason: "imap requires password or oauth2 authentication".to_owned(),
        }),
    }
}

fn remaining_budget(started: Instant, budget: Duration) -> Result<Duration, MailError> {
    let rem = budget.saturating_sub(started.elapsed());
    if rem.is_zero() {
        Err(MailError::Timeout {
            reason: "imap operation deadline exceeded".to_owned(),
        })
    } else {
        Ok(rem)
    }
}

pub(crate) async fn run_session<T, F, Fut>(
    account: &Arc<ImapAccountConfig>,
    budget: Duration,
    op: &str,
    work: F,
) -> Result<T, MailError>
where
    F: FnOnce(Session<MailStream>, Arc<ImapAccountConfig>) -> Fut,
    Fut: Future<Output = (Session<MailStream>, Result<T, MailError>)>,
{
    let started = Instant::now();
    let session = open_session(account, budget).await?;
    let remaining = budget.saturating_sub(started.elapsed());
    if remaining.is_zero() {
        return Err(MailError::Timeout {
            reason: format!("imap {op} timed out before command execution"),
        });
    }
    let (mut session, output) = tokio::time::timeout(remaining, work(session, Arc::clone(account)))
        .await
        .map_err(|_| MailError::Timeout {
            reason: format!("imap {op} timed out"),
        })?;
    let _ = tokio::time::timeout(Duration::from_secs(2), session.logout()).await;
    output
}
