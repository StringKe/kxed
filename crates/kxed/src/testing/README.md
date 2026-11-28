# 集成测试客户端（`kxed::testing`）

在 `kxed` 主包开启 `testing` feature 后，`kxed::testing::TestApp::start(app)` 可在回环临时端口上启动完整应用实例，支持免公网端口发送 HTTP / Procedure / WebSocket 请求、推进虚拟时钟，并直接断言后台任务提交与事件广播。

## HTTP 请求与断言

`app.get(path)`、`post`、`put`、`patch`、`delete`、`request(method, path)` 及对应的五个 `*_json` 方法均返回 `TestRequest`（支持链式附加 `header`、`with_token`、`with_basic_auth`、`idempotency_key`、`query`、`json`、`form`、`body` 或 `with(|builder| ..)`），`.await` 后得到可连续链式断言的 `TestResponse`：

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

SSE 流式响应可先调 `send().await` 逐块消费，也可交给 `TestResponse::read(response).await` 复用上表断言。断言失败时除打印响应状态码与截断正文外，会自动附加 `diagnosis:` 行。

## 以用户身份发请求

`app.client()` 返回与 `TestApp` 共享连接池的匿名 `TestClient`。需要携带默认请求头、登录身份或 Cookie 会话时使用下列构造方法：

| 构造方法 | 认证与请求头机制 | 所需 Feature |
| --- | --- | --- |
| `app.acting_as(principal).await` | 在默认 guard 签发真实可撤销会话 Token（`acting_as_on` 指定 guard，`acting_as_from` 附来源 IP/UA） | `auth` |
| `app.create_account(username, password).await` | 在 `with_accounts()` 账户表中创建带安全戳的账户并返回 `AuthPrincipal` | `auth` + 任一 `seaorm-*` |
| `app.client().with_token(token)`、`with_header(name, value)` | 为客户端所有后续请求注入 `Authorization: Bearer <token>` 或默认请求头（单次 `.header(..)` 可覆盖） | 无 |
| `app.session_client()` | 独立维护 Cookie 罐并自动附带同源 `Origin` 头（通过 `SecurityPlugin` CSRF 检查） | 无 |

使用内置 `AuthPlugin::new().with_accounts()` 时，账户校验要求带安全戳，须先调用 `create_account` 再交给 `acting_as`：

<!-- 不编译：片段依赖测试里启动的、注册了 with_accounts() 的 app -->
```rust,ignore
let alice = app.create_account("alice", "correct horse battery").await;
let user = app.acting_as(alice).await;
user.get("/me").await.assert_status(200);
```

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
- **仍走真实单调时钟（测试中请配短超时）**：Task 存储租约与保留期、Redis 限流、全局 `tower_governor` 限流、Redis Session 过期及原生 Tokio 定时器。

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

`app.call(name, input)` 与 `app.subscribe(name, input)` 以进程内 `Origin::Local`（不扣减外部限流配额）走完整 8 步安全流水线，返回 `serde_json::Value` 或 `WireItem { value, seq }` 流：

<!-- 不编译：示例依赖测试里定义的 procedure 名与输入类型 -->
```rust,ignore
let value = app.call("orders.show", serde_json::json!({ "id": 1 })).await?;
let mut stream = app.subscribe("orders.ticks", ()).await?;
```

## WebSocket

`app.ws(path)` 携带同源 `Origin` 建立原始 WebSocket 连接并返回 `TestWs`（单次接收超时 5 秒）：

| `TestWs` 方法 | 作用 |
| --- | --- |
| `send_text`、`send_binary`、`send_json(&value)` | 发送文本、二进制或 JSON 数据帧 |
| `recv_text()`、`recv_binary()`、`recv_json::<T>()` | 自动跳过 ping / pong 控制帧，读取下一条数据帧 |
| `assert_receive_json(value).await`、`assert_no_frame().await` | 子集匹配下一条 JSON 帧，或断言 200ms 内无任何下行数据帧 |

### 业务 TCP、UDP 与 CLI 命令

除 HTTP 与 WebSocket 外，`TestApp` 与 `App` 还提供原生二进制监听与运维子命令的进程内测试入口：

| 入口方法 | 返回类型 | 作用 |
| --- | --- | --- |
| `app.tcp(name).await` | `TestTcp` | 连接 `App::tcp(name, ..)` 监听端口，提供带 5 秒超时的字节流与帧读写 |
| `app.udp(name).await` | `TestUdp` | 绑定本地临时端口并对准 `App::udp(name, ..)` 监听地址收发数据报 |
| `app.wait_until(desc, \|app\| ..).await` | `()` | 轮询等待异步副作用（如 `.within(&txn)` 提交后的事件派发）满足条件，超时打印 `desc` |
| `App::call(argv).await` | `CommandOutcome` | 不启动常驻端口直接执行 CLI 子命令，支持链式 `assert_success()`、`assert_code(code)`、`assert_stdout_contains(text)`、`assert_stderr_contains(text)` 与 `json::<T>()` |

## 并行与多进程

单个进程同一时刻只运行一个 `App`：同一测试二进制内的多个 `TestApp` 自动排队串行运行，使用 `cargo nextest` 时每个用例独立进程并行无锁。上述提交、事件记录与 `TestClock` 仅作用于当前测试进程，不影响 `TestCluster` 拉起的外部子进程。
