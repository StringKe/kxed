mod commands;
mod idle;

use crate::tls_fixture::server_tls_acceptor;
use commands::{
    check_login, handle_expunge, handle_list, handle_select, handle_uid_fetch, handle_uid_move,
    handle_uid_search, handle_uid_store, should_drop, unquote,
};
pub use idle::IdlePushPoint;
use idle::{IdleSignals, handle_idle};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MockTlsMode {
    Implicit,
    StartTls,
    Plain,
}

#[derive(Clone, Debug)]
pub(super) struct MockMsg {
    pub(super) uid: u32,
    pub(super) flags: BTreeSet<String>,
    pub(super) raw: Vec<u8>,
}

#[derive(Clone, Debug)]
pub(super) struct MockMailbox {
    pub(super) uid_validity: u32,
    pub(super) next_uid: u32,
    pub(super) messages: BTreeMap<u32, MockMsg>,
}

impl MockMailbox {
    fn new(uid_validity: u32) -> Self {
        Self {
            uid_validity,
            next_uid: 1,
            messages: BTreeMap::new(),
        }
    }

    fn push(&mut self, raw: Vec<u8>, flags: &[&str]) -> u32 {
        let uid = self.next_uid;
        self.next_uid += 1;
        let flags = flags.iter().map(ToString::to_string).collect();
        self.messages.insert(uid, MockMsg { uid, flags, raw });
        uid
    }
}

pub(super) struct MockState {
    pub(super) mailboxes: BTreeMap<String, MockMailbox>,
    pub(super) expected_user: String,
    pub(super) expected_pass: String,
    pub(super) expected_xoauth2_b64: String,
    pub(super) drop_on_command: Option<String>,
    pub(super) scripted_push: Option<(IdlePushPoint, Vec<u8>)>,
    greeting_delay: Duration,
}

pub struct MockImapServer {
    pub port: u16,
    state: Arc<Mutex<MockState>>,
    idle_signals: Arc<IdleSignals>,
    body_fetch_count: Arc<AtomicUsize>,
    _task: tokio::task::JoinHandle<()>,
}

impl MockImapServer {
    pub async fn start(mode: MockTlsMode) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut mailboxes = BTreeMap::new();
        mailboxes.insert("INBOX".to_owned(), MockMailbox::new(10));
        mailboxes.insert("Archive".to_owned(), MockMailbox::new(20));

        // user=ada@example.com\x01auth=Bearer tok_valid\x01\x01 -> base64
        let state = Arc::new(Mutex::new(MockState {
            mailboxes,
            expected_user: "ada@example.com".to_owned(),
            expected_pass: "s3cr3t".to_owned(),
            expected_xoauth2_b64: "dXNlcj1hZGFAZXhhbXBsZS5jb20BYXV0aD1CZWFyZXIgdG9rX3ZhbGlkAQE="
                .to_owned(),
            drop_on_command: None,
            scripted_push: None,
            greeting_delay: Duration::ZERO,
        }));
        let idle_signals = Arc::new(IdleSignals::default());
        let body_fetch_count = Arc::new(AtomicUsize::new(0));
        let acceptor = server_tls_acceptor();

        let state_bg = Arc::clone(&state);
        let signals_bg = Arc::clone(&idle_signals);
        let fetches_bg = Arc::clone(&body_fetch_count);
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let st = Arc::clone(&state_bg);
                let signals = Arc::clone(&signals_bg);
                let fetches = Arc::clone(&fetches_bg);
                let acc = acceptor.clone();
                tokio::spawn(async move {
                    let _ = handle_conn(stream, mode, acc, st, signals, fetches).await;
                });
            }
        });

        Self {
            port,
            state,
            idle_signals,
            body_fetch_count,
            _task: task,
        }
    }

    pub fn inject_message(&self, mailbox: &str, raw: Vec<u8>, flags: &[&str]) -> u32 {
        let mut st = self.state.lock().unwrap();
        let folder = st
            .mailboxes
            .entry(mailbox.to_owned())
            .or_insert_with(|| MockMailbox::new(1));
        let uid = folder.push(raw, flags);
        drop(st);
        self.idle_signals.mailbox_changed.notify_waiters();
        uid
    }

    /// 等到有一条连接进入 `IDLE` 并开始监听邮箱变化。
    pub async fn wait_until_idling(&self) {
        self.idle_signals.listening.notified().await;
    }

    pub fn push_during_next_idle(&self, at: IdlePushPoint, raw: Vec<u8>) {
        self.state.lock().unwrap().scripted_push = Some((at, raw));
    }

    pub fn delay_greeting(&self, delay: Duration) {
        self.state.lock().unwrap().greeting_delay = delay;
    }

    pub fn bump_uid_validity(&self, mailbox: &str, new_val: u32) {
        let mut st = self.state.lock().unwrap();
        if let Some(folder) = st.mailboxes.get_mut(mailbox) {
            folder.uid_validity = new_val;
        }
    }

    pub fn set_drop_on_command(&self, prefix: Option<&str>) {
        self.state.lock().unwrap().drop_on_command = prefix.map(|s| s.to_ascii_uppercase());
    }

    pub fn body_fetch_count(&self) -> usize {
        self.body_fetch_count.load(Ordering::SeqCst)
    }

    pub fn mailbox_uids(&self, mailbox: &str) -> Vec<u32> {
        self.state
            .lock()
            .unwrap()
            .mailboxes
            .get(mailbox)
            .map(|f| f.messages.keys().copied().collect())
            .unwrap_or_default()
    }
}

