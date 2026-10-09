# WebSocket

本篇写一个聊天 WebSocket：第一帧加入房间，之后每条消息广播给房间里的全部连接。

## 写代码

新建 `Cargo.toml`：

```toml
[package]
name = "guide-websocket"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

新建 `src/ws.rs`：

```rust
use kxed::prelude::*;

#[derive(Deserialize)]
struct Join {
    room: String,
    user: String,
}

#[derive(Deserialize)]
struct Incoming {
    text: String,
}

/// `#[event]` 生成 `Event` 实现与 codec 注册；改动字段形状要显式写
/// `#[event(version = N)]` 抬升版本，否则滚动升级期新旧进程互相拒收这类 Event。
#[event]
pub(crate) struct ChatPosted {
    room: String,
    user: String,
    text: String,
}

/// 第一帧是 join，之后每一帧是一条消息。
pub(crate) async fn chat(mut socket: Ws) -> Result<(), AppErr> {
    let Some(first) = socket.recv().await? else {
        return Ok(());
    };
    let join: Join = first.json()?;
    let topic = format!("room:{}", join.room);
    socket.bind(Uid(Bytes::from(join.user.clone())))?;
    socket.join(&topic)?;
    socket.send_text(format!("joined {}", join.room))?;

    while let Some(frame) = socket.recv().await? {
        let incoming: Incoming = frame.json()?;
        let event = ChatPosted {
            room: join.room.clone(),
            user: join.user.clone(),
            text: incoming.text,
        };
        if let Err(error) = socket.broadcast(&topic, event) {
            kxed::tracing::warn!(%error, %topic, "room broadcast was not fully delivered");
        }
    }
    Ok(())
}
```

`src/main.rs`：

```rust
mod ws;

use kxed::prelude::*;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    App::new().ws("/ws", ws::chat).run().await
}
```

`App::ws(path, handler)` 在 HTTP listener 上注册一个 WebSocket 路由，handler 的签名是 `Fn(Ws) -> Future<Output = Result<(), AppErr>> + Send + 'static`。`Ws` 是这条连接的读写句柄。要在别的 task 里往这条连接写，clone `sink()` 带过去。连接固定在接入进程，不会为了多进程被转发。

`ChatPosted` 不需要在 `App` 上注册。`#[event]` 与 `#[on]` 经 inventory 登记，`EventPlugin` 启动时统一校验二进制里的全部声明，codec 冲突、重复声明和版本不一致在启动前失败。

## 验证

