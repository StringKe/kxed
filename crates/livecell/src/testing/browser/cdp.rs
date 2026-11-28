use super::WAIT;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

/// 一条 browser 级 CDP WebSocket，页面命令带 flatten 模式的 `sessionId` 走同一条连接。
/// 命令逐条发出并等到同 id 的回应，期间到达的事件只记主 frame 的开始与停止加载，其余页面状态靠 `Runtime.evaluate` 轮询。
pub(super) struct Cdp {
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    next: u64,
    frame: FrameLoading,
}

/// 主 frame 的加载进度。跳转被取消（204 或下载）时只有开始与停止加载，没有新文档，页面里观察不到。
#[derive(Default)]
pub(super) struct FrameLoading {
    id: Option<String>,
    pub(super) starts: u64,
    pub(super) loading: bool,
}

impl FrameLoading {
    fn observe(&mut self, message: &Value) {
        let frame = message.pointer("/params/frameId").and_then(Value::as_str);
        if frame.is_none() || frame != self.id.as_deref() {
            return;
        }
        match message.get("method").and_then(Value::as_str) {
            Some("Page.frameStartedLoading") => {
                self.starts += 1;
                self.loading = true;
            }
            Some("Page.frameStoppedLoading") => self.loading = false,
            _ => {}
        }
    }
}

impl Cdp {
    pub(super) async fn connect(endpoint: &str) -> Result<Self, String> {
        let (socket, _) = tokio_tungstenite::connect_async(endpoint)
            .await
            .map_err(|error| {
                format!("could not connect to Chrome DevTools at {endpoint}: {error}")
            })?;
        Ok(Self {
            socket,
            next: 0,
            frame: FrameLoading::default(),
        })
    }

    /// 顶层 target 的 id 就是它主 frame 的 id。
    pub(super) fn watch_frame(&mut self, id: &str) {
        self.frame.id = Some(id.to_owned());
    }

    pub(super) fn frame(&self) -> &FrameLoading {
        &self.frame
    }

    /// 发一条命令，返回 `result`；CDP 的 `error` 与期限内没有回应都是 `Err`。
    pub(super) async fn call(
        &mut self,
        session: Option<&str>,
        method: &str,
        params: Value,
    ) -> Result<Value, String> {
        self.next += 1;
        let id = self.next;
        let mut command = json!({"id": id, "method": method, "params": params});
        if let Some(session) = session {
            command["sessionId"] = Value::from(session);
        }
        let reply = tokio::time::timeout(WAIT, async {
            self.socket
                .send(Message::text(command.to_string()))
                .await
                .map_err(|error| format!("{method}: could not send to Chrome: {error}"))?;
            loop {
                let frame = self
                    .socket
                    .next()
                    .await
                    .ok_or_else(|| format!("{method}: Chrome closed the DevTools connection"))?
                    .map_err(|error| format!("{method}: DevTools connection failed: {error}"))?;
                let Message::Text(text) = frame else { continue };
                let message: Value = serde_json::from_str(text.as_str())
                    .map_err(|error| format!("{method}: Chrome sent invalid JSON: {error}"))?;
                if message.get("id").and_then(Value::as_u64) == Some(id) {
                    return Ok::<_, String>(message);
                }
                self.frame.observe(&message);
            }
        })
        .await
        .map_err(|_| format!("{method}: Chrome did not answer within {WAIT:?}"))??;
        if let Some(error) = reply.get("error") {
            return Err(format!("{method}: {error}"));
        }
        Ok(reply.get("result").cloned().unwrap_or(Value::Null))
    }

    /// 在页面里求值一段表达式并按值取回结果，表达式抛出的异常是 `Err`。
    pub(super) async fn evaluate(
        &mut self,
        session: &str,
        expression: &str,
    ) -> Result<Value, String> {
        let params = json!({"expression": expression, "returnByValue": true, "awaitPromise": true});
        let result = self.call(Some(session), "Runtime.evaluate", params).await?;
        if let Some(exception) = result.get("exceptionDetails") {
            let text = exception
                .pointer("/exception/description")
                .or_else(|| exception.get("text"))
                .cloned()
                .unwrap_or(Value::Null);
            return Err(format!("the page threw: {text}"));
        }
        Ok(result
            .pointer("/result/value")
            .cloned()
            .unwrap_or(Value::Null))
    }
}
