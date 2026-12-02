use crate::mail::pop3::transport::LivePop3Client;
use crate::mail::pop3::{Pop3MessageInfo, Pop3UidlEntry};
use crate::mail::MailError;
use async_pop::error::ErrorKind as PopErrorKind;
use async_pop::response::list::ListResponse;
use async_pop::response::types::number::Number;
use async_pop::response::types::DataType;
use async_pop::response::uidl::UidlResponse;
use std::io;
use std::time::Duration;

pub(crate) async fn run_live_call<'a, T, F, Fut>(
    client: &'a mut LivePop3Client,
    budget: Duration,
    op: &str,
    call: F,
) -> Result<T, (MailError, bool)>
where
    F: FnOnce(&'a mut LivePop3Client) -> Fut,
    Fut: std::future::Future<Output = async_pop::error::Result<T>>,
{
    if budget.is_zero() {
        return Err((MailError::DeadlineExceeded, false));
    }
    tokio::time::timeout(budget, call(client))
        .await
        .map_err(|_| {
            (
                MailError::Timeout {
                    reason: format!("pop3 {op} timed out"),
                },
                true,
            )
        })?
        .map_err(map_pop3_error)
}

pub(crate) fn ensure_msg_num(msg_num: usize) -> Result<(), MailError> {
    if msg_num == 0 {
        return Err(MailError::invalid_request(
            "pop3 message number starts at 1",
        ));
    }
    Ok(())
}

pub(crate) fn ensure_message_size(
    msg_num: usize,
    size: usize,
    max_bytes: usize,
) -> Result<(), MailError> {
    if size > max_bytes {
        return Err(MailError::invalid_request(format!(
            "pop3 message {msg_num} size ({size} bytes) exceeds max_message_bytes ({max_bytes} bytes)"
        )));
    }
    Ok(())
}

pub(crate) fn parse_number(number: &Number, label: &str) -> Result<usize, (MailError, bool)> {
    number.value().map_err(|error| {
        (
            MailError::Interrupted {
                reason: format!("invalid POP3 {label}: {error}"),
            },
            true,
        )
    })
}

pub(crate) fn convert_uidl_response(
    resp: UidlResponse,
) -> Result<Vec<Pop3UidlEntry>, (MailError, bool)> {
    match resp {
        UidlResponse::Single(item) => Ok(vec![Pop3UidlEntry {
            number: parse_number(item.index(), "UIDL index")?,
            uid: item.id().as_str_lossy().into_owned(),
        }]),
        UidlResponse::Multiple(list) => {
            let mut out = Vec::with_capacity(list.items().len());
            for item in list.items() {
                out.push(Pop3UidlEntry {
                    number: parse_number(item.index(), "UIDL index")?,
                    uid: item.id().as_str_lossy().into_owned(),
                });
            }
            Ok(out)
        }
    }
}

pub(crate) fn convert_list_response(
    resp: ListResponse,
) -> Result<Vec<Pop3MessageInfo>, (MailError, bool)> {
    match resp {
        ListResponse::Single(stat) => Ok(vec![Pop3MessageInfo {
            number: parse_number(stat.counter(), "LIST index")?,
            size: parse_number(stat.size(), "LIST size")?,
        }]),
        ListResponse::Multiple(list) => {
            let mut out = Vec::with_capacity(list.items().len());
            for stat in list.items() {
                out.push(Pop3MessageInfo {
                    number: parse_number(stat.counter(), "LIST index")?,
                    size: parse_number(stat.size(), "LIST size")?,
                });
            }
            Ok(out)
        }
    }
}

/// 将 `async_pop::error::Error` 映射为 `(MailError, should_drop_session)`。
pub(crate) fn map_pop3_error(error: async_pop::error::Error) -> (MailError, bool) {
    match error.kind() {
        PopErrorKind::ServerError(msg) => (classify_server_error(msg.clone()), false),
        PopErrorKind::Io(io_err) => (classify_io_kind(io_err.kind(), io_err.to_string()), true),
        PopErrorKind::ConnectionClosed
        | PopErrorKind::NotConnected
        | PopErrorKind::ShouldNotBeConnected => (
            MailError::Interrupted {
                reason: error.to_string(),
            },
            true,
        ),
        PopErrorKind::ResponseTooLarge
        | PopErrorKind::MessageIsDeleted
        | PopErrorKind::IncorrectStateForCommand
        | PopErrorKind::FeatureUnsupported => {
            (MailError::invalid_request(error.to_string()), false)
        }
        _ => (
            MailError::Interrupted {
                reason: error.to_string(),
            },
            true,
        ),
    }
}

pub(crate) fn classify_server_error(message: String) -> MailError {
    let upper = message.to_ascii_uppercase();
    if upper.contains("[SYS/TEMP]") || upper.contains("[IN-USE]") {
        MailError::Transient {
            status: None,
            reason: message,
        }
    } else {
        MailError::Rejected {
            status: None,
            reason: message,
        }
    }
}

pub(crate) fn map_io_error(error: io::Error) -> MailError {
    classify_io_kind(error.kind(), error.to_string())
}

fn classify_io_kind(kind: io::ErrorKind, reason: String) -> MailError {
    match kind {
        io::ErrorKind::TimedOut => MailError::Timeout { reason },
        io::ErrorKind::UnexpectedEof
        | io::ErrorKind::ConnectionReset
        | io::ErrorKind::ConnectionAborted
        | io::ErrorKind::BrokenPipe => MailError::Interrupted { reason },
        _ => MailError::Unavailable { reason },
    }
}

/// 标准 RFC 4648 Base64 编码，用于 `AUTH XOAUTH2` 初始响应，零额外依赖。
pub(crate) fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((triple >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(triple & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}
