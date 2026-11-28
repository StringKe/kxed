# WebSocket

单向实时事件推送优先用 `#[subscription]`，需要浏览器与服务端全双工收发自定义帧或维护连接级在线成员表时使用原生 `Ws`。本篇实现多连接实时广播的网页聊天室并编写双端测试。

网页聊天室围绕三个核心概念运转：

- **`Ws` 连接句柄**：代表单条升级后的长连接，`recv()` 读取客户端发来的帧，`send_text()` 向当前连接回写文本帧。
- **房间频道（topic）**：以 `.` 分段的命名分组（如 `rooms.lobby`），连接调用 `join` 加入后即可接收该房间的广播。
- **跨节点广播（`broadcast`）**：将类型化事件发给房间内的全部在线连接（含发送者自身，多实例集群自动跨节点投递）。

一次发言从建立连接到广播送达的交互时序如下：

```mermaid
%%{init: {"sequence": {"width": 120, "actorMargin": 40, "diagramMarginX": 12, "noteMargin": 8}}}%%
sequenceDiagram
    participant B as 浏览器
    participant S as 服务端
    B->>S: 升级到 /ws
    S->>S: join rooms.lobby
    B->>S: {"text":"hello"}
    S-->>B: {"from":"guest","text":"hello"}
    S-->>B: 同房间的其他连接同步收到该帧
```

## 编写聊天室服务

工程基础见 [第一个应用](01-start.md) 与 [HTTP 路由](02-http.md)。

第 1 步，新建 `Cargo.toml`：

```toml
[package]
name = "guide-websocket"
version = "0.0.2-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.2-alpha"
serde = { version = "1", features = ["derive"] }
```

第 2 步，新建 `src/chat.rs`，定义入站发言结构 `Say`、出站广播事件 `Said` 与连接处理函数 `chat`：

```rust
use kxed::net::Ws;
use kxed::prelude::*;
use serde::{Deserialize, Serialize};

pub(crate) const ROOM: &str = "rooms.lobby";

/// 客户端发来的单条发言 JSON。
#[derive(Deserialize)]
pub(crate) struct Say {
    pub(crate) text: String,
}

/// 服务端向房间广播的事件载荷。
#[event]
#[derive(Serialize, Deserialize)]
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

- **连接生命周期**：`chat` 函数返回即关闭该条 WebSocket 连接；浏览器正常关闭标签页时 `socket.recv().await?` 返回 `None` 退出循环。
- **单帧局部容错**：用 `let Ok(say) = frame.json::<Say>() else` 拦截畸形 JSON，回写错误提示后 `continue`，避免一条坏输入踢掉整条长连接。
- **自动关联登录身份**：握手请求若携带有效会话或 Token，`socket.identity()` 直接拿到当前登录用户（见 [认证](13-auth.md)），未登录时回退为 `"guest"`。

第 3 步，新建 `src/page.rs`，提供一个极简聊天网页用于浏览器实测：

```rust
use kxed::axum::response::Html;

