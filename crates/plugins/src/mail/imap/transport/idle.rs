use crate::mail::MailError;
use crate::mail::imap::error::map_imap_error;
use crate::mail::imap::transport::ops::select_mailbox;
use crate::mail::imap::types::{ImapIdleCancel, ImapIdleEvent};
use crate::mail::tls::MailStream;
use async_imap::Session;
use async_imap::extensions::idle::{Handle, IdleResponse};
use async_imap::imap_proto::{MailboxDatum, Response};
use async_imap::types::UnsolicitedResponse;
use std::time::Duration;

pub(crate) async fn idle_once(
    mut session: Session<MailStream>,
    mailbox: &str,
    timeout: Duration,
    cancel: Option<ImapIdleCancel>,
) -> Result<ImapIdleEvent, MailError> {
    select_mailbox(&mut session, mailbox, false).await?;
    let side_channel = session.unsolicited_responses.clone();
    let mut handle = session.idle();
    handle
        .init()
        .await
        .map_err(|err| map_imap_error("idle_init", err))?;
    // 服务端可以在 `+` 应答之前或 `DONE` 应答之前推送变更，async-imap 把这两段收到的都放进旁路队列，`wait` 不会再给出。
    let mut event = match side_channel_change(|| side_channel.try_recv().ok()) {
        Some(change) => change,
        None => map_idle_response(wait_for_push(&mut handle, timeout, cancel).await?),
    };
    let mut session = handle
        .done()
        .await
        .map_err(|err| map_imap_error("idle_done", err))?;
    if event == ImapIdleEvent::Timeout
        && let Some(change) = side_channel_change(|| side_channel.try_recv().ok())
    {
        event = change;
    }
    let _ = session.logout().await;
    Ok(event)
}

async fn wait_for_push(
    handle: &mut Handle<MailStream>,
    timeout: Duration,
    cancel: Option<ImapIdleCancel>,
) -> Result<IdleResponse, MailError> {
    let (wait_fut, stop_source) = handle.wait_with_timeout(timeout);
    match cancel {
        Some(token) => {
            tokio::pin!(wait_fut);
            let mut stopper = Some(stop_source);
            tokio::select! {
                res = &mut wait_fut => res.map_err(|err| map_imap_error("idle", err)),
                _ = token.cancelled() => {
                    drop(stopper.take());
                    wait_fut.await.map_err(|err| map_imap_error("idle", err))
                }
            }
        }
        None => {
            let _keep_alive = stop_source;
            wait_fut.await.map_err(|err| map_imap_error("idle", err))
        }
    }
}

fn side_channel_change(next: impl FnMut() -> Option<UnsolicitedResponse>) -> Option<ImapIdleEvent> {
    std::iter::from_fn(next).find_map(|response| match response {
        UnsolicitedResponse::Exists(n) => Some(ImapIdleEvent::MailboxChanged {
            exists: Some(n),
            recent: None,
            expunged: None,
            raw: None,
        }),
        UnsolicitedResponse::Recent(n) => Some(ImapIdleEvent::MailboxChanged {
            exists: None,
            recent: Some(n),
            expunged: None,
            raw: None,
        }),
        UnsolicitedResponse::Expunge(n) => Some(ImapIdleEvent::MailboxChanged {
            exists: None,
            recent: None,
            expunged: Some(n),
            raw: None,
        }),
        UnsolicitedResponse::Other(data) if matches!(data.parsed(), Response::Fetch(..)) => {
            Some(map_idle_response(IdleResponse::NewData(data)))
        }
        _ => None,
    })
}

fn map_idle_response(resp: IdleResponse) -> ImapIdleEvent {
    match resp {
        IdleResponse::ManualInterrupt => ImapIdleEvent::Cancelled,
        IdleResponse::Timeout => ImapIdleEvent::Timeout,
        IdleResponse::NewData(data) => match data.parsed() {
            Response::MailboxData(MailboxDatum::Exists(n)) => ImapIdleEvent::MailboxChanged {
                exists: Some(*n),
                recent: None,
                expunged: None,
                raw: None,
            },
            Response::MailboxData(MailboxDatum::Recent(n)) => ImapIdleEvent::MailboxChanged {
                exists: None,
                recent: Some(*n),
                expunged: None,
                raw: None,
            },
            Response::Expunge(n) => ImapIdleEvent::MailboxChanged {
                exists: None,
                recent: None,
                expunged: Some(*n),
                raw: None,
            },
            other => ImapIdleEvent::MailboxChanged {
                exists: None,
                recent: None,
                expunged: None,
                raw: Some(format!("{other:?}")),
            },
        },
    }
}