不需要额外工具的部分：同一路径上的非 upgrade GET 请求返回 `426 Upgrade Required`。

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/ws
```

预期输出：

```text output
426
```

完整往返需要一个 WebSocket 客户端，例如 `websocat`：

```bash exec
websocat ws://127.0.0.1:8080/ws
```

连上后逐行输入下面两行，每行回车发送一帧：

```text input
{"room":"lobby","user":"alice"}
{"text":"hello"}
```

预期收到两行：

```text output
joined lobby
{"kind":"ChatPosted","body":{"room":"lobby","user":"alice","text":"hello"}}
```

## Ws 的方法

没有配置 `server.websocket.bind` 时 WebSocket 走 HTTP 端口的 upgrade；配置之后已注册的 WebSocket 路由整体搬到那个专用 listener 上，HTTP 端口不再接受 upgrade。

| `Ws` 方法 | 说明 |
|---|---|
| `recv().await -> Result<Option<WsFrame>, AppErr>` | 读下一帧；`None` 表示对端已离开，坏帧返回 400 的 `Err`，细节见表后 |
| `WsFrame::json::<T>() -> Result<T, AppErr>` | 文本帧与二进制帧都按 JSON 解，失败是 400 |
| `send_text(impl Into<Utf8Bytes>) -> Result<(), Reject>` | 非阻塞试探，队列满返回 `Reject::Busy`；`String`、`&str` 与 Axum 的 `Utf8Bytes` 都可直接传入，不再重复 UTF-8 校验 |
| `send_bytes(Bytes) -> Result<(), Reject>` | 同上，二进制帧 |
| `send_text_wait(..).await -> Result<(), Reject>` | 唯一的等待型发送，等待窗口 1 秒并受连接终止收口 |
| `bind(Uid)` / `unbind()` | 把连接登记进 Presence，`push(uid, event)` 才找得到它 |
| `join(&str)` / `leave(&str)` | 进程内 topic 成员，`broadcast(topic, event)` 的投递面 |
| `close()` | 请求关闭连接 |
| `WsExt::send::<E: Event>(event)` | 把一个 typed Event 只发给这条连接 |
| `sink() -> &Arc<dyn ConnectionSink>` | 底层写入面，可 clone 后跨 task 持有 |
| `app() -> &AppCtx` | 进程的 `AppCtx`，取 plugin 提供的 state；`Ws` 也实现 `AsRef<AppCtx>`，可以直接调用 `submit`、`emit`、`resident`、`push` 与 `broadcast`，全部入口见 [SPEC 的跨能力调用一览](../SPEC.md#121-跨能力调用一览) |
| `identity()` | HTTP upgrade 请求上认证出的身份，没有认证 plugin 时为 `None` |

`recv` 的结束与错误：

- `None` 表示对端已离开：发 close 帧、不发 close 帧直接断开、RST、探活超时（`TimedOut`）或路由不可达。之后 handler 在下一个挂起点被取消，只能做同步收尾。
- 进程关停时 handler 直接被停止，不保证先看到 `None`。
- 断电或断网而没有发 FIN 的客户端按下文的连接存活上限断开，之后 `recv` 结束。
- Ping 与 Pong 由框架在后台应答并吞掉，handler 不在 `recv` 时也照常应答。前提是没有未取走的预读数据帧：收到数据帧后不再 `recv` 的 handler 不会应答其后的 Ping。
- 超限、协议违规与非法 UTF-8 返回 400 的 `Err`。handler 用 `?` 传出时框架只记 DEBUG 日志，5xx 才记 ERROR，分级表见 [SPEC 第 14 节](../SPEC.md#14-可观测性)。

框架已经提供首帧与读空闲期限，handler 不需要自己给 `recv` 套超时，期限与断开时机见本篇的 [连接存活](#连接存活)。

`ConnectionSink` 由 `kxed-core` 拥有，`Ws::sink()` 是它唯一的来源。只依赖 `kxed-core` 的 plugin 通过 `WsRoutes::ws(path, handler)` 注册 WebSocket，handler 签名同样是 `Fn(Ws)`，差别见 [`PLUGIN.md`](../PLUGIN.md) 第 6 节。

## 推送与广播

`push(uid, event)` 与 `broadcast(topic, event)` 会跨进程定位目标连接，`send*` 只写当前这条连接。广播会投递给该 topic 上的每一条连接，包括发消息的那一条自己。

`broadcast` 不等远端，立即返回 `Result<(), BroadcastError>`：`Rejected(reject)` 表示没有任何连接或进程接纳这一帧，分类同内层 `Reject`；`PartiallyDelivered(reject)` 表示本机或其他进程的一部分成员已经收到、其余被拒（例如某条连接的发送队列满），已收到的不回滚，归 `Indeterminate`，转成 504、code `broadcast_partially_delivered`。

broadcast 是尽力投递，handler 一般记日志后继续，不要用 `CallRetry` 或让客户端重发整个请求，否则已收到的连接会再收一次。

`push` 要 `.await`，返回 `Result<(), PushError>`。多进程时已知 uid 所在进程就只把帧交给发往它的有界发送队列，不等确认，`Ok` 不代表远端连接或客户端已经收到；只有本进程还没有该 uid 路由的收敛期才向候选进程扇出，并最多等 1 秒确认。

要确认送达的通知由客户端回执或改用持久的 Task、`emit_durable`。`PushError::Unconfirmed` 是收敛期等确认超时或断连，帧可能已经送达，调用方不能原样重发，否则用户可能收到两次；`Rejected` 表示确定没有送达：

```rust
ctx.push(Uid(Bytes::from("alice")), ChatPosted { .. }).await?;
```

## 业务 TCP 与 UDP

业务 TCP 与业务 UDP 用具名监听注册：`App::tcp("game", TcpService::new(handler))` 的 handler 收到一条连接的 `Tcp`，`App::udp("game", UdpService::new(handler))` 的 handler 收到一个数据报的 `Udp`。两者都提供 `app()` 并实现 `AsRef<AppCtx>`；业务 TCP 没有认证层，身份由业务协议自己建立。

`Udp` 的 `reply` 与 `reply_bytes` 只回复本数据报的来源，`bind(uid)` 只绑定本来源。UDP 来源地址可以伪造，所以来源尚未 `bind` 时，对它的回复累计不超过入站数据报字节数的 3 倍，超出返回 `Reject::TooLarge` 并计入 `kxed_udp_reply_reject_total{reason="amplification"}`。

业务协议先认证再 `bind`，之后不受这个预算约束。分帧、监听配置与 UDP 合同见 [SPEC 第 6 节](../SPEC.md#6-业务-tcp-和业务-udp)。

## Event 的信封与名字

Event 发到 WebSocket 客户端时是一层固定信封：`{"kind":"<名字>","body":{<字段>}}`。`kind` 取 `#[event(name = "chat.posted")]` 写的名字，没写时取类型名，本例是 `ChatPosted`。整个 binary 里两个 Event 的 `kind` 相同会让启动失败，错误给出两条声明，给其中一条写 `name` 即可。

