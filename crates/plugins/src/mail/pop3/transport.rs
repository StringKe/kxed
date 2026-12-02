use crate::mail::pop3::codec::{
    classify_server_error, encode_base64, map_io_error, map_pop3_error,
};
use crate::mail::pop3::Pop3AccountConfig;
use crate::mail::tls::{self, MailStream};
use crate::mail::{MailAuth, MailError, MailTlsMode};
use kxed_core::ExposeSecret;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, ReadBuf};

const MAX_LINE_BYTES: usize = 4096;

/// 包装 [`MailStream`]：支持预置已读取的 `+OK` 欢迎行，并在对端 EOF 时返回 `UnexpectedEof` 防止底层空转。
pub(crate) struct Pop3WireStream {
    prefix: Vec<u8>,
    prefix_pos: usize,
    inner: MailStream,
}

impl Pop3WireStream {
    pub(crate) fn new(inner: MailStream) -> Self {
        Self {
            prefix: Vec::new(),
            prefix_pos: 0,
            inner,
        }
    }

    pub(crate) fn with_prefix(inner: MailStream, prefix: Vec<u8>) -> Self {
        Self {
            prefix,
            prefix_pos: 0,
            inner,
        }
    }
}

impl AsyncRead for Pop3WireStream {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.prefix_pos < self.prefix.len() {
            let remaining = &self.prefix[self.prefix_pos..];
            let count = remaining.len().min(buf.remaining());
            buf.put_slice(&remaining[..count]);
            self.prefix_pos += count;
            return Poll::Ready(Ok(()));
        }
        let capacity = buf.remaining();
        let before = buf.filled().len();
        match Pin::new(&mut self.inner).poll_read(cx, buf) {
            Poll::Ready(Ok(())) if capacity > 0 && buf.filled().len() == before => {
                Poll::Ready(Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "pop3 connection closed by peer",
                )))
            }
            other => other,
        }
    }
}

impl AsyncWrite for Pop3WireStream {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.inner).poll_write(cx, buf)
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

pub(crate) type LivePop3Client = async_pop::Client<Pop3WireStream>;

/// 建立 POP3 传输连接（POP3S / STLS / Plain）并完成认证，返回就绪会话。
pub(crate) async fn connect_session(
    account: &Pop3AccountConfig,
    budget: Duration,
) -> Result<LivePop3Client, MailError> {
    account.validate()?;
    let started = Instant::now();
    let (mut stream, mut greeting) = match account.tls_mode {
        MailTlsMode::Implicit => {
            let rem = remaining_budget(started, budget, "pop3 tls connect")?;
            let tls = tls::connect_implicit_tls(
                &account.host,
                account.port,
                account.tls_config.clone(),
                rem,
            )
            .await?;
            (tls, None)
        }
        MailTlsMode::None => {
            let rem = remaining_budget(started, budget, "pop3 plain connect")?;
            let plain = tls::connect_plain(
                &account.host,
                account.port,
                account.allow_insecure_plaintext,
                rem,
            )
            .await?;
            (plain, None)
        }
        MailTlsMode::StartTls => {
            let rem = remaining_budget(started, budget, "pop3 tcp connect")?;
            let mut tcp = tls::connect_tcp(&account.host, account.port, rem).await?;
            let rem = remaining_budget(started, budget, "pop3 greeting")?;
            let greet = read_ok_line(&mut tcp, rem, "pop3 greeting").await?;
            let rem = remaining_budget(started, budget, "pop3 STLS")?;
            write_command(&mut tcp, b"STLS\r\n", rem, "pop3 STLS").await?;
            let rem = remaining_budget(started, budget, "pop3 STLS response")?;
            read_ok_line(&mut tcp, rem, "pop3 STLS").await?;
            let rem = remaining_budget(started, budget, "pop3 STLS upgrade")?;
            let tls =
                tls::upgrade_starttls(tcp, &account.host, account.tls_config.clone(), rem).await?;
            (tls, Some(greet))
        }
    };

    if matches!(account.auth, MailAuth::OAuth2 { .. }) {
        if greeting.is_none() {
            let rem = remaining_budget(started, budget, "pop3 greeting")?;
            greeting = Some(read_ok_line(&mut stream, rem, "pop3 greeting").await?);
        }
        authenticate_xoauth2(&mut stream, &account.auth, started, budget).await?;
    }

    let wire = match greeting {
        Some(prefix) => Pop3WireStream::with_prefix(stream, prefix),
        None => Pop3WireStream::new(stream),
    };
    let rem = remaining_budget(started, budget, "pop3 session init")?;
    let mut client = tokio::time::timeout(rem, async_pop::new(wire))
        .await
        .map_err(|_| MailError::Timeout {
            reason: "pop3 session initialization timed out".to_owned(),
        })?
        .map_err(|error| map_pop3_error(error).0)?;

    if let MailAuth::Password { username, password } = &account.auth {
        let rem = remaining_budget(started, budget, "pop3 login")?;
        tokio::time::timeout(rem, client.login(username, password.expose_secret()))
            .await
            .map_err(|_| MailError::Timeout {
                reason: "pop3 authentication timed out".to_owned(),
            })?
            .map_err(|error| map_pop3_error(error).0)?;
    }

    Ok(client)
}

