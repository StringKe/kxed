use crate::mail::imap::error::map_imap_error;
use crate::mail::imap::types::{
    check_uid_validity, ImapFetchBatch, ImapFetchedMessage, ImapUidCursor, MailboxInfo,
    MailboxStatus,
};
use crate::mail::tls::MailStream;
use crate::mail::{InboundMail, InboundMailLimits, MailError};
use async_imap::types::{Fetch, Flag, Mailbox};
use async_imap::Session;
use futures_util::TryStreamExt;

pub(crate) async fn list_mailboxes(
    session: &mut Session<MailStream>,
    reference: &str,
    pattern: &str,
) -> Result<Vec<MailboxInfo>, MailError> {
    let stream = session
        .list(Some(reference), Some(pattern))
        .await
        .map_err(|err| map_imap_error("list", err))?;
    let names: Vec<_> = stream
        .try_collect()
        .await
        .map_err(|err| map_imap_error("list", err))?;
    Ok(names
        .into_iter()
        .map(|entry| MailboxInfo {
            name: entry.name().to_owned(),
            delimiter: entry.delimiter().map(str::to_owned),
            attributes: entry
                .attributes()
                .iter()
                .map(|attr| format!("{attr:?}"))
                .collect(),
        })
        .collect())
}

pub(crate) async fn select_mailbox(
    session: &mut Session<MailStream>,
    mailbox: &str,
    read_only: bool,
) -> Result<MailboxStatus, MailError> {
    let info = if read_only {
        session
            .examine(mailbox)
            .await
            .map_err(|err| map_imap_error("examine", err))?
    } else {
        session
            .select(mailbox)
            .await
            .map_err(|err| map_imap_error("select", err))?
    };
    Ok(mailbox_to_status(&info))
}

pub(crate) async fn search_uids(
    session: &mut Session<MailStream>,
    mailbox: &str,
    query: &str,
) -> Result<Vec<u32>, MailError> {
    select_mailbox(session, mailbox, true).await?;
    let set = session
        .uid_search(query)
        .await
        .map_err(|err| map_imap_error("uid_search", err))?;
    let mut uids: Vec<u32> = set.into_iter().collect();
    uids.sort_unstable();
    Ok(uids)
}

pub(crate) async fn fetch_uid(
    session: &mut Session<MailStream>,
    mailbox: &str,
    uid: u32,
    limits: &InboundMailLimits,
) -> Result<ImapFetchedMessage, MailError> {
    select_mailbox(session, mailbox, true).await?;
    fetch_uid_in_selected(session, mailbox, uid, limits).await
}

pub(crate) async fn fetch_since_uid(
    session: &mut Session<MailStream>,
    mailbox: &str,
    cursor: ImapUidCursor,
    max_fetch_batch: usize,
    limits: &InboundMailLimits,
) -> Result<ImapFetchBatch, MailError> {
    let status = select_mailbox(session, mailbox, true).await?;
    check_uid_validity(mailbox, cursor, status)?;
    if status.exists == 0 {
        return Ok(ImapFetchBatch {
            status,
            messages: Vec::new(),
            next_cursor: ImapUidCursor::new(status.uid_validity, cursor.last_uid),
            has_more: false,
        });
    }
    let next_start = cursor.last_uid.saturating_add(1);
    let set = session
        .uid_search(format!("UID {next_start}:*"))
        .await
        .map_err(|err| map_imap_error("uid_search", err))?;
    let mut uids: Vec<u32> = set
        .into_iter()
        .filter(|uid| *uid > cursor.last_uid)
        .collect();
    uids.sort_unstable();
    let has_more = uids.len() > max_fetch_batch;
    uids.truncate(max_fetch_batch);

    let mut messages = Vec::with_capacity(uids.len());
    let mut last_uid = cursor.last_uid;
    for uid in uids {
        let fetched = fetch_uid_in_selected(session, mailbox, uid, limits).await?;
        last_uid = fetched.uid;
        messages.push(fetched);
    }
    Ok(ImapFetchBatch {
        status,
        messages,
        next_cursor: ImapUidCursor::new(status.uid_validity, last_uid),
        has_more,
    })
}

pub(crate) async fn update_flags(
    session: &mut Session<MailStream>,
    mailbox: &str,
    uid: u32,
    flags: &[&str],
    add: bool,
) -> Result<(), MailError> {
    if flags.is_empty() {
        return Ok(());
    }
    select_mailbox(session, mailbox, false).await?;
    let op = if add {
        "+FLAGS.SILENT"
    } else {
        "-FLAGS.SILENT"
    };
    let query = format!("{op} ({})", flags.join(" "));
    let stream = session
        .uid_store(uid.to_string(), query)
        .await
        .map_err(|err| map_imap_error("uid_store", err))?;
    let _: Vec<_> = stream
        .try_collect()
        .await
        .map_err(|err| map_imap_error("uid_store", err))?;
    Ok(())
}

