# kxed::testing

`kxed` 的 `testing` feature 打开这里的测试工具，只给测试用。`TestApp::start(app)` 在回环临时端口上启动完整的 `App`，测试经它发 HTTP、WebSocket、TCP、UDP 请求，控制应用读到的时间，并断言 handler 提交了哪些 Task、发布了哪些 Event。

## HTTP 请求与断言

`app.get(path)`、`post`、`put`、`patch`、`delete`、`request(method, path)` 与五个 `*_json` 方法都返回 `TestRequest`，`.await` 后得到读完响应体的 `TestResponse`。`*_json` 带 `Accept: application/json`，写入类方法把 `body` 编成 JSON 请求体。

<!-- 不编译：片段依赖测试里启动的 app 与路由 -->
```rust,ignore
app.get("/welcome").await.assert_status(200);
app.post_json("/orders", &json!({ "name": "lamp" }))
    .await
    .assert_status(201)
    .assert_json(json!({ "data": { "name": "lamp" } }))
    .assert_json_path("/data/id", 1);
```

| 方法 | 作用 |
| --- | --- |
| `assert_status(code)` | 状态码相等 |
| `assert_json(value)` | 响应体包含 `value`：对象只比写出的键，数组按位置比且长度相同 |
| `assert_json_path(pointer, value)` | RFC 6901 JSON Pointer 处的值相等，不存在也失败 |
| `assert_error_code(code)` | `AppErr::with_code` 写进响应体 `error` 字段的错误码相等 |
| `assert_header(name, value)` | 响应头相等 |
| `assert_see(text)`、`assert_dont_see(text)` | 响应体包含或不包含 `text`，与 Livecell `LiveTest` 同名同义 |
| `assert_redirect(location)` | 状态码是 3xx 且 `Location` 头等于 `location` |
| `json::<T>()`、`text()`、`bytes()` | 读响应体 |
| `json_redacted(&[pointer])` | 把指定位置换成 `"[redacted]"`，给快照用 |

断言方法返回 `&Self`，可以连续写。断言失败时 panic，消息里有期望值、状态码和截断到 2048 字节的响应体，位置指向测试里的调用行。测试客户端不跟随重定向，3xx 原样交给断言；要看跳转后的页面，再按 `Location` 发一次请求。

`TestRequest` 上有 `header`、`with_token`、`with_basic_auth`、`query`、`json`、`form`、`body`，与出站请求 `HttpRequest` 同名同参；其他 reqwest 选项（如单请求超时）用 `with(|builder| ..)` 改底层 builder。SSE 这类流式响应用 `send().await` 拿到未读响应体的 `reqwest::Response` 逐块读，读完后可交给 `TestResponse::read(response).await` 走同一组断言。

## 以用户身份发请求

`app.client()` 是匿名客户端，与 `TestApp` 上直接发的请求共用连接池。下表前四种构造返回的都是 `TestClient`，请求写法与 `TestApp` 相同；`create_account` 造出交给 `acting_as` 的 principal。

| 构造 | 认证方式 | 需要的 feature |
| --- | --- | --- |
| `app.acting_as(principal).await` | 在默认 guard 上签发真实 token | `auth` |
| `app.acting_as_on(guard, principal).await` | 在指定 guard 上签发真实 token | `auth` |
| `app.acting_as_from(principal, ip, user_agent).await` | 默认 guard 上签发，认证记录带登录来源 | `auth` |
| `app.client().with_token(token)` | 每个请求带 `Authorization: Bearer <token>` | 无 |
| `app.session_client()` | 保存响应设置的 cookie，每个请求带同源 `Origin` | 无 |
| `app.create_account(username, password).await` | 在 `with_accounts()` 账户表注册账户，返回带安全戳的 principal | `auth` 加任一 `seaorm-*` |

`acting_as` 经 `AuthSessions::issue_token` 签发，撤销、账户停用与过期对它照常生效。账户 validator 拒绝、没有注册 `AuthPlugin` 或默认 guard 没有认证记录存储时 panic；要断言签发被拒，直接调用 `AuthSessions::issue_token`。`AuthPrincipal` 的 subject 要能按 `audit.actor_id_type` 解析，缺省类型下写数字，例如 `AuthPrincipal::new("7")`。

用 `AuthPlugin::new().with_accounts()` 的应用，账户表只认带安全戳的 principal，`AuthPrincipal::new("7")` 签发时被拒并 panic。先用 `app.create_account(username, password).await` 在账户表里注册一个账户（需要 `auth` 加任一 `seaorm-*` feature），它返回带安全戳的 principal：