async fn handle_conn(
    tcp: tokio::net::TcpStream,
    mode: MockTlsMode,
    acceptor: TlsAcceptor,
    state: Arc<Mutex<MockState>>,
    idle_signals: Arc<IdleSignals>,
    body_fetches: Arc<AtomicUsize>,
) -> std::io::Result<()> {
    match mode {
        MockTlsMode::Implicit => {
            let tls = acceptor.accept(tcp).await?;
            serve_session(tls, false, state, idle_signals, body_fetches).await
        }
        MockTlsMode::Plain => serve_session(tcp, false, state, idle_signals, body_fetches).await,
        MockTlsMode::StartTls => {
            let mut reader = BufReader::new(tcp);
            reader
                .get_mut()
                .write_all(b"* OK [CAPABILITY IMAP4rev1 STARTTLS AUTH=XOAUTH2 IDLE MOVE] ready\r\n")
                .await?;
            let mut line = String::new();
            if reader.read_line(&mut line).await? == 0 {
                return Ok(());
            }
            let mut parts = line.trim().splitn(2, ' ');
            let tag = parts.next().unwrap_or("*");
            let cmd = parts.next().unwrap_or("").to_ascii_uppercase();
            if cmd == "STARTTLS" {
                reader
                    .get_mut()
                    .write_all(format!("{tag} OK Begin TLS negotiation\r\n").as_bytes())
                    .await?;
                reader.get_mut().flush().await?;
                let tls = acceptor.accept(reader.into_inner()).await?;
                serve_session(tls, true, state, idle_signals, body_fetches).await
            } else {
                reader
                    .get_mut()
                    .write_all(format!("{tag} BAD STARTTLS required\r\n").as_bytes())
                    .await
            }
        }
    }
}

async fn serve_session<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    skip_greeting: bool,
    state: Arc<Mutex<MockState>>,
    idle_signals: Arc<IdleSignals>,
    body_fetches: Arc<AtomicUsize>,
) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream);
    if !skip_greeting {
        let delay = state.lock().unwrap().greeting_delay;
        tokio::time::sleep(delay).await;
        reader
            .get_mut()
            .write_all(b"* OK [CAPABILITY IMAP4rev1 AUTH=XOAUTH2 IDLE MOVE] Mock IMAP ready\r\n")
            .await?;
    }
    let mut selected: Option<String> = None;
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).await? == 0 {
            break;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        let Some((tag, rest)) = trimmed.split_once(' ') else {
            continue;
        };
        let upper = rest.to_ascii_uppercase();
        if should_drop(&state, &upper) {
            break;
        }
        if upper.starts_with("LOGIN ") {
            let resp = if check_login(&state, rest) {
                format!("{tag} OK LOGIN completed\r\n")
            } else {
                format!("{tag} NO [AUTHENTICATIONFAILED] invalid credentials\r\n")
            };
            reader.get_mut().write_all(resp.as_bytes()).await?;
        } else if upper == "AUTHENTICATE XOAUTH2" {
            reader.get_mut().write_all(b"+ \r\n").await?;
            let mut auth_line = String::new();
            if reader.read_line(&mut auth_line).await? == 0 {
                break;
            }
            let b64 = auth_line.trim_end_matches(['\r', '\n']);
            let resp = if state.lock().unwrap().expected_xoauth2_b64 == b64 {
                format!("{tag} OK AUTHENTICATE completed\r\n")
            } else {
                format!("{tag} NO [AUTHENTICATIONFAILED] invalid oauth2 token\r\n")
            };
            reader.get_mut().write_all(resp.as_bytes()).await?;
        } else if upper.starts_with("LIST ") {
            let resp = handle_list(&state, tag);
            reader.get_mut().write_all(resp.as_bytes()).await?;
        } else if upper.starts_with("SELECT ") || upper.starts_with("EXAMINE ") {
            let name = unquote(rest.split_once(' ').map_or("", |(_, r)| r));
            let resp = handle_select(&state, tag, &name, &mut selected);
            reader.get_mut().write_all(resp.as_bytes()).await?;
        } else if upper.starts_with("UID SEARCH ") {
            let resp = handle_uid_search(&state, tag, selected.as_deref(), &rest[11..]);
            reader.get_mut().write_all(resp.as_bytes()).await?;
        } else if upper.starts_with("UID FETCH ") {
            let resp =
                handle_uid_fetch(&state, tag, selected.as_deref(), &rest[10..], &body_fetches);
            reader.get_mut().write_all(&resp).await?;
        } else if upper.starts_with("UID STORE ") {
            let resp = handle_uid_store(&state, tag, selected.as_deref(), &rest[10..]);
            reader.get_mut().write_all(resp.as_bytes()).await?;
        } else if upper.starts_with("UID MOVE ") {
            let resp = handle_uid_move(&state, tag, selected.as_deref(), &rest[9..]);
            reader.get_mut().write_all(resp.as_bytes()).await?;
        } else if upper == "EXPUNGE" {
            let resp = handle_expunge(&state, tag, selected.as_deref());
            reader.get_mut().write_all(resp.as_bytes()).await?;
        } else if upper == "IDLE" {
            handle_idle(&mut reader, tag, &state, selected.as_deref(), &idle_signals).await?;
        } else if upper == "NOOP" {
            reader
                .get_mut()
                .write_all(format!("{tag} OK NOOP completed\r\n").as_bytes())
                .await?;
        } else if upper == "LOGOUT" {
            reader
                .get_mut()
                .write_all(format!("* BYE logout\r\n{tag} OK LOGOUT completed\r\n").as_bytes())
                .await?;
            break;
        } else {
            reader
                .get_mut()
                .write_all(format!("{tag} BAD unsupported command\r\n").as_bytes())
                .await?;
        }
    }
    Ok(())
}
