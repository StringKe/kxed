use super::{MockMsg, MockState};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::Notify;

pub(super) fn should_drop(state: &Arc<Mutex<MockState>>, upper: &str) -> bool {
    state
        .lock()
        .unwrap()
        .drop_on_command
        .as_deref()
        .is_some_and(|prefix| upper.starts_with(prefix))
}

pub(super) fn check_login(state: &Arc<Mutex<MockState>>, rest: &str) -> bool {
    let args = rest[6..].trim();
    let tokens: Vec<String> = split_imap_args(args);
    if tokens.len() < 2 {
        return false;
    }
    let st = state.lock().unwrap();
    tokens[0] == st.expected_user && tokens[1] == st.expected_pass
}

pub(super) fn handle_list(state: &Arc<Mutex<MockState>>, tag: &str) -> String {
    let st = state.lock().unwrap();
    let mut out = String::new();
    for name in st.mailboxes.keys() {
        out.push_str(&format!("* LIST (\\HasNoChildren) \"/\" \"{name}\"\r\n"));
    }
    out.push_str(&format!("{tag} OK LIST completed\r\n"));
    out
}

pub(super) fn handle_select(
    state: &Arc<Mutex<MockState>>,
    tag: &str,
    name: &str,
    selected: &mut Option<String>,
) -> String {
    let st = state.lock().unwrap();
    let Some(folder) = st.mailboxes.get(name) else {
        return format!("{tag} NO mailbox not found\r\n");
    };
    *selected = Some(name.to_owned());
    let exists = folder.messages.len();
    format!(
        "* {exists} EXISTS\r\n* 0 RECENT\r\n* OK [UIDVALIDITY {}] UIDs valid\r\n* OK [UIDNEXT {}] next uid\r\n{tag} OK [READ-WRITE] SELECT completed\r\n",
        folder.uid_validity, folder.next_uid
    )
}

pub(super) fn handle_uid_search(
    state: &Arc<Mutex<MockState>>,
    tag: &str,
    selected: Option<&str>,
    query: &str,
) -> String {
    let st = state.lock().unwrap();
    let Some(folder) = selected.and_then(|name| st.mailboxes.get(name)) else {
        return format!("{tag} NO no mailbox selected\r\n");
    };
    let upper = query.trim().to_ascii_uppercase();
    let uids: Vec<String> = folder
        .messages
        .values()
        .filter(|msg| {
            if let Some(range) = upper.strip_prefix("UID ") {
                let start: u32 = range
                    .split(':')
                    .next()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(1);
                msg.uid >= start
            } else if upper == "UNSEEN" {
                !msg.flags.contains("\\Seen")
            } else if upper == "SEEN" {
                msg.flags.contains("\\Seen")
            } else {
                true
            }
        })
        .map(|msg| msg.uid.to_string())
        .collect();
    if uids.is_empty() {
        format!("* SEARCH\r\n{tag} OK SEARCH completed\r\n")
    } else {
        format!(
            "* SEARCH {}\r\n{tag} OK SEARCH completed\r\n",
            uids.join(" ")
        )
    }
}

pub(super) fn handle_uid_fetch(
    state: &Arc<Mutex<MockState>>,
    tag: &str,
    selected: Option<&str>,
    args: &str,
    body_fetches: &Arc<AtomicUsize>,
) -> Vec<u8> {
    let Some((uid_str, items)) = args.split_once(' ') else {
        return format!("{tag} BAD invalid fetch\r\n").into_bytes();
    };
    let Ok(uid) = uid_str.trim().parse::<u32>() else {
        return format!("{tag} BAD invalid uid\r\n").into_bytes();
    };
    let st = state.lock().unwrap();
    let Some(folder) = selected.and_then(|name| st.mailboxes.get(name)) else {
        return format!("{tag} NO no mailbox selected\r\n").into_bytes();
    };
    let Some(msg) = folder.messages.get(&uid) else {
        return format!("{tag} OK FETCH completed\r\n").into_bytes();
    };
    let seq = folder.messages.keys().position(|k| *k == uid).unwrap_or(0) + 1;
    let flags = msg.flags.iter().cloned().collect::<Vec<_>>().join(" ");
    let wants_body = items.to_ascii_uppercase().contains("BODY");
    let mut out = Vec::new();
    if wants_body {
        body_fetches.fetch_add(1, Ordering::SeqCst);
        let head = format!(
            "* {seq} FETCH (UID {uid} FLAGS ({flags}) RFC822.SIZE {} BODY[] {{{}}}\r\n",
            msg.raw.len(),
            msg.raw.len()
        );
        out.extend_from_slice(head.as_bytes());
        out.extend_from_slice(&msg.raw);
        out.extend_from_slice(format!(")\r\n{tag} OK FETCH completed\r\n").as_bytes());
    } else {
        let line = format!(
            "* {seq} FETCH (UID {uid} FLAGS ({flags}) RFC822.SIZE {})\r\n{tag} OK FETCH completed\r\n",
            msg.raw.len()
        );
        out.extend_from_slice(line.as_bytes());
    }
    out
}

