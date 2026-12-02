use crate::mail::MailError;
use async_imap::error::Error as AsyncImapError;
use std::io::ErrorKind;

/// 将 `async-imap` 协议与 I/O 错误映射为带 `CallFailure` 重试分级的 [`MailError`]。
pub(crate) fn map_imap_error(op: &str, error: AsyncImapError) -> MailError {
    match error {
        AsyncImapError::No(detail) => MailError::Rejected {
            status: None,
            reason: format!("imap {op} rejected (NO): {detail}"),
        },
        AsyncImapError::Bad(detail) => MailError::InvalidRequest {
            reason: format!("imap {op} bad command or state (BAD): {detail}"),
        },
        AsyncImapError::Validate(err) => MailError::InvalidRequest {
            reason: format!("imap {op} invalid argument: {err}"),
        },
        AsyncImapError::ConnectionLost => MailError::Interrupted {
            reason: format!("imap {op} connection lost"),
        },
        AsyncImapError::Io(io_err) => map_io_error(op, &io_err),
        AsyncImapError::Parse(err) => MailError::Interrupted {
            reason: format!("imap {op} response parse failed: {err}"),
        },
        other => MailError::Interrupted {
            reason: format!("imap {op} failed: {other}"),
        },
    }
}

/// 认证阶段（LOGIN / AUTHENTICATE）错误映射：服务端返回 NO/BAD 归为不可重试的 `Rejected`。
pub(crate) fn map_auth_error(error: AsyncImapError) -> MailError {
    match error {
        AsyncImapError::No(detail) | AsyncImapError::Bad(detail) => MailError::Rejected {
            status: None,
            reason: format!("imap authentication failed: {detail}"),
        },
        AsyncImapError::ConnectionLost => MailError::Unavailable {
            reason: "imap connection closed during authentication".to_owned(),
        },
        AsyncImapError::Io(io_err) => match io_err.kind() {
            ErrorKind::TimedOut => MailError::Timeout {
                reason: format!("imap authentication timed out: {io_err}"),
            },
            _ => MailError::Unavailable {
                reason: format!("imap transport error during authentication: {io_err}"),
            },
        },
        other => map_imap_error("authenticate", other),
    }
}

fn map_io_error(op: &str, error: &std::io::Error) -> MailError {
    match error.kind() {
        ErrorKind::TimedOut => MailError::Timeout {
            reason: format!("imap {op} io timed out: {error}"),
        },
        ErrorKind::ConnectionRefused | ErrorKind::NotFound | ErrorKind::HostUnreachable => {
            MailError::Unavailable {
                reason: format!("imap {op} unavailable: {error}"),
            }
        }
        _ => MailError::Interrupted {
            reason: format!("imap {op} io interrupted: {error}"),
        },
    }
}
