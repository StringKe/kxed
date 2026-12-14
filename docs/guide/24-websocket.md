# WebSocket

让两个浏览器标签页加入同一聊天室。任一端发送消息，两端都应收到广播。

## 编写聊天室服务

新建 `Cargo.toml`。

```toml
[package]
name = "guide-websocket"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.19-alpha"
```

新建 `src/chat.rs`，定义入站发言结构 `Say`、出站广播事件 `Said` 与连接处理函数 `chat`。

```rust
use kxed::net::Ws;
use kxed::prelude::*;

pub(crate) const ROOM: &str = "rooms.lobby";

/// 客户端发来的单条发言 JSON。
#[derive(Deserialize)]
pub(crate) struct Say {
    pub(crate) text: String,
}

/// 服务端向房间广播的事件载荷。
#[event]
pub(crate) struct Said {
    pub(crate) from: String,
    pub(crate) text: String,
}

/// 加入大厅房间并循环读帧；单帧格式错误只回写提示，不中断整条连接。
pub(crate) async fn chat(mut socket: Ws) -> Result<(), AppErr> {
    socket.join(ROOM)?;
    while let Some(frame) = socket.recv().await? {
        let Ok(say) = frame.json::<Say>() else {
            socket.send_text(r#"{"error":"bad_frame"}"#)?;
            continue;
        };
        let from = socket
            .identity()
            .map_or_else(|| "guest".to_owned(), |who| who.subject().to_owned());
        let said = Said { from, text: say.text };
        if let Err(error) = socket.broadcast(ROOM, said).await {
            kxed::tracing::warn!(%error, "room broadcast was rejected by every target");
        }
    }
    Ok(())
}
```

新建 `src/page.rs`。先等连接打开，再发消息。广播帧的 `body` 包含发言人和正文。

```rust
use kxed::axum::response::Html;

const PAGE: &str = r#"<!doctype html>
<meta charset="utf-8">
<title>聊天室</title>
<form id="form"><input id="text" aria-label="消息" autocomplete="off" required> <button disabled>发送</button></form>
<pre id="log" aria-live="polite"></pre>
<script>
  const log = (line) => { document.getElementById("log").textContent += line + "\n"; };
  const scheme = location.protocol === "https:" ? "wss" : "ws";
  const socket = new WebSocket(`${scheme}://${location.host}/ws`);
  const send = document.querySelector("button");
  socket.addEventListener("open", () => { send.disabled = false; });
  socket.addEventListener("close", () => {
    send.disabled = true;
    log("连接已断开，请刷新页面");
  });
  socket.addEventListener("message", (event) => {
    const frame = JSON.parse(event.data);
    if (frame.kind === "Said") log(frame.body.from + ": " + frame.body.text);
  });
  document.getElementById("form").addEventListener("submit", (event) => {
    event.preventDefault();
    const input = document.getElementById("text");
    socket.send(JSON.stringify({ text: input.value }));
    input.value = "";
  });
</script>
"#;

pub(crate) async fn index() -> Html<&'static str> {
    Html(PAGE)
}
```

新建 `src/main.rs`，挂载聊天室连接与前端页面。

```rust
mod chat;
mod page;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .ws("/ws", chat::chat)
        .routes(|router| {
            router.route("/", get(page::index));
        })
        .run()
        .await
}
```

`App::ws` 与 HTTP 共享监听端口。

## 验证

启动聊天服务。

```bash run
cargo run
```

另开终端验证首页可访问，普通 HTTP 请求无法直接连接 WebSocket。

```bash exec
curl --silent --output /dev/null \
  --write-out '%{http_code} %{content_type}\n' \
  http://127.0.0.1:8080/
curl --silent --output /dev/null \
  --write-out '%{http_code}\n' \
  http://127.0.0.1:8080/ws
```

预期输出如下。

```text output
200 text/html; charset=utf-8
426
```

在浏览器打开两个[聊天室](http://127.0.0.1:8080/)标签页。等两边的「发送」按钮可用，在任意一页发送 `hello`。两边都应显示 `guest: hello`。

### 用 websocat 发帧

也可以用 `websocat` 连接房间。

```bash exec
websocat ws://127.0.0.1:8080/ws
```

连接建立后输入一行 JSON：

```text input
{"text":"hello"}
```

预期收到的广播事件帧：

```text output
{"kind":"Said","body":{"from":"guest","text":"hello"},"topic":"rooms.lobby"}
```

## 房间管理、定向推送与在线成员

`join` 加入频道，`leave` 退出。向指定用户推送时，连接要先绑定相同的 `Uid`。查看[在线成员](../../crates/runtime/docs/PRESENCE.md)与[连接管理](../reference/WEBSOCKET.md)。

## 自动化测试

用 `TestApp` 建立两条连接，检查广播是否送到双方。

在 `Cargo.toml` 末尾追加：

```toml
[dev-dependencies]
kxed = { version = "0.0.19-alpha", features = ["testing"] }
```

新建 `src/tests.rs`。

```rust
use crate::chat::Said;
use kxed::prelude::*;
use kxed::testing::TestApp;

#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_message_reaches_every_connection_in_the_room() {
    let app = App::new().ws("/ws", crate::chat::chat);
    let app = TestApp::start(app).await.unwrap();
    let mut alice = app.ws("/ws").await.unwrap();
    let mut bob = app.ws("/ws").await.unwrap();

    alice.send_text(r#"{"text":"hello"}"#).await.unwrap();
    for client in [&mut alice, &mut bob] {
        let frame: kxed::serde_json::Value = client.recv_json().await.unwrap();
        assert_eq!(frame["kind"], "Said");
        let said: Said = kxed::serde_json::from_value(frame["body"].clone()).unwrap();
        assert_eq!((said.from.as_str(), said.text.as_str()), ("guest", "hello"));
    }

    app.shutdown().await.unwrap();
}
```

挂上测试模块后，到这一步 `src/main.rs` 的完整内容是：

```rust
mod chat;
mod page;
#[cfg(test)]
mod tests;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .ws("/ws", chat::chat)
        .routes(|router| {
            router.route("/", get(page::index));
        })
        .run()
        .await
}
```

运行 `cargo test`，两端都应收到同一条消息。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 客户端请求 `/ws` 返回 `426` | 发送了普通 HTTP 请求而未带 WebSocket 协议升级头 | 浏览器使用 `new WebSocket("ws://...")`，命令行调试使用 `websocat` |
| 调 `ctx.push(uid, event)` 返回 `Ok(false)` 收不到消息 | 原生 `Ws` 未自动关联自定义用户 ID，或 `Uid::of` 的 guard 名大小写不一致 | 未接入 `AuthPlugin` 时在连接建立后显式调 `socket.bind(uid)?`，确保 guard 名全小写一致 |
| 客户端发了一条错误 JSON 后整条连接直接断开 | 在读帧循环里写了 `frame.json::<Say>()?` 直接向上抛出错误结束了函数 | 改用 `let Ok(say) = frame.json::<Say>() else { .. continue; };` 单帧容错 |
| 浏览器跨域连 `/ws` 握手返回 `403` | `SecurityPlugin` 默认开启 `security.cors.enforce_websocket_origin` 检查同源 `Origin` | 前后端分离域名部署时，在 `security.cors.allow_origins` 显式列出前端域名 |

继续阅读 [WebSocket 参考](../reference/WEBSOCKET.md)、[Procedure](02-procedures.md)、[流式 Procedure](17-procedure-streams.md)。
