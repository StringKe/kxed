use crate::mock_cmds::{handle_list, handle_retr, handle_top, handle_uidl};
use crate::mock_tls::test_tls_acceptor;
use parking_lot::Mutex;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MockTlsMode {
    Plain,
    Implicit,
    StartTls,
}

#[derive(Clone)]
pub struct MockMessage {
    pub uid: String,
    pub raw: Vec<u8>,
}

#[derive(Clone)]
pub struct MockPop3Config {
    pub tls: MockTlsMode,
    pub expected_user: Option<String>,
    pub expected_pass: Option<String>,
    pub expected_xoauth2_b64: Option<String>,
    pub drop_once_on_cmd: Option<String>,
}

pub struct MockPop3Server {
    pub port: u16,
    transcript: Arc<Mutex<Vec<String>>>,
    mailbox: Arc<Mutex<Vec<MockMessage>>>,
    handle: tokio::task::JoinHandle<()>,
}

impl MockPop3Server {
    pub async fn spawn(config: MockPop3Config, messages: Vec<MockMessage>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let transcript = Arc::new(Mutex::new(Vec::new()));
        let mailbox = Arc::new(Mutex::new(messages));
        let drop_once = Arc::new(Mutex::new(config.drop_once_on_cmd.clone()));
        let t_clone = transcript.clone();
        let m_clone = mailbox.clone();
        let handle = tokio::spawn(async move {
            let acceptor = (config.tls != MockTlsMode::Plain).then(test_tls_acceptor);
            while let Ok((tcp, _)) = listener.accept().await {
                let cfg = config.clone();
                let t = t_clone.clone();
                let m = m_clone.clone();
                let d = drop_once.clone();
                let acc = acceptor.clone();
                tokio::spawn(async move {
                    handle_conn(tcp, cfg, acc, t, m, d).await;
                });
            }
        });
        Self {
            port,
            transcript,
            mailbox,
            handle,
        }
    }

    pub fn transcript(&self) -> Vec<String> {
        self.transcript.lock().clone()
    }

    pub fn remaining_uids(&self) -> Vec<String> {
        self.mailbox
            .lock()
            .iter()
            .map(|msg| msg.uid.clone())
            .collect()
    }
}

impl Drop for MockPop3Server {
    fn drop(&mut self) {
        self.handle.abort();
    }
}

async fn handle_conn(
    mut tcp: tokio::net::TcpStream,
    cfg: MockPop3Config,
    acceptor: Option<TlsAcceptor>,
    transcript: Arc<Mutex<Vec<String>>>,
    mailbox: Arc<Mutex<Vec<MockMessage>>>,
    drop_once: Arc<Mutex<Option<String>>>,
) {
    match cfg.tls {
        MockTlsMode::Implicit => {
            let Ok(tls) = acceptor.unwrap().accept(tcp).await else {
                return;
            };
            serve_session(tls, &cfg, &transcript, &mailbox, &drop_once, true).await;
        }
        MockTlsMode::Plain => {
            serve_session(tcp, &cfg, &transcript, &mailbox, &drop_once, true).await;
        }
        MockTlsMode::StartTls => {
            if tcp
                .write_all(b"+OK mock pop3 stls ready\r\n")
                .await
                .is_err()
            {
                return;
            }
            let mut reader = BufReader::new(tcp);
            let mut line = String::new();
            if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                return;
            }
            let trimmed = line.trim().to_owned();
            transcript.lock().push(trimmed.clone());
            if !trimmed.eq_ignore_ascii_case("STLS") {
                let _ = reader
                    .into_inner()
                    .write_all(b"-ERR STLS required\r\n")
                    .await;
                return;
            }
            let mut tcp = reader.into_inner();
            if tcp
                .write_all(b"+OK begin TLS negotiation\r\n")
                .await
                .is_err()
            {
                return;
            }
            let Ok(tls) = acceptor.unwrap().accept(tcp).await else {
                return;
            };
            serve_session(tls, &cfg, &transcript, &mailbox, &drop_once, false).await;
        }
    }
}

