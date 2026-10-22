# channels：客户端订阅协议

浏览器自己申请订阅 topic，服务端按 `App::channel` 的规则判定是否放行。放行后，`broadcast` 到这个 topic 的 Event 照常送达，连接发出的 whisper 转给同 topic 的其他连接。

- `mod.rs`：`kxed::net::channels()` handler 与 `channels_script`。
- `frames.rs`：控制帧的解析与编码，fuzz target `channel_request` 经它进入。
- `app.rs`：`App::channel` 登记规则、`App::allow_whisper` 登记 whisper 模式，两者同在 `crates/kxed/src/topic/channels.rs` 的规则表。
- `whisper.rs`：上行 `whisper` 帧的转发。只转发本连接经 channels 订阅成功、且匹配 `App::allow_whisper` 模式的 topic（模式与规则同在 `ChannelRules`），`data` 至多 4 KiB，按连接（滑动 1 秒 10 帧）与按 topic（本进程固定 1 秒 50 帧）限速，转发是排除发送者的 `broadcast`，信封 `kind` 是保留 Event 名 `kxed.whisper`。
- `presence/`：presence channel。第一段是 `presence` 的 topic 订阅成功后，带身份的连接按 `Identity::uid()` 登记为成员（`App::presence_info` 给出成员 `info`），`PresenceFrames` 把 Presence 的成员变化投给本机订阅者；`text.rs` 生成帧文本，`resync.rs` 给收不下 diff 的连接改发全量。
- `client.js`：浏览器客户端 `KxedChannels`，由 `channels_script` 原样提供；`join(topic)` 返回带 `here`、`joining`、`leaving` 的成员表，`whisper(topic, event, data)` 与 `onWhisper(event, listener)` 收发 whisper。

## 身份复查

带身份的连接按 `Identity::uid()`（`<guard>:<subject>`）登记，所属 guard 上的 `revoke(subject, RevokeScope::All)` 与 `disconnect_user` 立即以 close code 4001 关闭它，另一个 guard 的同名 subject 不受影响。登出、按会话、设备或 `Except` 撤销与闲置到期分不出是哪条连接，由 handler 每秒复查一次发现：经 `IdentityRevalidation` 以 `Initiator::Server` 调用 `is_identity_valid`，不延长闲置期限。复查时刻按认证会话散列错开，同一会话的多条连接在同一时刻复查，`AuthPlugin` 在进程内把 50 毫秒内开始的同会话复查合并成一次存储读取，撤销最迟在一个间隔加这 50 毫秒与一次读取内生效；连接正在处理别的帧而错过的复查合成一次，回到循环时立即执行，之后仍按原相位。身份失效时先退出全部 topic（presence 成员随之离开）、解除登记，再发 `{"type":"unauthorized"}` 并关闭连接，`KxedChannels` 收到后不重连，按 `onClosed(4001, "unauthorized")` 交给应用。匿名连接不复查。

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
| `{"type":"presence_state","topic":"presence.room.1","members":[{"id":"user:alice","info":{..}}],"truncated":false}` | 每次订阅成功后发给这条连接；订阅期间这条连接收不下 diff 时也会再收到一帧（见下文）。`members` 每个 uid 一项、按 uid 字节序，装不进一帧或超过 1024 个时 `truncated` 为 `true` |
| `{"type":"presence_diff","topic":"presence.room.1","joins":[{"id":"user:bob","info":null}],"leaves":[]}` | uid 在这个 topic 的第一条连接登记（不论在哪个进程）时进 `joins`，最后一条连接撤销或它所在的进程离开 membership 时进 `leaves` |

`id` 是成员的 subject，`info` 是 `App::presence_info` 的返回值，没有登记时为 `null`。Presence 把一次操作（进程离开、对端快照、连接关闭）的变化在每个 topic 合成一个 diff，同一 uid 先离开后加入时两边各有一项，客户端先应用 `leaves` 再应用 `joins`；超过一帧（64KiB）时切成多帧，`leaves` 全部在 `joins` 之前。diff 可能早于全量帧到达，客户端先缓存，收到全量后按序重放。

错过的 diff 无法补发，以下三种情况改发一帧 `presence_state`，连接不关闭：这条连接的发送队列或进程出站字节预算收不下 diff；一个 diff 的各帧合计超过连接的公平份额（256KiB）；Presence 的投递积压超限、丢弃了这个 topic 的增量。全量立即入队失败时，这条连接等出站预算，等待期间跳过后续 diff，等到后按那一刻的成员表发全量，被跳过的变化都在其中；等满 `OUTBOUND_STALL_LIMIT`（120s）仍收不下才按慢读关闭。全量之后到达的 diff 可能与它重叠，`KxedChannels` 按成员 id 应用，结果不变，`here` 回调会再触发一次。超过 1024 个成员的房间，重同步得到的全量与首次订阅时一样是截断的，客户端整体替换后其余成员要等各自再有变化才出现；这类房间不把帧里的成员表当作完整名单，处理方式见 [扩容指南的跨进程结局](../../../../../../docs/SCALING.md#跨进程才出现的结局)。只有 WebSocket 连接收到这些帧，自定义 `Ws` handler 加入 `presence.` 开头 topic 的连接也在其中。

写法、帧格式与浏览器客户端见 [WebSocket 教程的频道与浏览器客户端](../../../../../../docs/guide/03-websocket.md#频道与浏览器客户端)，合同见 [SPEC 第 5.2 节](../../../../../../docs/SPEC.md#52-websocket)与[第 8 节](../../../../../../docs/SPEC.md#8-presencepush-和-broadcast)，多进程语义见 [kxed-presence 的成员跟踪](../../../../../../capabilities/presence/README.md#成员跟踪)。
