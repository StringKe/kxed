# Socket 透传通道

光标位置或输入状态可以通过 `Socket::relay` 转发。消息需要写库或执行业务校验时，使用 [Procedure](../../../../../../docs/reference/PROCEDURE.md)。

在 `App::socket("/ws", Socket::new().relay::<Typing>("room.{id}"))` 中，`Typing` 是可以反序列化的事件。`App::socket` 会在应用启动时报告非法模式等登记错误。直接用 `Socket::into_handler` 转换时，登记错误会触发 panic。

主题模式限制的是事件可以往哪里发。订阅检查主题名和容量，不能用透传模式判断成员是否有权查看房间数据。只向这些主题广播允许订阅者看到的内容。私有业务数据通过有授权检查的订阅或自定义 [`Ws`](../../../../../../docs/reference/WEBSOCKET.md#原始-ws) 发送。

## 内部模块职责

| 文件 / 目录 | 职责 |
| --- | --- |
| `app.rs`、`mod.rs` | `App::socket` 路由挂载、`Socket` 构建器与主循环（串行分发、独立读泵响应 ping/close、定期复查身份、断连自动退订全部主题） |
| `join.rs`、`conn.rs` | 客户端 `subscribe` / `unsubscribe` 状态维护，以及封装已加入主题与写通道的连接句柄 `Conn` |
| `relay.rs`、`dispatch.rs` | `relay::<E>(pattern)` 主题白名单匹配、双层滑动限速、错误码映射与 panic 隔离 |
| `extract.rs`、`frames/` | 提取器（`Msg<E>`、`Topic`、`AppCtx`、`Conn`）与上下行 JSON 帧编解码（供模糊测试 `channel_request` 直接调用，线格式见 [SPEC 第 5.2 节](../../../../../../docs/reference/SPEC.md#52-websocket)） |

## 允许的 topic 与限速

调用 `socket.relay::<E>(pattern)` 登记允许客户端直接透传的事件类型与主题模式（同一事件可登记多个模式）：

- **准入与大小校验**：主题未命中白名单回 403 `relay_not_allowed`；连接尚未订阅该主题回 403 `not_subscribed`；载荷反序列化失败回 400 `bad_body`；序列化后超过 4 KiB 回 413 `body_too_large`。
- **双层限流不断连**：单连接滑动窗口每秒最多 10 次尝试（校验失败同样扣减额度），单 `Socket` 下每个主题每秒最多 50 帧；超限返回 429 `rate_limited` 并保持连接不断开。
- **不回显与不可信载荷**：透传帧经 Fabric 广播给同主题其他连接（发送者自身不收），载荷原样来自客户端且不附带发送者身份标记，接收端须按不可信输入处理。

## 帧与应答

以下假设 `Typing::NAME` 为 `"typing"`，每行是一条独立的 JSON 消息。两个客户端分别订阅同一个主题，再由其中一端发事件。另一端应收到事件，发送端只收对应的 `reply`。

```json
{"type":"subscribe","topic":"room.7","ref":"1"}
```

```json
{"kind":"typing","topic":"room.7","body":{"active":true},"ref":"2"}
```

```json
{"type":"unsubscribe","topic":"room.7","ref":"3"}
```

`kind` 最长 256 字节，`ref` 最长 32 字节。每条连接最多订阅 256 个主题。超额返回 `429 topic_limit_exceeded`，先退订不再使用的主题，再重试。空主题、含控制字符的主题都会被拒绝。

订阅和退订都会返回 `reply`。事件带合法 `ref` 时按 `ref` 应答，不带时成功静默、失败返回 `type: "error"`。检查 `ok`、`status` 和 `error`，把失败记录关联到原请求。连接断开后登记会被清除，收到应答只表示服务端处理了这一帧。

重连时发送 `{"type":"subscribe","topic":"room.7","ref":"4","resume":true}`。成功回复包含 `"lagged":true`。服务端不会按 `payload.since` 回放透传事件，客户端应重新获取当前状态。已登录的连接空闲时也会复查凭据，撤销或过期后需要重新认证。具体恢复方式见[订阅中断](../../../../../../docs/reference/WEBSOCKET.md#订阅中断后如何恢复)。
