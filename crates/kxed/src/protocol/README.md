# TCP 与 UDP 的监听和调用

业务服务和客户端都从 `kxed::net` 导入。在应用里接收入站连接用 `App`，主动联系其他系统用客户端。客户端需要异步运行时，可以单独使用。

| 要做什么 | 入口 | 需要提供 |
| --- | --- | --- |
| 每条连接处理连续多帧 | `App::tcp(name, TcpService::new(handler))` | 接收 `Tcp` 的处理函数，按协议选择分帧方式 |
| 每个数据报处理一次 | `App::udp(name, UdpService::new(handler))` | 接收 `Udp` 的处理函数，校验来包并限制回复 |
| 让外部调用方访问 Procedure | `TcpService::procedures()`、`UdpService::procedures()` | 遵循[传输契约](../../../../docs/reference/SPEC.md#6-业务-tcp-和业务-udp)的客户端 |
| 复用一条连接并行请求，另收服务端推送 | [`TcpClientSession` 或 `TcpClient`](#出站-tcp-长连接) | 编解码器工厂、关联 ID 的提取规则、推送接收端 |
| 调用采用数据报协议的服务 | [`UdpRpcClient`](#出站-udp-请求) | 编解码器、关联 ID、允许的发送次数与每次等待时间 |

HTTP 入口另见[独立监听](../../../../docs/reference/HTTP.md#独立-http-监听)。浏览器长连接见 [WebSocket](../../../../docs/reference/WEBSOCKET.md)。业务协议的端口独立于集群内部通信。

## 注册具名监听

1. 给每个同协议服务起不同的名字。用 `with_bind_addr` 显式指定地址，或配 `server.tcp.listeners.<name>.bind`、`server.udp.listeners.<name>.bind`。两者都省略时使用该协议的默认地址。多个监听要分配不同端口。
2. 在允许公网连接的进程启动服务。`worker` 和 `server.public.enabled = false` 会跳过业务 TCP 与 UDP。端口填 0 时，用 `Running::tcp_addr(name)` 或 `udp_addr(name)` 查看实际地址。
3. 对端按相同协议发包。TCP 的 `recv().await?` 返回 `None` 时退出读取循环。UDP 用 `bytes()` 读取本次数据报，`reply_bytes` 回给来源地址。成功入队只表示本端接收了发送请求。

TCP 默认先写 4 字节小端无符号长度，再写载荷。`with_codec` 可替换编解码器。`with_max_frame_len` 针对包含长度等开销的整帧，解码后载荷仍受 `MAX_TCP_PAYLOAD` 限制。见[自定义分帧工程](../../../../examples/custom-tcp-framer/README.md)。

UDP 处理函数并发满时会丢弃新包。未绑定来源的普通回复总量不超过入站数据报的 3 倍。业务先确认对端身份，再调用 `bind(uid)` 接收[用户推送](../../../runtime/docs/PRESENCE.md)。来源地址本身不能证明用户身份。

### 用 Procedure 处理请求

| 服务 | 请求 | 结果边界 |
| --- | --- | --- |
| TCP | 第一帧为 `auth`，可携带 Bearer。其后按 `corr` 区分 `call` 与 `cancel` | 一条连接最多并行 64 个调用。回复可乱序，调用中的 `corr` 不能复用。重新认证切换主体会结束原有调用 |
| UDP | 每包一个 CBOR 请求，字段为 `corr`、`name`、`input` | 只适合公开、幂等的单值调用。无法解码时不回复。流式结果不能通过一个数据报返回 |

UDP 按来源 IP、`corr` 和过程名缓存已生成的回复。相同键的重发可能直接拿到缓存，输入不同也不要复用键。并发重发、缓存过期、实例切换与重启都可能让业务再次执行，写入必须自行去重。

## 出站 TCP 长连接

`TcpClientSession::connect` 建立单次会话。需要断线后自行恢复连接时使用 `TcpClient::spawn`。两者都返回一个客户端句柄和一个推送接收端。`spawn` 立即返回，在首次调用前可用 `wait_connected().await` 等到可用连接。若对端可能长时间离线，为这次等待设置业务期限。

### 配对乱序回复

以[行协议测试](tcp/client/tests/mod.rs)为例，发送 `REQ:1:alpha`、`REQ:2:beta`。即使先收到 `RESP:2:ok-beta`，第二个调用也能拿到自己的响应。没有匹配请求的 `PUSH:hello` 单独进入推送队列。

1. 提供能创建 `kxed::net::codec::Decoder` 和 `Encoder` 实现的工厂。读写两侧分别创建实例。行协议可传 `LinesCodec::new`，生产环境应按协议设置帧长上限。
2. 实现 `TcpFrameCorrelator<Req, Resp>`。`request_id` 与 `response_id` 提取相同类型的关联 ID。`submit` 缺 ID 会返回 `MissingCorrelationId`，同一会话有相同 ID 在等待时返回 `DuplicateCorrelationId`。
3. 持续消费推送接收端。没有 ID 或已经找不到等待者的回复也会进这个队列。队列满会阻塞后续读取，丢弃接收端后再来推送会使转发或读取循环退出。
4. 对需要回复的帧调用 `submit(request).await`。心跳等单向帧调用 `send_one_way`，或用 `session.writer().send(..)`。单向发送等待写出，不占用响应窗口。

### 如何处理提交结果

| `TcpSubmitOutcome` | 本端已知的事实 | 后续动作 |
| --- | --- | --- |
| `Response(reply)` | 收到匹配关联 ID 的回复 | 继续判断业务是否成功 |
| `NotSent` | 没有可用会话或写出前已停止接收 | 确认连接恢复，再按业务期限提交 |
| `Unknown(Some(late))` | 写出后等待超时，会话仍可收取迟到回复 | 先调 `late.wait().await`。收到 `Some(reply)` 正常处理，`None` 时查业务记录 |
| `Unknown(None)` | 写出发生错误、等待中断，或没有可用宽限期 | 无法断定对端有没有执行。用幂等键查结果，避免直接重复扣款或创建 |

响应计时从写出成功开始，等待并发名额和写队列的时间另算。宽限期内关联 ID 和窗口名额可能仍被占用。调用方主动取消等待也不能证明请求未送达。让关联 ID 在迟到帧可能到达期间保持唯一。

### 重连与关闭

`TcpClient::spawn_with_hooks` 在每次连接后先运行 `on_connected`，可在这里登录。钩子成功后连接才对外可用，失败会关闭会话并退避重连。钩子应自行约束耗时。重连只恢复连接，不会回放之前的请求。

显式调用 `client.close().await` 停止重连，有活跃会话时可执行 `on_logout`。独立会话用 `close_with_logout` 或 `close`。等到 `session.closed().await` 只说明会话断开，未确认的业务操作仍需核对。

| `TcpClientOptions` | 默认值 | 作用 |
| --- | --- | --- |
| `connect_timeout`、`response_timeout` | 5 秒、10 秒 | 单次建连和写出后的等待期限 |
| `late_response_grace`、`logout_timeout` | 20 秒、3 秒 | 迟到回复的保留时间和退出钩子的最长等待。宽限期设 0 时超时后不再保留等待者 |
| `max_in_flight` | 64 | 每条会话等待回复的名额，满额时后续请求等待 |
| `write_queue_capacity`、`push_queue_capacity` | 各 256 | 按帧数限制队列。编码层仍应限制单帧字节数 |
| `nodelay` | `true` | 尝试开启 `TCP_NODELAY` |
| `reconnect_policy` | 初始 1 秒，基准最多 30 秒，抖动 25% | `TcpReconnectPolicy` 在指数退避基准上增加或减去抖动。连接初始化成功后重置失败次数 |

## 出站 UDP 请求

`UdpRpcClient::connect(target, codec, options)` 固定一个对端，默认选择同地址族的临时本地端口。用 `with_local_bind` 固定本地地址。克隆后的客户端共用套接字、关联 ID 和并发窗口。释放最后一个句柄会停止收包任务。

实现 `UdpRpcCodec<Req, Resp>`，让 `encode` 把 ID 与请求编码为 `Bytes`，`decode` 从回包恢复 `(id, response)`。客户端按 ID 投递。没有匹配者的回包会被忽略。解码失败只记录警告，等待中的调用可能继续重发。

| 调用方式 | 何时使用 | 发送行为 |
| --- | --- | --- |
| `call(&request)` | 编解码器的 `Id = u64`，允许重发 | 自动分配 ID。默认含首次共发至多 6 次，每次等 500 毫秒 |
| `call_once_for(&request, timeout)` | 同样使用 `u64`，只想发一次 | 一次发送，超过期限返回 `Timeout`。仍可能是对端执行后丢失回复 |
| `call_with_id(id, &request, attempts, wait_per_attempt)` | 使用自定义 ID 或覆盖单次策略 | 同一包原样重发，`attempts` 至少为 1。与在途请求重名返回 `DuplicateCorrelationId` |

`UdpRpcOptions` 默认允许 1024 个在途调用，报文上限为 65,507 字节。编码失败返回 `Codec`，超限在发送前返回 `DatagramTooLarge`。并发已满时先等名额。`Timeout { attempts, waited }` 的 `waited` 仅含各次等待预算之和，排队和发送时间另算。

取消或超时后会释放等待槽，可用 `in_flight()` 核对。[数据报测试](udp/client/tests.rs)覆盖首次丢包后重发、取消释放和仅发送一次。需要验证自己的协议时，在服务端按关联 ID 记录收包与处理次数，区分重发和重复执行业务。

## 在仓库中验证

以下测试使用本地临时端口，服务端由用例启动。

```bash
cargo test --locked -p kxed --lib protocol::tcp::client::tests
cargo test --locked -p kxed --lib protocol::udp::client::tests
```

[主包入口](../../README.md) · [配置参考](../../../../docs/reference/CONFIGURATION.md) · [容量限制](../../../../docs/reference/LIMITS.md#12-http长连接与网络传输)
