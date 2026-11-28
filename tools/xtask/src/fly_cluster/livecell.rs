//! Livecell 线协议的最小客户端：从首屏 HTML 取 page 凭据，拼 event、remount 与 connect 消息，解析 `ServerMessage`，并把 WebSocket 分块帧重组成完整消息。

use super::browser::{attribute, Browser};
use crate::protocol::ws_client::WsClient;
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;

const WS_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Debug)]
pub struct Page {
    pub path: String,
    pub token: String,
    pub connection: String,
    pub csrf: String,
    pub guard: Option<String>,
    pub revision: u64,
}

impl Page {
    pub fn tag(&self) -> &str {
        &self.token[..16.min(self.token.len())]
    }

    fn base(&self, kind: &str, event_id: &str, target: &str) -> Value {
        let mut message = json!({
            "version": 1, "connection": self.connection, "page": self.token, "csrf": self.csrf,
            "revision": self.revision, "event_id": event_id, "kind": kind, "target": target,
        });
        if let Some(guard) = &self.guard {
            message["guard"] = json!(guard);
        }
        message
    }

    /// 字段更新与一次调用放进同一条消息，与浏览器提交表单时的批量形态一致。
    pub fn event(&self, event_id: &str, fields: &[(&str, &str)], call: Option<&str>) -> String {
        let target = call.unwrap_or("field");
        let mut message = self.base("event", event_id, target);
        message["payload"] = json!({});
        message["updates"] = updates(fields);
        message["calls"] = match call {
            Some(method) => json!([{"method": method, "params": [], "metadata": {}}]),
            None => json!([]),
        };
        message.to_string()
    }

    pub fn remount(&self, event_id: &str, fields: &[(&str, &str)]) -> String {
        let mut message = self.base("remount", event_id, &self.path);
        message["updates"] = updates(fields);
        message.to_string()
    }

    pub fn connect(&self) -> String {
        self.base("connect", "connect", "connect").to_string()
    }

    /// remount 与导航回执带来新的 page 凭据；缺少 connection 或 csrf 时沿用当前值。
    pub fn successor(&self, message: &Value) -> Result<Page> {
        let text = |name: &str| message[name].as_str().map(str::to_owned);
        Ok(Page {
            path: self.path.clone(),
            token: text("page").context("reply omitted the page token")?,
            connection: text("connection").unwrap_or_else(|| self.connection.clone()),
            csrf: text("csrf").unwrap_or_else(|| self.csrf.clone()),
            guard: self.guard.clone(),
            revision: message["revision"].as_u64().unwrap_or_default(),
        })
    }
}

fn updates(fields: &[(&str, &str)]) -> Value {
    fields
        .iter()
        .map(|(name, value)| json!({"path": format!("field:{name}"), "value": value}))
        .collect()
}

pub fn mount(browser: &mut Browser, path: &str) -> Result<(Page, String)> {
    let (status, html) = browser.get_text(path)?;
    ensure!(
        status == 200,
        "GET {path} on {} returned {status}: {html}",
        browser.port
    );
    let page = parse_page(path, &html)?;
    Ok((page, html))
}

pub fn parse_page(path: &str, html: &str) -> Result<Page> {
    let read = |name: &str| attribute(html, name).with_context(|| format!("{path} omitted {name}"));
    Ok(Page {
        path: path.to_owned(),
        token: read("data-livecell-page")?,
        connection: read("data-livecell-connection")?,
        csrf: read("data-livecell-csrf")?,
        guard: attribute(html, "data-livecell-guard"),
        revision: 0,
    })
}

/// 要求回显 `event_id`；命令级 `error` 交给调用方判断。
pub fn reply(body: &[u8], event_id: &str) -> Result<Value> {
    let text = std::str::from_utf8(body).context("Livecell reply was not UTF-8")?;
    let message: Value = serde_json::from_str(text)
        .with_context(|| format!("Livecell reply was not JSON: {text}"))?;
    ensure!(
        message["event_id"].as_str() == Some(event_id),
        "reply did not echo event_id {event_id}: {text}"
    );
    Ok(message)
}

pub fn failed(message: &Value) -> bool {
    message.get("error").is_some_and(|error| !error.is_null())
}