pub(super) fn handle_uid_store(
    state: &Arc<Mutex<MockState>>,
    tag: &str,
    selected: Option<&str>,
    args: &str,
) -> String {
    let parts: Vec<&str> = args.splitn(3, ' ').collect();
    if parts.len() < 3 {
        return format!("{tag} BAD invalid store\r\n");
    }
    let Ok(uid) = parts[0].parse::<u32>() else {
        return format!("{tag} BAD invalid uid\r\n");
    };
    let add = parts[1].starts_with('+');
    let flag_list = parts[2]
        .trim()
        .trim_start_matches('(')
        .trim_end_matches(')');
    let mut st = state.lock().unwrap();
    let Some(folder) = selected.and_then(|name| st.mailboxes.get_mut(name)) else {
        return format!("{tag} NO no mailbox selected\r\n");
    };
    let Some(msg) = folder.messages.get_mut(&uid) else {
        return format!("{tag} NO uid not found\r\n");
    };
    for flag in flag_list.split_whitespace() {
        if add {
            msg.flags.insert(flag.to_owned());
        } else {
            msg.flags.remove(flag);
        }
    }
    format!("{tag} OK STORE completed\r\n")
}

pub(super) fn handle_uid_move(
    state: &Arc<Mutex<MockState>>,
    tag: &str,
    selected: Option<&str>,
    args: &str,
) -> String {
    let Some((uid_str, dest_raw)) = args.split_once(' ') else {
        return format!("{tag} BAD invalid move\r\n");
    };
    let Ok(uid) = uid_str.parse::<u32>() else {
        return format!("{tag} BAD invalid uid\r\n");
    };
    let dest = unquote(dest_raw);
    let mut st = state.lock().unwrap();
    if !st.mailboxes.contains_key(&dest) {
        return format!("{tag} NO destination not found\r\n");
    }
    let Some(msg) = selected
        .and_then(|name| st.mailboxes.get_mut(name))
        .and_then(|folder| folder.messages.remove(&uid))
    else {
        return format!("{tag} NO message not found\r\n");
    };
    let target = st.mailboxes.get_mut(&dest).unwrap();
    let new_uid = target.next_uid;
    target.next_uid += 1;
    target.messages.insert(
        new_uid,
        MockMsg {
            uid: new_uid,
            flags: msg.flags,
            raw: msg.raw,
        },
    );
    format!("{tag} OK MOVE completed\r\n")
}

pub(super) fn handle_expunge(
    state: &Arc<Mutex<MockState>>,
    tag: &str,
    selected: Option<&str>,
) -> String {
    let mut st = state.lock().unwrap();
    if let Some(folder) = selected.and_then(|name| st.mailboxes.get_mut(name)) {
        folder
            .messages
            .retain(|_, msg| !msg.flags.contains("\\Deleted"));
    }
    format!("{tag} OK EXPUNGE completed\r\n")
}

pub(super) async fn handle_idle<S: AsyncRead + AsyncWrite + Unpin>(
    reader: &mut BufReader<S>,
    tag: &str,
    state: &Arc<Mutex<MockState>>,
    selected: Option<&str>,
    idle_notify: &Arc<Notify>,
) -> std::io::Result<()> {
    reader.get_mut().write_all(b"+ idling\r\n").await?;
    reader.get_mut().flush().await?;
    let mut done_line = String::new();
    loop {
        tokio::select! {
            _ = idle_notify.notified() => {
                let exists = {
                    let st = state.lock().unwrap();
                    selected
                        .and_then(|name| st.mailboxes.get(name))
                        .map_or(1, |f| f.messages.len())
                };
                reader
                    .get_mut()
                    .write_all(format!("* {exists} EXISTS\r\n").as_bytes())
                    .await?;
                reader.get_mut().flush().await?;
            }
            read = reader.read_line(&mut done_line) => {
                if read? == 0 || done_line.trim().eq_ignore_ascii_case("DONE") {
                    reader
                        .get_mut()
                        .write_all(format!("{tag} OK IDLE terminated\r\n").as_bytes())
                        .await?;
                    reader.get_mut().flush().await?;
                    break;
                }
                done_line.clear();
            }
        }
    }
    Ok(())
}

pub(super) fn unquote(raw: &str) -> String {
    raw.trim().trim_matches('"').to_owned()
}

fn split_imap_args(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in raw.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            ' ' if !in_quotes => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}
