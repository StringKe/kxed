# 常见问题

进程起不来、编译报错或接口返回意外状态码时，直接在本页搜索终端报错英文原文或 HTTP 错误码（`error` 字段）。每节先给速查表，带链接的条目在表后给出完整报错原文与修复命令；表里没有的线上异常见末尾 [日志与错误上报](#日志与错误上报)。

## 启动失败与配置

启动期配置或端口有问题时，进程会直接退出并打印具体配置键。发布前可先跑 `cargo run -- config check` 一次性检查全部配置项（见 [配置预检](../CONFIGURATION.md#配置预检)）。

| 现象 / 终端报错 | 为什么发生 | 怎么解决 |
|---|---|---|
| [错误含 `cannot be bound`](#端口被占用) | 监听端口已被其他进程占用 | 查出占用进程并停掉，或修改监听端口 |
| [改了配置文件没生效](#改了配置没生效) | 放错了目录、文件名拼错或环境变量少写了下划线 | 看启动日志 `configuration loaded` 核对实际读取路径 |
| 错误含 `selected but` 与 `does not exist` | `KXED_ENV` 指定的环境目录与 `.env.<env>` 都不存在 | 改对 `KXED_ENV`，或新建 `config/environments/<env>/` |
| 错误含 `have no ConfigSection` | 配置键前缀拼错，没有任何结构体读取该段配置 | 修正键名拼写，自定义配置需加 `#[derive(ConfigSection)]`（见 [配置](03-config.md)） |
| 错误含 `path "users" must start with '/'` | 路由路径漏写了前导斜杠（`group` 内同样要求） | 改成 `"/users"`，组根路径写 `"/"` |
| [Task 或 dispatch 声明重名](#声明重名) | 不同模块定义了同名的 `#[task]` 或 `#[dispatch]` | 给其中一个加上 `name = ".."` 区分 |

### 端口被占用

终端报错原文：

```text
server.http.bind 127.0.0.1:8080 cannot be bound: Address already in use
```

- 原因：8080 端口（或集群 UDP 端口）已被别的程序监听。
- 解决：查出占用进程后停掉它，或按 [配置](03-config.md#改端口) 换一个端口：

```bash
# 查 HTTP 等 TCP 端口占用
lsof -nP -iTCP:8080 -sTCP:LISTEN
# 查集群默认 gossip UDP 端口占用
lsof -nP -iUDP:7901
```

### 改了配置没生效

- 原因：配置文件没放在当前工作目录的 `config/` 下，或环境变量把双下划线 `__` 写成了单下划线。
- 解决：查看启动日志里 `target` 为 `kxed::config` 的 `configuration loaded` 行（`files` 与 `dotenv` 是实际加载的文件，`dotenv_ignored` 是被忽略的键），确保文件名等于配置段名，环境变量写成 `KXED__段名__键名`。

### 声明重名

终端报错是以下四种之一：

```text
Task name .. is declared twice
dispatch name .. is declared twice
Task key .. is derived by both
dispatch key .. collision
```

- 原因：两个模块里声明了同名的 `#[task]` 类型或 `#[dispatch]` 函数。
- 解决：按报错提示，给其中一个加上 `#[task(name = "..")]` 或 `#[dispatch(name = "..")]`（线上已有任务记录时先看 [跨进程名字与改名](../SPEC.md#712-跨进程名字与改名)）。

## 日志与就绪检查

| 现象 | 为什么发生 | 怎么解决 |
|---|---|---|
| 终端看不到调试日志 | 默认日志级别是 `info`，或把 `RUST_LOG` 写进了 `.env`（不生效） | 在命令行执行 `RUST_LOG=debug cargo run`，按模块过滤见 [按 crate 过滤日志](#按-crate-过滤日志) |
| [`/readyz` 返回 503](#readyz-返回-503) | 进程刚启动、正在停机、插件依赖未连通或集群未达多数派 | 查看响应正文里的 `reason:` 行对症处理 |
| [接口返回与预期不符](#验证命令的输出与预期不一致) | 改完代码没重启服务，或请求触发了下游错误 | 重启 `cargo run`，对照日志和 `/metrics` 排查 |

### 按 crate 过滤日志

把包名里的 `-` 换成 `_` 即可单独打开某一部分的 `debug` 日志，例如 `RUST_LOG=info,kxed_runtime::task=debug` 或 `RUST_LOG=info,kxed_plugins::auth=debug`。配置、插件生命周期和 Livecell 使用固定 target：`kxed::config`、`kxed::plugin`、`kxed::livecell`（完整列表见 [NAMING 第 7 节](../NAMING.md#7-指标告警日志与-span)）。

### readyz 返回 503

`/readyz` 返回 503 时，第一行是 `not ready`，后续每行给出具体 `reason:`：

| `reason` 内容 | 原因与处理办法 |
|---|---|
| `starting` / `draining` | 正在启动或优雅停机，无需干预 |
| `plugin <name>` | 对应插件连不上外部依赖（如数据库或 Redis），检查连接配置 |
| `health check <name>` | `App::health_check` 注册的自定义检查失败，查看同刻错误日志（见 [就绪检查](03-config.md#就绪检查)） |
| `placement degraded` | 多实例集群在线实例不足多数派，检查实例存活、`fabric.discovery.mode` 或 `fabric.seeds`（见 [多实例集群](16-cluster.md)） |
| `resident takeover pending` | 多实例冷启动或扩容后的保护期，等待默认 7.5 秒后自动恢复 200 |

### 验证命令的输出与预期不一致

- 先重启服务进程（改了 Rust 源码或配置文件不会热重载），再跑 `curl -s http://127.0.0.1:8080/metrics` 对照 `kxed_*` 计数和终端 `warn` / `error` 日志。
- 运行 `cargo run -- ai describe --json` 可一次性查看当前二进制注册的全部路由、Procedure Schema、配置预检与契约诊断；本地开发环境挂载 `InspectPlugin` 后还可通过 `/inspect` 或 `POST /inspect/mcp` 实时排查最近报错请求与慢 SQL（见 [AI 辅助开发](04-commands.md#ai-辅助开发ai-describe-与-ai-create)）。
- 接口返回 JSON 错误时，按 `error` 字段查阅对应错误码表：[HTTP 参考](../HTTP.md#路由与错误写法)、[后台任务](10-tasks.md#提交与读取结果的错误)、[Resident](14-residents.md#调用与错误)、[Result dispatch](15-dispatch.md#错误与分类)。

## 监听、插件与集群校验

| 现象 / 终端报错 | 为什么发生 | 怎么解决 |
|---|---|---|
| [错误含 `is reachable beyond loopback`](#绑定非回环地址被拒绝) | 监听了 `0.0.0.0` 等非本地地址（或运行 release 包），但漏配了安全项 | 按错误里 `; also` 列出的缺项逐一补齐 |
| [错误含 `read by plugins this App does not register`](#配置了没有-plugin-读取的-section) | 配置文件写了某个插件的配置，但 `App` 没注册该插件 | 在 `App::new()` 上补 `.plugin(..)`，或删掉多余配置 |
| [集群启动拒绝进程内存储](#配了-seeds-却用进程内存储) | 配置了 `fabric.discovery.mode` 或 `fabric.seeds` 组集群，但任务、会话、缓存或限流仍用单机内存或相对路径文件 | 切换为共享数据库或 Redis |

### 绑定非回环地址被拒绝

监听非 `127.0.0.1` 地址（或运行 release 构建，`this release build serves public connections`）时，启动报错会用 `; also` 一次列出全部缺失的安全配置：

```text
is reachable beyond loopback
server.management.bind is required
security.trusted_proxy.policy
KXED_ENV is unset
```

按提示逐条补齐即可（详见 [`SECURITY.md`](../../SECURITY.md)）：

- 开启 `security` 特性并注册 `SecurityPlugin`，同时设好 `security.trusted_proxy.policy`（客户端直连写 `peer`，挂在反向代理后写 `forwarded_headers`）；纯内网测试不装安全插件可显式设 `server.http.allow_without_security = true`。
- 配置独立的管理端口 `server.management.bind`。
- 设置部署环境变量 `KXED_ENV=production`（避免线上误读 `local` 开发配置）。

### 配置了没有 plugin 读取的 section

- 原因：配置文件或环境变量里写了某段配置（如 `i18n (I18nPlugin or LivecellPlugin)`），但代码里没注册对应的插件。
- 解决：注册报错括号里提示的插件，或删掉不用的配置段；如果是业务代码自己读这段配置，在 `App` 上加 `App::uses_config::<DatabaseConfig>()` 声明即可（见 [配置](03-config.md)）。

### 配了 seeds 却用进程内存储

- 原因：开启了 `fabric.discovery.mode` 或配置了 `fabric.seeds` 组集群，但 Task 存储、Cache、Session、限流、认证存储、可靠推送或对象存储仍落在单机内存里，会导致各节点数据不一致。
- 解决（判定表见 [进程内数据的判定](../SCALING.md#进程内数据的判定)）：
  - 会话、缓存与限流：开启 `cluster-backends`（或单独开 `session-redis`、`cache-redis`、`security-redis`），注册 `RedisPlugin` 并把各自的 `backend` 设为 `"redis"`。
  - 会话与认证走数据库：开启 `seaorm-*` 并注册 `SeaOrmPlugin`，设 `session.backend = "database"` 加 `AuthPlugin::new().with_database(accounts)`（Fly 后台用 `FlyAccountPlugin::seaorm` 一键配齐）。
  - 对象存储：改用 `ObjectStorePlugin::new()` 并配置 `object_store.s3.*`。
  - 确实允许每个节点各算各的时，把报错指出的名字填进 `fabric.allow_process_local`。

## 编译失败

宏与 trait 报错有时会连带打印几条内部类型提示，**只看第一条报错**即可定位问题：

| 首条编译报错关键字 | 为什么发生 | 改哪一行解决 |
|---|---|---|
| [缺 `#[kxed::handles]`](#缺-kxedhandles) | `impl Handles<M>` 上漏写了宏属性 | 补上 `#[kxed::handles]`（或 prelude 下的 `#[handles]`） |
| [`handle` 返回类型不对](#handle-返回类型不对) | `handle` 的错误类型与 `activate` 不一致 | 把返回类型改成报错提示的 `Result<Reply, E>` |
| [Resident 不处理这个消息](#resident-不处理这个消息) | `call` 传入了该 Resident 没实现的消息类型 | 补写 `#[handles] impl Handles<Msg> for Room` |
| [错误类型没有 `CallFailure`](#错误类型没有-callfailure) | 重试任务或 `CallRetry` 用了 `String` 等无分类错误 | 改回 `AppErr`，或在自定义错误枚举上加 `#[derive(kxed::CallFailure)]` |
| [`ConfigSection` 缺 `Deserialize`](#configsection-缺-deserialize) | 配置结构体只派生了 `ConfigSection` | 改成 `#[derive(Deserialize, ConfigSection)]` |
| [`config(check = ..)` 签名不对](#configcheck---签名不对) | 校验函数没返回 `Result<(), E>` | 改为返回 `Result<(), String>` 或 `Result<(), AppErr>` |
| [`config(default = ..)` 字面量与类型对不上](#configdefault---字面量与类型对不上) | 默认值给数字字段写了引号字符串（或反之） | 改成匹配字段类型的字面量，如 `default = 50` |
| [Task 的错误类型不能序列化](#task-的错误类型不能序列化) | `run` 返回了 `kxed::Result`（含不可序列化的 `Box<dyn Error>`） | 改成 `Result<O, AppErr>` |
| [Resident 的错误类型不能序列化或 Clone](#resident-的错误类型不能序列化或-clone) | `activate` 返回了 `kxed::Result` | 改成 `Result<Self, AppErr>` |
| [`#[dispatch]` 返回类型不能序列化](#dispatch-返回类型不能序列化) | 返回值或错误不支持跨进程序列化 | 改成 `Result<T, AppErr>` 或补 `Serialize, Deserialize` |
| [`#[on(..)]` 订阅函数的参数写法](#on-订阅函数的参数写法) | 上下文没传引用或顺序写反了 | 改成 `(ctx: &AppCtx, event: E)` 或只写 `(event: E)` |
| [找不到类型或模块](#找不到类型或模块) | 用到了不在 `prelude` 里的类型 | 补 `use kxed::task::..` 等子模块导入 |
| [`Router::route` 收到 axum 的 `MethodRouter`](#routerroute-收到-axum-的-methodrouter) | 误导入了 `axum::routing::get` | 改用 `kxed::prelude::*` 里的 `get`、`post` |
| [租户实体的同名方法参数不对](#租户实体的同名方法参数不对) | `#[kxed::tenant]` 实体查询漏传了第一个租户参数 | 改成 `Entity::find(&ctx)?`、`model.update(&ctx, &db)` |
| [`group` 闭包里找不到 `map_axum`](#group-闭包里找不到-map_axum) | `map_axum`、`merge_axum`、`fallback` 只在顶层 `Router` 可用 | 移到 `.group(..)` 外面，加中间件直接用 `.layer(..)` |
| [Command 派生与实现对不上](#command-派生与实现对不上) | 写了 `#[derive(Command)]` 没写 `impl Command`，或字段未实现 `FromStr` | 补齐 `impl Command`，命令行参数换成支持 `FromStr` 的类型 |
| [Procedure 带 `Found` 漏写 `can`](#procedure-带-found-漏写-can) | 用 `Found<Entity>` 查记录却没声明权限动作 | 在宏上补 `can = "update"` 并在 `App` 注册对应 `Policy` |
| [局部变量与 Procedure 同名](#局部变量与-procedure-同名) | 函数内 `let` 变量名与 `#[query]` / `#[mutation]` 函数同名报 E0308/E0530 | 把函数内的局部变量换个名字 |

### 缺 kxed::handles

```text
is missing `#[kxed::handles]`
```

在对应消息的 `impl Handles<..>` 上加上 `#[handles]` 即可（忽略后续 `HandlesAttribute` 内部提示，见 [有状态房间](14-residents.md)）。

### handle 返回类型不对

```text
`handle` returns `X`, the Resident requires `Y`
```

同一个 Resident 的所有 `handle` 方法共用同一个错误类型（默认取 `activate` 返回的 `Result<Self, E>` 中的 `E`，见 [声明参数](14-residents.md#声明参数)）。把 `handle` 返回值改成报错里要求的 `Y` 即可（忽略后续 `{anon_assoc#0}` 提示）。

### Resident 不处理这个消息

```text
`Room` does not handle `Pong`
```

`call`、`call_until` 或 `notify` 传入了未实现的消息类型，为 `Room` 补上 `#[handles] impl Handles<Pong> for Room` 即可。

### 错误类型没有 CallFailure

```text
`T` does not implement `CallFailure`, so its failure class is unknown
```

`#[task(retry = "at_least_once")]`、`durable` 订阅或 `CallRetry` 需要知道哪些错误该重试。把错误类型换成 `AppErr`，或在自定义错误枚举上加 `#[derive(kxed::CallFailure)]`（见 [错误与分类](15-dispatch.md#错误与分类)）。

### ConfigSection 缺 Deserialize

```text
#[derive(ConfigSection)] needs `<类型名>` to implement `Deserialize`
```

配置结构体补上 `Deserialize`，写成 `#[derive(Deserialize, ConfigSection)]`（见 [配置](03-config.md)）。

### config(check = ..) 签名不对

```text
#[derive(ConfigSection)] `check = ..` requires `fn(&Self) -> Result<(), E>` with `E: Display`, but the check function returns `<实际返回类型>`
```

把自定义校验函数的签名改成 `fn(&Self) -> Result<(), String>`（或任意实现了 `Display` 的错误类型）。

### config(default = ..) 字面量与类型对不上

```text
`usize` field takes a number literal; write default = 50 without quotes
```

去掉多余引号（或给 `String` 字段补上引号），让 `default = ..` 的字面量类型与字段类型一致。

### Task 的错误类型不能序列化

```text
cannot be a Task error: Task errors are stored with the task record and must be Serialize + Deserialize
```

不要在 `#[task]` 的 `run` 里返回 `kxed::Result`（它只用于 `main` 函数），改成 `Result<O, AppErr>` 或给自定义错误加上 `#[derive(Serialize, Deserialize)]`（见 [后台任务](10-tasks.md)）。

### Resident 的错误类型不能序列化或 Clone

```text
cannot be a Resident error: Resident errors cross processes and must be Serialize + Deserialize + Clone
```

把 `activate` 的返回类型从 `kxed::Result<Self>` 改成 `Result<Self, AppErr>`，或给自定义错误加上 `#[derive(Clone, Serialize, Deserialize)]`。

### dispatch 返回类型不能序列化

```text
cannot be a #[dispatch] return type: the reply crosses processes
```

把 `#[dispatch]` 函数的返回类型改成 `Result<T, AppErr>`，或给返回值与错误类型加上 `#[derive(Serialize, Deserialize)]`（见 [函数签名](15-dispatch.md#函数签名)）。

### on 订阅函数的参数写法

报错首行以 `#[on(` 开头，含 `first parameter must be` 或 `always receives the event after the context`。订阅函数只接受 `(event: E)` 或 `(ctx: &AppCtx, event: E)`（`durable` 订阅可写 `ctx: &TaskCtx`），上下文必须传不可变引用 `&` 且排在事件前面（见 [事件](12-events.md)）。

### 找不到类型或模块

```text
cannot find type `X` in this scope
cannot find type `X` in crate `kxed`
cannot find `task` in `task`
```

- `prelude` 只导出最常用的宏与入口类型；用到 `TaskId`、`TaskStatus`、`RetryPolicy` 等类型时补 `use kxed::task::{RetryPolicy, TaskId, TaskStatus};`（完整模块路径表见 [SPEC 第 2 节](../SPEC.md#2-应用依赖和入口)）。
- 属性宏直接写 `#[kxed::task]`（或导入 prelude 后写 `#[task]`），不要写成 `#[kxed::task::task]`。

### Router::route 收到 axum 的 MethodRouter

首行是：

```text
`Router::route` takes a kxed `MethodRoute`
```

删掉 `axum::routing::get` 导入，改用 `kxed::prelude::*` 提供的 `get`、`post`；如果确实要挂载第三方现成的 axum `MethodRouter`，用 `kxed::http::MethodRoute::from_axum(..)` 包一层（见 [HTTP 参考](../HTTP.md#路由与错误写法)）。

### 租户实体的同名方法参数不对

加了 `#[kxed::tenant]` 的实体强制要求第一个参数传入租户来源：

- `Entity::find()` 漏参时，首行是 E0061 `this function takes 1 argument but 0 arguments were supplied`。
- `model.insert(db)` 漏传租户时，首行是 E0277 `` `DatabaseConnection` is not a tenant source ``。

统一把租户来源放在第一个参数：`Entity::find(&ctx)?`、`model.update(&ctx, &db)`、`model.update_checked(&ctx, &db)`，后台任务里传 `&self.who`（见 [按租户隔离数据](05-database.md#按租户隔离数据)）。

### group 闭包里找不到 map_axum

`group` 闭包里首行是：

```text
no method named `map_axum` found for mutable reference `&mut kxed::http::Router<Grouped>`
```

`map_axum`、`merge_axum` 和 `fallback` 作用于整棵路由树，移到 `.group(..)` 外面的顶层 `Router` 调用；只想给一组路由加中间件时直接调 `.layer(..)`（见 [路由分组与局部中间件](../HTTP.md#路由分组与局部中间件)）。

### Command 派生与实现对不上

```text
`ReplayOrder` derives Command but does not implement it
`T` cannot be a command argument
```

第一条补上 `impl Command for ReplayOrder`；第二条把命令结构体里的字段换成实现了 `FromStr` 的基础类型（见 [运维命令](04-commands.md#写一条命令)）。

### Procedure 带 Found 漏写 can

```text
#[mutation] binds a record with `Found<..>`, which does no authorization; add can = "<action>" so the Policy judges the record
```

用 `Found<Entity>` 自动查库绑定记录时，必须在宏上写明权限动作（如 `#[mutation(.., can = "update")]`），并在 `App::new().policy::<Model>(..)` 注册对应权限策略（见 [Procedure 教程](02-procedures.md#列表记录绑定与发货)）。

### 局部变量与 Procedure 同名

`#[query]`、`#[mutation]`、`#[subscription]` 会生成同名单元结构体。如果在函数内部又写了同名局部变量（例如在 `fn total` 里写 `let total = 1;`），编译器会误当成结构体解构并报错 E0308 或 E0530，把局部变量改名为 `sum` 等即可（见 [同名的局部变量与参数](02-procedures.md#同名的局部变量与参数)）。

## Task、事件与队列

| HTTP 状态码与错误码 | 为什么发生 | 怎么解决 |
|---|---|---|
| [500 `task_origin_forbidden`](#500-task_origin_forbidden) | 在 `#[on(E, every_process)]` 订阅里调用了 `submit` 或 `emit` | 去掉 `every_process`，或改用 `durable` 订阅 |
| [500 `event_transaction_unsupported`](#emit-返回-500-event_transaction_unsupported) | `emit(..).within(&txn)` 没配同库 SQL 任务存储 | 让 `tasks.storage.url` 留空跟随业务库（无 Task 声明时显式设成 `database.url`） |
| [SQLite 上 503 `task_storage_unavailable`](#sqlite-上-503-task_storage_unavailable) | 用 `db.begin()` 开了延迟锁事务，并发写锁升级失败 | 改用 `db.begin_write().await?` 开启立即写事务 |
| [500 `task_transaction_database_mismatch`](#500-task_transaction_database_mismatch) | `.within(&txn)` 的业务事务与任务存储不在同一个库 | 删掉指向别处的 `tasks.storage.url`（测试里内存库换成临时文件） |
| 500 `event_durable_storage_required` | 事件有 `durable` 订阅者，但自定义组装的 `TaskPlugin` 没接存储 | 改用 `kxed::App` 启动，或给 `TaskPlugin` 接上 `with_sql_storage` |
| [400 `task_invalid_exclusive_key` / `task_invalid_unique_key`](#400-task_invalid_exclusive_key) | 互斥键（1~128 字节可见 ASCII）或唯一键（1~256 字节）超长或含空格中文 | 键里只放数字或英文 ID，长文本先算哈希值 |
| 400 `task_invalid_unique_period` | `.unique_period(..)` 超出 1ms 到 365 天范围 | 调整时间窗为合法整毫秒时长 |
| [500 `task_internal`](#500-task_internal) | 内存模式下用了唯一键、互斥键、任务链或失败钩子 | 开启 `task-sqlite` 等持久化存储（同时写 `.unique` 与 `.cancellation` 也会报错，二选一） |
| 队列命令退出码 64 或 400 `task_invalid_queue_control` | 传入了未声明的队列名，或队列并发大于总 `tasks.concurrency` | 跑 `./app task queue list` 核对已声明队列名 |

### 500 task_origin_forbidden

`#[on(E, every_process)]` 在每个实例都会跑一遍，为防止把下游任务放大 N 倍，框架禁止在里面提交任务、注册 Cron 或继续 `emit`。需要执行后台动作请去掉 `every_process` 或改成 `durable`；只是推消息给前端连接直接调 `ctx.broadcast`（见 [订阅里能做什么](12-events.md#订阅里能做什么)）。

### emit 返回 500 event_transaction_unsupported

`.within(&txn)` 要求任务存储与业务事务在同一个 SQL 数据库里（Redis 或内存模式不支持）。有 Task 或 `durable` 订阅时删掉 `tasks.storage.url` 让它自动共用 `database.url`；纯普通事件订阅的应用把 `tasks.storage.url` 显式设成与 `database.url` 相同即可（不需要同事务时直接去掉 `.within`，见 [与业务写入同提交](12-events.md#与业务写入同提交)）。

### SQLite 上 503 task_storage_unavailable

SQLite 并发写入时，`db.begin()` 开启的事务如果先读后写，升级写锁容易撞锁返回 503。统一改成 `ctx.db()?.begin_write().await?`（在 SQLite 上直接加 `IMMEDIATE` 写锁，见 [与业务写入同提交](12-events.md#与业务写入同提交)）。

### 500 task_transaction_database_mismatch

`.within(&txn)` 检测到事务连接与任务存储不在同一个库。常见原因与修法：

- 配了独立的 `tasks.storage.url`：删掉它，让任务存储跟随主 `database.url`（见 [提交与结果](10-tasks.md#提交与结果)）。
- 测试用了 `sqlite::memory:`：内存库每次打开互不相通，测试 `.within` 时把 `database.url` 指向临时 SQLite 文件。
- 数据库连接池前挂了轮询多台 MySQL 的代理：改为直连同一台主库（见 [事务内接纳](../../crates/runtime/docs/STORAGE.md#事务内接纳)）。

### 400 task_invalid_exclusive_key

互斥键要求是 1 到 128 字节的不含空格可见 ASCII 字符（唯一键 `task_invalid_unique_key` 要求 1 到 256 字节）。检查 `#[task(exclusive = "account:{id}")]` 展开后的字段是否混入了中文、空白或空字符串，任意用户输入先做哈希再拼键（见 [去重与并发限制](10-tasks.md#去重与并发限制)）。

### 500 task_internal

日志里看到 `UniqueNeedsStorage`、`ChainNeedsStorage` 或启动提示 `requires durable Task storage`，是因为显式内存模式不支持唯一键、互斥键、任务链（`.then`/`.catch`）、`failed` 钩子和全局限速，接上持久化 Task 存储即可（见 [失败钩子与任务链](10-tasks.md#失败钩子与任务链)）。若日志为 `UniqueLinkedCancellation`，去掉同时设置的 `.unique` 或 `.cancellation(..)` 之一。

## 认证、授权与两步登录

| 状态码与错误码 | 为什么发生 | 怎么解决 |
|---|---|---|
| [`require_role` 对所有人返回 403](#require_role-对所有用户都返回-403) | 该 guard 没挂角色权限数据源（或 Fly 用户未选所属租户） | 调 `with_access` 注册权限源；Fly 后台跑 `fly member show` 检查租户成员关系 |
| [`require_role` 对有角色的用户也返回 403](#require_role-对有角色的账户也返回-403) | 签发 token 时 `LoginOptions::abilities` 限制了子集权限 | 改用 `LoginOptions::default()` 签发全权限会话 |
| 500 `policy_not_registered` | 未在 `App` 注册该类型的 `Policy`，或校验时传成了 `&Arc<Post>` | 注册 `App::policy::<Post>(..)`，授权时传 `&Post`（见 [对象级授权](07-auth.md#对象级授权)） |
| [403 `tenant_required`](#403-tenant_required) | 当前登录身份缺少租户标识，或租户 ID 格式不规范 | 在 JWT claim / 登录态写入规范租户 ID；无身份命令用 `TenantId::trusted` |
| [401 `invalid_login_challenge`](#401-invalid_login_challenge) | 两步登录 challenge 已超 5 分钟、密码刚改过或多节点 `app.key` 不一致 | 退回第一步重新输密码取新 challenge，统一集群 `app.key` |
| [401 `invalid_two_factor`](#401-invalid_two_factor) | 6 位动态码重复使用，或服务器时钟偏差超过 30 秒 | 等下一个 30 秒新码再试，校准服务器 NTP 时间 |
| [403 `auth_password_confirmation_required`](#403-auth_password_confirmation_required) | 敏感操作缺少 `x-password-confirmation` 头或确认已超时 | 前端弹窗验证密码拿到新确认 token 后重发 |
| 500 `auth_password_confirmation_unsupported` | 当前 JWT 既无 `exp` 也无 `jti`，无法绑定确认凭据 | 给 JWT 加上 `exp` 或 `jti`（见 [确认密码](../../crates/plugins/docs/AUTH-README.md#确认密码)） |
| 409 `totp_enabled_conflict` / `totp_disabled_conflict` | 账户已开启 TOTP 却重复开启，或未开启就重置恢复码 | 换绑验证器先停用再启用；先完成扫码确认再生成恢复码 |
| [422 `totp_invalid_setup` 或 `totp_invalid_code`](#422-totp_invalid_setup-或-totp_invalid_code) | 绑定 token 超过 10 分钟过期，或扫了旧二维码 | 重新调用 `begin` 生成新二维码扫码验证 |

### require_role 对所有用户都返回 403

看终端日志是否出现 `guard has no GuardAccess source` 或 `no authentication plugin publishes GuardAccess`。普通应用在 `AuthPlugin` / `AuthGuard` 上调 `with_access` 挂上角色查询实现；Fly 后台默认读当前租户的成员角色（不重复注册 `AuthPlugin`），全员 403 说明没进租户路径或不是该租户成员，跑 `fly member show` 核对（见 [角色与权限](07-auth.md#角色与权限)）。

### require_role 对有角色的账户也返回 403

`issue_token` 传入自定义 `abilities` 列表（或空列表）时，该 token 仅限所列权限且不再拥有账户角色。需要完整角色权限请传 `LoginOptions::default()`。

### 403 tenant_required

检查 JWT 是否包含 `auth.jwt.tenant_claim` 指定的字段，且租户列为 `i64` 或 `Uuid` 时格式规范（如不含前导零、小写 UUID）。后台任务通过载荷里的 `TaskIdentity` 传租户；定时任务和运维命令用 `TenantId::trusted(val)`（数据库读出的值接 `.map_err(AppErr::invariant)?`，见 [按租户隔离数据](05-database.md#按租户隔离数据) 与 [认证合同的租户](../../crates/plugins/docs/AUTH.md#租户)）。

### 401 invalid_login_challenge

两步登录第一步签发的 challenge 有效期为 5 分钟，改密或停用账户会立即令旧凭据失效。让前端退回密码登录页重取，并确认集群所有节点的 `app.key` 完全一致（见 [JSON 两步登录](../../crates/plugins/docs/AUTH-README.md#json-两步登录)）。

### 401 invalid_two_factor

同一个 6 位 TOTP 验证码只能使用一次（防重放），且服务器时间与手机验证器不能相差超过 30 秒；300 秒内连续错满 5 次会触发 429 `rate_limited`。校准机器时间，等下一个码再提交。

### 403 auth_password_confirmation_required

改密码、关闭两步验证等高危接口要求近期验证过密码。检查请求头是否带了 `x-password-confirmation`（表单应用检查 session 里的 `RECENT_AUTH_SESSION_KEY`），且未超过路由设定的 `max_age`、期间未重新登录换 token（见 [确认密码](../../crates/plugins/docs/AUTH-README.md#确认密码)）。

### 422 totp_invalid_setup 或 totp_invalid_code

`totp_invalid_setup` 表示绑定二维码已超过 10 分钟有效期或跨节点 `app.key` 不一致，重新调 `begin` 获取新码即可；`totp_invalid_code` 表示手机扫的不是本次二维码或服务器时钟不准（见 [JSON 应用的 TOTP 管理](../../crates/plugins/docs/AUTH-README.md#json-应用的-totp-管理)）。

## 路由绑定、请求校验与限流

| 状态码与错误码 | 为什么发生 | 怎么解决 |
|---|---|---|
| 400 `invalid_path` | 客户端把 `"abc"` 传给了 `i64` 主键路径参数 | 属于客户端入参错误；若主键本身是 UUID/字符串，修改实体主键类型 |
| [500 `invalid_path`](#found-返回-500-invalid_path) | 多参数路由未指明 `Found<E>` 读哪个参数，或参数名写错 | 设置 `#[kxed::tenant(param = "note")]` 与路由 `{note}` 一致 |
| 403 `tenant_mismatch` | URL 路径里的租户与当前登录身份所属租户不同 | `tenant_route` 正常拦截越权访问，前端改用当前租户拼 URL |
| 500 `tenant_invalid_route` | `tenant_route("..")` 指定的参数名在路由模板里不存在 | 改成与路由模板 `{tenant}` 完全一致的名字 |
| 400 `invalid_page` | 分页参数越界（`page` 从 1 起，`per_page`/`limit` 为 1~100）或游标被篡改 | 看响应 `parameter` 字段修正参数，`after` 原样传回 `next_cursor`（见 [列表分页](22-openapi-http-client.md#列表分页)） |
| 413 `file_too_large` / `too_many_fields` / `invalid_body` | 上传单文件、表单项数超 `FileRule`，或总请求体超 `server.http.max_body_bytes` | 按需调大 `FileRule::max_bytes`、`max_fields` 与 `server.http.max_body_bytes`（见 [文件上传与对象存储生产要点](20-files-storage.md#文件上传与对象存储生产要点)） |
| [429 限流](#返回-429) | 触发登录保护、`ctx.rate_limiter()` 或 `security.rate_limit` | 按响应头 `Retry-After` 秒数退避，或放宽对应配额 |

### Found 返回 500 invalid_path

日志出现 `several path parameters` 或 `not a parameter of this route`。当路由包含多个路径参数（如 `/teams/{team}/notes/{note}`）时，必须在实体上用 `#[kxed::tenant(param = "note")]`、`#[kxed::audit(param = "note")]` 或 `RouteBinding::PARAM` 指明主键对应哪个参数（见 [路由模型绑定](../../crates/plugins/docs/SEAORM.md#路由模型绑定)）。

### 返回 429

按响应体是否带 `rate_limited` 定位限流规则：

- JSON 带 `"error": "rate_limited"`：来自业务代码 `ctx.rate_limiter()?.check(..)` 或认证内置防爆破配额（`SOURCE_QUOTA` 同 IP 60 秒 20 次失败、`LOGIN_QUOTA`、`ACCOUNT_LOGIN_QUOTA`、`TWO_FACTOR_QUOTA`、`PASSWORD_CONFIRMATION_QUOTA`，见 [账户注册与登录接口](08-accounts.md)）。若挂在反向代理后全员被限流，说明漏配了 `forwarded_headers` 导致所有人共用代理 IP。
- 不带 `rate_limited`：来自全局 `security.rate_limit` 配置，按需调大配额，多实例下记得切到 Redis 后端（见 [handler 内按主体限流](../../crates/plugins/docs/SECURITY.md#handler-内按主体限流)）。

## 签名与 Webhook

| 状态码 / 启动报错 | 为什么发生 | 怎么解决 |
|---|---|---|
| [500 `app_key_missing`](#500-app_key_missing) | 调用了加解密、签名链接、私有 Cookie 或两步验证，但未配 `app.key` | 生成 64 字节随机密钥填入 `KXED__APP__KEY` |
| [签名链接 403 `signature_invalid`](#签名链接-403-signature_invalid) | 链接已过期、反向代理改写了路径，或多节点 `app.key` 不同 | 统一 `app.key`（轮换旧密钥放 `app.previous_keys`），按代理改写后的路径签发 |
| [Webhook 403 `signature_invalid`](#webhook-回调-403-signature_invalid) | `SCHEME` 选错、密钥填错、机器时钟差超 5 分钟或提前消费了 body | 核对平台 `WebhookScheme` 与密钥，把 `VerifiedWebhook` 放在提取参数最前 |
| [Webhook 500 `webhook_invalid_secret`](#webhook-回调-500-webhook_invalid_secret) | 第三方 `SCHEME` 漏配 `webhooks.<name>.secret` 或格式非法 | 配置 `KXED__WEBHOOKS__<NAME>__SECRET`，并在 `App` 挂 `.webhook::<S>()` 提前预检 |
| [启动报 `App::webhook at <location> failed`](#启动报-appwebhook-failed) | 注册的 Webhook 来源缺少密钥或 base64 解码失败 | 按报错指出的 `<name>` 补齐合法的 `webhooks.<name>.secret` |

### 500 app_key_missing

运行下面命令生成密钥并配置到 `KXED__APP__KEY`（多实例集群必须使用同一个值，见 [加密与签名](23-signing-webhooks.md#加密与签名)）：

```bash
openssl rand 64 | base64 | tr -d '\n'
```

### 签名链接 403 signature_invalid

签名覆盖编码后的 URL path、排序后的 query 和 `expires`（不含域名与协议）。如果前置网关做了路径前缀剥离，签发时要按网关转发给后端的实际路径签名；轮换密钥时把旧密钥保留在 `app.previous_keys` 里过渡（见 [crypto README](../../crates/core/src/crypto/README.md#格式)）。

### webhook 回调 403 signature_invalid

逐项检查：`WebhookSource::SCHEME` 是否与发送方平台匹配（`Stripe`、`Github`、`StandardWebhooks` 或默认 `Kxed`）；`secret` 是否为最新签名密钥（轮换期旧值放 `previous_secrets`）；本机时间偏差是否在 5 分钟内；中间件或 handler 有没有在 `VerifiedWebhook` 之前改动原始请求体（见 [接收 webhook](23-signing-webhooks.md#接收-webhook)）。

### webhook 回调 500 webhook_invalid_secret

非 `Kxed` 签名方案必须配置 `webhooks.<name>.secret`（`StandardWebhooks` 去掉 `whsec_` 前缀后必须是合法 base64）。建议在 `App::new()` 上调 `.webhook::<来源>()`，这样漏配密钥在启动期就能立刻发现。

### 启动报 App::webhook failed

`config check` 或启动出现：

```text
App::webhook at <location> failed: webhooks.<name> uses scheme ...
```

按报错指出的来源名称补齐 `webhooks.<name>.secret`（默认的 `Kxed` 方案不单独配 `secret` 时也可用全局 `app.key`）。

## 数据库与事务

| 状态码 / 启动报错 | 为什么发生 | 怎么解决 |
|---|---|---|
| 409 `database_version_conflict` | 乐观锁检测到记录已被他人抢先修改或删除 | 客户端重新拉取最新记录与版本号后再提交（见 [乐观锁](05-database.md#事务第二个数据库与乐观锁)） |
| 500 `database_connection_missing` | `ctx.db_of("name")` 指定的具名连接未配置 | 配置 `database.connections.<name>.url`（环境变量 `KXED__DATABASE__CONNECTIONS__<NAME>__URL`） |
| 503 `database_busy` | 高并发下触发数据库死锁、锁超时或 SQLite `BUSY` | 改用 `ctx.transaction(3, ..)` 自动重放冲突事务（SQLite 写事务用 `begin_write`） |
| [500 `database_backend_unsupported`](#500-database_backend_unsupported) | 在 MySQL / TiDB 上调用了不支持的 `exec_with_returning` | 改为先执行 `exec` 再查询，或在事务内先查后改 |
| [`from_connection` 启动失败](#from_connection-的应用启动失败) | 外部传入的连接池与 `database.url` 指向不同实例，或缺少系统函数权限 | 确保两边直连同一台主库，PostgreSQL 补授 `pg_control_system()` 权限 |
| [PostgreSQL 缺 `pg_control_system` 权限](#postgresql-上-pg_control_system-被收回) | 数据库加固脚本收回了 `pg_control_system()` 执行权 | 执行 `GRANT EXECUTE` 恢复权限 |
| [500 `account_transaction_database_mismatch`](#事务内删账户返回-500-account_transaction_database_mismatch) | `delete_user_within` 传入的事务不在账户表所在的默认库上 | 用默认库 `ctx.db()?.begin_write().await?` 开启事务 |

### 500 database_backend_unsupported

日志出现 `exec_with_returning on <表> is not available on MySql` 或 `BackendNotSupported`。MySQL 与 TiDB 不支持带冲突处理的 `exec_with_returning` 以及租户批量写入的 `exec_with_returning`：单行操作改为在 `ctx.transaction(3, |txn| ..)` 里先查后写，批量操作改调 `.exec(&db)` 后再用 `Entity::find(&ctx)?` 读回（见 [冲突结局](../../crates/plugins/docs/SEAORM.md#冲突结局)）。

### from_connection 的应用启动失败

错误含 `are not the same database` 或 `database identity check failed`。检查传入 `SeaOrmPlugin::from_connection` 的连接池与 `database.url` 是否直连同一台主库的同一个库（不要经代理随机分发到不同节点，见 [SeaORM Config](../../crates/plugins/docs/SEAORM.md#config)）。

### PostgreSQL 上 pg_control_system 被收回

错误含 `account table database identity`、`task storage is unavailable` 或日志提示 `permission denied for function pg_control_system`。kxed 核对 [库身份](../GLOSSARY.md#db-identity) 需要调用该函数，由管理员执行下面 SQL 补回权限即可：

```sql
GRANT EXECUTE ON FUNCTION pg_control_system() TO <角色>;
```

### 事务内删账户返回 500 account_transaction_database_mismatch

调用 `delete_current_within`、`delete_user_within` 或 `FlyAdmin::delete_user_within` 时，传入的事务必须来自账户表所在的默认主库连接（`ctx.db()?.begin_write().await?`），不能用 `ctx.db_of(..)` 的副库连接或经代理分发的连接（见 [SeaORM 账户表](../../crates/plugins/docs/AUTH-README.md#seaorm-账户表) 与 [SeaOrmAccountService](../../crates/livecell/docs/FLY.md#参考实现-seaormaccountservice)）。

## WebSocket、HTTP 客户端、维护模式与运维命令

| 领域 | 现象 / 错误码 | 原因与一步解决 |
|---|---|---|
| WebSocket | [500 `push_invalid_guard`](#push_invalid_guard) | `Uid::of` 的 guard 名含大写字母、用了保留词 `"system"` 或自定 ID 带大写前缀（如 `"Shop:42"`）。统一改用小写 guard 名或直接传 `identity.uid()`（见 [推送与广播](../WEBSOCKET.md#推送与广播)） |
| 第三方 HTTP | 502 / 503 / 504 `http_client_*` | 上游服务出错或超时，查看同刻 `warn` 日志里的目标域名与路径（映射见 [失败分类与状态码](../../crates/plugins/docs/HTTP-CLIENT.md#失败分类与状态码)；测试返回 500 `http_client_fake_route_not_found` 说明 `HttpFake` 漏配了桩路由） |
| 第三方 HTTP | 422 `http_client_private_target_denied` | 调了 `.only_public_targets()` 防 SSRF，而用户传入的 URL 解析到了内网或回环 IP，按非法输入提示用户（见 [重定向与 SSRF](../../crates/plugins/docs/HTTP-CLIENT.md#重定向与-ssrf)） |
| 第三方 HTTP | 500 `http_client_private_upstream_denied` | 全局开了 `http_client.only_public_targets = true` 拦住了自己的内网微服务调用；关掉全局开关，只在用户输入的 URL 上单独调 `.only_public_targets()` |
| 维护模式 | [业务接口全回 503 `maintenance`（`/readyz` 仍为 200）](#业务路由全部-503-maintenance) | 之前执行过 `./app down` 进入了维护状态（重启不会自动解除）；运行 `./app up` 即可立即恢复 |
| 维护模式 | [`down`/`up` 退出码 69 `task_shared_storage_required`](#down-或-up-以-69-退出task_shared_storage_required) | 配了多实例集群但没有共享数据库或 Task 存储，无法同步维护开关；配好共享 `database.url` 或 `tasks.storage.url` |
| 维护模式 | [`down`/`up` 退出码 69 或 503 `maintenance_unavailable`](#down-up-以-69-退出或-503-maintenance_unavailable) | 单机无库模式下读写工作目录 `kxed-maintenance` 文件无权限；修复目录写权限或删掉损坏的 `kxed-maintenance` 文件 |
| 维护模式 | 400 `maintenance_invalid` / 放行路径 429 | 自定义口令不符合 32~128 位字母数字横线下划线规则（建议直接用 `down --secret` 自动生成）；输错口令超限则等 `Retry-After` 后访问 `/_kxed/maintenance/<口令>` |
| 运维命令 | [命令查不到线上任务或退出码 69 `does not exist`](#命令看不到服务进程的数据) | 执行命令时的工作目录或 `KXED_ENV` 与服务进程不一致，导致相对路径 SQLite 指到了空位置；切回服务目录或改用绝对路径（见 [执行运维命令](../../deploy/README.md#执行运维命令)） |
| 运维命令 | [退出码 64 提示命令不存在](#命令以-64-退出错误说没有这条命令) | 命令名拼错、漏注册对应插件或漏开 `seaorm-migration` 特性；跑 `cargo run -- --help` 对照 `note:` 提示补齐 |
| 运维命令 | 自定义启动参数被当成子命令报 64 退出 | `#[kxed::main]` 把首个非全局选项参数当作运维子命令；应用配置请改走配置文件或环境变量，工具入口写成 `#[derive(Command)]` |
| 运维命令 | 脚本跑破坏性命令报 64 退出 / `--json` 解析失败 | 非交互终端跑删库等危险命令需加 `--force`（见 [SPEC 第 2 节](../SPEC.md#2-应用依赖和入口)）；命令内禁止 `println!`，管道只读 `stdout` |

### push_invalid_guard

检查传入 `Uid::of(guard, id)` 或 `socket.bind(..)` 的前缀：必须是小写字母开头的合法 guard 名（不能写 `"Admin"` 或保留名 `"system"`），两边保持一致。

### 业务路由全部 503 maintenance

维护状态保存在共享数据库、Task 存储或工作目录 `kxed-maintenance` 文件中。执行 `./app up` 后全集群在一个轮询周期内恢复对外服务；维护期间运维人员自己验证页面可用 `./app down --secret` 生成免拦截访问路径（见 [维护模式](../../crates/kxed/src/protocol/http/maintenance/README.md)）。

### down 或 up 以 69 退出，task_shared_storage_required

stderr 以 `the configuration runs several processes` 开头：多实例配置下本地文件无法通知其他机器停服，将 `database.url` 或 `tasks.storage.url` 指向共享存储后再执行（见 [内建命令](04-commands.md#内建命令) 与 [状态来源与多实例](../../crates/kxed/src/protocol/http/maintenance/README.md#状态来源与多进程)）。

### down up 以 69 退出或 503 maintenance_unavailable

报错含 `the maintenance file <路径> cannot be read or written`：给运行用户赋上该目录的读写权限，删除损坏的 `kxed-maintenance` 文件即等同于恢复正常服务。

### 命令看不到服务进程的数据

先跑 `cargo run -- about` 查看当前读取的环境名与 `task_storage` 路径。相对路径 `sqlite://app.sqlite` 按当前终端所在目录解析，切换到服务进程同一目录并带上相同的 `--env <name>`，或直接把数据库路径改成绝对路径即可。

### 命令以 64 退出，错误说没有这条命令

查看终端 `note:` 提示：若提示缺少插件则补 `.plugin(..)`；若提示 `needs the kxed feature seaorm-migration` 则在 `Cargo.toml` 开启该特性；自定义命令需确保所在模块已在 `main.rs` 里 `mod` 引入（见 [写一条命令](04-commands.md#写一条命令)）。

## 日志与错误上报

- 标准输出分工：常驻服务进程把运行日志打到 `stdout`（就绪时最后一行输出 `kxed ready`），启动致命错误写 `stderr`；运维子命令把日志写到 `stderr`，`stdout` 只留给纯命令结果以便脚本解析 `--json`。
- 接入 Sentry 或告警平台：在 `App::new()` 上挂载 `.report_errors(|event: &ErrorEvent| { .. })`，框架会自动汇总 HTTP 5xx、捕获的 panic、彻底失败的后台任务和失败的事件订阅（可用 `.dont_report(["conflict"])` 忽略特定错误码，用 `.report_sample(0.2)` 按比例采样）。`ErrorEvent` 只含错误码、代码行号 `location`、`request_id` 和 `trace_id`，不会泄露用户隐私正文。
- 挂载自定义 Tracing Layer：需要把结构化日志发往外部日志中心时，写 `.logging(Logging::from_env()?.layer(custom_layer))`（见 [进程缺省行为](../CONFIGURATION.md#进程缺省行为)）。
