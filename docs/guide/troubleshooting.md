# 按现象排查

只拿到错误码、想知道含义和能否重试时，查[按错误码排查](../reference/ERRORS.md)。

在本页搜索日志里的英文报错或 HTTP 响应的 `error` 字段。定位不到时，用 `RUST_LOG=debug cargo run` 重现，对照请求 ID 查看同一次调用的日志。

| 现象 | 先看哪里 |
| --- | --- |
| 命令和运行中的服务读到不同的值 | [配置来源](#启动失败与配置)、[运维命令](../how-to/OPERATIONS.md) |
| 主站正常，内部方法、后台任务或计划没有执行 | [监听地址](#监听插件与集群校验)、[角色与排空](#task事件与队列) |
| 客户端超时，数据库里可能还在执行 | [事务和回滚确认](#数据库与事务) |
| 接口可用，页面打不开或数据没有更新 | [页面、授权与宿主](#页面授权与宿主)、[调试记录](../design/KXED-DEBUG.md) |
| 回调验签通过，业务重复或一直没有发送 | [Webhook](#签名与-webhook) |

## 启动失败与配置

先在服务进程使用的工作目录运行 `cargo run -- config check`。若[预检](../reference/CONFIGURATION.md#配置预检)通过，再运行 `cargo run -- config show --all` 核对最终生效值。排查生产实例时使用已部署的二进制，并沿用原来的环境和配置来源。

如果启动脚本指定了 `--config-dir` 或 `--env-file`，把它们放在 `config` 前面。仅复现环境名无法排除文件路径差异。见[配置对照实验](03-config.md)。

| 现象 / 终端报错 | 可能原因 | 处理 |
|---|---|---|
| `cannot be bound` | 端口已占用 | 用 `lsof -nP -iTCP:8080 -sTCP:LISTEN` 核对进程，或把 `KXED__SERVER__HTTP__BIND` 改为 `127.0.0.1:8081` |
| 改了配置文件没生效 | 放错了目录、文件名拼错或环境变量少写了下划线 | 看启动日志 `configuration loaded` 核对实际读取路径 |
| 错误含 `selected but` 与 `does not exist` | `KXED_ENV` 指定的环境目录与 `.env.<env>` 都不存在 | 改对 `KXED_ENV`，或新建 `config/environments/<env>/` |
| 错误含 `have no ConfigSection` | 配置键前缀拼错，没有任何结构体读取该段配置 | 修正键名拼写，自定义配置需加 `#[derive(ConfigSection)]`（见 [配置](03-config.md)） |
| 错误含 `path "users" must start with '/'` | 路由路径漏写了前导斜杠（`group` 内同样要求） | 改成 `"/users"`，组根路径写 `"/"` |
| 启动或 `config check` 报错含 `HTTP route` 缺少授权声明 | 开启了 `Router::require_route_auth_decls()`，但组内、域名组或 `nest_http`/`merge_http`/`map_http` 路由未声明授权意图 | 逐条补齐 `.action(..)`、`.action_id(..)` 或 `.public(..)`，详见[路由授权声明](../how-to/UPGRADING.md#路由授权声明在启动时检查) |
| 统一身份启动报 `unknown typed field` 或 `required_for_roles` 非空 | 配置中保留了已删除的身份键或未实现的按角色强制 TOTP 键 | 删除对应键，全局强制两步验证改用热开关 `require_mfa_all`（见[统一身份的配置与钩子](../how-to/UPGRADING.md#统一身份的配置与钩子)） |
| Task 或 dispatch 声明重名 | 不同模块定义了同名的 `#[task]` 或 `#[dispatch]` | 给其中一个加上 `name = ".."` 区分 |

## 日志与就绪检查

| 现象 | 可能原因 | 处理 |
|---|---|---|
| 看不到调试日志 | 默认级别为 `info`，写在 `.env` 里的 `RUST_LOG` 不会注入进程环境 | 在终端执行 `RUST_LOG=info,kxed=debug cargo run` |
| `/readyz` 返回 503 | 进程刚启动、正在停机、插件依赖未连通或集群未达多数派 | 查看响应正文里的 `reason:` 行对症处理 |
| 接口返回与预期不符 | 改完代码没重启服务，或请求触发了下游错误 | 重启 `cargo run`，对照日志和 `/metrics` 排查 |

| `reason` 内容 | 原因与处理办法 |
|---|---|
| `starting` / `draining` | 正在启动或优雅停机，无需干预 |
| `plugin <name>` | 对应插件连不上外部依赖（如数据库或 Redis），检查连接配置 |
| `health check <name>` | `App::health_check` 注册的自定义检查失败，查看同刻错误日志（见 [就绪检查](03-config.md#就绪检查)） |
| `placement degraded` | 多实例集群在线实例不足多数派，检查实例存活、`fabric.discovery.mode` 或 `fabric.seeds`（见 [多实例集群](16-cluster.md)） |
| `resident takeover pending` | 多实例冷启动或扩容后的保护期，等待默认 7.5 秒后自动恢复 200 |

## 监听、插件与集群校验

| 现象 / 终端报错 | 可能原因 | 处理 |
|---|---|---|
| `is reachable beyond loopback` | 服务监听非本地地址但安全配置不全 | 按错误列出的缺项逐一补齐，开发时可改回 `127.0.0.1` |
| 错误含 `read by plugins this App does not register` | 配置文件写了某个插件的配置，但 `App` 没注册该插件 | 在 `App::new()` 上补 `.plugin(..)`，或删掉多余配置 |
| 集群启动拒绝进程内存储 | 配置了 `fabric.discovery.mode` 或 `fabric.seeds` 组集群，但任务、会话、缓存或限流仍用单机内存或相对路径文件 | 切换为共享数据库或 Redis |

独立 JSON-RPC 接口在主端口返回 `404` 时，先从 `server.addr_file` 里的 `http_listeners` 找出实际地址，再检查角色、公开入口开关和请求大小。内部端口可达且主口没有同一路由，可能正是预期的隔离效果。用[双端口示例](32-jsonrpc-listener.md)复查。

## 编译失败

先修第一条编译报错，再运行 `cargo check`，排除后续的连带报错。

| 首条编译报错关键字 | 可能原因 | 处理 |
|---|---|---|
| 缺 `#[kxed::handles]` | `impl Handles<M>` 上漏写了宏属性 | 补上 `#[kxed::handles]`（或 prelude 下的 `#[handles]`） |
| `handle` 返回类型不对 | `handle` 的错误类型与 `activate` 不一致 | 把返回类型改成报错提示的 `Result<Reply, E>` |
| Resident 不处理这个消息 | `call` 传入了该 Resident 没实现的消息类型 | 补写 `#[handles] impl Handles<Msg> for Room` |
| 错误类型没有 `CallFailure` | 重试任务或 `CallRetry` 用了 `String` 等无分类错误 | 改回 `AppErr`，或在自定义错误枚举上加 `#[derive(kxed::CallFailure)]` |
| `ConfigSection` 缺 `Deserialize` | 配置结构体只派生了 `ConfigSection` | 改成 `#[derive(Deserialize, ConfigSection)]` |
| `config(check = ..)` 签名不对 | 校验函数没返回 `Result<(), E>` | 改为返回 `Result<(), String>` 或 `Result<(), AppErr>` |
| `config(default = ..)` 字面量与类型对不上 | 默认值给数字字段写了引号字符串（或反之） | 改成匹配字段类型的字面量，如 `default = 50` |
| Task 的错误类型不能序列化 | `run` 返回了 `kxed::Result`（含不可序列化的 `Box<dyn Error>`） | 改成 `Result<O, AppErr>` |
| Resident 的错误类型不能序列化或 Clone | `activate` 返回了 `kxed::Result` | 改成 `Result<Self, AppErr>` |
| `#[dispatch]` 返回类型不能序列化 | 返回值或错误不支持跨进程序列化 | 改成 `Result<T, AppErr>` 或补 `Serialize, Deserialize` |
| `#[on(..)]` 订阅函数的参数写法 | 上下文没传引用或顺序写反了 | 改成 `(ctx: &AppCtx, event: E)` 或只写 `(event: E)` |
| 找不到类型或模块 | 用到了不在 `prelude` 里的类型 | 补 `use kxed::task::..` 等子模块导入 |
| `Router::route` 收到 axum 的 `MethodRouter` | 误导入了 `axum::routing::get` | 改用 `kxed::prelude::*` 里的 `get`、`post` |
| 租户实体的同名方法参数不对 | `#[kxed::tenant]` 实体查询漏传了第一个租户参数 | 改成 `Entity::find(&ctx)?`、`model.update(&ctx, &db)` |
| `group` 闭包里找不到 `map_http` | `map_http`、`merge_http`、`fallback` 只在顶层 `Router` 可用 | 移到 `.group(..)` 外面，加中间件直接用 `.layer(..)` |
| `group` 闭包里找不到 `require_route_auth_decls` | 这个开关管整个应用，只在顶层 `Router` 可用 | 移到 `App::routes` 闭包的顶层调用一次，组内路由会一并检查 |
| Command 派生与实现对不上 | 写了 `#[derive(Command)]` 没写 `impl Command`，或字段未实现 `FromStr` | 补齐 `impl Command`，命令行参数换成支持 `FromStr` 的类型 |
| 局部变量与 Procedure 同名 | 函数内 `let` 变量名与 `#[query]` / `#[mutation]` 函数同名报 E0308/E0530 | 把函数内的局部变量换个名字 |

## Task、事件与队列

队列有记录但未执行时，依次检查以下三项。

1. 确认实例的 `server.role`。`web` 不领取任务，也不负责调度 Cron。确认集群有能领取目标队列的进程。
2. 对目标实例运行 `./app drain --status`。若已排空但取消了发布，按[恢复步骤](../how-to/OPERATIONS.md#任务排空与恢复)恢复领取。处于停机阶段的实例需要替补。
3. 只有某个计划没有自动触发时，再查[暂停状态](../../crates/runtime/docs/TASK.md#暂停和恢复计划)。手动触发成功不能证明自动调度已恢复。

| HTTP 状态码与错误码 | 可能原因 | 处理 |
|---|---|---|
| 500 `task_origin_forbidden` | 在 `#[on(E, every_process)]` 订阅里调用了 `submit` 或 `emit` | 去掉 `every_process`，或改用 `durable` 订阅 |
| 500 `event_transaction_unsupported` | `emit(..).within(&txn)` 没配同库 SQL 任务存储 | 让 `tasks.storage.url` 留空跟随业务库（无 Task 声明时显式设成 `database.url`） |
| SQLite 上 503 `task_storage_unavailable` | 用 `db.begin()` 开了延迟锁事务，并发写锁升级失败 | 启用 `task-sqlite`，用 `db.begin_write().await?` 开启立即写事务 |
| 500 `task_transaction_database_mismatch` | `.within(&txn)` 的业务事务与任务存储不在同一个库 | 删掉指向别处的 `tasks.storage.url`（测试里内存库换成临时文件） |
| 500 `event_durable_storage_required` | 事件有 `durable` 订阅者，但自定义组装的 `TaskPlugin` 没接存储 | 改用 `kxed::App` 启动，或给 `TaskPlugin` 接上 `with_sql_storage` |
| 400 `task_invalid_exclusive_key` / `task_invalid_unique_key` | 互斥键不是 1 到 128 字节的可见 ASCII（空格和中文都不行），或唯一键为空、超过 256 字节 | 互斥键只放英文、数字和 ASCII 标点，长文本先算哈希值 |
| 400 `task_invalid_unique_period` | `.unique_period(..)` 超出 1ms 到 365 天范围 | 调整时间窗为合法整毫秒时长 |
| 500 `task_internal` | 内存模式下用了唯一键、互斥键、任务链或失败钩子 | 开启 `task-sqlite` 等持久化存储（同时写 `.unique` 与 `.cancellation` 也会报错，二选一） |
| 队列命令退出码 64 或 400 `task_invalid_queue_control` | 传入了未声明的队列名，或队列并发大于总 `tasks.concurrency` | 跑 `./app task queue list` 核对已声明队列名 |

## 认证、授权与两步登录

| 状态码与错误码 | 可能原因 | 处理 |
|---|---|---|
| 已登录但无法一次性展示密钥 | 票据缺少会话 ID，或当前登录与签发时不同 | 执行写入前用 `SecretRevealStore::can_reveal` 检查。旧票据缺少编号时重新登录，已轮换的密钥按[一次性展示密钥](../../crates/livecell/docs/FLY.md#一次性展示密钥)处理 |
| 已登录仍返回 403 | 当前身份无权执行操作，或不属于目标租户 | 按[认证示例](07-auth.md)核对用户和资源，Fly 后台用 `fly member show` 查租户成员 |
| 403 `tenant_required` | 当前登录身份缺少租户标识，或租户 ID 格式不规范 | 在 JWT claim / 登录态写入规范租户 ID。无身份命令用 `TenantId::trusted` |
| 401 `invalid_login_challenge` | 两步登录 challenge 已超 5 分钟、密码刚改过或多节点 `app.key` 不一致 | 退回第一步重新输密码取新 challenge，统一集群 `app.key` |
| 401 `invalid_two_factor` | 6 位动态码重复使用，或服务器时钟偏差超过 30 秒 | 等下一个 30 秒新码再试，校准服务器 NTP 时间 |
| 403 `auth_password_confirmation_required` | 敏感操作缺少 `x-password-confirmation` 头或确认已超时 | 前端弹窗验证密码拿到新确认 token 后重发 |
| 500 `auth_password_confirmation_unsupported` | JWT 同时缺 `exp` 和 `jti`，无法绑定确认凭据 | 签发 JWT 时加 `exp` 或 `jti` |
| `IdentityRoutes` 重新生成恢复码时返回 401 `invalid_login_challenge` | 提交了恢复码，或动态码无效、已用过 | 等验证器显示新码后再[重新生成恢复码](../../crates/plugins/docs/IDENTITY.md#重新生成恢复码)。收到 429 时先等 `Retry-After` 指定的秒数 |
| 409 `totp_enabled_conflict` / `totp_disabled_conflict` | 账户已开启 TOTP 却重复开启，或未开启就重置恢复码 | 换绑验证器先停用再启用。先完成扫码确认再生成恢复码 |
| 422 `totp_invalid_setup` 或 `totp_invalid_code` | 绑定 token 超过 10 分钟过期，或扫了旧二维码 | 重新调用 `begin` 生成新二维码扫码验证 |
| 统一身份 `/oauth/{provider}/*` 或 `/passkey/*` 返回 `404` | 未向 `IdentityPlugin` 注册对应验证器，端点不会挂载 | 用 `with_oauth_verifier` / `with_passkey_verifier` 注册验证器（见[接入第三方登录与 Passkey](../../crates/plugins/docs/IDENTITY.md#接入第三方登录与-passkey)） |
| 统一身份删号、签发 API key、改已有 PIN 或添加登录手段返回 `403` `recent_auth_required` | 当前会话尚未完成近期验证，或已超过有效期 | 先调用 `POST /api/auth/recent-auth/confirm` 后重发原请求；PIN 或动态码连续输错返回 `429` 时按 `Retry-After` 退避（见[改密、两步验证和近期验证](../../crates/plugins/docs/IDENTITY.md#改密两步验证和近期验证)） |
| 统一身份 `/otp/verify` 返回 `401` 或 `/password/reset` 返回 `404` | 对应的手机或邮箱尚未验证（`verified_at` 为空） | 确认归属后调用 `bind_identity` 并传入 `verified: true`（见[绑定标识与自定义登录接口](../../crates/plugins/docs/IDENTITY.md#绑定标识与自定义登录接口)） |
| 统一身份换票 `/session/exchange` 返回 `401` `invalid_login_challenge` | 签发票据的来源会话已登出、过期或被吊销 | 先完成换票再登出来源会话（见[删号、签发 key 与改 PIN 要求近期验证](../how-to/UPGRADING.md#删号签发-key-与改-pin-要求近期验证)） |

## 路由绑定、请求校验与限流

| 状态码与错误码 | 可能原因 | 处理 |
|---|---|---|
| 400 `invalid_path` | 客户端把 `"abc"` 传给了 `i64` 主键路径参数 | 属于客户端入参错误。若主键本身是 UUID/字符串，修改实体主键类型 |
| 500 `invalid_path` | 多参数路由未指明 `Found<E>` 读哪个参数，或参数名写错 | 设置 `#[kxed::tenant(param = "note")]` 与路由 `{note}` 一致 |
| 403 `tenant_mismatch` | URL 路径里的租户与当前登录身份所属租户不同 | `tenant_route` 正常拦截越权访问，前端改用当前租户拼 URL |
| 500 `tenant_invalid_route` | `tenant_route("..")` 指定的参数名在路由模板里不存在 | 改成与路由模板 `{tenant}` 完全一致的名字 |
| 400 `invalid_page` | 分页参数越界（`page` 从 1 起，`per_page`/`limit` 为 1 到 100）或游标被篡改 | 看响应 `parameter` 字段修正参数，`after` 原样传回 `next_cursor`（见 [列表分页](22-openapi-http-client.md#列表分页)） |
| 413 `file_too_large` / `too_many_fields` / `invalid_body` | 上传单文件、表单项数超 `FileRule`，或总请求体超 `server.http.max_body_bytes` | 按需调大 `FileRule::max_bytes`、`max_fields` 与 `server.http.max_body_bytes`（见 [文件上传与对象存储生产要点](20-files-storage.md#文件上传与对象存储生产要点)） |
| 429 限流 | 触发登录保护、`ctx.rate_limiter()` 或 `security.rate_limit` | 按响应头 `Retry-After` 秒数退避，或放宽对应配额 |

## 签名与 Webhook

| 状态码 / 启动报错 | 可能原因 | 处理 |
|---|---|---|
| 500 `app_key_missing` | 调用了加解密、签名链接、私有 Cookie 或两步验证，但未配 `app.key` | 生成 64 字节随机密钥填入 `KXED__APP__KEY` |
| 签名链接 403 `signature_invalid` | 链接已过期、反向代理改写了路径，或多节点 `app.key` 不同 | 统一 `app.key`（轮换旧密钥放 `app.previous_keys`），按代理改写后的路径签发 |
| Webhook 403 `signature_invalid` | `SCHEME` 选错、密钥填错、机器时钟差超 5 分钟或提前消费了 body | 核对平台 `WebhookScheme` 与密钥，把 `VerifiedWebhook` 放在处理函数参数列表的最后 |
| Webhook 500 `webhook_invalid_secret` | 第三方 `SCHEME` 漏配 `webhooks.<name>.secret` 或格式非法 | 配置 `KXED__WEBHOOKS__<NAME>__SECRET`，并在 `App` 挂 `.webhook::<S>()` 提前预检 |
| 启动报 `App::webhook at <location> failed` | 注册的 Webhook 来源缺少密钥或 base64 解码失败 | 按报错指出的 `<name>` 补齐合法的 `webhooks.<name>.secret` |

回调到达两次时，先核对经验证的事件 ID。验签能排除篡改，不能保证只处理一次。需要持久去重时，把去重键和业务变更放在同一事务中。发件记录一直待处理时，检查投递循环是否启动、是否连接到同一个存储。见 [Webhook 手册](../../crates/plugins/docs/WEBHOOK.md)。

## 数据库与事务

| 状态码 / 启动报错 | 可能原因 | 处理 |
|---|---|---|
| 409 `database_version_conflict` | 乐观锁检测到记录已被他人抢先修改或删除 | 客户端重新拉取最新记录与版本号后再提交（见 [乐观锁](05-database.md#事务第二个数据库与乐观锁)） |
| 500 `database_connection_missing` | `ctx.db_of("name")` 指定的具名连接未配置 | 配置 `database.connections.<name>.url`（环境变量 `KXED__DATABASE__CONNECTIONS__<NAME>__URL`） |
| 503 `database_busy` | 高并发下触发数据库死锁、锁超时或 SQLite `BUSY` | 改用 `ctx.transaction(3, ..)` 自动重放冲突事务（SQLite 写事务用 `begin_write`） |
| 504 `database_connection_lost`，提交日志是 `kind="protocol"`、`error="invalid utf-8 sequence ..."` | 数据库回了错误报文，但文本不是 UTF-8，驱动读不出错误号；常见于 TiDB 写冲突带出索引键值 | 按业务键回查后再决定是否重发。根因与受影响的列类型见 [数据库错误](../../crates/plugins/docs/SEAORM.md#数据库错误) |
| 500 `database_backend_unsupported` | 在 MySQL / TiDB 上调用了不支持的 `exec_with_returning` | 改为先执行 `exec` 再查询，或在事务内先查后改 |
| `from_connection` 启动失败，或 PostgreSQL 缺 `pg_control_system` 权限 | 外部传入的连接池与 `database.url` 指向不同实例，或数据库收回了应用账号的函数执行权限 | 确保两边直连同一台主库，请数据库管理员给应用账号补授 `pg_control_system()` 权限 |
| 迁移报 `missing or invalid indexes after creation` 或 `unexpected index` | 名称已被其他表占用，或索引的列和唯一性与迁移要求不符 | 核对 schema、表、键列和唯一性，保留仍被其他业务使用的索引。解决名称或定义冲突后[重新检查存储](../../crates/plugins/docs/SEAORM.md#业务表迁移) |
| 事务内写授权（`upsert_entity_on_tx` / `set_entity_active_on_tx`）阻塞或版本号冲突 | 权限版本号由计数行原子取号，长事务或同库另一连接并发写会等待 | 缩短事务并把授权写入放在业务写入之后，期间不要经另一条连接写授权（见[管理授权数据](../../crates/plugins/docs/AUTHZ.md#管理授权数据)） |

### 超时后是否可以重试

先记录超时发生在开启事务、执行语句还是提交阶段。收到错误后，若有回滚句柄，应等它给出结果。`Confirmed` 表示数据库已确认回滚。`TimedOut` 或 `Isolated` 仍需核对数据库会话和锁。若提交结果不明，先用业务幂等键查最终状态，再决定是否重试。

用 [SQLite 实验](33-transaction-timeout.md)验证事务体超时后的可见数据。其他数据库的取消和清理差异见[超时与回滚](../../crates/plugins/docs/SEAORM.md#带超时的事务取消与回滚确认)。

## 页面、授权与宿主

| 现象 | 检查方法 |
| --- | --- |
| OAuth 登录能跳转，回调后仍无本地身份 | 先区分[登录外部平台](../../crates/plugins/docs/OAUTH.md)与[自行签发令牌](../../crates/plugins/docs/OAUTH-PROVIDER.md)。核对回调地址、会话连续性和账号绑定结果 |
| 子站注册成功，角色或权限范围缺失 | 检查总台支持的清单版本与同步结果。旧格式无法完整表达作用域与策略模板，见[多站清单](../concepts/AUTHZ-MULTI-SITE-MANIFEST.md) |
| Fly 取消权限后仍看见应用入口 | 核对动态清单和 `Panel::with_apps` 的静态回退。用同一身份直接访问受限页面再验证拒绝结果，见 [Fly](../../crates/livecell/docs/FLY.md) |
| Fly 表单上传文件期间点击提交或向导换步无响应 | 文件仍在上传时前端会拦住提交与换步，防止写入未完成状态。等待上传完成或移除失败条目后再提交 |
| Fly 远程下拉打开为空，或筛选搜索后下拉面板异常 | 远程下拉打开即拉取第一页，检查 `Select::remote` / `remote_options` 是否处理空搜索词并返回仍有效的已选项，见[远程选项](../../crates/livecell/docs/SDUI-FIELDS.md#远程选项) |
| 调试条能打开，查询记录返回 `404` | 核对当前查看者、请求所在实例、记录保留时间和容量。见[调试记录的归属](../design/KXED-DEBUG.md) |
| 导航有页面内容，探针却得到 `503` 或 `504` | [Web SSR](../../crates/plugins/docs/WEB-SSR.md)失败时可以给浏览器返回页面外壳。查原始响应码、排队长度和剩余渲染预算 |
| 宿主升级后再次启动回到旧版 | 检查首屏能否交互、更新命令名和待确认槽。见[客户端恢复步骤](../design/KXED-CLIENTS.md#rust-宿主切换资源槽) |

## WebSocket、HTTP 客户端、维护模式与运维命令

连接已经建立但一直没收到第一条业务数据时，分别记录握手、订阅和首条消息的时间。检查[生成客户端](../../crates/plugins/docs/RPC-TS.md)的首条数据预算与重连策略。无序号流不能靠最后一个序号补齐历史。

| 领域 | 现象 / 错误码 | 原因与处理 |
|---|---|---|
| WebSocket | 500 `push_invalid_guard` | `Uid::of` 的 guard 名含大写字母、用了保留词 `"system"` 或自定 ID 带大写前缀（如 `"Shop:42"`）。统一改用小写 guard 名或直接传 `identity.uid()`（见 [推送与广播](../reference/WEBSOCKET.md#推送与广播)） |
| TCP 与 UDP | 长连接断开，调用结果未返回 | 先确认这次调用是否已经执行，各类结果的含义见 [TCP 与 UDP](../reference/TCP-UDP.md) |
| 第三方 HTTP | 502 / 503 / 504 `http_client_*` | 上游服务出错或超时，查看同刻 `warn` 日志里的目标域名与路径（映射见 [失败分类与状态码](../../crates/plugins/docs/HTTP-CLIENT.md#失败分类与状态码)。测试返回 500 `http_client_fake_route_not_found` 说明 `HttpFake` 漏配了桩路由） |
| 第三方 HTTP | 422 `http_client_private_target_denied` | 调了 `.only_public_targets()` 防 SSRF，而用户传入的 URL 解析到了内网或回环 IP，按非法输入提示用户（见 [重定向与 SSRF](../../crates/plugins/docs/HTTP-CLIENT.md#重定向与-ssrf)） |
| 第三方 HTTP | 500 `http_client_private_upstream_denied` | 全局 `http_client.only_public_targets` 拒绝内网地址。核对上游域名和出口策略，保留对用户输入 URL 的检查 |
| 维护模式 | 业务接口全回 503 `maintenance`（`/readyz` 仍为 200） | 之前执行过 `./app down` 进入了维护状态（重启不会自动解除）。运行 `./app up` 即可立即恢复 |
| 维护模式 | `down`/`up` 退出码 69 `task_shared_storage_required` | 配了多实例集群但没有共享数据库或 Task 存储，无法同步维护开关。配好共享 `database.url` 或 `tasks.storage.url` |
| 维护模式 | `down` 或 `up` 退出码 69、503 `maintenance_unavailable` | 检查工作目录读写权限和 `kxed-maintenance` 文件完整性 |
| 维护模式 | 400 `maintenance_invalid` / 放行路径 429 | 自定义口令不符合 32 到 128 位字母数字横线下划线规则（建议直接用 `down --secret` 自动生成）。输错口令超限则等 `Retry-After` 后访问 `/_kxed/maintenance/<口令>` |
| 运维命令 | 命令查不到线上任务或退出码 69 `does not exist` | 执行命令时的工作目录或 `KXED_ENV` 与服务进程不一致，导致相对路径 SQLite 指到了空位置。切回服务目录或改用绝对路径（见 [执行运维命令](../../deploy/README.md#执行运维命令)） |
| 运维命令 | 退出码 64 提示命令不存在 | 命令名拼错、漏注册对应插件或漏开 `seaorm-migration` 特性。跑 `cargo run -- --help` 对照 `note:` 提示补齐 |
| 运维命令 | 自定义启动参数被当成子命令报 64 退出 | `#[kxed::main]` 把首个非全局选项参数当作运维子命令。应用配置请改走配置文件或环境变量，工具入口写成 `#[derive(Command)]` |
| 运维命令 | 脚本跑破坏性命令报 64 退出 / `--json` 解析失败 | 非交互终端跑删库等危险命令需加 `--force`（见 [SPEC 第 2 节](../reference/SPEC.md#2-应用依赖和入口)）。命令里不要用 `println!`，它会混进脚本读取的 `stdout` |

## 日志与错误上报

- 服务日志写入 `stdout`，启动错误写入 `stderr`。子命令把日志写入 `stderr`，脚本可直接读取 `stdout` 的 JSON。
- 用 `.report_errors(|event: &ErrorEvent| { .. })` 接收 HTTP 5xx、panic、任务和订阅失败。通过 `request_id`、`trace_id` 和 `location` 定位故障。
- 自定义日志输出用 `.logging(Logging::from_env()?.layer(custom_layer))`，见[日志配置](../reference/CONFIGURATION.md#进程缺省行为)。
