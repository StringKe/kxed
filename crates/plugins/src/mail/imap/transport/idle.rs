use crate::mail::imap::error::map_imap_error;
use crate::mail::imap::transport::ops::select_mailbox;
use crate::mail::imap::types::{ImapIdleCancel, ImapIdleEvent};
use crate::mail::tls::MailStream;
use crate::mail::MailError;
use async_imap::extensions::idle::IdleResponse;
use async_imap::imap_proto::{MailboxDatum, Response};
use async_imap::Session;
use std::time::Duration;

pub(crate) async fn idle_once(
    mut session: Session<MailStream>,
    mailbox: &str,
    timeout: Duration,
    cancel: Option<ImapIdleCancel>,
) -> Result<ImapIdleEvent, MailError> {
    select_mailbox(&mut session, mailbox, false).await?;
    let mut handle = session.idle();
    handle
        .init()
        .await
        .map_err(|err| map_imap_error("idle_init", err))?;
    let (wait_fut, stop_source) = handle.wait_with_timeout(timeout);
    let response = match cancel {
        Some(token) => {
            tokio::pin!(wait_fut);
            let mut stopper = Some(stop_source);
            tokio::select! {
                res = &mut wait_fut => res.map_err(|err| map_imap_error("idle", err))?,
                _ = token.cancelled() => {
                    drop(stopper.take());
                    wait_fut.await.map_err(|err| map_imap_error("idle", err))?
                }
            }
        }
        None => {
            let _keep_alive = stop_source;
            wait_fut.await.map_err(|err| map_imap_error("idle", err))?
        }
    };
    let mut session = handle
        .done()
        .await
        .map_err(|err| map_imap_error("idle_done", err))?;
    let _ = session.logout().await;
    Ok(map_idle_response(response))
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
