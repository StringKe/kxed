# kxed::testing

`kxed` 的 `testing` feature 打开这里的测试工具，只给测试用。`TestApp::start(app)` 在回环临时端口上启动完整的 `App`，测试经它发 HTTP、WebSocket、TCP、UDP 请求，并断言 handler 提交了哪些 Task、发布了哪些 Event。

## HTTP 请求与断言

`app.get_json(path)`、`post_json(path, &body)`、`put_json`、`patch_json`、`delete_json` 返回 `TestRequest`，`.await` 后得到读完响应体的 `TestResponse`。`*_json` 带 `Accept: application/json`，写入类方法把 `body` 编成 JSON 请求体。

<!-- 不编译：片段依赖测试里启动的 app 与路由 -->
```rust,ignore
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
| `json::<T>()`、`text()`、`bytes()` | 读响应体 |
| `json_redacted(&[pointer])` | 把指定位置换成 `"[redacted]"`，给快照用 |

断言方法返回 `&Self`，可以连续写。断言失败时 panic，消息里有期望值、状态码和截断到 2048 字节的响应体，位置指向测试里的调用行。

`app.get(path)`、`post`、`request` 仍返回 `reqwest::RequestBuilder`，需要完整 reqwest 能力时用它；`TestResponse::read(response).await` 把它的结果转成 `TestResponse`。`TestRequest::with(|builder| ..)` 可以直接改底层 builder，例如设单请求超时。查询串直接写进 path。

## 以用户身份发请求

三种客户端都是 `TestClient`，请求写法相同：`get`、`post`、`put`、`patch`、`delete`、`request` 与五个 `*_json` 方法。

| 构造 | 认证方式 | 需要的 feature |
| --- | --- | --- |
| `app.acting_as(principal).await?` | 在默认 guard 上签发真实 token | `auth` |
| `app.acting_as_on(guard, principal).await?` | 在指定 guard 上签发真实 token | `auth` |
| `app.with_token(token)` | 每个请求带 `Authorization: Bearer <token>` | 无 |
| `app.session_client()` | 保存响应设置的 cookie，每个请求带同源 `Origin` | 无 |

`acting_as` 经 `AuthSessions::issue_token` 签发，撤销、账户停用与过期对它照常生效；账户 validator 拒绝时返回 `AuthError::Unauthorized`。默认 guard 没有认证记录存储时 panic。`AuthPrincipal` 的 subject 要能按 `audit.actor_id_type` 解析，缺省类型下写数字，例如 `AuthPrincipal::new("7")`。

`session_client` 每次调用都新建一个 cookie 存储，两个会话客户端互不共享登录状态。它给每个请求补上本应用的 `Origin`，注册了 SecurityPlugin 时带 cookie 的写请求因此通过同源检查。session cookie 缺省带 `Secure`，回环地址按安全来源处理，cookie 照常回传。

## Task 提交断言

`app.submissions::<T>()` 返回 `start` 之后本进程准入成功的 `T` 提交，每条是 `Submission<T>`：解回的 `input` 与 `priority`、`run_at`、`key`、`deadline`、`exclusive`。只要输入时写 `app.submissions::<T>().into_iter().map(|submission| submission.input)`。

| 方法 | 作用 |
| --- | --- |
| `assert_submitted::<T>(\|submission\| ..)` | 至少一条 `T` 的提交满足条件 |
| `assert_submitted_times::<T>(n)` | `T` 恰好提交了 `n` 次 |
| `assert_nothing_submitted()` | 任何类型都没有提交 |

断言失败时消息列出实际记录：输入按 JSON 写出，`T` 不必实现 `Debug`。被拒的提交不进记录。`.within(..)` 的提交在事务提交、本进程领取之后才进记录，断言前用 `app.wait_until(..)` 等。只断言提交、不想执行 handler 时，测试配置覆盖 `tasks.execution.enabled = false`。

`app.tasks()` 返回本进程的 `TaskService`。测试据此立即触发计划、读积压或暂停队列，再用 `app.app().lookup_task::<T>(id)` 等结果：

<!-- 不编译：片段依赖测试里启动的 app 与 Report 声明 -->
```rust,ignore
let schedule = app.app().schedule_cron("0 0 0 1 1 * 2099", Report).await?;
let id = app.tasks().trigger_cron(schedule.id()).await?;
let outcome = app.app().lookup_task::<Report>(id).await?.outcome().await?;
```

## 并行与多进程

同一进程同一时刻只运行一个 `App`，同一测试 binary 里的 `TestApp` 按启动顺序排队。`cargo nextest` 每个测试一个进程，测试之间互不排队。提交与发布记录只覆盖本进程：`TestCluster` 子进程里的提交、N>1 部署里其他进程领取的 `.within(..)` 提交都不在记录里。