<!-- 不编译：片段依赖测试里启动的、注册了 with_accounts() 的 app -->
```rust,ignore
let alice = app.create_account("alice", "correct horse battery").await;
let user = app.acting_as(alice).await;
user.get("/me").await.assert_status(200);
```

`session_client` 每次调用都新建一个 cookie 存储，两个会话客户端互不共享登录状态。它给每个请求补上本应用的 `Origin`，注册了 SecurityPlugin 时带 cookie 的写请求因此通过同源检查。session cookie 缺省带 `Secure`，回环地址按安全来源处理，cookie 照常回传。

## 控制时间

`app.clock()` 返回 `TestClock`，它改的是 `kxed_core::clock::now()`，handler 里读作 `ctx.now()`。

| 方法 | 作用 |
| --- | --- |
| `freeze()` | 停在此刻并返回这个时刻 |
| `travel(duration)` | 前移，冻结中仍冻结 |
| `travel_to(time)` | 跳到指定时刻，可以早于现在 |
| `travel_back()` | 回到系统时钟并解除冻结 |
| `now()` | 应用此刻读到的时间 |

<!-- 不编译：片段依赖测试里启动的 app 与 auth 路由 -->
```rust,ignore
let user = app.acting_as(AuthPrincipal::new("7")).await;
user.get("/me").await.assert_status(200);
app.clock().travel(Duration::from_secs(8 * 86_400));
user.get("/me").await.assert_status(401);
```

按应用时间判断的有：签名 token 与签名 URL 的过期，认证记录与身份的过期（HTTP、长连接、SSE、Livecell 连接），进程内限流（handler 的 `RateLimiter` 与分档限流），Task 提交的 `.at(..)` 与 `.deadline(..)` 换算，以及 `Submission::run_at`。下列仍按各自的时钟：Task 存储判断到期与 Cron 产生 occurrence（存储服务端时钟，SQLite 也在 SQL 里取时间，延迟提交不会因前移而提前执行，Cron 不会补出 occurrence；Cron 用 `tasks()?.trigger_cron(..)` 立即触发，延迟 Task 的逻辑用 `perform(task)` 直接执行，执行时刻断言 `Submission::run_at`。不让存储跟随 `TestClock` 是因为到期、租约与保留期在同一个 SQL 时间表达式上判断，前移会让执行中记录的租约一起过期、被重新领取，与部署行为不同）、Redis 限流（Redis 服务器时间）、全局限流（tower_governor）、JWT 的 `exp`（jsonwebtoken）、`SessionPlugin` 的会话过期与 tokio 定时器。

时钟是进程级的。`TestApp` 停机时回到系统时钟；`PluginHarness` 测试用 `TestClock::new()` 自己持有一个，丢弃时回到系统时钟。同一进程同一时刻只用一个 `TestClock`。

## Task 提交断言

`app.submissions::<T>()` 返回 `start` 之后本进程准入成功的 `T` 提交，每条是 `Submission<T>`：解回的 `input` 与 `priority`、`run_at`、`key`、`deadline`、`exclusive`、`unique`（`Unique`：唯一键与 `UniquePolicy`）；`exclusive` 是 `Exclusive`，带互斥键与 `ExclusivePolicy`。只要输入时写 `app.submissions::<T>().into_iter().map(|submission| submission.input)`。

| 方法 | 作用 |
| --- | --- |
| `assert_submitted::<T>(\|submission\| ..)` | 至少一条 `T` 的提交满足条件 |
| `assert_submitted_times::<T>(n)` | `T` 恰好提交了 `n` 次 |
| `assert_nothing_submitted()` | 任何类型都没有提交 |

断言失败时消息列出实际记录：输入按 JSON 写出，`T` 不必实现 `Debug`。被拒的提交不进记录。`.within(..)` 的提交在事务提交、本进程领取之后才进记录，断言前用 `app.wait_until(..)` 等。只断言提交、不想执行 handler 时，测试配置覆盖 `tasks.execution.enabled = false`。

## Event、broadcast 与 push 断言