pub(crate) async fn move_uid(
    session: &mut Session<MailStream>,
    mailbox: &str,
    uid: u32,
    destination: &str,
) -> Result<(), MailError> {
    select_mailbox(session, mailbox, false).await?;
    let uid_set = uid.to_string();
    match session.uid_mv(&uid_set, destination).await {
        Ok(()) => Ok(()),
        Err(async_imap::error::Error::Bad(_)) => {
            session
                .uid_copy(&uid_set, destination)
                .await
                .map_err(|err| map_imap_error("uid_copy", err))?;
            mark_deleted_and_expunge(session, &uid_set).await
        }
        Err(err) => Err(map_imap_error("uid_mv", err)),
    }
}

pub(crate) async fn delete_uid(
    session: &mut Session<MailStream>,
    mailbox: &str,
    uid: u32,
) -> Result<(), MailError> {
    select_mailbox(session, mailbox, false).await?;
    mark_deleted_and_expunge(session, &uid.to_string()).await
}

async fn fetch_uid_in_selected(
    session: &mut Session<MailStream>,
    mailbox: &str,
    uid: u32,
    limits: &InboundMailLimits,
) -> Result<ImapFetchedMessage, MailError> {
    let uid_str = uid.to_string();
    let meta_stream = session
        .uid_fetch(&uid_str, "(UID FLAGS RFC822.SIZE)")
        .await
        .map_err(|err| map_imap_error("uid_fetch_meta", err))?;
    let metas: Vec<Fetch> = meta_stream
        .try_collect()
        .await
        .map_err(|err| map_imap_error("uid_fetch_meta", err))?;
    let meta = match metas
        .into_iter()
        .find(|item| item.uid.unwrap_or(uid) == uid)
    {
        Some(meta) => meta,
        None => {
            session
                .run_command_and_check_ok("NOOP")
                .await
                .map_err(|err| map_imap_error("uid_fetch_meta", err))?;
            return Err(MailError::InvalidRequest {
                reason: format!("imap message uid {uid} not found in mailbox {mailbox:?}"),
            });
        }
    };
    if let Some(size) = meta.size {
        if size as usize > limits.max_message_bytes {
            return Err(MailError::InvalidRequest {
                reason: format!(
                    "imap message uid {uid} size ({size} bytes) exceeds max_message_bytes ({} bytes)",
                    limits.max_message_bytes
                ),
            });
        }
    }

    let body_stream = session
        .uid_fetch(&uid_str, "(UID FLAGS RFC822.SIZE BODY.PEEK[])")
        .await
        .map_err(|err| map_imap_error("uid_fetch", err))?;
    let fetches: Vec<Fetch> = body_stream
        .try_collect()
        .await
        .map_err(|err| map_imap_error("uid_fetch", err))?;
    let fetch = match fetches
        .into_iter()
        .find(|item| item.uid.unwrap_or(uid) == uid)
    {
        Some(fetch) => fetch,
        None => {
            session
                .run_command_and_check_ok("NOOP")
                .await
                .map_err(|err| map_imap_error("uid_fetch", err))?;
            return Err(MailError::InvalidRequest {
                reason: format!("imap message uid {uid} body not returned in mailbox {mailbox:?}"),
            });
        }
    };
    let raw = fetch.body().ok_or_else(|| MailError::Interrupted {
        reason: format!("imap message uid {uid} response missing BODY[] payload"),
    })?;
    let mail = InboundMail::parse_with_limits(raw, limits)?;
    let flags = fetch.flags().map(format_flag).collect();
    Ok(ImapFetchedMessage {
        uid: fetch.uid.unwrap_or(uid),
        flags,
        size: fetch.size.map_or(raw.len(), |s| s as usize),
        mail,
    })
}

async fn mark_deleted_and_expunge(
    session: &mut Session<MailStream>,
    uid_set: &str,
) -> Result<(), MailError> {
    let store_stream = session
        .uid_store(uid_set, "+FLAGS.SILENT (\\Deleted)")
        .await
        .map_err(|err| map_imap_error("uid_store_deleted", err))?;
    let _: Vec<_> = store_stream
        .try_collect()
        .await
        .map_err(|err| map_imap_error("uid_store_deleted", err))?;
    let expunge_stream = session
        .expunge()
        .await
        .map_err(|err| map_imap_error("expunge", err))?;
    let _: Vec<_> = expunge_stream
        .try_collect()
        .await
        .map_err(|err| map_imap_error("expunge", err))?;
    Ok(())
}

fn mailbox_to_status(info: &Mailbox) -> MailboxStatus {
    MailboxStatus {
        uid_validity: info.uid_validity,
        uid_next: info.uid_next,
        exists: info.exists,
        recent: info.recent,
    }
}

fn format_flag(flag: Flag<'_>) -> String {
    match flag {
        Flag::Seen => "\\Seen".to_owned(),
        Flag::Answered => "\\Answered".to_owned(),
        Flag::Flagged => "\\Flagged".to_owned(),
        Flag::Deleted => "\\Deleted".to_owned(),
        Flag::Draft => "\\Draft".to_owned(),
        Flag::Recent => "\\Recent".to_owned(),
        Flag::MayCreate => "\\*".to_owned(),
        Flag::Custom(other) => other.into_owned(),
    }
}
