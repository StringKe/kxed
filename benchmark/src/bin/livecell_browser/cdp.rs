use crate::server::text;
use futures_util::{SinkExt, StreamExt};
use kxed::serde_json::{self, json, Value};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tempfile::TempDir;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::TcpStream;
use tokio::process::{Child, Command};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

pub(crate) const CHROME_ENV: &str = "KXED_BROWSER_CHROME";
const LAUNCH_LIMIT: Duration = Duration::from_secs(30);
const CANDIDATES: [&str; 4] = [
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "google-chrome",
    "chromium",
    "chromium-browser",
];

/// headless Chrome 子进程与浏览器级 DevTools 连接；profile 放在临时目录，drop 时进程与目录一起清理。
pub(crate) struct Browser {
    child: Child,
    socket: WebSocketStream<MaybeTlsStream<TcpStream>>,
    next_id: u64,
    pub version: String,
    _profile: TempDir,
}

impl Browser {
    pub(crate) async fn launch() -> Result<Self, String> {
        let executable = executable()?;
        let profile = tempfile::tempdir().map_err(text)?;
        let mut child = Command::new(&executable)
            .args([
                "--headless=new",
                "--remote-debugging-port=0",
                "--no-first-run",
                "--no-default-browser-check",
                "--disable-background-timer-throttling",
                "--disable-renderer-backgrounding",
                "--disable-backgrounding-occluded-windows",
                "--disable-extensions",
            ])
            .arg(format!("--user-data-dir={}", profile.path().display()))
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| format!("launch {}: {error}", executable.display()))?;
        let stderr = child.stderr.take().ok_or("Chrome stderr is not piped")?;
        let mut lines = BufReader::new(stderr).lines();
        let endpoint = tokio::time::timeout(LAUNCH_LIMIT, async {
            while let Some(line) = lines.next_line().await.map_err(text)? {
                if let Some(url) = line.strip_prefix("DevTools listening on ") {
                    return Ok(url.trim().to_owned());
                }
            }
            Err("Chrome exited before DevTools was listening".to_string())
        })
        .await
        .map_err(|_| "Chrome did not report a DevTools endpoint".to_string())??;
        tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
        let (socket, _) = tokio_tungstenite::connect_async(endpoint.as_str())
            .await
            .map_err(text)?;
        let mut browser = Self {
            child,
            socket,
            next_id: 0,
            version: String::new(),
            _profile: profile,
        };
        let version = browser.call(None, "Browser.getVersion", json!({})).await?;
        browser.version = version["product"].as_str().unwrap_or_default().to_owned();
        Ok(browser)
    }

    /// 新建空白 target 并以 flatten 模式附着，返回之后各命令使用的 sessionId。
    pub(crate) async fn open_page(&mut self) -> Result<String, String> {
        let created = self
            .call(None, "Target.createTarget", json!({ "url": "about:blank" }))
            .await?;
        let attached = self
            .call(
                None,
                "Target.attachToTarget",
                json!({ "targetId": created["targetId"], "flatten": true }),
            )
            .await?;
        let session = attached["sessionId"]
            .as_str()
            .ok_or("attachToTarget omitted sessionId")?
            .to_owned();
        for method in ["Page.enable", "Runtime.enable"] {
            self.call(Some(&session), method, json!({})).await?;
        }
        Ok(session)
    }

    /// 在 page 中求值并等待 Promise，返回按值序列化的结果；页面异常按错误返回。
    pub(crate) async fn evaluate(
        &mut self,
        session: &str,
        expression: &str,
    ) -> Result<Value, String> {
        let reply = self
            .call(
                Some(session),
                "Runtime.evaluate",
                json!({ "expression": expression, "awaitPromise": true, "returnByValue": true }),
            )
            .await?;
        if let Some(details) = reply.get("exceptionDetails") {
            let description = details["exception"]["description"]
                .as_str()
                .unwrap_or_default();
            return Err(format!("page exception: {description} {}", details["text"]));
        }
        Ok(reply["result"]["value"].clone())
    }

    /// 发一条命令并等同 id 的回复；其间的 CDP 事件没有 id，直接跳过。
    pub(crate) async fn call(
        &mut self,
        session: Option<&str>,
        method: &str,
        params: Value,
    ) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        let mut message = json!({ "id": id, "method": method, "params": params });
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        self.socket
            .send(Message::text(message.to_string()))
            .await
            .map_err(text)?;
        while let Some(frame) = self.socket.next().await {
            let Message::Text(body) = frame.map_err(text)? else {
                continue;
            };
            let reply: Value = serde_json::from_str(&body).map_err(text)?;
            if reply["id"].as_u64() != Some(id) {
                continue;
            }
            if !reply["error"].is_null() {
                return Err(format!("{method}: {}", reply["error"]));
            }
            return Ok(reply["result"].clone());
        }
        Err(format!("DevTools connection closed during {method}"))
    }

    pub(crate) async fn close(mut self) -> Result<(), String> {
        let _ = self.call(None, "Browser.close", json!({})).await;
        tokio::time::timeout(LAUNCH_LIMIT, self.child.wait())
            .await
            .map_err(|_| "Chrome did not exit".to_string())?
            .map_err(text)?;
        Ok(())
    }
}

fn executable() -> Result<PathBuf, String> {
    if let Ok(path) = std::env::var(CHROME_ENV) {
        return Ok(PathBuf::from(path));
    }
    for candidate in CANDIDATES {
        let path = PathBuf::from(candidate);
        if path.is_absolute() && path.exists() {
            return Ok(path);
        }
        if !path.is_absolute() {
            if let Some(found) = std::env::var_os("PATH").and_then(|paths| {
                std::env::split_paths(&paths)
                    .map(|dir| dir.join(candidate))
                    .find(|path| path.exists())
            }) {
                return Ok(found);
            }
        }
    }
    Err(format!("no Chrome or Chromium found; set {CHROME_ENV}"))
}
