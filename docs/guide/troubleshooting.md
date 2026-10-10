# 排查

验证结果与教程写的预期不一致、进程起不来或配置没生效时，按下表从现象查起。

先看进程自己的输出：`main` 返回的错误打印在 stderr，warn、error 与配置来源日志写在 stdout，`run()` 默认安装这份日志，调用了 `.without_logging()` 的应用要自己装 subscriber。启动成功时最后一行是 `kxed ready`，带版本与实际监听的全部地址。

| 现象 | 先看什么 | 处理 |
|---|---|---|
| 启动失败，错误含 `cannot be bound` | 错误里写出了配置键与地址，例如 `server.http.bind 127.0.0.1:8080 cannot be bound: Address already in use` | 用 `lsof -nP -iTCP:8080 -sTCP:LISTEN` 找占用者，停掉它或按[配置](08-config.md#改端口)改端口；组网时 Fabric 缺省的 `7901` 是 UDP，用 `lsof -nP -iUDP:7901` |
| 改了配置没生效 | 启动日志里 `target` 为 `kxed::config` 的 `configuration loaded` 一行：`environment`、`config_dir`、`files`、`dotenv` 是实际读到的来源，`dotenv_ignored` 是被忽略的键名 | 确认文件在列出的 `config_dir` 下、文件名就是 namespace、环境变量以 `KXED__` 开头并用双下划线分层 |
| 启动失败，错误含 `selected but` 与 `does not exist` | `KXED_ENV` 指向的环境目录与 `.env.<env>` 都不存在 | 改正环境名，或建出 `config/environments/<env>/` |
| 启动失败，错误含 `have no ConfigSection` | 错误列出了没有任何 section 认领的 namespace，多半是键拼错了 | 改正拼错的键；应用自己的配置写一个 `#[derive(ConfigSection)]` 的类型，它编进 binary 就认领自己的 namespace，见[配置](08-config.md) |
| 看不到日志 | `RUST_LOG` 是否把需要的 target 过滤掉了 | 默认级别是 `info`；临时排查用 `RUST_LOG=debug cargo run`，只看框架某一部分时写 `RUST_LOG=info,kxed::config=debug`。`RUST_LOG` 只从进程环境读取，写在 `.env` 里不生效，键名会出现在启动日志的 `dotenv_ignored` 里 |
| `/readyz` 返回 503 | 正文第一行 `not ready`，之后每行一个 `reason:` | `starting` 是还没就绪；`draining` 是正在停机；`plugin <name>` 是该 plugin 的依赖不可用；`placement degraded` 是多进程放置视图不足 quorum，见[跑多进程](10-cluster.md)；`resident takeover pending` 是多进程冷启动或新进程加入时 Resident 接管门控还没第一次放行，等一个接管跨度（默认 7.5 秒）后自动消失 |
| 启动失败，错误含 `is reachable beyond loopback`、`server.management.bind is required` 或 `security.trusted_proxy.policy` | HTTP 或 WebSocket 绑定了非回环地址，一条错误用 `; also` 列出全部缺项 | 按列出的每一项补齐：启用 `security` feature 并注册 `SecurityPlugin`（或显式设 `server.http.allow_without_security = true`）；配置 `server.management.bind`；注册了 SecurityPlugin 时设 `security.trusted_proxy.policy`，客户端直连写 `peer`，入口代理覆盖写入 `X-Forwarded-For` 时写 `forwarded_headers`。见 [`SECURITY.md`](../../SECURITY.md) |
| 启动失败，错误含 `read by plugins this App does not register` | 错误按 `<namespace> (<plugin>)` 列出配了值、但读取它的 plugin 没有注册的 section，多半是漏写了 `.plugin(..)` | 注册括号里的 plugin；不需要这段配置就删掉；应用自己连库、自己读这段时，写 `App::uses_config::<DatabaseConfig>()` 这类声明，见 [配置](08-config.md) |
| 带 `fabric.seeds` 启动失败，错误指名 Task 存储、cache、session、限流、search、认证存储或对象存储 | 进程内的存储在集群里每个进程一份 | 按 [扩容指南的进程内数据的判定](../SCALING.md#进程内数据的判定) 换成该项的共享做法：Session、Cache 与限流启用 `cluster-backends` feature（逐项是 `session-redis`、`cache-redis`、`security-redis`），注册 `RedisPlugin` 并设 `redis.url`，让 `backend = "auto"` 选 Redis；对象存储换 `ObjectStorePlugin::new()` 加 `object_store.s3.*`。确实要按进程分裂时在 `fabric.allow_process_local` 里列出报错里的名字 |
| 编译失败，错误含 `is missing #[kxed::handles]`，`help` 里出现 `HandlesAttribute` | 报错首行指出的 Resident 类型与消息类型 | `HandlesAttribute` 是框架内部约束，不需要自己实现；在该消息的 `impl Handles<..>` 上补 `#[kxed::handles]`，见 [Resident](06-resident.md) |
| 编译失败，错误是 E0271 `expected ... Result<R, A>`、`found ... Result<R, B>`，note 里出现 `Handles::handle` 与 `kxed_resident` 的内部路径 | 某个 `#[handles]` 的 `handle` 返回的错误类型与 Resident 的错误类型不同 | 一个 Resident 的全部 `handle` 共用同一个错误类型：`#[resident(error = ..)]` 写的类型，没写时取 `activate` 签名里 `Result<Self, E>` 的 `E`（单参数别名取别名里的错误类型）。把 `handle` 的返回类型改成它，或改 `activate` 与 `error = ..`，见 [Resident 的声明参数](06-resident.md#声明参数)；内部路径与 `{anon_assoc#0}` 可以忽略 |
| 编译失败，错误首行是 `` `Room` does not handle `Pong` ``，指向 `call`、`call_until` 或 `notify` | 传入了这个 Resident 没有登记的消息 | 给该消息补 `#[kxed::handles] impl Handles<Pong> for Room`，见 [Resident](06-resident.md) |
| 编译失败，错误首行是 `` `T` does not implement `CallFailure`, so its failure class is unknown `` | 首行里的错误类型，多半是 `#[task(retry = "at_least_once")]`、durable 订阅或 `CallRetry` 用了 `String` 这类没有失败分类的错误 | 在错误枚举上写 `#[derive(kxed::CallFailure)]` 按变体声明分类，或把错误转成 `AppErr`，见 [Result dispatch 的错误与分类](11-dispatch.md#错误与分类)；后面列出的其他实现类型与 `required by a bound` 的内部路径可以忽略 |
| 编译失败，错误首行是 ``the trait bound `<类型名>: serde::Deserialize<'de>` is not satisfied``，紧跟一条 `DeserializeOwned` 的同类报错 | `#[derive(ConfigSection)]` 的结构体漏写了 `Deserialize` | 两条是同一个原因：写成 `#[derive(Deserialize, ConfigSection)]`，见 [配置](08-config.md) |
| 编译失败，错误首行是 `` `usize` field takes a number literal; write default = 50 without quotes `` | `#[config(default = ..)]` 的字面量与字段类型对不上，数字、`bool` 与 `String` 字段由宏直接指出 | 写字段类型的字面量，例如 `usize` 字段写 `default = 50`；其他类型对不上时 rustc 报 `From<..>` 约束，随后列出的实现来自依赖图，可以忽略 |
| 编译失败，错误含 `` `kxed::Result` cannot be a Task result `` | `#[task]` 的 `run`、`map` 或 `reduce` 返回了 `kxed::Result`，它的 `Box<dyn Error>` 不能序列化 | 写 `Result<O, AppErr>`，或给自己的错误类型加 `#[derive(Serialize, Deserialize)]`；同时出现的 serde 约束报错是同一个原因，见 [Task](04-tasks.md) |
| 编译失败，错误含 `cannot find type X in crate kxed` 或 `could not find task in task` | 报错里的名字 | 根路径的类型只有 `App`、`AppCtx`、`AppErr`、`Result`、`CallFailure` 和宏（另有再导出的依赖 crate，如 `kxed::tracing`），其余名字加主题模块前缀，例如 `kxed::task::TaskService`、`kxed::config::SecretString`、`kxed::http::sse::Sse`；属性宏写 `#[kxed::task]`，不写 `#[kxed::task::task]`。rustc 不提示模块路径，按 [SPEC 第 2 节的模块表](../SPEC.md#2-应用依赖和入口) 查 |
| 发布前想确认配置 | `KXED_CONFIG_CHECK=1 cargo run` 的报告 | `error:` 行列出全部问题，结论与退出码见 [配置预检](../CONFIGURATION.md#配置预检) |
| 验证命令的输出与预期不一致 | `curl -s http://127.0.0.1:8080/metrics` 里对应的 `kxed_*` 指标，以及进程日志里同一时刻的 warn 与 error | 每次改完代码要重启进程；HTTP 错误响应带 JSON 的 `error` 字段时按 [HTTP 路由](02-http.md#路由与错误写法)、[后台任务](04-tasks.md#提交与读取结果的错误)、[Resident](06-resident.md#调用与错误)、[Result dispatch](11-dispatch.md#错误与分类) 的 code 表判断原因 |