const PAGE: &str = r#"<!doctype html>
<meta charset="utf-8">
<title>chat</title>
<form id="form"><input id="text" autocomplete="off"> <button>发送</button></form>
<pre id="log"></pre>
<script>
  const log = (line) => { document.getElementById("log").textContent += line + "\n"; };
  const scheme = location.protocol === "https:" ? "wss" : "ws";
  const socket = new WebSocket(`${scheme}://${location.host}/ws`);
  socket.addEventListener("message", (event) => {
    const said = JSON.parse(event.data);
    log(said.from + ": " + said.text);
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

第 4 步，挂载聊天室连接与前端页面，写 `src/main.rs`：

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

`App::ws("/ws", chat::chat)` 默认与 HTTP 路由共用同一个监听端口、连接数配额与优雅停机流程（也可单独配置 `server.websocket.bind`）。

## 验证

启动应用：

```bash run
cargo run
```

另开终端，检查首页返回 `200`，且不带协议升级头的普通 HTTP 请求访问 `/ws` 返回 `426`：

```bash exec
curl --silent --output /dev/null \
  --write-out '%{http_code} %{content_type}\n' \
  http://127.0.0.1:8080/
curl --silent --output /dev/null \
  --write-out '%{http_code}\n' \
  http://127.0.0.1:8080/ws
```

预期输出：

```text output
200 text/html; charset=utf-8
426
```

在浏览器同时打开两个 `http://127.0.0.1:8080/` 标签页发送 `hello`，两个窗口都会实时收到消息。

### 用 websocat 发帧

命令行环境下可用 `websocat`（通过 `brew install websocat` 或 `cargo install websocat` 安装）直接收发 WebSocket 帧：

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

除了全员广播，服务端还可以精细控制房间进出、单用户推送与在线成员列表（Presence）：

- **房间校验与数量上限**：调用 `join(topic)` 加入、`leave(topic)` 离开，单条连接最多同时加入 256 个 topic（超出返回 429 `topic_limit_exceeded`）。客户端发来的房间参数必须先经过白名单或数据库权限校验，需要维护权威房间状态时配合 [Resident](06-residents.md)。
- **按用户定向推送**：已登录连接自动按用户 `Uid` 注册，服务端任意位置可调 `push(uid, event)` 向该用户的所有在线设备发消息；`push` 与 `broadcast` 均为尽力实时投递，不可丢业务请走 Task 或 durable 事件订阅。

广播时若不想发回给当前发送者自身，可链式排除当前连接：

<!-- 不编译：示意片段，排除当前连接自身 -->
```rust,ignore
socket.broadcast(ROOM, said).except(socket.connection_id()).await?;
```

需要展示「当前页面有几人正在浏览」这类实时在线成员表时，为连接绑定 `Uid` 并调用 `join_with` 加入带元数据的 Presence 频道。下方是官网实时在线人数组件的运行源码：

<!-- 不编译：由官网 examples/site 编译并在页面上方实时运行 -->
```rust,ignore demo=presence/viewers
#[derive(Deserialize)]
struct Hello {
    page: String,
}

/// 浏览器连上后发的第一帧带页面路径；之后服务端只推送 Presence 的 `presence_state` 与 `presence_diff`。
pub async fn viewers(mut socket: Ws) -> Result<(), AppErr> {
    let live = socket.require_state::<Live>()?;
    let Some(_slot) = live.connections.admit(socket.client_ip()) else {
        // 升级已经完成，只在关闭前说明原因：不写这一帧，浏览器只能看到一次普通的断开。
        let _ = socket.send_text(json!({ "rejected": "busy" }).to_string());
        let _ = socket.close();
        return Ok(());
    };
    // 匿名连接没有身份，自己 bind 一个；连接结束时自动解除，成员随之离开。
    socket.bind(Uid::of("viewer", &live.viewer().to_string()))?;
    socket.join_with("presence.site", &json!({}))?;
    send_members(&socket, "presence.site")?;
    let hello = timeout(Duration::from_secs(5), socket.recv()).await;
    if let Ok(Ok(Some(frame))) = hello {
        if let Some(topic) = frame
            .json::<Hello>()
            .ok()
            .and_then(|hello| page_topic(&live, &hello.page))
        {
            socket.join_with(&topic, &json!({}))?;
            send_members(&socket, &topic)?;
        }
    }
    // 之后的帧只是心跳，读到对端离开为止。
    while let Ok(Some(_)) = socket.recv().await {}
    Ok(())
}

/// 自定义 `Ws` 只收到后续的 `presence_diff`，起点的成员表要自己读本进程的全集群副本发给它。
fn send_members(socket: &Ws, topic: &str) -> Result<(), AppErr> {
    let present = socket.topic_presence(topic, 1024)?;
    let members: Vec<_> = present
        .members
        .iter()
        .map(|member| json!({ "id": String::from_utf8_lossy(&member.uid.0) }))
        .collect();
    let frame = json!({ "type": "presence_state", "topic": topic, "members": members });
    socket.send_text(frame.to_string())?;
    Ok(())
}
```

## 心跳保活与踢人下线

- **自动 Ping 与空闲回收**：服务端默认每隔 `min(15s, read_idle_timeout / 4)` 自动向客户端发送 WebSocket Ping；连续超过 `server.websocket.read_idle_timeout`（默认 60 秒）未收到任何入站帧或 Pong 时自动回收死连接。
- **全集群强制踢下线**：后台封禁账号或会话注销时，调用 `ctx.disconnect_user(uid, CloseReason::Unauthorized)?` 可立即关闭该用户在全集群的所有连接（客户端收到关闭码 `4001`；违规封禁传 `CloseReason::PolicyViolation` 对应关闭码 `1008`）。

## 自动化测试

开启 `testing` 特性后，使用 `TestApp` 的 `app.ws("/ws")` 建立多个测试客户端断言广播收发。

在 `Cargo.toml` 末尾追加：

```toml
[dev-dependencies]
kxed = { version = "0.0.2-alpha", features = ["testing"] }
```

新建 `src/tests.rs`：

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
    let frame: kxed::serde_json::Value = bob.recv_json().await.unwrap();
    assert_eq!(frame["kind"], "Said");
    let said: Said = kxed::serde_json::from_value(frame["body"].clone()).unwrap();
    assert_eq!((said.from.as_str(), said.text.as_str()), ("guest", "hello"));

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

运行 `cargo test` 即可验证两个客户端之间的实时广播（测试模块挂在 binary 内的原因见 [HTTP 路由的自动化测试](02-http.md#自动化测试)）。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 客户端请求 `/ws` 返回 `426` | 发送了普通 HTTP 请求而未带 WebSocket 协议升级头 | 浏览器使用 `new WebSocket("ws://...")`，命令行调试使用 `websocat` |
| 调 `ctx.push(uid, event)` 返回 `Ok(false)` 收不到消息 | 原生 `Ws` 未自动关联自定义用户 ID，或 `Uid::of` 的 guard 名大小写不一致 | 未接入 `AuthPlugin` 时在连接建立后显式调 `socket.bind(uid)?`，确保 guard 名全小写一致 |
| 客户端发了一条错误 JSON 后整条连接直接断开 | 在读帧循环里写了 `frame.json::<Say>()?` 直接向上抛出错误结束了函数 | 改用 `let Ok(say) = frame.json::<Say>() else { .. continue; };` 单帧容错 |
| 浏览器跨域连 `/ws` 握手返回 `403` | `SecurityPlugin` 默认开启 `security.cors.enforce_websocket_origin` 检查同源 `Origin` | 前后端分离域名部署时，在 `security.cors.allow_origins` 显式列出前端域名 |

## 参考

- [WebSocket 参考](../WEBSOCKET.md)：`Ws` 完整方法表、relay 通道、Presence 成员表与多进程广播合同
- [Procedure](23-procedures.md) 与 [流式 Procedure](24-procedure-streams.md)：常规请求响应与单向事件订阅推荐写法
