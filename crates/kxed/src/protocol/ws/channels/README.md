# channels：客户端订阅协议

浏览器自己申请订阅 topic，服务端按 `App::channel` 的规则判定是否放行。放行后，`broadcast` 到这个 topic 的 Event 照常送达。

- `mod.rs`：`kxed::net::channels()` handler 与 `channels_script`。
- `frames.rs`：控制帧的解析与编码，fuzz target `channel_request` 经它进入。
- `app.rs`：`App::channel` 登记规则，规则表在 `crates/kxed/src/topic/channels.rs`。
- `presence.rs`：presence channel。第一段是 `presence` 的 topic 订阅成功后，带身份的连接按 subject 登记为成员（`App::presence_info` 给出成员 `info`），`PresenceFrames` 把 Presence 的成员变化投给本机订阅者。
- `client.js`：浏览器客户端 `KxedChannels`，由 `channels_script` 原样提供；`join(topic)` 返回带 `here`、`joining`、`leaving` 的成员表。

## 身份复查

带身份的连接按 subject 登记，`revoke(subject, RevokeScope::All)` 与 `disconnect_user` 立即以 close code 4001 关闭它。登出、按会话、设备或 `Except` 撤销与闲置到期分不出是哪条连接，由 handler 每秒复查一次发现：经 `IdentityRevalidation` 以 `Initiator::Server` 调用 `validate_identity`，不延长闲置期限。身份失效时先退出全部 topic（presence 成员随之离开）、解除登记，再发 `{"type":"unauthorized"}` 并关闭连接，`KxedChannels` 收到后不重连，按 `onClosed(4001, "unauthorized")` 交给应用。匿名连接不复查。

认证存储不可用（复查超时或报错）与身份失效分开处理：

| 复查结果 | 连接 |
|---|---|
| 身份已登出、被撤销、闲置到期或本地过期 | 立即按上面的方式告别，不看之前有没有不可用 |
| 存储不可用，连续不到 3 次（`UNAVAILABLE_GRACE_CHECKS`，约 3 秒） | 保持连接，照常收广播；下一次复查成功即清零 |
| 存储连续 3 次不可用 | 退出全部 topic、解除登记后关闭，不发 `unauthorized`，客户端按退避重连，由升级准入重新认证 |

宽限让秒级的存储抖动不同时断开全部连接，也不让重连集中去读刚恢复的存储；代价是存储持续故障期间，按会话撤销最迟晚约 3 秒生效（按 subject 的撤销与 `disconnect_user` 不经复查，仍然立即生效）。复查逻辑与 `Sse::new`、`Sse::from_topic` 共用 `crates/kxed/src/protocol/http/revalidation.rs`。

成本：每条带认证记录的连接每秒读一次认证存储并调用一次账户 validator，与推送是否发生无关；只带 JWT、没有认证记录的身份只检查本地到期时刻，不读存储。N>1 时复查在连接所在进程执行，读的是全集群共享的认证存储，结论与进程数无关。

## presence channel

presence channel 的服务端帧：

| 帧 | 时机 |
|---|---|
| `{"type":"presence_state","topic":"presence.room.1","members":[{"id":"alice","info":{..}}],"truncated":false}` | 每次订阅成功后发给这条连接，`members` 每个 uid 一项、按 uid 字节序，装不进一帧或超过 1024 个时 `truncated` 为 `true` |
| `{"type":"presence_joined","topic":"presence.room.1","member":{"id":"bob","info":null}}` | uid 在这个 topic 的第一条连接登记，不论在哪个进程 |
| `{"type":"presence_left","topic":"presence.room.1","member":{"id":"bob","info":null}}` | uid 的最后一条连接撤销，或它所在的进程离开 membership |

`id` 是成员的 subject，`info` 是 `App::presence_info` 的返回值，没有登记时为 `null`。增量帧可能早于全量帧到达，客户端先缓存，收到全量后按序重放；发送队列满的连接会错过增量帧，重新订阅时由全量纠正。只有 WebSocket 连接收到这些帧。

写法、帧格式与浏览器客户端见 [WebSocket 教程的频道与浏览器客户端](../../../../../../docs/guide/03-websocket.md#频道与浏览器客户端)，合同见 [SPEC 第 5.2 节](../../../../../../docs/SPEC.md#52-websocket)与[第 8 节](../../../../../../docs/SPEC.md#8-presencepush-和-broadcast)，多进程语义见 [kxed-presence 的成员跟踪](../../../../../../capabilities/presence/README.md#成员跟踪)。