pub fn has_remount(message: &Value) -> bool {
    message["effects"]
        .as_array()
        .is_some_and(|effects| effects.iter().any(|effect| effect["kind"] == "remount"))
}

/// remount 信号的 `reason`：owner 已离线为 `gone`，owner 可达但停止服务为 `unavailable`。
pub fn remount_reason(message: &Value) -> Option<&str> {
    message["effects"]
        .as_array()?
        .iter()
        .find(|effect| effect["kind"] == "remount")
        .and_then(|effect| effect["reason"].as_str())
}

/// 连到任意节点的 WebSocket；非 owner 节点在 mesh 上把帧代理给 owner。
pub struct Socket {
    inner: WsClient,
    chunks: BTreeMap<String, Vec<Option<Vec<u8>>>>,
}

impl Socket {
    pub fn open(browser: &Browser, page: &Page) -> Result<(Self, Value)> {
        let cookie = browser.cookie_header();
        let inner = WsClient::connect_with_cookie(browser.port, "/_livecell", &cookie, WS_TIMEOUT)?;
        let mut socket = Self {
            inner,
            chunks: BTreeMap::new(),
        };
        let ack = socket.send(&page.connect(), "connect")?;
        ensure!(!failed(&ack), "WebSocket connect was rejected: {ack}");
        Ok((socket, ack))
    }

    /// 发一条消息并等到回显同一 `event_id` 的回执；中途的推送帧跳过。
    pub fn send(&mut self, message: &str, event_id: &str) -> Result<Value> {
        self.inner.send_text(message)?;
        loop {
            let frame = self.frame()?;
            if frame["event_id"].as_str() == Some(event_id) {
                return Ok(frame);
            }
        }
    }

    /// 等一条不回应任何命令的推送帧，内容含 `needle`；中途的其他帧跳过，每次读受 WebSocket 读超时约束。
    pub fn await_push(&mut self, needle: &str) -> Result<Value> {
        self.await_push_without(needle, None)
    }

    pub fn await_push_without(&mut self, needle: &str, forbidden: Option<&str>) -> Result<Value> {
        for _ in 0..16 {
            let frame = self.frame()?;
            let text = frame.to_string();
            ensure!(
                forbidden.is_none_or(|marker| !text.contains(marker)),
                "unexpected notification before {needle}: {frame}"
            );
            if frame["event_id"].is_null() && text.contains(needle) {
                return Ok(frame);
            }
        }
        bail!("16 WebSocket frames arrived without a push carrying {needle}")
    }

    /// 服务端结束连接为止：Close 帧、对端关闭或 reset 都算，读超时说明连接仍开着。
    pub fn await_end(&mut self) -> Result<()> {
        self.inner.await_end(WS_TIMEOUT)
    }

    fn frame(&mut self) -> Result<Value> {
        loop {
            let text = self.inner.recv()?.into_text()?;
            let frame: Value = serde_json::from_str(&text)
                .with_context(|| format!("WebSocket frame was not JSON: {text}"))?;
            if frame["$kxed"] != "chunk" {
                return Ok(frame);
            }
            if let Some(whole) = self.assemble(&frame)? {
                return serde_json::from_slice(&whole).context("chunked message was not JSON");
            }
        }
    }

    fn assemble(&mut self, frame: &Value) -> Result<Option<Vec<u8>>> {
        let id = frame["id"].as_str().context("chunk omitted id")?.to_owned();
        let index = frame["index"].as_u64().context("chunk omitted index")? as usize;
        let total = frame["total"].as_u64().context("chunk omitted total")? as usize;
        ensure!(
            index < total && total <= 1024,
            "chunk {index}/{total} is out of range"
        );
        let data = STANDARD.decode(frame["data"].as_str().context("chunk omitted data")?)?;
        let parts = self
            .chunks
            .entry(id.clone())
            .or_insert_with(|| vec![None; total]);
        if parts.len() != total {
            bail!("chunk {id} changed its total");
        }
        parts[index] = Some(data);
        if parts.iter().any(Option::is_none) {
            return Ok(None);
        }
        let parts = self.chunks.remove(&id).unwrap_or_default();
        Ok(Some(parts.into_iter().flatten().flatten().collect()))
    }
}
