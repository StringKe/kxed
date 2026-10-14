# channels：客户端订阅协议

浏览器自己申请订阅 topic，服务端按 `App::channel` 的规则判定是否放行。放行后，`broadcast` 到这个 topic 的 Event 照常送达。

- `mod.rs`：`kxed::net::channels()` handler 与 `channels_script`。
- `frames.rs`：控制帧的解析与编码，fuzz target `channel_request` 经它进入。
- `app.rs`：`App::channel` 登记规则，规则表在 `crates/kxed/src/topic/channels.rs`。
- `client.js`：浏览器客户端 `KxedChannels`，由 `channels_script` 原样提供。

## 身份复查

带身份的连接按 subject 登记，`revoke(subject, RevokeScope::All)` 与 `disconnect_user` 立即以 close code 4001 关闭它。登出、按会话、设备或 `Except` 撤销与闲置到期分不出是哪条连接，由 handler 每秒复查一次发现：经 `IdentityRevalidation` 以 `Initiator::Server` 调用 `validate_identity`，不延长闲置期限。身份失效时先退出全部 topic、解除登记，再发 `{"type":"unauthorized"}` 并关闭连接，`KxedChannels` 收到后不重连，按 `onClosed(4001, "unauthorized")` 交给应用；认证存储不可用时直接关闭，客户端按退避重连。匿名连接不复查。复查逻辑与 `Sse::new`、`Sse::from_topic` 共用 `crates/kxed/src/protocol/http/revalidation.rs`。

成本：每条带认证记录的连接每秒读一次认证存储并调用一次账户 validator，与推送是否发生无关；只带 JWT、没有认证记录的身份只检查本地到期时刻，不读存储。N>1 时复查在连接所在进程执行，读的是全集群共享的认证存储，结论与进程数无关。

写法、帧格式与浏览器客户端见 [WebSocket 教程的频道与浏览器客户端](../../../../../../docs/guide/03-websocket.md#频道与浏览器客户端)，合同见 [SPEC 第 5.2 节](../../../../../../docs/SPEC.md#52-websocket)与[第 8 节](../../../../../../docs/SPEC.md#8-presencepush-和-broadcast)。