`kind` 只是 WebSocket 上的名字。Event 跨进程投递时，信封按另一个名字声明 identity 匹配：改 Event 的类型名或 crate 名会改变缺省 identity，滚动升级期间新旧进程互相丢弃这类 Event。给已上线的 Event 改名时，同时写 `name` 与 `identity` 固定旧值，各类声明的缺省名字见 [SPEC 的跨进程名字与改名](../SPEC.md#712-跨进程名字与改名)。

本篇只把 Event 直接广播给连接。用 `emit` 发布 Event、用 `#[on]` 订阅它的写法见 [Event 订阅](07-events.md)。

## 连接存活

框架提供的首帧与读空闲期限：

| 协议 | 条件 | 行为 | 配置与指标 |
|---|---|---|---|
| WebSocket | 连续 `server.websocket.read_idle_timeout`（默认 60 秒）没有任何入站帧，Pong 也算入站帧 | 关闭连接，`recv` 结束 | 服务端每 `min(15s, read_idle_timeout / 4)` 发一次 Ping，有出站流量时也照发；计入 `kxed_connection_read_timeout_total{protocol="websocket",reason="read_idle"}` |
| 业务 TCP | handler 在 `Tcp::recv` 等第一帧超过 `server.tcp.first_frame_timeout`（默认 10 秒） | 关闭连接，`recv` 返回 `None` | `kxed_connection_read_timeout_total{protocol="tcp",reason="first_frame"}` |
| 业务 TCP | handler 在 `Tcp::recv` 等后续数据超过 `server.tcp.read_idle_timeout`（默认 5 分钟） | 关闭连接，`recv` 返回 `None` | `reason="read_idle"`；只在 handler 等待 `recv` 时计时 |

除读空闲期限外，连接存活上限如下，handler 是否在 `recv` 都成立：

- 业务 TCP 对端静默消失且没有待确认出站数据：所有平台由 TCP keepalive 在约 60 秒内断开。
- WebSocket 对端静默消失：收不到 Pong，读空闲期限到期即断开，默认 60 秒，与平台无关。读泵只在 socket 上等待时计时，handler 收到数据帧后不再 `recv` 时读泵停在那一帧上，这时由下面的出站检查发现对端离开。
- handler 只推送、不再 `recv` 时，对端离开由出站 writer 发现：WebSocket 的定时 Ping 在对端已关闭或 close 握手已完成时写失败，约 30 秒内断开；业务 TCP 的 writer 空闲满 15 秒就读取 socket 上待取的错误（RST 或 keepalive 超时），在错误出现后 15 秒内断开。
- `Tcp::recv` 读到 FIN 即结束连接，此后产生的回复被丢弃。协议需要「客户端发完请求再等回复」时，客户端不能先 `shutdown(Write)`。
- 半关闭只对从不 `recv` 的只推送 handler 存在：客户端正常关闭（FIN）后，连接仍占着连接槽。handler 继续推送时，客户端的 RST 让下一次写或空闲检查结束连接；一直不推送时，Linux 客户端约 75 到 90 秒后断开（`tcp_fin_timeout` 默认 60 秒，加 keepalive 探测与最多 15 秒空闲检查）。
- 客户端只 `shutdown(Write)` 而仍在读取时属于正常半关闭，连接一直保留。
- 框架写 socket 时 60 秒内写不进去（对端消失或不再读取）：所有平台都关闭连接，仍在线但长期不读的客户端同样会被断开。
- 数据已写进内核发送缓冲区但对端不再确认：Linux 与 Android 由 `TCP_USER_TIMEOUT` 在 60 秒内断开；其他平台（包括 macOS）要等下一次写触发上一条，或等内核重传超时放弃，通常是数分钟级。

## 参考

- [Event 订阅](07-events.md)：`emit`、`#[on]` 与 durable 订阅
- [SPEC 第 6 节](../SPEC.md#6-业务-tcp-和业务-udp)：业务 TCP、UDP 的分帧与监听合同
- [`PLUGIN.md`](../PLUGIN.md) 第 6 节：plugin 注册 WebSocket
