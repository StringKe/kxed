use super::cluster::Kind;
use crate::protocol::ws_client::WsClient;
use crate::support::{self, jwt::Signer};
use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

/// 与 `Middleware/kxed-client-limit` 的 `inFlightReq.amount` 一致。
const LIMIT: usize = 256;
/// 长于 Traefik entryPoint 的缺省 `idleTimeout`（180 秒），连接仍在线才说明升级后的 WebSocket 不受它约束。
const IDLE_HOLD: Duration = Duration::from_secs(200);
const IO_TIMEOUT: Duration = Duration::from_secs(5);
/// full-backend 的 `rate_limit` 是每来源 100 次每秒、突发 200，应用在超出时同样回 429；建连间隔 15 毫秒（约 66 次每秒）让桶不被抽干，第 257 个请求前再静置到桶回满，429 才只可能来自 Traefik 的在途数上限。
const CONNECT_GAP: Duration = Duration::from_millis(15);
const BUCKET_REFILL: Duration = Duration::from_secs(3);

struct Entry {
    host: String,
    port: u16,
    signer: Signer,
}

impl Entry {
    fn connect(&self, subject: usize) -> Result<WsClient> {
        let token = self.signer.user(&(10_000 + subject).to_string())?;
        WsClient::connect_with_bearer(
            &self.host,
            self.port,
            &self.host,
            "/ws",
            Some(&token),
            IO_TIMEOUT,
        )
        .with_context(|| format!("WebSocket #{subject} through Traefik"))
    }

    fn rejected_status(&self) -> Result<u16> {
        let token = self.signer.user("20000")?;
        WsClient::rejected_status(
            &self.host,
            self.port,
            &self.host,
            "/ws",
            Some(&token),
            IO_TIMEOUT,
        )
    }

    /// 第 257 个在途请求是普通 HTTP 时同样被拒：限流按请求计，不区分协议。
    fn http_status(&self, path: &str) -> Result<u16> {
        let mut stream = TcpStream::connect((self.host.as_str(), self.port))?;
        stream.set_read_timeout(Some(IO_TIMEOUT))?;
        stream.set_write_timeout(Some(IO_TIMEOUT))?;
        write!(
            stream,
            "GET {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
            self.host
        )?;
        let mut head = [0_u8; 32];
        let mut filled = 0;
        while filled < head.len() {
            let read = stream.read(&mut head[filled..])?;
            if read == 0 {
                break;
            }
            filled += read;
            if head[..filled].contains(&b'\n') {
                break;
            }
        }
        let line = String::from_utf8_lossy(&head[..filled]);
        line.split_whitespace()
            .nth(1)
            .and_then(|code| code.parse().ok())
            .with_context(|| format!("unreadable HTTP status line: {line:?}"))
    }
}

fn entry(kind: &Kind) -> Result<Entry> {
    let port = support::output(kind.kube().args([
        "-n",
        "traefik",
        "get",
        "service",
        "traefik",
        "-o",
        "jsonpath={.spec.ports[?(@.name==\"web\")].nodePort}",
    ]))?;
    let port = String::from_utf8(port.stdout)?
        .trim()
        .parse()
        .context("Service/traefik has no web NodePort")?;
    let secret = support::output(kind.kube().args([
        "-n",
        "kxed",
        "get",
        "secret",
        "kxed-resources",
        "-o",
        "jsonpath={.data.auth\\.toml}",
    ]))?;
    let auth = STANDARD.decode(String::from_utf8(secret.stdout)?.trim())?;
    Ok(Entry {
        host: kind.node_address()?,
        port,
        signer: Signer::from_auth_config(&String::from_utf8(auth)?)?,
    })
}

/// 在真实 Traefik 上实测 README 写的两项入口合同：同一来源在 `/ws` 上的在途请求超过 256 回 429，已升级的 WebSocket 空闲超过 controller 缺省 `idleTimeout` 仍在线。
pub fn check(kind: &Kind) -> Result<()> {
    let entry = entry(kind)?;
    let mut held = Vec::with_capacity(LIMIT);
    for subject in 0..LIMIT {
        std::thread::sleep(CONNECT_GAP);
        let mut client = entry.connect(subject)?;
        let bind = client.recv().context("WebSocket bind response")?;
        ensure!(
            bind.bytes() == b"bound to uid and joined lobby",
            "unexpected WebSocket bind response on connection #{subject}"
        );
        held.push(client);
    }
    println!("PASS: Traefik carried {LIMIT} concurrent WebSockets from one source");

    std::thread::sleep(BUCKET_REFILL);
    let status = entry.rejected_status()?;
    ensure!(
        status == 429,
        "WebSocket #{} answered HTTP {status}, expected 429",
        LIMIT + 1
    );
    println!(
        "PASS: Traefik answered 429 to in-flight WebSocket #{}",
        LIMIT + 1
    );

    let status = entry.http_status("/plugins")?;
    ensure!(
        status == 200,
        "GET /plugins answered {status} while /ws was saturated, expected 200"
    );
    println!("PASS: the limit counts per router, /plugins is unaffected while /ws is saturated");

    drop(held.pop());
    let deadline = Instant::now() + IO_TIMEOUT * 2;
    let replacement = loop {
        match entry.connect(LIMIT) {
            Ok(client) => break client,
            Err(error) if Instant::now() >= deadline => {
                return Err(error.context("no WebSocket slot freed after one connection closed"));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    };
    held.push(replacement);
    println!("PASS: Traefik accepts a new WebSocket once an in-flight one ends");

    let mut sentinel = held.swap_remove(0);
    drop(held);
    println!("k8s-runtime: holding one idle WebSocket for {IDLE_HOLD:?}");
    if sentinel.await_end(IDLE_HOLD).is_ok() {
        bail!("Traefik closed an idle WebSocket within {IDLE_HOLD:?}");
    }
    sentinel.send_text(&serde_json::to_string(&json!({"text": "idle-hold"}))?)?;
    let event: Value = serde_json::from_slice(
        sentinel
            .recv()
            .context("Event broadcast after the idle hold")?
            .bytes(),
    )?;
    ensure!(
        event["body"]["text"] == "idle-hold",
        "unexpected event after the idle hold: {event}"
    );
    println!(
        "PASS: Traefik kept an idle WebSocket open for {IDLE_HOLD:?} and it still carried an Event"
    );
    Ok(())
}
