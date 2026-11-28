# Socket 透传通道（Relay）

`Socket`（`kxed::net::Socket`，通过 `App::socket` 挂载）是构建在原始 `Ws` 之上的轻量级客户端事件透传通道，专为「正在输入」「光标移动」等无需服务端业务逻辑落库的实时状态广播设计。涉及参数校验、权限控制与持久化的业务操作应编写为 Procedure 并通过 `/_rpc` 或 `/_rpc/ws` 调用（见 [SPEC 第 4.2 节](../../../../../../docs/SPEC.md#42-对外传输-_rpc) 与 [WebSocket 参考](../../../../../../docs/WEBSOCKET.md#relay-通道)）。

## 内部模块职责

| 文件 / 目录 | 职责 |
| --- | --- |
| `app.rs`、`mod.rs` | `App::socket` 路由挂载、`Socket` 构建器与主循环（串行分发、独立读泵响应 ping/close、定期复查身份、断连自动退订全部主题） |
| `join.rs`、`conn.rs` | 客户端 `subscribe` / `unsubscribe` 状态维护，以及封装已加入主题与写通道的连接句柄 `Conn` |
| `relay.rs`、`dispatch.rs` | `relay::<E>(pattern)` 主题白名单匹配、双层滑动限速、错误码映射与 panic 隔离 |
| `extract.rs`、`frames/` | 提取器（`Msg<E>`、`Topic`、`AppCtx`、`Conn`）与上下行 JSON 帧编解码（供模糊测试 `channel_request` 直接调用，线格式见 [SPEC 第 5.2 节](../../../../../../docs/SPEC.md#52-websocket)） |

## 允许的 topic 与限速

调用 `socket.relay::<E>(pattern)` 登记允许客户端直接透传的事件类型与主题模式（同一事件可登记多个模式）：

- **准入与大小校验**：主题未命中白名单回 403 `relay_not_allowed`；连接尚未订阅该主题回 403 `not_subscribed`；载荷反序列化失败回 400 `bad_body`；序列化后超过 4 KiB 回 413 `body_too_large`。
- **双层限流不断连**：单连接滑动窗口每秒最多 10 次尝试（校验失败同样扣减额度），单 `Socket` 下每个主题每秒最多 50 帧；超限返回 429 `rate_limited` 并保持连接不断开。
- **不回显与不可信载荷**：透传帧经 Fabric 广播给同主题其他连接（发送者自身不收），载荷原样来自客户端且不附带发送者身份标记，接收端须按不可信输入处理。

## 帧与应答

- **上下行帧格式**：上行订阅为 `{"type":"subscribe","topic":..,"ref":..}`，退订为 `{"type":"unsubscribe","topic":..}`，事件为 `{"kind":"<事件名>","body":{..},"topic":"room.7"}`（`kind` 上限 256 字节，`ref` 上限 32 字节）。
- **应答与身份复查**：携带 `ref` 的帧必回且仅回一条 `reply`；不带 `ref` 的帧成功静默、失败回脱敏 `{"type":"error",..}`。连接按 `REVALIDATE_INTERVAL` 周期复查登录凭据，会话撤销或过期后在下一个复查周期内主动关闭连接。