async fn serve_session<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    cfg: &MockPop3Config,
    transcript: &Arc<Mutex<Vec<String>>>,
    mailbox: &Arc<Mutex<Vec<MockMessage>>>,
    drop_once: &Arc<Mutex<Option<String>>>,
    send_greeting: bool,
) {
    let mut reader = BufReader::new(stream);
    if send_greeting
        && reader
            .get_mut()
            .write_all(b"+OK mock pop3 ready\r\n")
            .await
            .is_err()
    {
        return;
    }
    let mut authed = cfg.expected_user.is_none() && cfg.expected_xoauth2_b64.is_none();
    let mut pending_user: Option<String> = None;
    let mut snapshot: Vec<(MockMessage, bool)> =
        mailbox.lock().iter().cloned().map(|m| (m, false)).collect();
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
            break;
        }
        let cmd = line.trim().to_owned();
        if cmd.is_empty() {
            continue;
        }
        transcript.lock().push(cmd.clone());
        let verb = cmd
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_uppercase();
        if drop_once.lock().as_deref() == Some(verb.as_str()) {
            *drop_once.lock() = None;
            break;
        }
        let w = reader.get_mut();
        match verb.as_str() {
            "CAPA" => {
                let _ = w
                    .write_all(b"+OK Capability list follows\r\nTOP\r\nUIDL\r\nUSER\r\nSASL XOAUTH2\r\n.\r\n")
                    .await;
            }
            "USER" => {
                pending_user = cmd.split_once(' ').map(|(_, u)| u.to_owned());
                let _ = w.write_all(b"+OK user accepted\r\n").await;
            }
            "PASS" => {
                let pass = cmd.split_once(' ').map(|(_, p)| p);
                if pending_user.as_deref() == cfg.expected_user.as_deref()
                    && pass == cfg.expected_pass.as_deref()
                {
                    authed = true;
                    let _ = w.write_all(b"+OK maildrop locked\r\n").await;
                } else {
                    let _ = w.write_all(b"-ERR invalid credentials\r\n").await;
                }
            }
            "AUTH" => {
                let expected = cfg
                    .expected_xoauth2_b64
                    .as_deref()
                    .map(|b64| format!("AUTH XOAUTH2 {b64}"));
                if expected.as_deref() == Some(cmd.as_str()) {
                    authed = true;
                    let _ = w.write_all(b"+OK xoauth2 authenticated\r\n").await;
                } else {
                    let _ = w.write_all(b"-ERR xoauth2 rejected\r\n").await;
                }
            }
            "QUIT" => {
                if authed {
                    let mut guard = mailbox.lock();
                    *guard = snapshot
                        .iter()
                        .filter(|(_, del)| !del)
                        .map(|(m, _)| m.clone())
                        .collect();
                }
                let _ = w.write_all(b"+OK bye\r\n").await;
                break;
            }
            _ if !authed => {
                let _ = w.write_all(b"-ERR authentication required\r\n").await;
            }
            "NOOP" => {
                let _ = w.write_all(b"+OK\r\n").await;
            }
            "STAT" => {
                let active: Vec<_> = snapshot.iter().filter(|(_, d)| !d).collect();
                let total: usize = active.iter().map(|(m, _)| m.raw.len()).sum();
                let _ = w
                    .write_all(format!("+OK {} {}\r\n", active.len(), total).as_bytes())
                    .await;
            }
            "LIST" => handle_list(w, &cmd, &snapshot).await,
            "UIDL" => handle_uidl(w, &cmd, &snapshot).await,
            "TOP" => handle_top(w, &cmd, &snapshot).await,
            "RETR" => handle_retr(w, &cmd, &snapshot).await,
            "DELE" => {
                let idx = cmd
                    .split_whitespace()
                    .nth(1)
                    .and_then(|s| s.parse::<usize>().ok());
                if let Some((_, del)) = idx
                    .and_then(|n| n.checked_sub(1))
                    .and_then(|i| snapshot.get_mut(i))
                {
                    if !*del {
                        *del = true;
                        let _ = w.write_all(b"+OK marked deleted\r\n").await;
                        continue;
                    }
                }
                let _ = w.write_all(b"-ERR no such message\r\n").await;
            }
            "RSET" => {
                for (_, del) in &mut snapshot {
                    *del = false;
                }
                let _ = w.write_all(b"+OK reset\r\n").await;
            }
            _ => {
                let _ = w.write_all(b"-ERR unknown command\r\n").await;
            }
        }
    }
}