`app.emitted::<E>()` 返回 `start` 之后本进程经 `ctx.emit(..)` 发布成功的 `E`；`app.broadcasts::<E>(topic)` 返回经 `ctx.broadcast(topic, ..)` 投出的 `E`，`app.pushes::<E>(uid)` 返回经 `ctx.push(uid, ..)` 推给这个 uid 的 `E`，都按发生顺序。没有连接加入 topic、对方离线（`Ok(false)`）时照常记录，测试不必先建 WebSocket；被拒的发布与投递不在记录里。要断言客户端真的收到帧和信封格式时，用下面的 `app.ws(path)` 订阅后 `recv_json`。

| 方法 | 作用 |
| --- | --- |
| `assert_emitted::<E>(\|event\| ..)` | 至少一条发布的 `E` 满足条件 |
| `assert_emitted_times::<E>(n)` | `E` 恰好发布了 `n` 次 |
| `assert_nothing_emitted()` | 任何类型都没有发布 |
| `assert_broadcast::<E>(topic, \|event\| ..)` | 投到 `topic` 的 `E` 至少一条满足条件 |
| `assert_broadcast_times::<E>(topic, n)` | 投到 `topic` 的 `E` 恰好 `n` 条 |
| `assert_nothing_broadcast()` | 任何 topic 上都没有任何类型的 broadcast |
| `assert_pushed::<E>(uid, \|event\| ..)` | 推给 `uid` 的 `E` 至少一条满足条件 |
| `assert_pushed_times::<E>(uid, n)` | 推给 `uid` 的 `E` 恰好 `n` 条 |
| `assert_nothing_pushed()` | 没有推给任何 uid 的 push |

三族与 Task 的 `assert_submitted`、`assert_submitted_times`、`assert_nothing_submitted` 一一对应。失败时消息按 JSON 列出实际记录：按条件与按次数的断言列出同一目标上的 `E`，`assert_nothing_*` 列出全部记录并写出 Event 名与目标；`E` 不必实现 `Debug`。

<!-- 不编译：片段依赖测试里启动的 app 与 OrderShipped 声明 -->
```rust,ignore
app.post("/orders/7/ship").await.assert_status(204);
app.assert_broadcast::<OrderShipped>("orders:7", |shipped| shipped.order == 7);
app.assert_pushed::<OrderShipped>("buyer-7", |shipped| shipped.order == 7);
```

## 执行 Task

Task 在 `TestApp` 里真实执行。

| 方法 | 作用 |
| --- | --- |
| `drain_tasks().await` | 等到积压里没有排队与执行中的记录，即已提交的 Task 与它们派生的 Task 都执行完；未到期的延迟提交与 Cron 排期不等，上限 `EVENT_LIMIT` |
| `perform(task).await` | 提交并等到结局，返回 `Arc<TaskOutcome<..>>`；提交被拒或 `EVENT_LIMIT` 内没有结局时 panic |
| `tasks()?` | 本进程的 `TaskService`，与 handler 里的 `ctx.tasks()?` 是同一个方法：立即触发计划、读积压、暂停队列 |

关掉 `tasks.execution.enabled` 时积压不会消化，`drain_tasks` 与 `perform` 超时 panic。立即触发一个计划再等它的结果：

<!-- 不编译：片段依赖测试里启动的 app 与 Report 声明 -->
```rust,ignore
let schedule = app.app().schedule_cron("0 0 0 1 1 * 2099", Report).await?;
let id = app.tasks()?.trigger_cron(schedule.id()).await?;
let outcome = app.app().lookup_task::<Report>(id).await?.outcome().await?;
```

## WebSocket

`app.ws(path)` 以同源 `Origin` 握手，返回 `TestWs`；接收有 5 秒上限。

| 方法 | 作用 |
| --- | --- |
| `send_text`、`send_binary`、`send_json(&value)` | 发一帧 |
| `recv_text()`、`recv_binary()`、`recv_json::<T>()` | 跳过 ping 与 pong，收下一帧 |
| `assert_receive_json(value).await` | 下一帧是包含 `value` 的 JSON，比较规则同 `assert_json`，返回整帧 |
| `assert_no_frame().await` | 200ms 内没有数据帧，断言服务端没有推送 |

## 并行与多进程

同一进程同一时刻只运行一个 `App`，同一测试 binary 里的 `TestApp` 按启动顺序排队。`cargo nextest` 每个测试一个进程，测试之间互不排队。提交、发布与投递记录、`TestClock` 只覆盖本进程：`TestCluster` 子进程里的提交、N>1 部署里其他进程领取的 `.within(..)` 提交都不在记录里，子进程的时间也不受 `TestClock` 影响。
