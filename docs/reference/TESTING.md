# 集成测试

[参考手册](README.md)

启用 `testing` 后，用 `TestApp::start(app).await?` 在测试进程中启动完整应用。HTTP、WebSocket、TCP 和 UDP 客户端会连接真实的本地端口。测试结束时调用 `app.shutdown().await?`，让测试同时检查停机错误。

| 要验证的行为 | 入口 |
| --- | --- |
| 路由、中间件、Cookie、错误响应 | [HTTP 请求](#http-请求与断言) · [登录身份](#以用户身份发请求) |
| 延迟工作、重试和事件 | [控制时间](#控制时间) · [执行 Task](#执行-task) · [推送断言](#eventbroadcast-与-push-断言) |
| 过程内部校验或流式输出 | [直接调用](#直接调用-procedure) |
| 握手、分帧和数据报 | [WebSocket](#websocket) · [TCP 与 UDP](#业务-tcpudp-与-cli-命令) |
| 真正的命令进程、信号和节点重启 | [多进程](#并行与多进程) · [进程测试](../../tests/runtime/README.md) |

## 选择测试配置

未传 `App::config` 时，`TestApp::start` 使用 `kxed::testing::config()`，不读取配置文件和环境变量。Fabric、HTTP、TCP、UDP 均使用回环临时端口。显式传入 `App::config(loader)` 后，测试会原样使用这个加载器。需要读取测试配置目录又想保留临时端口时，先调用 `kxed::testing::ephemeral(loader)`。

只有启用 `task-sqlite` 时，`config()` 和 `ephemeral(loader)` 才会把 Task 的默认文件地址改成 `sqlite::memory:`。这个[测试默认值](../../crates/kxed/src/server/public_config.rs)不会覆盖显式配置，也不会阻止[复用业务库](../../crates/runtime/docs/TASK-STORAGE.md#复用业务库)。若未启用 `task-sqlite`，未指定 Task 后端和地址，也没有可复用的业务库，普通任务就在进程内存中运行。

| 测试目标 | 配置与判据 |
| --- | --- |
| 普通任务只在当前进程执行 | 用默认测试配置。若已配置业务库但仍要隔离 Task，可将 `tasks.storage.backend` 显式设为 `"memory"`，此时存储 URL 不生效 |
| 事务内提交 | 让业务和 Task 使用同一测试库。以 PostgreSQL 为例，启用 `seaorm-postgres` 和 `task-postgres`，只指定 `database.url`。SQLite 用同一个临时文件，两个连接池即使都写 `sqlite::memory:` 也各有一份库。分别断言提交后可见、回滚后不可见，见[事务记录测试](../../crates/kxed/src/testing/record_tests.rs) |
| 持久事件订阅或重启后恢复 | 给 `tasks.storage.url` 指定测试专用的持久库并启用对应驱动。不要保留 `backend = "memory"`。进程内存与内存 SQLite 都会被 `#[on(E, durable)]` 的预检拒绝 |

测试连接了意料之外的库时，先检查传给 `App::config` 的加载器、编译特性和显式覆盖项。可对照[临时端口与存储默认值测试](../../crates/kxed/src/tests/config/task_storage.rs)。需要保留业务库、隔离任务库时，显式覆盖 `tasks.storage.url`，并使用不同的测试文件或命名空间。

需要记录 Outbox、同时停用后台投递时，启用 `domain-events` 并导入 `kxed::testing::TestConfigExt`。测试 Mesh 通信时用 `loader.without_domain_events()` 保留 Mesh。连 Mesh 也要关闭时，启用 `mesh` 并用 `loader.without_mesh_and_domain_events()`。

将返回的加载器传给 `App::config`。应用在预检和启动时只为已注册或声明的插件将 `domain_events.enabled` 或 `mesh.enabled` 设为 `false`。手工写入未注册插件的配置仍会报错。插件自身的 `with_config` 仍优先，见[预设用例](../../crates/kxed/tests/domain_events_preset.rs)。

预设只停用当前应用的后台投递。测试应使用独立的 Outbox 和 Redis 命名空间。写入事件仍会发送唤醒通知，共用 Outbox 的其他进程仍可投递；显式调用投递或重放也能外发。

## HTTP 请求与断言

1. 用 `app.get(path)`、`post`、`put`、`patch`、`delete` 或 `request(method, path)` 创建 `TestRequest`。前五种方法各有 `*_json` 形式。
2. 按需调用 `header`、`with_token`、`with_basic_auth`、`idempotency_key`、`query`、`json`、`form`、`body` 或 `with(|builder| ..)`。
3. 用 `.await` 取得 `TestResponse`，逐项断言状态码和响应内容。

<!-- 不编译：片段依赖测试里启动的 app 与路由 -->
```rust,ignore
app.get("/welcome").await.assert_status(200);
app.post_json("/orders", &json!({ "name": "lamp" }))
    .await
    .assert_status(201)
    .assert_json(json!({ "data": { "name": "lamp" } }))
    .assert_json_path("/data/id", 1);
```

| `TestResponse` 方法 | 作用 |
| --- | --- |
| `assert_status(code)`、`assert_success()`、`assert_redirect(location)` | 断言精确状态码、任一 2xx 成功状态码，或 3xx 且 `Location` 头匹配（客户端默认不自动跟随重定向） |
| `assert_json(value)`、`assert_json_path(pointer, value)` | 子集匹配 JSON 对象字段（数组按等长位置比对），或按 RFC 6901 JSON Pointer 精确断言单值 |
| `assert_error_code(code)`、`assert_validation_error(field)` | 断言 `ErrorBody` 的 `error` 机器码，或断言返回 422 且指定 `field` 存在校验违规 |
| `assert_header(name, value)`、`assert_header_present(name)`、`assert_no_header(name)` | 断言响应头精确取值、存在或不存在；`header(name)` 读取首个同名响应头字符串 |
| `assert_see(text)`、`assert_dont_see(text)` | 断言响应文本包含或不包含子串（与 Livecell `LiveTest` 同名同义） |
| `json::<T>()`、`json_path::<T>(pointer)`、`text()`、`bytes()`、`json_redacted(&[pointer])` | 解码完整载荷或指定 JSON Pointer 子节点，读取文本/字节，或将动态字段替换为 `"[redacted]"` 供快照测试使用 |
| `diagnosis()` | 返回常见 4xx 拒绝（缺认证、CSRF/跨源、密码二次确认、422 违规字段、限流等待等）的可读归因说明 |

SSE 响应用 `send().await` 逐块消费，设置测试期限并在收到预期事件后关闭流。只有能正常结束的响应才适合交给 `TestResponse::read(response).await` 读取整个正文。断言失败时除响应状态码与截断正文外，还会附带 `diagnosis:` 行。

## 以用户身份发请求

`app.client()` 返回与 `TestApp` 共享连接池的匿名 `TestClient`。需要携带默认请求头、登录身份或 Cookie 会话时使用下列构造方法：

| 构造方法 | 认证与请求头机制 | 所需 Feature |
| --- | --- | --- |
| `app.acting_as(principal).await` | 在默认 guard 签发真实可撤销会话 Token（`acting_as_on` 指定 guard，`acting_as_from` 附来源 IP/UA） | `auth` |
| `app.acting_as_sso(&claims)` | 用 `StatelessSsoClaims` 签发携带用户、租户、成员角色和有效期的测试 Cookie，子站照常验签、核对吊销并执行授权。启用 Mesh 但未启动 Hub 的测试中，设 `fly.accounts.sso.revocation.mode = "off"`。未启用 Mesh 时，默认模式跳过远端核对 | `livecell-fly` |
| `app.client().with_token(token)`、`with_header(name, value)` | 为客户端所有后续请求注入 `Authorization: Bearer <token>` 或默认请求头（单次 `.header(..)` 可覆盖） | 无 |
| `app.session_client()` | 独立维护 Cookie 罐并自动附带同源 `Origin` 头（通过 `SecurityPlugin` CSRF 检查） | 无 |

## 控制时间

`app.clock()` 返回进程级虚拟时钟 `TestClock`（控制 `ctx.now()`，停机或 `Drop` 时自动恢复系统时钟；独立插件测试可用 `TestClock::new()`）：

| 方法 | 作用 |
| --- | --- |
| `freeze()`、`travel(duration)`、`travel_to(time)` | 冻结当前时刻、相对前移时长，或跳转到任意指定时刻 |
| `travel_back()`、`now()` | 恢复真实系统时钟并解除冻结，或读取当前应用时间 |
| `app.sync_cron_clock().await` | 将持久 Cron 计划游标按时钟偏移同步拨动，触发积压补跑（旧 `CronHandle` 随之换代失效） |

<!-- 不编译：片段依赖测试里启动的 app 与 auth 路由 -->
```rust,ignore
let user = app.acting_as(AuthPrincipal::new("7")).await;
user.get("/me").await.assert_status(200);
app.clock().travel(Duration::from_secs(8 * 86_400));
user.get("/me").await.assert_status(401);
```

- **受虚拟时钟驱动**：签名 URL / Token 过期、认证记录与 JWT `exp`/`nbf`、内存与 SQL Session 过期、进程内 `RateLimiter`、延迟 Task 到期与重试退避。
- **仍走真实单调时钟（测试中请配短超时）**：Task 存储租约与保留期、Redis 限流、`SecurityPlugin` 的全局请求限流、Redis Session 过期及原生 Tokio 定时器。

## Task 提交断言

`app.submissions::<T>()` 返回启动以来本进程成功准入的 `Submission<T>` 列表（含 `input`、`priority`、`run_at`、`key`、`deadline`、`exclusive` 与 `unique`；若只想测入队不想执行 handler，可在测试配置设 `tasks.execution.enabled = false`）：

| 断言方法 | 作用 |
| --- | --- |
| `assert_submitted::<T>(\|submission\| ..)` | 断言至少有一条 `T` 任务提交满足闭包条件（失败时以 JSON 打印实际记录，`T` 无需实现 `Debug`） |
| `assert_submitted_times::<T>(n)` | 断言 `T` 恰好提交了 `n` 次 |
| `assert_nothing_submitted()` | 断言没有任何任务被提交 |

事务内 `.within(..)` 提交需等事务提交并被领取后才进入记录，断言前可配合 `app.wait_until(..)` 等待。

## Event、broadcast 与 push 断言

`app.emitted::<E>()`、`app.broadcasts::<E>(topic)` 与 `app.pushes::<E>(uid)` 按发生顺序记录本进程发出的领域事件、房间广播与单用户推送（即使当前无客户端连接也照常记录）：

| 断言方法 | 作用 |
| --- | --- |
| `assert_emitted::<E>(\|e\| ..)`、`assert_emitted_times::<E>(n)`、`assert_nothing_emitted()` | 断言服务端 `ctx.emit` 领域事件的发布内容与次数 |
| `assert_broadcast::<E>(topic, \|e\| ..)`、`assert_broadcast_times::<E>(topic, n)`、`assert_nothing_broadcast()` | 断言向指定 `topic` 投出的广播事件 |
| `assert_pushed::<E>(uid, \|e\| ..)`、`assert_pushed_times::<E>(uid, n)`、`assert_nothing_pushed()` | 断言向指定用户 `uid` 推送的事件 |

<!-- 不编译：片段依赖测试里启动的 app 与 OrderShipped 声明 -->
```rust,ignore
app.post("/orders/7/ship").await.assert_status(204);
app.assert_broadcast::<OrderShipped>("orders:7", |shipped| shipped.order == 7);
app.assert_pushed::<OrderShipped>("buyer-7", |shipped| shipped.order == 7);
```

## 执行 Task

| 方法 | 作用 |
| --- | --- |
| `drain_tasks().await` | 等待当前所有已到期任务（含派生子任务与已触发 Cron）执行完毕，返回增量统计 `DrainReport { succeeded, failed, dead }` |
| `perform(task).await` | 立即提交单个任务并等待终态返回 `Arc<TaskOutcome<..>>`（超时或被拒则 panic） |
| `tasks()?` | 获取本进程 `TaskService` 句柄，用于手动触发 Cron、查看积压或暂停队列 |

<!-- 不编译：片段依赖测试里启动的 app 与 Report 声明 -->
```rust,ignore
let schedule = app.app().schedule_cron("0 0 0 1 1 * 2099", Report).await?;
let id = app.tasks()?.trigger_cron(schedule.id()).await?;
let outcome = app.app().lookup_task::<Report>(id).await?.outcome().await?;
```

## 直接调用 procedure

`TestApp::call(name, input)` 调用单值过程，返回 `serde_json::Value`。`TestApp::subscribe(name, input)` 获取 `WireItem { value, seq, epoch }` 流。混用会返回 400。两者都使用 `Origin::Local`、HTTP 能力和无凭据会话，不扣减外部入口配额。`acting_as` 得到的客户端身份不会自动传给这两个调用。需要验证登录、限流或路径参数覆盖时，直接请求相应 HTTP 或 WebSocket 入口。

<!-- 不编译：示例依赖测试里定义的 procedure 名与输入类型 -->
```rust,ignore
let value = app.call("orders.show", serde_json::json!({ "id": 1 })).await?;
let mut stream = app.subscribe("orders.ticks", ()).await?;
```

## WebSocket

`app.ws(path)` 携带同源 `Origin` 建立原始 WebSocket 连接并返回 `TestWs`（单次接收超时 5 秒）：

握手需要带 `Authorization` 等请求头时用 `app.ws_with(path, headers)`。服务端拒绝握手时两者返回 `TestWsError::Rejected`，里面有状态码和响应体。要验证未登录被拒，就匹配这个变体。

| `TestWs` 方法 | 作用 |
| --- | --- |
| `send_text`、`send_binary`、`send_json(&value)` | 发送文本、二进制或 JSON 数据帧 |
| `recv_text()`、`recv_binary()`、`recv_json::<T>()` | 自动跳过 ping / pong 控制帧，读取下一条数据帧 |
| `assert_receive_json(value).await`、`assert_no_frame().await` | 子集匹配下一条 JSON 帧，或断言 200ms 内无任何下行数据帧 |

### 业务 TCP、UDP 与 CLI 命令

除 HTTP 与 WebSocket 外，`TestApp` 与 `App` 还提供原生二进制监听与运维子命令的进程内测试入口：

| 入口方法 | 返回类型 | 作用 |
| --- | --- | --- |
| `app.tcp(name).await?` | `TestTcp` | 默认按 4 字节小端长度加正文分帧。`recv` 最多等 5 秒，对端关闭时返回 `None`。自定义协议用 `into_stream()` 取原始连接 |
| `app.udp(name).await?` | `TestUdp` | 绑定本地临时端口并对准 `App::udp(name, ..)`。`recv` 最多等 5 秒，用 `socket()` 查看底层套接字 |
| `app.wait_until(desc, \|app\| ..).await` | `()` | 轮询等待异步副作用（如 `.within(&txn)` 提交后的事件派发）满足条件，超时打印 `desc` |
| `App::call(argv).await` | `CommandOutcome` | 不启动常驻端口直接执行 CLI 子命令，支持链式 `assert_success()`、`assert_code(code)`、`assert_stdout_contains(text)`、`assert_stderr_contains(text)` 与 `json::<T>()` |

## 并行与多进程

同一进程中的 `TestApp` 会排队，前一个应用停机或被释放后才能启动下一个。验证多实例协作时，在 Unix 上用 `TestCluster::builder(binary)` 启动独立进程。进程内的提交记录、事件记录和 `TestClock` 不会传播给它们。

1. 默认启动两个节点，`nodes(n)` 改变数量，`env(key, value)` 可覆盖传给各进程的监听、种子和存储配置。[测试集群](../../crates/kxed/src/testing/cluster.rs)默认用 `KXED__TASKS__STORAGE__URL` 给各节点指向同一个临时 SQLite 文件的绝对路径。目标程序须启用 `task-sqlite`，也可以改用已编入驱动的共享库。若程序显式选择 `memory`，只覆盖 URL 无法切换后端。
2. 多节点启动时，第一个节点会在其他节点就绪后重启一次。`start().await?` 返回后再读取 `node(index)`，并在各节点调用 `wait_live_nodes(index, expected, timeout)`，确认成员已经互见。
3. `stop` 暂停进程，`resume` 恢复。`kill` 后该节点的地址为 `None`。`restart` 重启后重新读 PID 和地址。按 `log_path(index)` 查本节点的合并日志，重启会追加到同一文件。
4. 使用共享 SQLite 时，测试进程自身不要打开同一个库。暂停工具会避开持写锁的瞬间，若返回 `TimedOut` 或 `NotFound`，目标仍在运行。测试结束释放集群会清理子进程，若要检查优雅退出，应在释放前单独验证信号和退出码。

见[冻结、恢复与重启用例](../../crates/smoke/tests/cluster.rs)和[独立进程测试说明](../../crates/smoke/README.md)。
