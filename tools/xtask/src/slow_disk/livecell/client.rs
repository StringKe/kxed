use crate::fly_cluster::browser::Browser;
use crate::fly_cluster::livecell::{self, Page};
use crate::protocol::http::{self, Response};
use anyhow::{Context, Result, ensure};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

pub const BODY_IDLE: Duration = Duration::from_secs(1);
pub const BODY_TOTAL: Duration = Duration::from_secs(4);
pub const HANDLER: Duration = Duration::from_secs(2);
const SOCKET_LIMIT: Duration = Duration::from_secs(6);
const MAX_RESPONSE: u64 = 2 * 1024 * 1024;
pub const PAYLOAD: &[u8] = b"livecell-frozen-disk-payload";

pub struct Request {
    stream: TcpStream,
    started: Instant,
}

impl Request {
    pub fn start(browser: &Browser, page: &Page, name: &str, partial: bool) -> Result<Self> {
        let mut stream = TcpStream::connect(("127.0.0.1", browser.port))?;
        stream.set_read_timeout(Some(SOCKET_LIMIT))?;
        stream.set_write_timeout(Some(SOCKET_LIMIT))?;
        write!(
            stream,
            "POST /_livecell/upload HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: http://127.0.0.1\r\nConnection: close\r\nCookie: {}\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nx-kxed-page: {}\r\nx-kxed-connection: {}\r\nx-kxed-csrf: {}\r\nx-kxed-revision: {}\r\nx-kxed-upload-field: field%3Aavatar\r\nx-kxed-upload-name: {name}\r\nx-kxed-upload-type: application%2Foctet-stream\r\n",
            browser.cookie_header(),
            PAYLOAD.len(),
            page.token,
            page.connection,
            page.csrf,
            page.revision
        )?;
        if let Some(guard) = &page.guard {
            write!(stream, "x-kxed-guard: {guard}\r\n")?;
        }
        stream.write_all(b"\r\n")?;
        let started = Instant::now();
        stream.write_all(if partial { &PAYLOAD[..1] } else { PAYLOAD })?;
        stream.flush()?;
        Ok(Self { stream, started })
    }

    pub fn page_event(browser: &Browser, page: &Page, id: &str, method: &str) -> Result<Self> {
        let body = page.event(id, &[("note", "slow-page-note")], Some(method));
        let mut stream = TcpStream::connect(("127.0.0.1", browser.port))?;
        stream.set_read_timeout(Some(SOCKET_LIMIT))?;
        stream.set_write_timeout(Some(SOCKET_LIMIT))?;
        write!(
            stream,
            "POST /_livecell HTTP/1.1\r\nHost: 127.0.0.1\r\nOrigin: http://127.0.0.1\r\nConnection: close\r\nCookie: {}\r\nContent-Length: {}\r\nContent-Type: application/json\r\n\r\n",
            browser.cookie_header(),
            body.len()
        )?;
        let started = Instant::now();
        stream.write_all(body.as_bytes())?;
        stream.flush()?;
        Ok(Self { stream, started })
    }

    pub fn finish(self, status: u16, bound: Duration) -> Result<Duration> {
        let mut raw = Vec::new();
        self.stream.take(MAX_RESPONSE + 1).read_to_end(&mut raw)?;
        let elapsed = self.started.elapsed();
        ensure!(
            raw.len() as u64 <= MAX_RESPONSE,
            "upload response exceeded limit"
        );
        let response = http::parse(&raw)?;
        ensure!(
            response.status == status,
            "upload expected {status}, got {}: {}",
            response.status,
            String::from_utf8_lossy(&response.body)
        );
        ensure!(elapsed < bound, "upload took {elapsed:?}, bound {bound:?}");
        if status == 200 {
            let file: serde_json::Value = serde_json::from_slice(&response.body)?;
            ensure!(
                file["size"].as_u64() == Some(PAYLOAD.len() as u64),
                "uploaded size mismatch: {file}"
            );
        }
        Ok(elapsed)
    }
}

pub fn event(browser: &mut Browser, page: &mut Page, id: &str) -> Result<Duration> {
    let started = Instant::now();
    let marker = format!("frozen-{id}");
    let response = browser.livecell(&page.event(id, &[("note", &marker)], Some("save")))?;
    ensure!(
        response.status == 200,
        "page event returned {}",
        response.status
    );
    let reply = livecell::reply(&response.body, id)?;
    ensure!(
        !livecell::failed(&reply) && !livecell::has_remount(&reply),
        "page event failed: {reply}"
    );
    ensure!(
        reply.to_string().contains(&marker),
        "page event did not render {marker}: {reply}"
    );
    page.revision = reply["revision"]
        .as_u64()
        .context("event omitted revision")?;
    let elapsed = started.elapsed();
    ensure!(elapsed < HANDLER, "other page event took {elapsed:?}");
    Ok(elapsed)
}

pub fn health(port: u16) -> Result<()> {
    let Response { status, .. } =
        http::request_to("127.0.0.1", port, "127.0.0.1", "GET", "/healthz", None)?;
    ensure!(status == 200, "healthz returned {status}");
    Ok(())
}