async fn authenticate_xoauth2(
    stream: &mut MailStream,
    auth: &MailAuth,
    started: Instant,
    budget: Duration,
) -> Result<(), MailError> {
    let raw = auth
        .xoauth2_sasl_bytes()
        .ok_or_else(|| MailError::invalid_request("missing XOAUTH2 credentials"))?;
    let encoded = encode_base64(&raw);
    let command = format!("AUTH XOAUTH2 {encoded}\r\n");
    let rem = remaining_budget(started, budget, "pop3 AUTH XOAUTH2")?;
    write_command(stream, command.as_bytes(), rem, "pop3 AUTH XOAUTH2").await?;
    let rem = remaining_budget(started, budget, "pop3 AUTH XOAUTH2 response")?;
    let line = read_raw_line(stream, rem, "pop3 AUTH XOAUTH2").await?;
    let text = String::from_utf8_lossy(&line);
    if text.starts_with("+OK") {
        return Ok(());
    }
    if text.starts_with("+ ") || text.starts_with("+\r") || text.starts_with("+\n") {
        let rem = remaining_budget(started, budget, "pop3 AUTH XOAUTH2 error ack")?;
        let _ = write_command(stream, b"\r\n", rem, "pop3 AUTH XOAUTH2 ack").await;
        let final_line = read_raw_line(stream, rem, "pop3 AUTH XOAUTH2 error")
            .await
            .unwrap_or(line);
        return Err(classify_server_error(
            String::from_utf8_lossy(&final_line).trim().to_owned(),
        ));
    }
    if text.starts_with("-ERR") {
        return Err(classify_server_error(text.trim().to_owned()));
    }
    Err(MailError::Interrupted {
        reason: format!("unexpected POP3 AUTH XOAUTH2 response: {}", text.trim()),
    })
}

async fn write_command<S: AsyncWrite + Unpin>(
    stream: &mut S,
    bytes: &[u8],
    timeout: Duration,
    op: &str,
) -> Result<(), MailError> {
    tokio::time::timeout(timeout, async {
        stream.write_all(bytes).await?;
        stream.flush().await
    })
    .await
    .map_err(|_| MailError::Timeout {
        reason: format!("{op} write timed out"),
    })?
    .map_err(map_io_error)
}

async fn read_ok_line<S: AsyncRead + Unpin>(
    stream: &mut S,
    timeout: Duration,
    op: &str,
) -> Result<Vec<u8>, MailError> {
    let line = read_raw_line(stream, timeout, op).await?;
    let text = String::from_utf8_lossy(&line);
    if text.starts_with("+OK") {
        return Ok(line);
    }
    if text.starts_with("-ERR") {
        return Err(classify_server_error(text.trim().to_owned()));
    }
    Err(MailError::Interrupted {
        reason: format!("unexpected {op} response: {}", text.trim()),
    })
}

async fn read_raw_line<S: AsyncRead + Unpin>(
    stream: &mut S,
    timeout: Duration,
    op: &str,
) -> Result<Vec<u8>, MailError> {
    tokio::time::timeout(timeout, async {
        let mut line = Vec::with_capacity(128);
        let mut byte = [0u8; 1];
        loop {
            let n = stream.read(&mut byte).await.map_err(map_io_error)?;
            if n == 0 {
                return Err(MailError::Interrupted {
                    reason: format!("{op}: connection closed by peer"),
                });
            }
            line.push(byte[0]);
            if byte[0] == b'\n' {
                return Ok(line);
            }
            if line.len() >= MAX_LINE_BYTES {
                return Err(MailError::Interrupted {
                    reason: format!("{op}: response line exceeds {MAX_LINE_BYTES} bytes"),
                });
            }
        }
    })
    .await
    .map_err(|_| MailError::Timeout {
        reason: format!("{op} read timed out"),
    })?
}

fn remaining_budget(started: Instant, budget: Duration, op: &str) -> Result<Duration, MailError> {
    let rem = budget.saturating_sub(started.elapsed());
    if rem.is_zero() {
        return Err(MailError::Timeout {
            reason: format!("{op} timed out"),
        });
    }
    Ok(rem)
}
