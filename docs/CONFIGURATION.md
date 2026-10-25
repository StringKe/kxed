# 配置参考

本文维护框架配置的来源、优先级、默认值、校验边界和进程级缺省行为。初次配置应用见 [上手教程的配置篇](guide/08-config.md)，部署操作见 [部署指南](../deploy/README.md)。

`ConfigLoader` 使用 `config-rs`、`dotenvy`、`serde_ignored` 与 `secrecy`，一次性构造不可变 `ConfigRepository`。框架、官方 plugin、业务 plugin 和应用都用 `#[derive(ConfigSection)]` 声明 section，以 namespace 提供默认值、typed deserialization 和启动期校验；每个 namespace 只有一个完整 schema owner，不能用多个 partial section 分别消费同一 namespace。解析结果按 Rust type 缓存为 `Arc<T>`。任何上下文的 `ctx.config::<T>()` 与 `Running` 的 `config::<T>()` 读取同一个 Repository。

<!-- 不编译：片段，完整工程见上手教程的配置篇 -->
```rust,ignore
use kxed::prelude::*;

#[derive(Deserialize, ConfigSection)]
#[config(check = check_chat)]
pub(crate) struct ChatConfig {
    #[config(default = 256)]
    pub(crate) max_text_bytes: usize,
}

fn check_chat(config: &ChatConfig) -> Result<(), String> {
    (1..=4096).contains(&config.max_text_bytes).then_some(()).ok_or_else(|| "max_text_bytes must be in 1..=4096".into())
}
```

namespace 缺省取类型名去掉 `Config` 后缀的 snake_case（上例是 `chat`），`#[config(namespace = "..")]` 改写它。字段写 `#[config(default = ..)]` 给缺省值，缺省值按字段类型在编译期检查；没写 default 的字段必填，缺失时报错写出点分键与环境变量名。结构体上还可写 `check = f`（`f(&Self) -> Result<(), E>`，`E: Display`，可直接复用返回 `AppErr` 的校验函数）、`owners = [P]`（读取它的 plugin，可列多个）与 `cluster_consistent = ["key"]`。

## 最少配置

单进程开发不需要任何配置文件：HTTP 监听 `127.0.0.1:8080`，Fabric 在回环上，Task 存储是工作目录下的 SQLite 文件（用 SeaORM 且 `database.url` 指向 SQL 库时改为业务库，见 `tasks.storage.url` 行）。部署时按拓扑只需要下面这些键，其余取默认值：

| 拓扑 | 必须给出的键 | 原因 |
|---|---|---|
| 单进程，绑定公网地址 | `server.http.bind`、`server.management.bind`，启用 `security` feature，注册 `SecurityPlugin` 并设 `security.trusted_proxy.policy`，部署环境设 `KXED_ENV`（例如 `production`）；不带 cookie 会话、已有其他 CSRF 措施的应用才改设 `server.http.allow_without_security = true`，参考网关不做 CSRF 与 Origin 校验，见 [运维端口](../deploy/README.md#运维端口) | 公网绑定缺 SecurityPlugin、management 端口或 `trusted_proxy.policy` 时启动失败；没设 `KXED_ENV` 而读到缺省环境 `local` 的 overlay 时，release 构建的公开连接进程即使绑回环（同机反向代理对外）也启动失败，`cargo run` 的 debug 构建只在离开回环时失败 |
| 多进程，同一台机器 | 每个进程不同的 `server.http.bind` 与 `fabric.cluster.bind`，`fabric.seeds`、`fabric.placement.expected_nodes`，共享的 Task 存储：`tasks.storage.url`（绝对路径或数据库），或者不写它而让 `database.url` 指向共享的 SQL 业务库 | 缺 `expected_nodes` 时 quorum 无法推出；相对路径 SQLite 在集群里每个进程一份，启动失败 |
| 多进程，跨主机 | 上一行加 `fabric.psk`（至少 32 字节），bind 用通配地址时再给 `fabric.cluster.advertise` 与 `fabric.gossip.advertise` | Fabric 离开回环必须加密 |
| 用了 Session、Cache 或限流的多进程 | 启用 `cluster-backends` feature（编入 `redis` 与 `task-redis`，并为已选入的 `session`、`cache`、`security` 打开 Redis 后端；逐项是 `session-redis`、`cache-redis`、`security-redis`），注册 `RedisPlugin` 并设 `redis.url`，再把用到的 `session.backend`、`cache.backend`、`security.rate_limit.backend` 写成 `redis`（缺省都是 `memory`），或在 `fabric.allow_process_local` 里列出接受按进程分裂的名字 | 进程内实现在集群里每个进程一份，未承认时启动失败 |

## 配置预检

上线前运行 `./app config check`：只加载并校验 serve 会用的配置，打印报告后退出，不启动 plugin、不绑定端口、不连接外部服务。通过退出 0，否则退出 78（`EX_CONFIG`）；serve 启动时遇到同类配置错误也退出 78，启动档命令同样以 78 退出，部署脚本按退出码 78 区分配置错误与其他启动失败。`--env <name>` 换环境，`--json` 输出一份 JSON 文档 `{status, environment, files, errors, unclaimed, cluster_consistent: [{key, fingerprint}], names}`。代码里同样的检查是 `App::check_config()`，返回 `ConfigReport`。其他运维命令见 [运维命令教程](guide/09-commands.md)。

启动时框架在每个 plugin 的 `build` 之前重跑预检的同一组判定（`check_config` 与进程内实现面），所以这类错误在 `serve` 与启动档命令里的文案是 `plugin <名> failed during build: ...`，退出码 78。

`./app config show [<namespace>]` 列出生效值，参数可以是 namespace 或它下面的键前缀，不匹配任何 namespace 时以 64 退出并列出可选名字；`--all` 同时列出只取缺省值的键。嵌套的 section（例如 `livecell` 与 `livecell.uploads`）各自输出自己的键，未认领的 namespace 只列键名。脱敏规则：

- secret 键及其子键显示 `<redacted>`。登记方式有三种：`#[derive(ConfigSection)]` 里类型含 `Secret`、`SecretString` 或标了 `#[config(secret)]` 的字段，secret 字段的每个 `#[serde(alias = "..")]` 与键名一并登记，按别名写的值同样显示 `<redacted>`；嵌套结构体里的 secret 在结构体上写 `#[config(secret_keys = ["provider.api_key"])]`，因为 derive 只看得到本结构体的字段；手写 `config_section!` 用 `secret_keys`。登记的键里 `*` 匹配任意一段，按名字分的子表写成 `disks.*.s3.secret_access_key`。
- 没登记的键按名字兜底：值是字符串，且路径里有一段按 `_` 分词后以 `password`、`passwd`、`pwd`、`pass`、`secret`、`psk`、`token`、`credential`、`apikey`、`secretkey`、`privkey`、`accesskey`、`passphrase`、`authorization`、`bearer`、`dsn` 结尾，或以 `api_key`、`private_key`、`secret_key`、`access_key`、`signing_key`、`encryption_key`、`app_key`、`master_key`、`hmac_key`、`session_key`、`cookie_key`、`client_key`、`auth_key`、`token_key`、`totp_key`、`previous_key`、`protection_key`、`key_base` 结尾时，同样显示 `<redacted>`；相邻两段连起来同样判定，`session.cookie.protection.key` 按 `protection_key` 判。结尾的 `base64`、`b64`、`pem`、`hex` 不参与判定，去掉它们后只剩 `key` 结尾的（`key_base64`）也算密钥。复数形式同样判定（`api_keys`、`previous_keys`）。数字与布尔照常显示。兜底不替代登记，名字不在这个清单里的 secret 必须登记；以 `key` 或 `keys` 结尾、不在上面组合里也没有编码后缀的名字（`key`、`cache_key`、`sort_key`）不在兜底范围，真是密钥时登记成 secret。
- 值是 URL 且 scheme 之后的 userinfo 没有 `:`（`https://TOKEN@host`、`postgres://user@host`）时，userinfo 整段显示为 `<redacted>`。
- 普通字符串值里的凭据去掉后再显示：连接串 userinfo 的密码、`user:pass@host`、`password=..` 这类键值对，以及查询参数 `key`、`sig`、`signature` 的值。

### 报告格式

报告按下表顺序逐行输出：

| 行 | 内容 |
|---|---|
| `config check: PASS` 或 `config check: FAIL` | 首行，给出总结论 |
| `environment: <environment>` | 加载时选中的环境；配置没能加载时没有这一行 |
| `file: <path>` | 每个读入的配置文件一行 |
| `error: <message>` | 每条错误一行，有任意一行时退出 78。错误一次列全：App 登记错误（setter 重复调用、保留路径、重复的 WebSocket 路由、冲突的 HTTP 路由、`cron_named` 重名等）与命令冲突（两条命令路径相同，或一条路径既是命令又是组）逐条列出，`start` 只报其中第一条；多个判定报出的同一条错误只列一次 |
| `unclaimed: <namespace>` | 没有 schema 认领的 namespace |
| `cluster_consistent: <key> <fingerprint>` | 每个登记键的取值指纹，见[集群一致键](#集群一致键) |
| `name:` | 编入 binary 的每条 `#[task]`、`#[dispatch]`、`#[event]` 声明，每个 `#[on(E, durable)]` 订阅者，每个 `#[resident]` 与它 `#[handles]` 的消息的跨进程名字，按 kind、所属 Resident 与名字排序 |

`name:` 行有两种格式：

- Task、dispatch、event、durable 订阅者与 Resident：`name: <kind> <name> explicit|derived`，kind 取 `task`、`dispatch`、`event`、`durable`、`resident`；写了 `name = ".."` 记为 `explicit`，否则记为 `derived`；有别名时追加 ` aliases=<a,b>`。
- 消息：`name: message <Resident 名>/<消息名>`，不标来源。

`derived` 的名字随类型名或函数名变化，落库的 Task、durable 投递与跨进程消息按名字找 handler：上线前分别用新旧 binary 跑一次预检并对比 `name:` 段，消失或改名的行就是旧记录会找不到 handler 的声明，改名规则见 [SPEC 第 7.12 节](SPEC.md#712-跨进程名字与改名)。

### 检查项

报告覆盖框架与应用自己的 section、owner 已注册或声明且有配置值的 plugin section、具名监听名与 `fabric.allow_process_local` 的拼写。下表各项与 `start` 用同一判定，失败都计为 `error:` 并以 78 退出：

| 检查项 | 失败条件 |
|---|---|
| `App` setter | 单值 setter 重复调用；`App::version` 长度、`App::task_concurrency` 或 `App::udp_idle_timeout` 覆盖值越界 |
| 直接登记的路由与监听 | 经 `App::routes`、`App::ws` 与 `App::axum_router` 登记的路由占用 `/healthz`、`/readyz`、`/metrics`；WebSocket 路由重复；`Router` 上 axum 会 panic 的登记组合，包括 `route(path, get(h))` 与简写 `get(path, h)` 以任意组合对同一路径同一方法登记两次、同形路径参数名不同（`/notes/{id}` 与 `/notes/{note}`）、`App::axum_router` 与 `map_axum` 合入的路由冲突（`conflicting HTTP route <path>: <axum 原因>`，冲突的那次登记不生效），路径缺前导 `/`（顶层与组内同一句 `path "<path>" must start with '/'`），`Router::group` 的登记错误（前缀不为空且不以 `/` 开头或以 `/` 结尾、带 `layer` 的组里登记 WebSocket 路由、没有路由的组调用 `layer`（`route group <prefix> has a layer but no routes`）、组与已有路由冲突即 `conflicting route group <prefix>: <axum 原因>`），顶层 `Router::layer` 与 WebSocket 路由同在一张表上或没有 HTTP 路由，以及 `App::routes` 闭包里的其他 panic，例如同一个 `MethodRoute` 写了两次同一方法（`get(a).get(b)`），报 `App::routes panicked: <panic 原文>`；具名监听重名或名称非法；公开连接进程上 `TcpService::with_max_frame_len` 越出 `1..=MAX_TCP_FRAME_LEN` |
| 监听地址重复 | 本进程会绑定的 `server.http.bind`、单独绑定的 `server.websocket.bind`（App 或已有实例的 plugin 登记了 WebSocket 路由时）、`server.management.bind` 与具名 TCP、UDP 监听里，两处落在同一协议、IP 与端口上，例如 HTTP 与 management 都写 `0.0.0.0:8080`，或两个 `App::tcp` 都取 `server.tcp.bind` 的缺省地址；端口 0 不判定，IP 按字面比较（`0.0.0.0:8080` 与 `127.0.0.1:8080` 不算重复）。报错写出相撞的两处配置，start 在绑定任何端口之前用同一判定 |
| 静态文件与 TLS | `static_files.mounts[*].dir` 不是可读目录，或挂载前缀与 App 直接登记的路由冲突；公开连接进程的 `server.tls.cert_path`、`key_path` 读不到、不是 PEM 或私钥与证书不配对（与 start 调用同一组函数，不绑定端口） |
| 公网暴露 | 公开连接进程的业务端口离开回环时缺 `SecurityPlugin`、`server.management.bind`、`security.trusted_proxy.policy`，或没设 `KXED_ENV` 却读到了缺省环境的 overlay；release 构建的公开连接进程绑回环时也检查最后一项（同机反向代理会把回环端口公开），debug 构建不检查。缺多项时合成一条错误，各项用 `; also` 连接；`SecurityPlugin` 经 `App::plugin`、`App::plugins` 注册，或经 `App::plugins_with`、`App::declare_plugin` 按类型声明都计入，与认领 section 用同一组 plugin |
| Livecell 转发 | 注册或声明了 `LivecellPlugin` 时 `livecell.forward.enabled = true` 而进程不接公开连接（与 build 共用 `LivecellSwitchMode::should_build_forward`） |
| owner 未注册的 section | 配了值的 section 只由 plugin 读取，这些 plugin 本 App 都没注册或声明，应用也没用 `App::uses_config` 声明、没在 `App::config_rule` 或 `App::provide_with` 的闭包里读过它（`ConfigError::UnregisteredOwners`）；`config.strict = false` 时只写 warn，见 [section 的归属](#section-的归属) |
| plugin 配置 | 注册实例的 `Plugin::check_config` 与只声明类型的 `Plugin::check_type_config` 报错，见 [plugin 配置错误](#plugin-配置错误) |
| plugin 依赖图 | 同一 plugin 注册两次（含与框架自带的 Presence、Event、Resident、Task plugin 重名，以及 `App::plugins_with` 返回的类型与直接注册或另一组重名）；注册实例 `require` 的 plugin 没注册、`require_capability` 的 capability 没有提供者（例如 `AuthPlugin::with_sessions` 没有注册 `SessionPlugin`）；同一 capability 有两个提供者；依赖成环。与 start 构建 plugin 前共用同一个图解析函数 |
| Resident 托管 | 托管 Resident 的进程关了 Task 执行面，见 [推导默认值与键间约束](#推导默认值与键间约束) |
| 进程内数据面 | 集群成员选中了没有承认的进程内实现，见 [进程内数据面的集群判定](#进程内数据面的集群判定) |
| 未认领 namespace | `config.strict` 为 `true` 时存在没有认领的 namespace，见 [section 的归属](#section-的归属) |
| 进程日志 | `KXED_LOG_FORMAT` 不是 `text` 或 `json`、`RUST_LOG` 或 `App::logging` 给的过滤器无法解析；这一项不在 `start` 里，判定与 `run()`、`supervise()` 安装日志时相同，写了 `App::without_logging()` 或进程已装全局 subscriber 时不判定 |
| 错误上报 | `App::report_sample` 超出 `0..=1` 或不是有限数；`start` 给出同一结论 |

### 不在预检范围的项

下面这些只在 `start` 判定，预检 PASS 不代表它们没问题：

- plugin 在 `start` 里经 `http_transform` 合入的路由与经 `WsRoutes` 登记的 WebSocket 路由。它们与应用路由同路径冲突、占用保留路径，以及 WebSocket 路由挂进 HTTP graph 时与同路径 HTTP 路由的冲突，都由 `start` 判定：应用路由与某个 plugin 的路由同路径时，预检通过而 start 失败。只有 plugin 登记了 WebSocket 路由时，单独的 `server.websocket.bind` 是否与其他监听重复也由 `start` 判定。
- 端口被本机其他进程占用，或 `0.0.0.0` 与具体 IP 的同端口能否共存（随平台与 socket 选项而定），要真正绑定才知道，由 `start` 判定。
- 只按类型声明（`App::plugins_with` 的闭包构造或 `App::declare_plugin` 声明）、没有实例的 plugin 的 `Plugin::check_config` 与进程内实现面，见 [要连库才能构造的 plugin](#要连库才能构造的-plugin)。不连外部服务的 plugin（如 `LivecellPlugin`、`SecurityPlugin`）直接用 `App::plugin` 注册，它们的实例级判定就留在预检里。
- 在 `App::plugins_with` 闭包里构造的 `FlyAccountPlugin` 或 `FlyAccountPlugin::database` 返回的 `FlyDatabaseAccountPlugin`：账户路由与 `auth.required_paths` 同名、注册了 `AuthorizationPlugin` 时账户路由没写进 `authorization.public_paths`，这两项要用 `FlyAccounts` 实例的账户前缀判定，`with_registration` 写在不是 `SeaOrmAccountService` 的账户 service 上也要看实例，预检不执行闭包，所以由 start 判定，报错列出冲突或缺的路径。直接注册的 `FlyAccountPlugin::seaorm` 有实例，预检同样判定。
- `FlyAccountPlugin::seaorm` 与 `database` 的 `with_panels` 回调：回调只在 start 时执行，`members_resource`、`users_resource` 返回的 `FlyAccountResourceError`（`R` 与 `with_roles` 登记的不同、没有登记、缺 `with_operators`）与 `Panel::register` 的错误都让 start 失败，预检 PASS 不代表回调能走通；`with_roles` 与 `with_operators` 本身的登记在预检里核对。见 [FLY 的内置成员页与用户管理页](FLY.md#内置成员页与用户管理页)。
- 账户 service 的 guard 绑定：`FlyAccountPlugin` 在 start 最后一步经 `AccountService::set_guard` 把账户所属的 guard 交给 service，同一个 service 已绑定别的 guard（交给了两个 guard 不同的 `FlyAccounts`）时 start 以配置错误失败、进程以 78 退出；预检时 service 还没有绑定任何 guard，所以不判定。见 [FLY 的账户与会话](FLY.md#账户与会话)。
- 在 `App::plugins_with` 闭包里构造、在 `declare` 里发布 `LoginPageRegistration` 的 plugin（含上一条的 `FlyAccountPlugin` 与它的 `{base}/login`）：预检没有实例，读不到它发布的登记，它的登录页判定（见下文 `AuthPlugin` 的实例级判定）留到 start，以配置错误失败、进程以 78 退出。
- `App::declare_plugin::<P>()` 声明了却没有 `App::plugin` 或 `App::plugins_with` 给出实例：预检分支可能有意不构造实例，预检不报；`start` 在启动任何 plugin 之前失败（`App::declare_plugin declared ... but the App does not register it`）。
- 存在只按类型声明的 plugin 时，依赖图里的缺依赖与缺 capability：没有实例就拿不到它的 `declare`，看不到它提供的 capability 与依赖，预检不据此下结论，只报重复注册、重复 capability 与环，其余由 start 判定。
- 没有任何取值的 plugin section 框架不校验，由读取它的 plugin 判定；应用自己的 section 不在此列，总是校验。官方 plugin 的必填 section 在 `check_config` 或 `check_type_config` 里读取：`database`（`SeaOrmPlugin`，按类型声明也判定）与 `object_store.s3`（`ObjectStorePlugin::new()` 实例）整段漏配时预检与启动同样失败；开了 `with_object_store_uploads()` 的 `LivecellPlugin` 实例同样读取 `livecell.uploads` 与 `app`，`app.key` 与 `token_key` 都没配时预检与启动同样失败；只按类型声明的 `ObjectStorePlugin` 与 `LivecellPlugin` 由启动判定。
- 证书只在运行时挂载时，构建期的预检读不到证书；这时去掉构建期预检，改在启动前用部署注入后的同一份环境预检。`livecell.assets.local_dir` 与 `publish_dir` 同理，预检只能看到构建期能看到的目录。
- `object_store.local.root` 能否创建为目录只在 start 判定：预检不碰文件系统，同名普通文件或没有写权限时 start 以配置错误失败并回滚，进程以 78 退出。
- `livecell.assets.local_dir` 里覆盖文件的内容（非 UTF-8 等）与 `publish_dir` 的写入权限，要真正读写才知道，由 `LivecellPlugin` 的 build 判定；预检只判定两个目录存在且是目录。
- seeds 为空、运行期才被别的进程加入的节点的进程内数据面判定。
- `App::cron` 与 `App::cron_named` 中只能在运行期判定的项：Task 存储不可用、payload 超出 Cron 的存储上限，以及用 `register_normal` 手工注册、没有 executor 的 Task 返回的 `NoExecutor`。Cron 表达式解析、计划名长度与同一 Task 类型下的重名在登记时判定，属于预检范围。
- Task 存储连不上、存储文件或目录对运行用户不可写：预检不打开存储，由 `start` 判定。
- `server.addr_file` 指向的路径能否写入：全部 plugin ready 之后才写，写不进去时启动失败并回滚，预检不尝试写。
- 下面两项 `start` 也不判定，到第一个请求才 500：没经 `App::webhook::<S>()` 登记的 webhook 来源缺密钥（首次用到时写一条 warn，登记后预检与启动都检查），以及 `Found<E>` 用在多参数路由上而 `RouteBinding::PARAM` 没指明其中的参数（extractor 类型对路由表不可见，见 [路由模型绑定](../plugins/seaorm/README.md#路由模型绑定)）。

### plugin 配置错误

plugin 配置错误按能否脱离实例判定分三处：

| 位置 | 放什么 | 预检如何执行 |
|---|---|---|
| section 校验 | 只看 section 自身的取值，例如 `session.cookie.protection.key` 的解码与长度 | 注册与声明的 plugin 都随 section 一起判定 |
| `Plugin::check_type_config` | 跨 section、但对这个 plugin 类型的任何实例都成立的判定 | `App::plugins_with` 或 `App::declare_plugin::<P>()` 只按类型声明时执行它 |
| `Plugin::check_config` | 还要结合构造参数或注册清单才能判定的项；只读配置、不连外部服务 | 对每个注册实例调用；启动时框架在每个 plugin 的 build 之前调用同一函数。默认实现调用 `check_type_config`，覆写时在开头调用 `Self::check_type_config` |

官方 plugin 的类型级判定，预检与启动由框架调用同一函数：

- `FlyAccountPlugin` 总走 session 认证，要求 session cookie 为 HTTP-only 且 `path=/`。
- `LivecellPlugin` 要求 `livecell.assets.local_dir` 与 `livecell.assets.publish_dir` 设了值时是已存在的目录。
- `I18nPlugin` 完整加载 `i18n.dir` 下的 FTL 目录。
- `TemplatesPlugin` 要求 `templates.dir` 是已存在的目录，`templates.autoreload = true` 要求编入 facade feature `templates-autoreload`。
- `SecurityPlugin` 预检响应头、CORS 与 CSRF 来源。
- `SeaOrmPlugin` 读取 `database` section，`database.url` 整段没配也失败；要求编译期登记的审计实体与 `audit.actor_id_type` 一致。
- `AuthorizationPlugin` 编译 `authorization.policies` 与 `grouping`；策略名到未声明 guard 的判定要看 `AuthPlugin` 实例，留在 start。

官方 plugin 的实例级判定：

- `SessionPlugin::new()` 选中 memory store 时 `(session.memory.max_entries + session.memory.max_anonymous_entries) × session.max_record_bytes` 不超过 256 MiB。默认 `(12288 + 4096) × 16384` 恰好用满，调大一项要同时调小另一项。`session.backend` 与构造器的组合规则见 [Session 配置](../plugins/session/README.md#config)。
- `AuthPlugin::with_sessions` 要求 session cookie 为 HTTP-only 且 `path=/`，并要求开 session 的 guard 有 `AuthStore`。
- `AuthPlugin` 核对应用（`with_login_page`）与 plugin 在 `declare` 里发布的 `LoginPageRegistration` 给出的全部登录页：登录页与 `with_account_routes` 登记的账户路由不是路径规则、登录页被 `auth.required_paths` 收紧、登记给未声明的 guard、同一 guard 两个不同的登录页时报错，与启动封存共用同一个判定。
- `CachePlugin` 选中 Redis 时要求设 `cache.time_to_live` 或 `cache.time_to_idle`。
- `search.sync.enabled = true` 要求 `SearchPlugin::with_sync`。
- `ObjectStorePlugin::new()` 写了 `object_store.local` 时读取它，`root` 为空或与 `object_store.s3` 同时配置时失败；否则读取 `object_store.s3`，`bucket` 整段没配也失败；`with_stores` 与 `memory` 不读 `object_store.s3` 与 `object_store.local`；三个构造器都读取 `object_store`，`read_buffer_bytes`、`write_buffer_bytes` 越界或这一层有拼错的键时失败，代码里的 `.with_read_buffer_bytes(bytes)` 与 `.with_write_buffer_bytes(bytes)` 覆盖它们，越界时同样失败。
- `object_store.disks.<name>.*` 的名字不全是 `a-z`、`0-9` 与 `_`，一个 disk 同时写了 `s3` 与 `local`，`prefix` 含空段、`.` 或 `..`，`object_store.default` 指向没有配置的 disk 时失败；`mirror_to` 指向没有配置的 disk、指向自己、与 `read_only` 同用、目标是 `read_only` 或目标自己也写了 `mirror_to`，或写了 `mirror_policy` 而没写 `mirror_to`、取值不是 `fail` 或 `warn` 时同样失败；`new()` 与 `with_stores` 下 disk 两段都没写时失败，`memory()` 不读这两段；`object_store.default` 与 `object_store.s3` 或 `object_store.local` 同时配置时，或与 `with_stores` 同用时失败。disk 的 `local.root` 能否创建为目录同样只在 start 判定，任一个 disk 打不开时已打开的都不发布。
- `LivecellPlugin::with_object_store_uploads()` 读取 `livecell.uploads` 与 `app`：`token_key` 与 `app.key` 都没配，或显式密钥不合格时失败。
- `FlyAccountPlugin` 挂载的账户路由由它在 build 期按精确路径逐条登记为匿名路径（前缀下与账户路由之下应用自己的路由不在其中）；`auth.required_paths` 含某个账户路由，或注册了 `AuthorizationPlugin` 却没把全部账户路由写进 `authorization.public_paths` 时报错，报错列出缺的路径。
- `LivecellPlugin` 先执行上面的类型级判定，再校验 endpoint、CSP、`i18n` section 的标签写法与 `default_locale` 归属、`i18n.supported` 的每种语言都在 runtime 目录里（`with_messages` 或 `with_catalog` 交入，都没写且开了 `sdui` 时是组件库内置目录；与 build 装目录共用 `kxed_livecell::i18n::check_setup`）、转发限额，并要求 `server.http.max_body_bytes` 与已注册 SecurityPlugin 的 `security.max_body_bytes` 不小于实例的 `max_upload_bytes`。核心上限由 host 经 `ProcessLocalProbe::http_body_limit` 交给 plugin，预检与 build 读到同一个值。
- Task 校验设置与声明。

### 进程内数据面的集群判定

配置了 `fabric.seeds` 的进程启动即按集群成员判定，`session`、`cache`、`rate_limit`、`task_storage`、`search`、`auth` 与 `object_store` 选中进程内实现而没有列进 `fabric.allow_process_local` 的，预检与 start 都失败。每个 plugin 由 `Plugin::process_local_surfaces` 按配置与注册清单报出自己会选用的进程内实现（例如 `session.backend` 缺省 `memory` 时报出 session 面，写成 `redis` 或 `database` 时不报；注册了 `RedisPlugin` 不改变选择），启动时框架在每个 plugin 的 build 之前、预检在加载配置后，把结果交给同一个 `ProcessTopology::check_process_local`。seeds 为空、运行期才被别的进程加入的节点不在预检范围，由对应 plugin 写 warn 并置降级 gauge。

### section 的归属

认领只有一条规则：编入 binary 的 `#[derive(ConfigSection)]` 都认领自己的 namespace，与是否注册读取它的 plugin、是否在运行时读过无关；`ConfigRepository::get::<T>(path)` 读过的路径同样算认领。剩下的未认领 namespace 只能是拼错的键或没有声明 schema 的配置，预检与 start 用同一判定，start 的这一步在任何 plugin 启动之前。

认领与校验分开判定。`owners` 为空的 section（框架与应用自己的 section）在预检与 start 里总是读取校验，必填项缺失在启动前失败。写了 `#[config(owners = [P])]` 的 section 只在 `P` 已注册或按类型声明、且配置里有取值时由框架校验；没注册 `P` 时这段配置被认领但框架不读取；配置里有它的取值、应用也没用 `App::uses_config` 声明、没在 `App::config_rule` 或 `App::provide_with` 的闭包里读过它时，多半是漏写了注册，`App::plugin`、`App::plugins_with` 的类型与 `App::declare_plugin` 都算注册；`config.strict` 下预检与 start 都以 `ConfigError::UnregisteredOwners` 失败，报错列出 namespace 与应注册的 owner plugin，`config.strict = false` 时只写 warn。另一个 crate 的 plugin 也读同一个 section 类型时，在它自己的 crate 里写 `kxed_core::config_section!(T, owners = [P])` 再登记一次（写法见 [PLUGIN 第 8 节](PLUGIN.md#8-typed-configsection)），同一类型的多次登记合并 owner，任一 owner 注册即算有读者，都没注册时报错用 ` or ` 列出全部 owner。

### 要连库才能构造的 plugin

预检只执行 `run()` 内的判定，`main` 里 `run()` 之前的代码照常执行，所以连库不写在 `run()` 之前。

不连外部服务就能构造的 plugin 直接用 `App::plugin` 注册；要连库才能构造的 plugin 交给 `App::plugins_with(|config| async { .. })`：闭包收到加载好的 `ConfigRepository`，从它读框架 section（例如 `audit`），连库、构造 service 后返回由 plugin 组成的元组（1 到 8 个，单个写 `(plugin,)`）；迁移交给 `SeaOrmPlugin::from_connection(db).migrate::<Migrator>(lock)`，闭包在每条启动档命令里也执行，里面不迁移、不写数据。几个 plugin 共用的连接与 service 在同一个闭包里构造一次。

预检不执行闭包，按元组里的类型做 Livecell 转发判定并执行各类型的 `Plugin::check_type_config`；`start` 在配置校验通过后、Fabric 启动前按注册顺序执行闭包，闭包返回错误时不启动任何 plugin，错误原样返回。闭包里的 plugin 在预检时没有实例，依赖构造参数的 `Plugin::check_config` 与进程内实现面留到 `start` 判定：例如 `AuthPlugin` 只有 `with_sessions` 的实例才要求 HTTP-only 的 `path=/` cookie，`SqlSessionStore` 与 `SqlAuthStore` 要连上库才知道是不是内存 SQLite。

`App::declare_plugin::<P>()` 是更底层的按类型声明，`start` 要求每个声明都有 `App::plugin` 或 `App::plugins_with` 注册的实例，否则在启动 plugin 之前失败。写法见 [Fly 的账户与会话](FLY.md#账户与会话)。

只由配置构造、不做 I/O 的业务依赖用 `App::provide_with(|config| Ok(config.config::<MailConfig>()?.mailer()))` 注入：闭包同步执行，预检与 start 各执行一次，错误进报告的 `error:` 行，报错带 `App::provide_with` 的调用位置。同一类型提供两次、或与框架自带的 state 同类型时，预检报出与 `start` 相同的 `plugin state .. is provided by both ..`；plugin 在启动时提供的 state 与之重复的情形只由 `start` 判定。

只做判定、不产生 state 的应用规则用 `App::config_rule(|config| { .. Ok(()) })`，例如拒绝 local 环境的演示密钥绑到回环之外：闭包同样同步执行、预检与 start 各执行一次，报错带 `App::config_rule` 的调用位置；它与运行预检的 `App::check_config()` 不是一回事。

入站 webhook 的来源用 `App::webhook::<S>()` 登记：预检与 start 各按 `S::SCHEME` 检查一次 `webhooks.<name>`（`<name>` 是 `S::NAME`）的密钥，报错带 `App::webhook` 的调用位置，见 [签名与 webhook 教程](guide/18-signing-webhooks.md#接收-webhook)。没登记的来源在请求时第一次用到才写一条 warn；`webhooks` 下没有登记来源的名字在预检里告警，不让预检失败。

应用在 `plugins_with` 闭包里自己使用某个 plugin 认领的 section（例如自己用 `DatabaseConfig` 连库、不注册 `SeaOrmPlugin`）时写 `App::uses_config::<DatabaseConfig>()`：预检不执行那个闭包，这一行让预检与 start 各读取校验一次，这段配置算应用自用。

`main` 因此只有一条路径，不需要在 `run()` 之前读配置，也不需要按预检分支。仓库里 `cargo xtask config-check <package> [--env <environment>]` 构建目标 binary 后执行它的 `config check`（`--env` 经 `KXED_ENV` 传入）并透传退出码。

### 集群一致键

`cluster_consistent` 行是集群内必须一致的键与取值指纹：取值按文本做 blake3 后截取前 16 位十六进制，不暴露取值。键未配置时按 section 声明的默认值计算，省略与显式写出默认值的进程指纹相同。登记的键里 `*` 匹配任意一段：报告按本进程配置了的条目逐个展开，例如 `object_store.disks.media.s3.bucket`，条目下没写的键按 null 计，所以这类键各进程要么都写、要么都不写。报告列出编入 binary 的全部登记，与是否注册对应 plugin 无关。第三方与应用 section 在 derive 上写 `#[config(cluster_consistent = ["key"])]` 登记自己的键。框架与官方 plugin 登记的键：

| 键 | 不一致的后果 |
|---|---|
| `fabric.cluster.id` | 进程互不入网 |
| `fabric.placement.quorum`、`fabric.placement.expected_nodes` | 各进程按不同的多数派判定放置视图，对称分区两侧可以同时成立 agreement。两键缺省都是 null：一台只写 `expected_nodes`、另一台写出推导结果相同的 `quorum` 时指纹也不同，各进程要么都写 `quorum`，要么都只写 `expected_nodes`；扩缩容滚动期间新旧 `expected_nodes` 并存，指纹不同属预期 |
| `residents.placement.lease_renew_interval`、`residents.placement.lease_duration`、`residents.placement.claim_grace`、`residents.placement.release_timeout`、`residents.placement.max_redirects`、`residents.placement.claim_concurrency`、`residents.call_timeout`、`residents.capacity.instances` | 接管门控按本机取值推算前任的租约、发布 degraded 的延迟与停用时限，取值不同时跳过握手的推理不成立，同一实体可能有两个 owner，见 [RESIDENT 第 6 节](RESIDENT.md#6-接管门控)。`residents.deactivate_timeout` 缺省由推导得出，省略与显式写出推导值的指纹不同，没有登记，各进程同样要配同一个值 |
| `app.key`、`app.previous_keys`、`app.url` | 一台进程签发的 token、签名 URL、加密值与 cookie 在另一台验不过、解不开 |
| `tasks.storage.namespace` | 进程各自看不到对方提交的 Task |
| `tasks.cron.misfire_grace` | `CronMisfire::Skip` 的计划由哪个进程推进，就按哪个进程的宽限期决定落后的 occurrence 是否触发 |
| `tasks.routes.*` | 同一个 Task 在不同进程进不同队列，暂停与并发控制只管住一部分进程 |
| `dispatch.timeout` | 执行侧按本机值截断，调用方的期限语义漂移 |
| `presence.single_connection` | 只在部分进程上关闭被顶替的旧连接 |
| `presence.max_owner_routes` | 接收端按本机上限拒收对端快照 |
| `session.cookie.name`、`session.cookie.protection.mode`、`session.cookie.protection.key`、`session.cookie.protection.previous_keys` | 另一台进程签发的 cookie 读不出或验签失败，用户随机登出 |
| `cache.redis.prefix` | 进程读写不同的 key 空间 |
| `security.rate_limit.backend`、`security.rate_limit.requests_per_second`、`security.rate_limit.burst`、`security.rate_limit.routes` | 一部分进程在本机计数而另一部分共享 Redis 计数；共享计数的 key 不含速率与 burst，各进程按自己的速率判定同一个计数，服务器墙钟后跳时还按自己的 burst 改写它，burst 较大的进程多放行 |
| `audit.actor_id_type`、`audit.actor_id_length` | 审计列类型与写入值不符 |
| `templates.dir` | 同一路由按不同模板目录渲染 |
| `i18n.dir`、`i18n.default_locale`、`i18n.supported` | 同一请求在不同进程得到不同语言或文案 |
| `object_store.s3.bucket`、`object_store.s3.region`、`object_store.s3.endpoint` | 一台进程写入的对象另一台读不到 |
| `object_store.default` | 各进程的 `ctx.object_store()` 落到不同的存储，一台写入的对象另一台按缺省存储读不到 |
| `object_store.disks.*.mirror_to`、`object_store.disks.*.mirror_policy` | 同名 disk 在各进程的镜像目标或失败策略不同，一台写入会镜像而另一台不镜像，或镜像失败时一台返回错误而另一台放行 |
| `object_store.disks.*.prefix` | 同名 disk 在各进程把 key 放到不同的前缀下，一台写入的对象另一台按这个 disk 读不到 |
| `object_store.disks.*.read_only` | 同名 disk 在一台进程可写、另一台写入返回 500 `object_store_write_forbidden` |
| `object_store.disks.*.s3.bucket`、`object_store.disks.*.s3.region`、`object_store.disks.*.s3.endpoint` | 同名 disk 在各进程连到不同的存储，一台写入的对象另一台按这个 disk 读不到 |
| `livecell.uploads.prefix` | 上传对象的 key 前缀不同，另一台进程找不到 |
| `livecell.uploads.direct_max_bytes` | 一台进程签发的直传授权在另一台回报时按更小的上限被拒，已写入的文件被删除 |
| `livecell.uploads.token_key`、`livecell.uploads.previous_token_keys` | 一台进程签发的上传 token 在另一台验不过，读取与签名下载返回 404 |

`app.key`、`app.previous_keys` 与 `session.cookie.protection.key` 解码后至少 64 字节，`livecell.uploads.token_key` 与 `livecell.uploads.previous_token_keys` 至少 32 字节，64 位截断指纹不足以反推密钥。几台机器的指纹对比方法见 [扩容](SCALING.md)。运行中的进程还经 gossip 交换全部登记键合成的摘要，与某个成员不同时持续累加 `kxed_fabric_cluster_consistent_mismatch_total`，持续 15 分钟触发告警 `KxedFabricClusterConsistentMismatched`；只计数与告警，不拒绝入网，机制见 [成员面与放置视图](FABRIC-TRANSPORT.md#成员面与放置视图)。

下列要求不在指纹范围内，部署时另行核对：

- `fabric.psk` 在[密钥轮换](FABRIC-TRANSPORT.md#密钥轮换)期间各进程本来就不同，以各进程互相建立 session、进入 membership 为准。
- `templates.dir`、`livecell.assets.local_dir` 与 `static_files.mounts[].dir` 指向的目录内容，用同一份 release 产物分发并比对校验和，指纹只覆盖路径文本。
- `webhooks.<name>.secret` 与 `previous_secrets` 按来源名在运行期才确定，没有登记成集群一致键；各进程用同一份配置分发，`kxed` 格式未设置 `secret` 时由 `app.key` 派生，随 `app.key` 一致。

## 推导默认值与键间约束

下列缺省值不是常数，而是由其他键推出；显式配置时按约束校验，违反时启动失败并指名键：

| 键 | 缺省值 | 约束 |
|---|---|---|
| `tasks.control_timeout` | min(`1s`, `tasks.storage.lease_duration` / 3) | 显式值不超过 `lease_duration` / 3 |
| `tasks.storage.poll_interval` | min(`100ms`, `tasks.storage.lease_duration` / 3) | 显式值不超过 `lease_duration` / 3 |
| `residents.deactivate_timeout` | min(`2s`, `residents.call_timeout`, 停机窗口的 80% 减 `call_timeout`) | 不大于 `call_timeout`，`call_timeout + deactivate_timeout` 不超过 `9s 600ms` |
| `fabric.placement.quorum` | seeds 为空取 1，否则 `expected_nodes / 2 + 1` | 显式值是 `expected_nodes` 的严格多数派 |
| `fabric.gossip.bind` | cluster bind 的同一 IP、端口加 1 | cluster 端口为 65535 时必须显式给出 |
| `server.connections.max_per_source` | min(256, `server.connections.max`) | 不超过 `connections.max` |
| `server.http.max_in_flight_body_bytes` | max(64MiB, `server.http.max_body_bytes`, `server.http.grpc.max_message_bytes`) | 不小于 `max_body_bytes` 与 `grpc.max_message_bytes` |
| `server.tcp.listeners.<name>.bind` | `server.tcp.bind` | 名字必须有同名 `App::tcp` 注册；UDP 同理 |

托管 Resident 依赖 Task 执行面：binary 编入了 `#[resident]` 声明时，`residents.hosting.enabled = true`（缺省）的进程要求 `tasks.execution.enabled = true`，否则预检与 `ResidentPlugin` 的 start 用同一判定失败，报错以 `residents.hosting.enabled requires tasks.execution.enabled` 开头。只调用 Resident、不托管的进程（例如关了 Task 执行面的接入进程）显式写 `residents.hosting.enabled = false`。

跨键约束：`server.http.max_body_bytes` 与 `security.max_body_bytes` 都不得小于 Livecell 的 `max_upload_bytes`；`server.http.grpc.streaming` 要求 `server.http.h2.enabled`；`tasks.map.per_root_in_flight` 不超过 `tasks.concurrency`；`residents.placement.release_timeout` 小于 `call_timeout` 与接管跨度；`session.backend`、`cache.backend` 或 `security.rate_limit.backend` 为 `redis` 时要求 `redis.url`。

## 来源与优先级

覆盖优先级从低到高固定为：

```text
ConfigLoader::with_default
-> <config-dir>/**/*.toml
-> <config-dir>/environments/<environment>/**/*.toml
-> <config-dir>/credentials/<environment>.toml.enc
-> <root>/.env
-> <root>/.env.<environment>
-> process KXED__* environment
-> ConfigLoader::with_override
```

`credentials/<environment>.toml.enc` 是加密配置文件，见下文 [加密配置文件](#加密配置文件)。

测试里还有一层：`testing` feature 下的 `ConfigLoader::with_section_default(path, value)` 替换 `ConfigSection::defaults()` 里的值，位于 section 默认值这一层，任何来源写了同一个键都覆盖它，`ConfigRepository::contains` 看不到它，所以不算写出；`kxed::testing::config()` 用它把 `tasks.storage.url` 的缺省值换成内存 SQLite。

各层之间表逐层合并，数组与标量整值覆盖：高层写出的数组（包括空数组 `[]`）替换低层与 section 默认值里的整个数组，不按下标合并。每层与每个 section 默认值按值树一次载入，加载时间与条目数成线性。

默认 `root` 是当前目录，`config-dir` 是 `config`，`environment` 是 `local`。`KXED_CONFIG_DIR` 和 `KXED_ENV` 选择它们，优先级从高到低是 builder 的 `config_dir`、`environment` 显式值、进程环境变量、`<root>/.env` 里的同名键、默认值。`.env.<environment>` 由 environment 决定，所以它不能再写这两个键，出现时以 `ConfigError::EnvironmentSelector` 拒绝启动。

| 条件 | 行为 |
|---|---|
| 默认的 `config` 目录不存在 | 视为没有配置文件 |
| `config_dir` 或 `KXED_CONFIG_DIR` 显式选择的目录不存在或不是目录 | `ConfigError::MissingConfigDir`，启动失败 |
| environment 由 builder、进程 `KXED_ENV` 或 `.env` 的 `KXED_ENV` 显式选择，config-dir 存在，但 `environments/<environment>` 目录、`credentials/<environment>.toml.enc` 与 `<root>/.env.<environment>` 文件都不存在 | `ConfigError::MissingEnvironment`（`config environment "<env>" selected but <path> does not exist`），拼错的 `KXED_ENV` 因此在启动时暴露 |
| 默认的 `local`，或 `ConfigLoader::testing()` 固定的 `test` | 不检查对应目录是否存在 |
| config-dir 整个不存在 | environment 只作为标签，不检查 |
| dotenv 文件里不以 `KXED__` 开头的键（如 `RUST_LOG`、`DATABASE_URL`），选择器 `KXED_ENV`、`KXED_CONFIG_DIR` 除外 | 不读取、不报错，键名列入启动日志的 `dotenv_ignored` |

`ConfigLoader::testing()` 固定 environment 为 `test`，默认不读取文件、dotenv 或 process environment。文件相对路径形成 namespace：`config/server.toml` 映射 `server`，`config/plugins/mail.toml` 映射 `plugins.mail`。同一层内按 namespace 段数从少到多合并，段数相同按路径排序，因此 `config/plugins/mail.toml` 覆盖 `config/plugins.toml` 里 `[mail]` 表的同名 key，未覆盖的 key 保留。符号链接按目标读取，namespace 取链接所在路径；名字以 `.` 开头的文件和目录不读取，因此 Kubernetes Secret 与 ConfigMap 可以整卷挂载为 config-dir（其 `..data` 与 `..<时间戳>` 目录被跳过）。悬空符号链接与目录环使加载失败。

没有任何 `ConfigSection` 认领的顶层 namespace 默认让启动失败。例如拼错第一段的 `KXED__SERVR__HTTP__BIND` 不属于任何 schema，放行就会带着默认值静默运行。`App::start()` 在任何 plugin 启动之前用 `ConfigRepository::unclaimed_namespaces()` 枚举这类 namespace，以 `ConfigError::UnclaimedNamespaces` 失败，报 `config namespaces have no ConfigSection: <list>; fix the key, or declare the section with #[derive(ConfigSection)]`：改正拼错的键，或给应用自己的配置声明 section。不靠关 `config.strict` 处理：那会让这段配置连同之后拼错的键一起被静默忽略。文件、`.env`、进程环境与 override 写入的 namespace 一律适用。

- 编入 binary 的 section 都认领自己的 namespace，见上文 [section 的归属](#section-的归属)。
- `ConfigRepository::get::<T>(path)` 读过的路径也算已认领；同一张表里拼错的兄弟键仍被报出。
- 点分 namespace（`plugins.mail`）只认领自己的子树，`plugins.mial` 这类同级拼错按完整路径报告。
- `config.strict = false`（`KXED__CONFIG__STRICT=false`）时改为每个 namespace 写一条 `target: "kxed::config"` 的 warn，不拒绝启动。
- 这项检查不覆盖已认领 namespace 内部的 unknown field，那条路径仍按[校验与错误](#校验与错误)fail closed，不受 `config.strict` 影响。

## 加密配置文件

`<config-dir>/credentials/<environment>.toml.enc` 让数据库密码、第三方 API key 这类 secret 加密后随代码入库，部署时只注入一个密钥，对应 Rails credentials 与 Laravel `env:encrypt`。明文是一份完整的配置 TOML，顶层表就是 namespace，不按文件路径加前缀：

```toml
[app]
key = "base64 of 64 random bytes"

[database]
url = "postgres://app:secret@db/app"
```

密钥来自进程环境变量 `KXED_CREDENTIALS_KEY`，空值按没设处理；`ConfigLoader::credentials_key(key)` 给出的值优先于它。写法与 `app.key` 相同，用 `openssl rand 64 | base64 | tr -d '\n'` 生成，至少 64 字节。它不从 `.env` 读，写在 `.env` 里时只列进启动日志的 `dotenv_ignored`；密钥不进仓库，也不能写进加密文件本身。各环境的文件可以用不同的密钥，N>1 时共用一个环境的进程取同一个密钥和同一份文件，文件随 release 产物分发。

文件内容是一行 base64url：AES-256-GCM 加密，格式与 `Crypto` 相同（版本、密钥编号、随机 nonce、密文与认证标签），用途串带环境名，所以 `production.toml.enc` 改名成 `staging.toml.enc` 后解不开。明文至多 49119 字节。只在读文件开启时读取，`ConfigLoader::testing()` 缺省不读。

| 条件 | 行为 |
|---|---|
| 文件不存在 | 跳过，不需要密钥 |
| 文件存在而没有密钥 | `ConfigError::Credentials`（`KXED_CREDENTIALS_KEY is not set`），启动失败 |
| 密钥不是标准 base64 或解码后不足 64 字节 | `ConfigError::Credentials`，不回显密钥 |
| 密文被改、密钥不对，或文件是别的环境的 | `ConfigError::Credentials`（`cannot be decrypted`），三种情形同一句话，不区分 |
| 解密后不是 UTF-8 或不是 TOML | `ConfigError::Credentials`，只给行列，不回显内容 |
| 读文件的 io 错误（不存在除外） | `ConfigError::Read` |

这些都在加载时判定，`config check` 与启动读同一份文件、给出同一结论。显式选中的环境只有加密文件、没有 `environments/<environment>` 目录与 `.env.<environment>` 时照常加载，不报 `MissingEnvironment`。

`config show` 把加密文件写出的键与其下的值一律显示为 `<redacted>`，不论键名像不像 secret；同一份信息经 `ConfigSources::credentials` 读到文件路径，启动日志的 `credentials` 字段写这个文件。

两条离线命令读写当前环境（`--env` 选择）的文件，明文只经 stdout 与 stdin 进出：

| 命令 | 行为 |
|---|---|
| `credentials show` | 解密后把明文 TOML 逐字节写到 stdout，输出含 secret；它不经其他命令文本结果的控制字符清理，CRLF 与字符串里的 C1、双向控制符原样输出，`show` 的输出交给 `update` 得回同一份文件；`--json` 输出一个 JSON 字符串。文件不存在或解不开时以 78 退出 |
| `credentials update [--rekey]` | 从 stdin 读整份 TOML，按 TOML 解析通过后用当前密钥加密，先写同目录的隐藏临时文件再改名替换，`credentials/` 目录不存在时创建；临时文件里只有密文。已有文件用当前密钥解不开（密钥不对、内容被改或已损坏）时以 78 拒绝、原文件不变，换密钥时写 `--rekey` 才替换它。stdin 是终端时以 64 拒绝（直接输入的明文会显示在屏幕上），stdin 为空时以 64 拒绝而不清空文件，不是 TOML 时以 78 拒绝、原文件不变；输出文件路径与环境 |

`credentials update` 整份替换，不合并，也不校验写进去的键属于哪个 section，写完运行 `config check`。命令本身不写明文临时文件；先把 `credentials show` 的输出存成文件再编辑时，那个文件由自己负责删除。追加一段 secret 时先把现有明文读进 shell 变量，`show` 失败就停下，不把只剩追加段的输入交给 `update`（`printf` 是 shell 内建命令，值不进进程的 argv）：

```bash
current="$(./app --env production credentials show)" && { printf '%s\n' "$current"; printf '\n[stripe]\nsecret_key = "%s"\n' "$STRIPE_SECRET_KEY"; } | ./app --env production credentials update
```

换密钥时用旧密钥解密、新密钥加密并带 `--rekey`，再把新文件与新密钥一起发布：

```bash
current="$(KXED_CREDENTIALS_KEY="$OLD_KEY" ./app --env production credentials show)" && printf '%s\n' "$current" | KXED_CREDENTIALS_KEY="$NEW_KEY" ./app --env production credentials update --rekey
```

`$(..)` 去掉明文末尾的换行，`printf '%s\n'` 补回一个；行内的 CRLF 与其他字符不变。

## 启动日志

`App` 启动时写一行 `target: "kxed::config"` 的 info `configuration loaded`。配置没有生效时先看这一行，它只列来源，不列值。

| 字段 | 含义 |
|---|---|
| `environment` | 生效的 environment 名 |
| `environment_source` | environment 的来源：`builder`、`process`、`dotenv` 或 `default` |
| `config_dir` | 读取的配置目录；目录不存在或不读文件时为 `none` |
| `files` | 实际读入的 TOML 文件，相对 `config_dir`，按合并顺序 |
| `dotenv` | 实际读入的 `.env` 与 `.env.<environment>` 文件路径 |
| `dotenv_ignored` | dotenv 里被忽略的非 `KXED__` 键名，只列键名 |
| `credentials` | 读入的加密配置文件，相对 `config_dir`；没有时为 `none` |

同样的信息经 `ConfigRepository::sources() -> &ConfigSources` 读取。

## 进程缺省行为

本节集中写进程级的缺省行为。跑通教程不需要它们，部署、排查或改启动方式时再查。

| 项目 | 缺省行为 | 要改时 |
|---|---|---|
| 入口 | `#[kxed::main] async fn main() -> kxed::Result<()>` 是唯一的应用入口：它自建多线程 Tokio runtime 运行 `main`，`main` 返回后 runtime 至多再等 2 秒就关闭 | 不需要改；`kxed::tokio::main` 只留给不启动 `App` 的程序 |
| `kxed::Result<T>` | 即 `Result<T, Box<dyn std::error::Error + Send + Sync>>`，只给 `main` 与组装 `App` 的函数用；它有意不进 prelude，handler 里的 `Result` 仍是标准库那个 | 不需要改 |
| 应用版本 | 由 `App::version` 给出，缺省不设 | `App::new().version(env!("CARGO_PKG_VERSION"))` 把版本写进就绪日志 `kxed ready` 与指标 `kxed_build_info{app_version}`，滚动发布时据此确认每个副本跑的版本 |
| 监听地址 | HTTP 监听 `127.0.0.1:8080`；内部 Fabric 在回环地址上监听内核分配的临时端口，不占固定端口，同机可以同时运行多个 kxed 应用，没有 seeds 也没显式 bind 时用进程内随机 key，同机进程无法入网；配置了 `fabric.seeds` 组网时，Fabric 缺省才是 `127.0.0.1:7900/tcp` 与 `127.0.0.1:7901/udp`。业务 TCP 与业务 UDP 是具名监听，用 `App::tcp(name, TcpService)`、`App::udp(name, UdpService)` 注册后才绑定 | 见 [配置键](#配置键) |
| panic 策略 | kxed 把每个 handler 的 panic 收成一次 500 或一次连接关闭，这依赖 unwind | 不要在 `[profile.*]` 里设 `panic = "abort"`：abort 下任何一个 handler panic 都会结束整个进程，readiness 与停机合同不再成立。用 abort 构建的 binary 启动时写一条 warn |

`run()` 与 `supervise()` 启动服务前安装进程日志：按 `RUST_LOG`（默认 `info`）过滤，按 `KXED_LOG_FORMAT`（`text` 或 `json`，默认 `text`）选择格式，非阻塞写 stdout，缓冲 8192 行，写不过来时丢弃新行并计数，计数由 `/metrics` 的 `kxed_log_line_drop_total` 导出。两个变量取值非法时 `run()` 返回错误。执行命令的进程（`./app <command>`）把日志同步写 stderr，stdout 只放命令结果：缺省级别 `warn`，设了 `RUST_LOG` 时以它为准，`-v` 与 `-vv` 提到 info 与 debug 并优先于 `RUST_LOG`；`App::logging(..)` 只沿用其中的过滤器与追加的 Layer，不导出 OTLP。进程已经装了全局 `tracing` subscriber 时沿用它。要换过滤条件或格式时写 `.logging(kxed::logging::Logging::new().filter("info,kxed_task=debug"))`；自己安装 subscriber 时写 `.without_logging()`。过滤指令里的 target 是 crate 的模块路径（package 名的 `-` 换成 `_`，如 `kxed_task`、`kxed_fabric`、`kxed_plugin_auth`），框架入口另有显式 target（如 `kxed::config`、`kxed::access`），清单见 [NAMING 第 7 节](NAMING.md#7-指标告警日志与-span)。应用自己的日志写 `kxed::tracing::info!(..)`，facade 再导出了 tracing，不必另外依赖它。

直接跑在主机上、没有日志收集的服务进程可以把日志写进文件：`.logging(Logging::from_env()?.file("/var/log/orders", LogRotation::Daily).max_files(14))` 写到该目录下的 `<可执行文件名>.<YYYY-MM-DD>.log`，每天 UTC 零点换文件，启动与换文件时只留最近 14 份（含当天，缺省 7），不再写 stdout；写入线程、缓冲与丢行计数与 stdout 相同。

- 裁剪只删名字恰为 `<可执行文件名>.<YYYY-MM-DD>.log` 的文件，同一目录里其他 binary（如 `orders-worker`）与其他文件不动。
- 新文件的权限按进程的 umask 创建，日志含请求路径与 id 时，用 umask 或目录权限限制读取者。
- 目录建不出或写不进、`max_files(0)` 时 `run()` 在启动前返回 `LoggingError::File`。
- 命令进程照旧写 stderr；按大小滚动与压缩不做。

要在 stdout 之外追加 Layer（如 `sentry_tracing::layer()` 或自写的计数层）时写 `.logging(Logging::from_env()?.layer(my_layer))`。追加的 Layer 与 stdout 用同一个过滤器，丢行计数与 OTLP 导出照常，命令进程同样装上这些 Layer；自写 Layer 从 `kxed::logging::tracing_subscriber` 取 trait。

错误上报：`App::report_errors(reporter)` 注册 `kxed::report::ErrorReporter`（闭包 `Fn(&ErrorEvent)` 直接可用，可注册多个），框架把 HTTP 5xx、被兜住的 panic、Task 失败结算（`failed`、`dead`、`lost`；panic 结算的 `failed` 只报 panic 那一条）与 Event 订阅者失败交给它，业务自己处理掉的失败用 `ctx.report(&error)` 上报。事件只带来源、`AppErr` code、源码位置 `location`（panic 的位置，或 `AppErr::internal` 与 `?` 转出 500 的那一行）、`request_id` 与 `trace_id`，不带业务 message。`dont_report(["conflict"])` 按 code 过滤，`report_sample(rate)` 缺省 `1.0`，超出 `0..=1` 时 `start` 与预检同样失败。reporter 在专用线程上串行调用，队列上限 1024 条，写满时丢弃新事件并计入 `kxed_error_report_drop_total`；事件来源表见 [`kxed_core::report`](../crates/core/src/report/README.md)。

两种 `spawn_blocking` 停机时表现不同。`PluginTasks::spawn_blocking` 跑在框架自有的有界 worker 上，停机到期后框架不再等它。`tokio::task::spawn_blocking` 与 `tokio::fs` 跑在 Tokio 阻塞线程池，框架的静态文件挂载（`static-files`）与证书热加载（`tls`）也走这个线程池：卡在慢盘或挂起的网络卷上时，Tokio runtime 析构会一直等它们。`#[kxed::main]` 在 `main` 返回后用 `shutdown_timeout` 关闭 runtime，至多再等 2 秒，卡住的阻塞任务不会让进程挂住，这段等待计入部署退出窗口，构成见 [SPEC 第 13 节](SPEC.md#13-生命周期)；启动后还要执行业务步骤的应用在同一个 `main` 里调用 `App::supervise()`，同样受这条保护。

## 取值写法

| 值的类型 | 写法 |
|---|---|
| 字节数 | 一律写整数字节数，例如 `67108864`，不接受 `64MiB` 这类带单位的字符串；下表在括号里给出换算 |
| 时长 | humantime 文本，例如 `500ms`、`5s`、`5m`、`30d`；键名不带单位后缀 |
| 列表 | TOML 数组；环境变量里写逗号分隔文本，见下文 |
| 对象列表 | TOML 数组表；环境变量里用从 0 开始的下标，见下文 |

列表字段在环境变量和其他文本来源里写成逗号分隔的文本，例如 `KXED__SERVER__CONNECTIONS__EXEMPT_SOURCES=10.0.0.0/8,127.0.0.0/8`：

- 每个元素去掉首尾空白；整个值为空得到空列表 `[]`。
- `a,,b` 或末尾多一个逗号这类空元素报 `list elements must not be empty`。
- 元素本身不能含逗号，不支持转义；需要逗号时改用下标写法。

对象列表用下标写法，例如 `KXED__AUTH__GUARD_PATHS__0__PREFIX=/admin` 与 `KXED__AUTH__GUARD_PATHS__0__GUARD=admin`。下标必须从 0 开始连续，否则报 `list indices must be contiguous from 0`。环境变量里出现的列表整体替换文件中的同名数组，不按下标合并。这两种写法对 environment 目录、`.env`、TOML 里的字符串值、override 与 `ConfigRepository::get` 同样生效。

## 配置键

环境变量使用 `KXED__<NAMESPACE>__<PATH>`。取值一律按文本读入，由 typed section 解析：整数字段接受整数文本，浮点字段接受有限小数文本，布尔字段接受不区分大小写的 `true`/`false`、`1`/`0`、`on`/`off`、`yes`/`no`，字符串字段原样保留，`fabric.node_id` 的前导零、`1.10` 这类文本不会先被改写成数字。文本解析是唯一的类型转换，合并后的值不区分来源：TOML 文件与 builder override 里的字符串也按同一规则解析，`secure = "no"` 得到 `false`，`"10"` 写进整数字段得到 `10`，不合规则的文本 fail-closed。非字符串的类型错配（小数写进整数字段、数字写进布尔字段）一律 fail-closed，不取整也不按非零判真；整数与布尔可以写进字符串字段。`ConfigRepository::get::<T>()` 按路径读取任意 key 时使用同一套规则，同一个 key 经 section 与经 `get` 读出的结论一致。自定义 `Deserialize` 若用 `deserialize_any` 或 untagged 枚举，会看到字符串而不是数字或布尔，需要自行接受文本形式。

| Config key | Environment key | 默认值或合同 |
|---|---|---|
| `app.key` | `KXED__APP__KEY` | 未设置；标准 base64，解码后至少 64 字节，可带 `base64:` 前缀，空白忽略；`Crypto`、`Signer`、signed 与 private cookie 的主密钥，未设置时这些入口返回 500 `app_key_missing`；session cookie 保护与 Fly TOTP 加密密钥缺省从它派生，见 [密钥派生](../crates/core/src/crypto/README.md#密钥派生)；集群内必须一致。`app` namespace 由框架认领，应用自己的 section 不能再用它 |
| `app.previous_keys` | `KXED__APP__PREVIOUS_KEYS` | `[]`；逗号分隔，只用于解密与验签，轮换时放旧 key；有它就必须有 `app.key` |
| `app.url` | `KXED__APP__URL` | 未设置；`http` 或 `https` 的绝对地址，`sign_url` 据此拼绝对地址，不读 Host 头；未设置时返回站内地址 |
| `webhooks.<name>.secret` | `KXED__WEBHOOKS__<NAME>__SECRET` | 未设置；对方给的签名密钥原文，签发与验证都用它。`<name>` 是 `WebhookSource::NAME`，签名格式只由代码里的 `S::SCHEME` 声明，各格式的头与 MAC 输入见 [加密与签名](SPEC.md#加密与签名)。`standard_webhooks` 去掉 `whsec_` 后按 base64 解码，其余格式按原文字节作 HMAC 密钥；空字符串等于未设置。`kxed` 以外的格式必须设置：用 `App::webhook::<S>()` 登记的来源缺了或解不开时 `config check` 与启动失败，没登记的来源到请求时返回 500 `webhook_invalid_secret`；`kxed` 格式未设置时从 `app.key` 按用途 `webhook <name>` 派生并随 `app.previous_keys` 轮换，只用于同一应用的进程之间，两者都没有时返回 500 `app_key_missing`；各进程要配同一个值，来源名在运行期才确定，不在 `config check` 指纹范围内，见 [集群一致键](#集群一致键) |
| `webhooks.<name>.previous_secrets` | `KXED__WEBHOOKS__<NAME>__PREVIOUS_SECRETS` | `[]`；逗号分隔，对方轮换密钥的过渡期放旧值，只用于验证；有它就必须有 `secret`，编码要求与 `secret` 相同 |
| `server.public.enabled` | `KXED__SERVER__PUBLIC__ENABLED` | `true`。`false` 时进程不接公开连接：`server.http.bind` 仍然绑定，但只提供 `/healthz`、`/readyz`、`/metrics` 三个运维端点，不挂应用路由、不协商 HTTP/2；不绑定独立 WebSocket 与业务 TCP、UDP 监听，不加载 TLS 证书，跳过公网暴露检查。用于 split 拓扑里只执行 Task、Cron 与 Resident 的后台进程，启动档运维命令的命令进程也按 `false` 启动 |
| `server.http.bind` | `KXED__SERVER__HTTP__BIND` | `127.0.0.1:8080` |
| `server.http.max_in_flight` | `KXED__SERVER__HTTP__MAX_IN_FLIGHT` | `4096`，范围 1..=65536；名额覆盖整个 handler，handler 在 Task 准入排队（最长 `tasks.admission_timeout`）或等待 SeaORM 连接池时仍占着名额，下游变慢时先耗尽的是这个上限 |
| `server.http.max_body_bytes` | `KXED__SERVER__HTTP__MAX_BODY_BYTES` | `2097152`（2MiB），范围 1..=1073741824；全部 HTTP 路由的请求体字节上限，含直接读 `Body` 流的 handler，超限返回 413；与 `security.max_body_bytes` 同时存在时取较小值；装载 Livecell 时小于 `LivecellLimits::max_upload_bytes` 则启动失败，注册了 `LivecellPlugin` 实例时预检同样以 78 退出 |
| `server.http.max_in_flight_body_bytes` | `KXED__SERVER__HTTP__MAX_IN_FLIGHT_BODY_BYTES` | 未设置时取 max(`67108864`（64MiB）, `max_body_bytes`, `grpc.max_message_bytes`)；显式设置时范围 1..=68719476736（64GiB），且不得小于 `max_body_bytes` 和 `grpc.max_message_bytes`，否则启动与预检失败。全进程已读入、请求尚未结束的请求体字节合计上限，按 1KiB 计量，持有到请求体与 handler 都释放为止；超出时带请求体的新请求返回 503（code `http_request_body_budget_exhausted`，带 `Connection: close`）；流式 gRPC 不计入。并发上传合计超过 64MiB 的应用按「并发上传数 × `max_body_bytes`」设置 |
| `server.http.body_idle_timeout` | `KXED__SERVER__HTTP__BODY_IDLE_TIMEOUT` | `30s`，范围大于 0 且不超过 `1h`，不大于 `body_timeout` |
| `server.http.body_timeout` | `KXED__SERVER__HTTP__BODY_TIMEOUT` | `5m`，范围大于 0 且不超过 `1h` |
| `server.http.write_idle_timeout` | `KXED__SERVER__HTTP__WRITE_IDLE_TIMEOUT` | `60s`，范围大于 0 且不超过 `1h` |
| `server.http.handler_timeout` | `KXED__SERVER__HTTP__HANDLER_TIMEOUT` | `30s`，范围大于 0 且不超过 `1h`；从准入起算到 handler 返回响应头，等待请求体的时间不计入。到期返回 504 并带 `connection: close`，handler 可能已执行；经 `kxed_core::DeadlineSetCookie` 登记的 Set-Cookie 仍随 504 下发；计入 `kxed_http_handler_timeout_total` |
| `server.http.access_log.enabled` | `KXED__SERVER__HTTP__ACCESS_LOG__ENABLED` | `true`；业务端口上每个经过准入的请求写一条 target 为 `kxed::access` 的 INFO 事件（`method`、`route`、`status`、`elapsed_ms`、`request_id`、`client_ip`）；探针、`/metrics` 与管理端口的请求不写。`false` 关闭，只按过滤器关时写 `RUST_LOG=info,kxed::access=off` |
| `server.http.slow_request_threshold` | `KXED__SERVER__HTTP__SLOW_REQUEST_THRESHOLD` | `0s`，`0s` 关闭，范围 `1ms`..=`60s`；业务端口上从准入到响应头超过它的请求写一条 WARN（`method`、`route`、`status`、`elapsed_ms`、`request_id`），每个路由模板每 10 秒至多一条，其余计入下一条的 `suppressed`；探针、`/metrics` 与管理端口的请求不写 |
| `server.http.allow_without_security` | `KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY` | `false`；公开连接进程的 `server.http.bind` 或 `server.websocket.bind` 不是回环地址（`0.0.0.0`、`[::]` 同样算非回环）而没有注册 `SecurityPlugin` 时启动失败，`true` 承认不带 SecurityPlugin 暴露，启动仍写一条 warn；错误原文见 [SECURITY.md](../SECURITY.md) |
| `server.websocket.bind` | `KXED__SERVER__WEBSOCKET__BIND` | 空，使用 HTTP upgrade |
| `server.websocket.read_idle_timeout` | `KXED__SERVER__WEBSOCKET__READ_IDLE_TIMEOUT` | `60s`，范围 `1s`..=`24h`；任何入站帧都重置计时，到期关闭连接；服务端每 `min(15s, read_idle_timeout / 4)` 发一次 Ping；计入 `kxed_connection_read_timeout_total{protocol="websocket",reason="read_idle"}` |
| `server.addr_file` | `KXED__SERVER__ADDR_FILE` | `null`；设置后进程就绪时用同目录临时文件加 rename 原子写出 JSON `{http, ws, tcp{name}, udp{name}, management, fabric_cluster, fabric_gossip, pid}`，写不进去时启动失败并回滚；用 `kxed::app::AddrFile::read` 读回，监听绑 `:0` 时取实际端口 |
| `server.slow_poll_threshold` | `KXED__SERVER__SLOW_POLL_THRESHOLD` | `100ms`，`0s` 关闭，范围 `1ms`..=`60s`；handler 单次 poll 超过它时计入 `kxed_handler_slow_polls_total{surface}`，用于发现阻塞 worker 的同步代码 |
| `server.http.grpc.streaming` | `KXED__SERVER__HTTP__GRPC__STREAMING` | `false`；`true` 时 `Content-Type` 以 `application/grpc` 开头的请求不受 `handler_timeout`、`body_timeout` 与累计 `max_body_bytes` 约束，只受 `body_idle_timeout` 约束，并按 5 字节帧头逐条检查单条消息；要求 `server.http.h2.enabled = true` |
| `server.http.grpc.max_message_bytes` | `KXED__SERVER__HTTP__GRPC__MAX_MESSAGE_BYTES` | `4194304`（4MiB），范围 1..=1073741824；gRPC 请求用它代替 `max_body_bytes`。非流式（`server.http.grpc.streaming = false`）按整个请求体计，超限回 HTTP 413，不带 `grpc-status`，tonic 客户端看到 `INTERNAL` 或 `UNKNOWN`；流式按单条消息计，超限回 `grpc-status: 8`（RESOURCE_EXHAUSTED） |
| `server.tcp.bind` | `KXED__SERVER__TCP__BIND` | `127.0.0.1:9443`；全部具名业务 TCP 监听的缺省地址，没有 `App::tcp` 注册时不绑定 |
| `server.tcp.listeners.<name>.bind` | `KXED__SERVER__TCP__LISTENERS__<NAME>__BIND` | 缺省取 `server.tcp.bind`；名字只能用 `[a-z0-9_]`，长度 1..=64，环境变量里写大写；配置了却没有同名 `App::tcp` 注册时启动失败。`TcpService::with_bind_addr(addr)` 优先于它 |
| `server.tcp.first_frame_timeout` | `KXED__SERVER__TCP__FIRST_FRAME_TIMEOUT` | `10s`，范围 `100ms`..=`10m`；只在 handler 调用 `Tcp::recv` 等待第一帧时计时，从第一次 `recv` 起算，读到残帧不顺延，到期关闭连接，`recv` 返回 `None` |
| `server.tcp.read_idle_timeout` | `KXED__SERVER__TCP__READ_IDLE_TIMEOUT` | `5m`，范围 `1s`..=`24h`；只在 handler 调用 `Tcp::recv` 等待入站数据时计时，到期关闭连接；两项计入 `kxed_connection_read_timeout_total{protocol="tcp",reason="first_frame"\|"read_idle"}` |
| `server.udp.bind` | `KXED__SERVER__UDP__BIND` | `127.0.0.1:9444`；全部具名业务 UDP 监听的缺省地址，没有 `App::udp` 注册时不绑定 |
| `server.udp.listeners.<name>.bind` | `KXED__SERVER__UDP__LISTENERS__<NAME>__BIND` | 缺省取 `server.udp.bind`；名字规则与未注册时的处理同 TCP |
| `server.udp.idle_timeout` | `KXED__SERVER__UDP__IDLE_TIMEOUT` | `30s`，范围大于 0 且不超过 `1h` |
| `server.udp.max_bindings` | `KXED__SERVER__UDP__MAX_BINDINGS` | `4096`，范围 1..=262144；UDP Presence binding 上限，当前值见 `kxed_udp_binding_limit` 与 `kxed_udp_bindings`，超限拒绝计入 `kxed_udp_binding_admission_reject_total{reason}` |
| `server.connections.max` | `KXED__SERVER__CONNECTIONS__MAX` | `4096`，范围 1..=262144；WebSocket、业务 TCP、SSE 与流式 gRPC 共用的全进程连接上限，满时 upgrade 与 SSE 返回 503、流式 gRPC 返回 `grpc-status: 14`，见 `kxed_connection_limit` 与 `kxed_connection_in_flight`。它不调整 Presence 的单进程 route 上限 `presence.max_owner_routes`，调大连接数时按需一并调大。topic membership 的进程总上限是它的 16 倍（默认 65536，与 [LIMITS 第 1 节](LIMITS.md#1-有界资源) 一致；每条连接另有 256 个上限），超限时订阅返回 `Reject::Busy` |
| `server.connections.max_per_source` | `KXED__SERVER__CONNECTIONS__MAX_PER_SOURCE` | 未设置时取 `min(256, connections.max)`；显式设置时范围 1..=`connections.max`。IPv4 按单个地址、IPv6 按 /64 计数；超额时 WebSocket upgrade 与 SSE 返回 429（code `source_busy`），流式 gRPC 返回 RESOURCE_EXHAUSTED（`grpc-status: 8`），业务 TCP 直接关闭连接，计入 `kxed_connection_admission_reject_total{reason="source_busy"}` |
| `server.connections.exempt_sources` | `KXED__SERVER__CONNECTIONS__EXEMPT_SOURCES` | `["127.0.0.0/8", "::1/128"]`；IP 或 CIDR 列表，来自这些网段的连接不受按来源配额约束。WebSocket、SSE 与流式 gRPC 按请求的 `ClientIp`（SecurityPlugin 按 `security.trusted_proxy` 还原，否则为连接对端）判定，业务 TCP 按连接对端判定；来源是连接对端时，经反向代理或 L4 负载均衡接入的连接都来自代理地址，必须把代理网段写进来；错误只报键名与下标，不回显取值 |
| `server.management.bind` | `KXED__SERVER__MANAGEMENT__BIND` | 空，配置时独立绑定运维端口，`/healthz`、`/readyz`、`/metrics` 只在这里应答，业务端口对它们返回 404，`stat --remote` 读的 `GET /stat` 与 plugin 经 `ManagementRoutes` 登记的端点（如 `GET /inspect/requests`）也只挂在这里，不配置时这些端点不对外提供；公开连接进程的 HTTP 或 WebSocket 绑定不是回环地址时必填，缺失时启动失败，没有承认键。运维端口不带认证，绑到明确的公网地址时启动写一条 `category=security` 的 warn，通配与私网地址不写。参考部署的取值见 [运维端口](../deploy/README.md#运维端口) |
| `dispatch.timeout` | `KXED__DISPATCH__TIMEOUT` | `5s`，范围 `100ms`..=`10m`；`#[dispatch]` 调用方的期限，执行侧按本机同一配置截断，所以集群内各进程必须一致；收到解不开或名字、version 与本机不符的调用时按 schema mismatch 返回 503（确定未执行），计入 `kxed_dispatch_schema_mismatch_total{reason="decode"\|"name"\|"version"}` |
| `health_checks.interval` | `KXED__HEALTH_CHECKS__INTERVAL` | `10s`，范围 `100ms`..=`1h`；`App::health_check` 登记的每项检查的调用间隔，没有登记检查时不使用 |
| `health_checks.timeout` | `KXED__HEALTH_CHECKS__TIMEOUT` | `5s`，范围 `10ms` 到 `interval`；单次检查的上限，超时按失败计 |
| `health_checks.failure_threshold` | `KXED__HEALTH_CHECKS__FAILURE_THRESHOLD` | `3`，范围 1..=100；连续失败这么多次后 `/readyz` 返回 503 并列出 `health check <name>`，一次成功即恢复 |
| `config.strict` | `KXED__CONFIG__STRICT` | `true`；未认领的 namespace 让启动失败、让 `config check` 预检以 78 退出，`false` 时只写 warn、预检只列 `unclaimed:` 行，见[来源与优先级](#来源与优先级) |
| `presence.single_connection` | `KXED__PRESENCE__SINGLE_CONNECTION` | `false`；`true` 时每个进程的 `PresencePlugin` 在 `start` 打开单登录，同一 uid 的新 bind 关闭其余连接（WebSocket close code 1008，客户端不应自动重连），同一份配置保证全部进程一致；带身份的 `channels()` 与 `Sse::from_topic` 连接也按 subject 绑定，同一用户的第二个标签页会顶掉第一个；`presence` 段的未知键让启动失败 |
| `presence.max_owner_routes` | `KXED__PRESENCE__MAX_OWNER_ROUTES` | `8192`，范围 1..=262144；单进程持有的 canonical route（不同 uid）上限，超过时新 uid 的 `bind` 返回 `Busy`。接收端用同一个值校验对端快照的 count，超过时拒收整份快照，所以集群内全部进程必须配置相同的值 |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | `true`；为 `false` 时本进程不执行 Task，也不作为 `#[dispatch]` 的执行进程 |
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | `true`；显式内存模式的 Cron 在进程间交接 seen 窗口计入 `kxed_task_cron_seen_transfer_total{outcome="applied"\|"stale"\|"unknown"\|"failed"}`，放置面不可用而推迟的判定计入 `kxed_task_cron_placement_unavailable_total` |
| `tasks.concurrency` | `KXED__TASKS__CONCURRENCY` | `64`，范围 1..=4096 |
| `tasks.ready.items` | `KXED__TASKS__READY__ITEMS` | `1024`，范围 1..=`u32::MAX` |
| `tasks.ready.bytes` | `KXED__TASKS__READY__BYTES` | `67108864`（64MiB），范围 1..=`u32::MAX`，按 encoded payload 的精确长度计费 |
| `tasks.scheduled.items` | `KXED__TASKS__SCHEDULED__ITEMS` | `4096`，范围 1..=`kxed::limits::MAX_TASK_SCHEDULED_CAPACITY_LIMIT`（当前 4096） |
| `tasks.scheduled.bytes` | `KXED__TASKS__SCHEDULED__BYTES` | `134217728`（128MiB），范围 1..=`u32::MAX`，按 encoded payload 的精确长度计费 |
| `tasks.scheduled.horizon` | `KXED__TASKS__SCHEDULED__HORIZON` | `30d`，大于 0、不超过 `kxed::limits::MAX_TASK_SCHEDULED_HORIZON_LIMIT`（365d）且 Instant/SystemTime 加法不溢出 |
| `tasks.results.items` | `KXED__TASKS__RESULTS__ITEMS` | `4096`，范围 1..=`u32::MAX` |
| `tasks.results.bytes` | `KXED__TASKS__RESULTS__BYTES` | `134217728`（128MiB），范围 1..=`u32::MAX`，按 encoded result 的精确长度计费 |
| `tasks.results.ttl` | `KXED__TASKS__RESULTS__TTL` | `5m`，大于 0 且不超过 `24h` |
| `tasks.idempotency.items` | `KXED__TASKS__IDEMPOTENCY__ITEMS` | `4096`，范围 1..=`u32::MAX`，仅 fresh keyed Task 计费 |
| `tasks.idempotency.key_bytes` | `KXED__TASKS__IDEMPOTENCY__KEY_BYTES` | `1048576`（1MiB），范围 1..=`u32::MAX`，按 idempotency key UTF-8 精确长度计费 |
| `tasks.cron.schedules` | `KXED__TASKS__CRON__SCHEDULES` | `1024`，范围 1..=1024 |
| `tasks.cron.occurrences` | `KXED__TASKS__CRON__OCCURRENCES` | `1024`，范围 1..=1024 |
| `tasks.cron.resume_fence` | `KXED__TASKS__CRON__RESUME_FENCE` | `3s`，不低于 `kxed::limits::MIN_TASK_CRON_RESUME_FENCE`（1s）；调度器 1s 心跳间隔超过它即判定本进程停摆，全部 schedule 先失效再向对端探针确认 |
| `tasks.cron.misfire_grace` | `KXED__TASKS__CRON__MISFIRE_GRACE` | `1m`，必须非零；`CronMisfire::Skip` 的计划里，最后一个到期 occurrence 落后数据库时钟不超过它时照常触发，超过就跳过 |
| `tasks.cron.generation` | `KXED__TASKS__CRON__GENERATION` | `0`，u64；`App::cron` 声明代次的覆盖值，旧代次的进程不改写、不取消更高代次的计划。`0` 表示取 `#[kxed::main]` 记下的构建时刻（unix 秒），日常发布不用设；设了 `SOURCE_DATE_EPOCH` 的构建取它，它必须随发布递增，早于 2026-01-01 的值改取编译时刻，固定成同一个较新常量的构建要给每次发布配递增的本项；非零时取代构建时刻，只在回退到旧产物后要让旧声明重新生效时设，值取回退时刻的 `date +%s`，再次发布前删掉，否则构建时刻低于它的产物改不动这些计划。启动对账取消的计划计入 `kxed_task_cron_reconcile_retire_total`，重试后仍失败的对账计入 `kxed_task_cron_reconcile_failure_total`，见 [SPEC 第 7.5 节](SPEC.md#75-trigger-和-cron-occurrence) |
| `tasks.map.child_items` | `KXED__TASKS__MAP__CHILD_ITEMS` | `4096`，范围 1..=`u32::MAX` |
| `tasks.map.child_payload_bytes` | `KXED__TASKS__MAP__CHILD_PAYLOAD_BYTES` | `134217728`（128MiB），范围 1..=`u32::MAX` 且不超过 `map.total_bytes` |
| `tasks.map.child_result_items` | `KXED__TASKS__MAP__CHILD_RESULT_ITEMS` | `4096`，范围 1..=`u32::MAX` |
| `tasks.map.child_result_bytes` | `KXED__TASKS__MAP__CHILD_RESULT_BYTES` | `134217728`（128MiB），范围 1..=`u32::MAX` 且不超过 `map.total_bytes` |
| `tasks.map.per_root_children` | `KXED__TASKS__MAP__PER_ROOT_CHILDREN` | `1024`，范围 1..=`u32::MAX` 且不超过 `map.child_items` |
| `tasks.map.per_root_in_flight` | `KXED__TASKS__MAP__PER_ROOT_IN_FLIGHT` | `32`，范围 1..=`u32::MAX`，且不超过 `map.per_root_children` 与 `tasks.concurrency` |
| `tasks.map.per_root_bytes` | `KXED__TASKS__MAP__PER_ROOT_BYTES` | `67108864`（64MiB），范围 1..=`u32::MAX` 且不超过 `map.total_bytes` |
| `tasks.map.total_bytes` | `KXED__TASKS__MAP__TOTAL_BYTES` | `268435456`（256MiB），范围 1..=`u32::MAX` |
| `tasks.map.reorder_window` | `KXED__TASKS__MAP__REORDER_WINDOW` | `64`，范围 `map.per_root_in_flight`..=`map.per_root_children` |
| `tasks.admission_timeout` | `KXED__TASKS__ADMISSION_TIMEOUT` | `1s`，大于 0 且不超过 `kxed::limits::MAX_TASK_ADMISSION_TIMEOUT_LIMIT`（60s） |
| `tasks.control_timeout` | `KXED__TASKS__CONTROL_TIMEOUT` | 未设置时取 min(`1s`, `tasks.storage.lease_duration` / 3)；显式值大于 0、能转换为当前平台可表示的 `Instant` deadline 且不超过 `tasks.storage.lease_duration` 的三分之一；就是 [Task 存储合同](../capabilities/task/STORAGE.md) 里的 `control_timeout`：持久 Task 的单次后台存储调用（续租、领取、开始与重试检查点、终态提交、Cron 扫描与推进、图协调写入、关联取消、结果批量读取与停机 release）以它为期限，超时按 `Unavailable` 重试，慢盘下是最先撞到的期限；同时约束无参的 `TaskService::drain`/`shutdown`、跨进程 status/result/cancel 的单次 ask 期限，以及退出时远端 tracker join 的下限；`TaskService::requeue_dead_letters` 第一页等存储时钟走过这一轮边界以它为期限，一页的重放部分以它为预算；不约束 `TaskService::backlog()`；不截断 lifecycle 给的退出窗口 |
| `tasks.remote_execute_timeout` | `KXED__TASKS__REMOTE_EXECUTE_TIMEOUT` | `5s`，大于 0 且不超过 `kxed::limits::MAX_TASK_REMOTE_EXECUTE_TIMEOUT_LIMIT`（24h）；只在任务既没有 deadline 也没有声明 attempt 超时时使用：协调端等待远端应答的时限先取 attempt 超时，其次取 deadline 的剩余时间；接收端执行 handler 的时限取 context deadline 与请求携带的 attempt 期限中较早的一个 |
| `tasks.slow_threshold` | `KXED__TASKS__SLOW_THRESHOLD` | `0s`，`0s` 关闭，范围 `1ms`..=`24h`；Normal Task 与图 child 的单次 attempt 超过它时写一条 WARN（`task`、`task_id`、`attempt`、`elapsed_ms`、`threshold_ms`），每个声明名每 10 秒至多一条；`#[task(slow = "5s")]` 按声明覆盖，`slow = "0s"` 对该声明关闭 |
| `tasks.storage.url` | `KXED__TASKS__STORAGE__URL` | 没写时开了 `seaorm-*` feature 且 `database.url` 指向 SQL 库（内存 SQLite 除外）就用业务库，否则是 `sqlite://kxed-tasks.sqlite?mode=rwc`；最多 8192 字节；SQL 对应驱动或 `task-redis` 支持 `redis://`、`valkey://`，TLS 追加 `task-redis-tls`；见 [存储运行要求](../capabilities/task/REDIS.md)。scheme 受支持但本次构建没开对应 feature 时启动报 `TaskStoreError::FeatureDisabled`，错误写出 kxed-task feature 与 facade feature 名（如 `task-postgres`、`task-mysql`、`task-redis-tls`）；不认识的 scheme 报 `UnsupportedBackend`。默认 assembly 在应用有 Task 声明或 durable 订阅者时打开 Task 存储；两者都没有时，只有显式写出的 `tasks.storage.url` 指向缺省文件与内存 SQLite 以外的 SQL 库时才打开，供 `.within(&txn)` 加入业务事务，沿用的 `database.url` 不作 Task 存储打开，不在业务库里建 Task 表，只建维护状态的共享控制表 `kxed_task_control`，`down` 与 `up` 因此不必另写 `tasks.storage.url`。沿用 SQLite 业务库而写入密集、不需要 `.within` 时，用 `tasks.storage.url` 把 Task 存储分到独立文件，见 [已知问题](KNOWN-ISSUES.md) |
| `tasks.storage.namespace` | `KXED__TASKS__STORAGE__NAMESPACE` | `kxed`，1..=128 个 ASCII 字母、数字或 `._-`；共用一个 Task 库的不同应用必须使用不同的 namespace，否则会扫描、领取对方的记录 |
| `tasks.storage.max_connections` | `KXED__TASKS__STORAGE__MAX_CONNECTIONS` | `4`，范围 1..=256 |
| `tasks.storage.startup_timeout` | `KXED__TASKS__STORAGE__STARTUP_TIMEOUT` | `10s`，大于 0 且不超过 300s；覆盖自建连接的初始化与健康检查，也是注入存储在 start 时健康检查的预算；同时约束启动时的声明名字普查（`name_census`）与 `TaskService::backlog()` 整次普查，超过返回 `Timeout` |
| `tasks.storage.connect_timeout` | `KXED__TASKS__STORAGE__CONNECT_TIMEOUT` | `5s`，大于 0 且不超过 300s |
| `tasks.storage.lease_duration` | `KXED__TASKS__STORAGE__LEASE_DURATION` | `30s`，范围 1ms 到 24h；持久 TaskService 要求至少为 `tasks.control_timeout` 的三倍 |
| `tasks.storage.poll_interval` | `KXED__TASKS__STORAGE__POLL_INTERVAL` | 未设置时取 min(`100ms`, 租期 / 3)；显式值大于 0 且不超过租期的三分之一；约束空闲存储扫描和控制状态轮询（没有打开 Task 存储、维护状态在业务库 `database.url` 时固定每秒读一次，不受它约束），本机接纳或执行槽位释放会立即唤醒领取；执行中的任务和已确认的 linked 取消监听不按它轮询，取消与终态经完成提示发现，提示丢失时由续租或租期兜底查询发现 |
| `tasks.dead_letter_retention` | `KXED__TASKS__DEAD_LETTER_RETENTION` | `7d`，范围 `1m`..=`365d`；`#[task(dead_letter)]` 的死信保留时长 |
| `tasks.queues.default_concurrency` | `KXED__TASKS__QUEUES__DEFAULT_CONCURRENCY` | 未设置时跟随 `tasks.concurrency`；显式值范围 1..=`tasks.concurrency`。`#[task(queue = "..")]` 声明过的队列不需要配置就存在，没在 `tasks.queues.<name>` 单独配置的队列（`default` 除外）取这个并发；`default` 队列未单独配置时只受 `tasks.concurrency` 约束。越界时报 `tasks: queues.default_concurrency must be in 1..=concurrency` |
| `tasks.queues.<name>.concurrency` | `KXED__TASKS__QUEUES__<NAME>__CONCURRENCY` | 写了这个队列时必填，范围 1..=`tasks.concurrency`；同队列的 Normal Task 在本进程同时执行的上限，只用来改并发，不写时取 `tasks.queues.default_concurrency`。配置了却没有任何 `#[task(queue = "..")]` 声明的队列名（`default` 除外）启动失败，用来拦拼写错误。最多 16 个。环境变量名一律大写，例如 `KXED__TASKS__QUEUES__REPORTS__CONCURRENCY`，加载时整个键转成小写再匹配，所以含大写字母或 `.`（`.` 会被当成层级分隔）的队列名只能写在配置文件里；含 `-` 的变量名 shell 无法 `export`，只能经 Compose 或 Kubernetes 的 env 设置。只用小写字母、数字与 `_` 命名的队列在各种来源里都能配置。越界时的报错文本为 `tasks: queues concurrency must be in 1..=concurrency`，不回显取值 |
| `tasks.queues.<name>.consume` | `KXED__TASKS__QUEUES__<NAME>__CONSUME` | `true`；`false` 时本进程不从存储领取该队列，本机提交与入站远端执行仍受该队列的并发约束 |
| `tasks.routes.<task>` | `KXED__TASKS__ROUTES__<TASK>` | 空表；值是队列名，把声明名为 `<task>` 的 Normal Task 改投到这个队列，覆盖 `#[task(queue = "..")]`，本进程按改投后的队列领取、计并发与暂停。目标必须是 `default` 或某个 `#[task(queue = "..")]` 声明过的队列，`<task>` 必须是本 binary 的 Normal `#[task]` 主名（别名不行），否则 `config check` 与启动都以 `TaskServiceError::UndeclaredRoute` 失败，报错写出声明名与队列名；队列名不合法（规则同 `tasks.queues`）时在读取配置时按键 `routes` 报错，不回显取值。最多 1024 条。环境变量名加载时整个转成小写，含大写字母或 `.` 的声明名只能写在配置文件里。集群一致键，见[集群一致键](#集群一致键) |
| `fabric.allow_process_local` | `KXED__FABRIC__ALLOW_PROCESS_LOCAL` | `[]`；列表或逗号文本，合法名字为 `session`、`cache`、`rate_limit`、`task_storage`、`search`、`auth`、`object_store`，未知名字启动失败并列出合法名。列出的进程内实现在集群里照常启动，运行期加入集群也不写 warn、不置 degraded gauge；没列出的在启动时已在集群中（配置了 `fabric.seeds`）的进程里启动失败，运行期才被加入集群时写一次 warn 并把对应 gauge 置 1（`search`、`auth` 与 `object_store` 只写 warn，没有 gauge），不摘 readiness。各项判据见 [SPEC 第 3.2 节](SPEC.md#32-官方插件和请求-pipeline) |
| `fabric.cluster.id` | `KXED__FABRIC__CLUSTER__ID` | `kxed`；集群名，只有取值相同的进程互相入网 |
| `fabric.cluster.bind` | `KXED__FABRIC__CLUSTER__BIND` | 空：没有 `fabric.seeds` 时取 `127.0.0.1:0`（内核分配端口），有 seeds 时取 `127.0.0.1:7900` |
| `fabric.cluster.advertise` | `KXED__FABRIC__CLUSTER__ADVERTISE` | 从 bind 或 pod IP 推导 |
| `fabric.gossip.bind` | `KXED__FABRIC__GOSSIP__BIND` | `null`，取 cluster bind 的同一 IP、端口加 1（有 seeds 的默认组合是 `127.0.0.1:7900` 与 `127.0.0.1:7901`）；cluster 端口为 0 时推出 0；为 65535 时必须显式给出，否则报 `fabric.gossip.bind is required when fabric.cluster.bind uses port 65535` |
| `fabric.gossip.advertise` | `KXED__FABRIC__GOSSIP__ADVERTISE` | 从 bind 或 pod IP 推导 |
| `fabric.seeds` | `KXED__FABRIC__SEEDS` | 空字符串或空 list 表示无 seed |
| `fabric.pod_ip` | `KXED__FABRIC__POD_IP` | Kubernetes downward API 来源 |
| `fabric.node_id` | `KXED__FABRIC__NODE_ID` | 与 generation 同时省略或设置 |
| `fabric.generation` | `KXED__FABRIC__GENERATION` | 正整数，稳定 identity 每次重启严格递增 |
| `fabric.placement.expected_nodes` | `KXED__FABRIC__PLACEMENT__EXPECTED_NODES` | 空；集群规模，给出时必须 `>= 1`。`fabric.seeds` 非空而它与 `quorum` 都没给时启动失败，报 `fabric.placement.expected_nodes is required when fabric.seeds is configured and fabric.placement.quorum is not`。部署清单只写这一项，扩缩容只改副本数与它 |
| `fabric.placement.quorum` | `KXED__FABRIC__PLACEMENT__QUORUM` | `null`，推导：seeds 为空取 `1`；seeds 非空取 `expected_nodes / 2 + 1`（2 -> 2、3 -> 2、4 -> 3、5 -> 3）。显式值仍有效：seeds 非空时必须 `>= 2`、为空时必须为 `1`，给了 `expected_nodes` 时必须是它的严格多数派且不超过它，不超过集群成员上限 32。seeds 为空的进程被其他进程当作 seed 拉进集群而 quorum 仍为 1 时，第一次观察到远端成员写一条 warn |
| `fabric.detector.phi_threshold` | `KXED__FABRIC__DETECTOR__PHI_THRESHOLD` | `8.0`，范围大于 0 且不超过 `64.0` |
| `fabric.detector.gossip_interval` | `KXED__FABRIC__DETECTOR__GOSSIP_INTERVAL` | `500ms`，范围 `50ms`..=`5s` |
| `fabric.detector.dead_node_grace` | `KXED__FABRIC__DETECTOR__DEAD_NODE_GRACE` | `1h`，范围 `1m`..=`24h` |
| `fabric.session.retire_timeout` | `KXED__FABRIC__SESSION__RETIRE_TIMEOUT` | `3s`，范围 `100ms`..=`60s`；只约束运行期被替换 session 的 drain，不影响关停时长 |
| `fabric.psk` | `KXED__FABRIC__PSK` | 空；配置时至少 32 字节（按 UTF-8 字节计，常量 `kxed_fabric::MIN_PSK_BYTES`），过短报 `fabric.psk must be at least 32 bytes`，不回显取值。`fabric.cluster.bind`、`fabric.gossip.bind` 或解析后的 `fabric.cluster.advertise`、`fabric.gossip.advertise` 任一不是回环地址时必须配置（`0.0.0.0` 这类通配 bind 不算回环），否则预检与启动（`FabricSettings::from_env`、`from_repository` 与 `validate_for_boot`）都报 `fabric.psk is required when Fabric binds or advertises a non-loopback address`。四个端点都在回环（`127.0.0.0/8`、`::1`、v4-mapped 回环）时可以不配，与任何配置的 PSK 都不互通：`fabric.seeds` 为空且 `fabric.cluster.bind`、`fabric.gossip.bind` 都没写时用进程内随机 key，同机进程无法入网；配了 seeds 或显式 bind 时用回环默认 key 走同一条加密路径，它由公开常量派生，同机任一能访问回环的进程都能用它入网，多用户主机与多容器 Pod 必须配置，见 [安全说明](../SECURITY.md#fabricpsk-的安全属性)。PSK 用于 Fabric TCP 的 Noise 握手与 record 层加密、gossip datagram 的 AEAD 封装，节点间路径可以经过 DNAT/SNAT，见 [安全说明](../SECURITY.md) |
| `fabric.psk_accept` | `KXED__FABRIC__PSK_ACCEPT` | 空；只用于接收的第二把钥，PSK 三阶段滚动轮换用，见 [密钥轮换](FABRIC-TRANSPORT.md#密钥轮换)。要求 `fabric.psk` 已配置（否则报 `fabric.psk_accept requires fabric.psk`），至少 32 字节（报 `fabric.psk_accept must be at least 32 bytes`，为空时报 `fabric.psk_accept cannot be empty`），且与 `fabric.psk` 不同（报 `fabric.psk_accept must differ from fabric.psk`）；错误不回显密钥，boot 时复核同样的规则 |
| `residents.hosting.enabled` | `KXED__RESIDENTS__HOSTING__ENABLED` | `true` |
| `residents.capacity.instances` | `KXED__RESIDENTS__CAPACITY__INSTANCES` | `16384`，范围 1..=262144 |
| `residents.capacity.mailbox` | `KXED__RESIDENTS__CAPACITY__MAILBOX` | `64`，范围 1..=4096 |
| `residents.capacity.mailbox_bytes` | `KXED__RESIDENTS__CAPACITY__MAILBOX_BYTES` | 字节数整数；默认 `67108864`（64MiB），范围 `65536`..=`1073741824`（1GiB），全进程 mailbox 排队与处理中调用的编码字节预算 |
| `residents.capacity.id_bytes` | `KXED__RESIDENTS__CAPACITY__ID_BYTES` | 字节数整数，不接受 `8MiB` 这类字符串；默认 `8388608`（8MiB），范围 `256`..=`268435456`（256MiB），下界是 `ResidentId` 的最大长度 |
| `residents.call_timeout` | `KXED__RESIDENTS__CALL_TIMEOUT` | `5s`，范围大于 0 且不超过 `60s` |
| `residents.activate_timeout` | `KXED__RESIDENTS__ACTIVATE_TIMEOUT` | `5s`，范围大于 0 且不超过 `60s` |
| `residents.deactivate_timeout` | `KXED__RESIDENTS__DEACTIVATE_TIMEOUT` | 未设置时取 min(`2s`, `call_timeout`, 停机窗口的 80% 减 `call_timeout`)；显式值大于 0 且不超过 `30s`，不大于 `call_timeout`；`call_timeout + deactivate_timeout` 不得超过 `9s 600ms`（12s 停机窗口减两个一成预留），否则启动失败 |
| `residents.idle_timeout` | `KXED__RESIDENTS__IDLE_TIMEOUT` | `5m`，不超过 `24h`，`0s` 常驻；只对省略 `idle` 的 `#[resident]` 声明生效，声明里写了 `idle` 就以声明值为准 |
| `residents.placement.lease_renew_interval` | `KXED__RESIDENTS__PLACEMENT__LEASE_RENEW_INTERVAL` | `500ms`，范围 `50ms`..=`5s` |
| `residents.placement.lease_duration` | `KXED__RESIDENTS__PLACEMENT__LEASE_DURATION` | `3s`，不超过 `60s` 且 `>= 4 * lease_renew_interval` |
| `residents.placement.claim_grace` | `KXED__RESIDENTS__PLACEMENT__CLAIM_GRACE` | `1s`，不超过 `30s`；`lease_duration + claim_grace` 不短于不握手下界（默认 4.5s）时，sweep 撤销时限加 `call_timeout` 加 `deactivate_timeout` 必须严格短于接管跨度，否则启动失败，见 [RESIDENT.md 第 6 节](RESIDENT.md#6-接管门控) |
| `residents.placement.release_timeout` | `KXED__RESIDENTS__PLACEMENT__RELEASE_TIMEOUT` | `1s`，不超过 `60s`，且小于 `call_timeout` 与接管跨度（`docs/RESIDENT.md` 第 6 节，默认 7.5s） |
| `residents.placement.max_redirects` | `KXED__RESIDENTS__PLACEMENT__MAX_REDIRECTS` | `3`，范围 0..=8 |
| `residents.placement.claim_concurrency` | `KXED__RESIDENTS__PLACEMENT__CLAIM_CONCURRENCY` | `4`，范围 1..=64 |
| `residents.call_retry.max_attempts` | `KXED__RESIDENTS__CALL_RETRY__MAX_ATTEMPTS` | `3`，范围 1..=16；`1` 表示不重试 |
| `residents.call_retry.initial_backoff` | `KXED__RESIDENTS__CALL_RETRY__INITIAL_BACKOFF` | `50ms`，范围 `1ms`..=`5s` |
| `residents.call_retry.max_backoff` | `KXED__RESIDENTS__CALL_RETRY__MAX_BACKOFF` | `400ms`，范围 `1ms`..=`30s`，且不小于 `initial_backoff` |
| `audit.actor_id_type` | `KXED__AUDIT__ACTOR_ID_TYPE` | `bigint`，可选 `uuid`、`varchar`；全应用审计 `*_by_id` 列的统一类型，应与用户表主键一致，见 [审计字段](AUDIT.md) |
| `audit.actor_id_length` | `KXED__AUDIT__ACTOR_ID_LENGTH` | `64`，范围 1..=255，只在 `varchar` 时决定列长度与 subject 上限 |
| `cache.backend` | `KXED__CACHE__BACKEND` | `memory`，可选 `redis`；`memory` 是进程内 Moka，注册了 `RedisPlugin` 也不改变；`redis` 需要编入 `cache-redis` 或 `cluster-backends` feature 并注册提供连接池的 `RedisPlugin`，缺连接池时预检与启动失败，报 `cache.backend = "redis" requires redis.url`，没编入 Redis 后端时报出 facade feature `cache-redis`。进程内后端在集群里按 `fabric.allow_process_local` 的 `cache` 判定 |
| `cache.redis.prefix` | `KXED__CACHE__REDIS__PREFIX` | `default`，1 到 64 字节可打印 ASCII，不含空白与 `:`；Redis 后端的 key 为 `kxed:cache:<prefix>:<generation>:<key>`，集群内必须一致 |
| `cache.redis.max_value_bytes` | `KXED__CACHE__REDIS__MAX_VALUE_BYTES` | `1048576`，范围 1..=16777216；超限写入返回 `ValueTooLarge` 并让该 key 的旧值失效 |
| `cache.redis.generation_refresh_interval` | `KXED__CACHE__REDIS__GENERATION_REFRESH_INTERVAL` | `1s`，范围 `100ms`..=`60s`；`invalidate_all` 递增 generation，其他进程最迟在这个间隔后可见。Redis 后端要求 `cache.time_to_live` 与 `cache.time_to_idle` 至少设一项 |
| `session.backend` | `KXED__SESSION__BACKEND` | `memory`，可选 `redis`、`database`；`SessionPlugin::new()` 的 store：进程内、Redis 或 `SeaOrmPlugin` 连接的库，取值、facade feature 与各构造器的组合规则见 [Session 配置](../plugins/session/README.md#config) |
| `session.cookie.protection.mode` | `KXED__SESSION__COOKIE__PROTECTION__MODE` | `plaintext`，可选 `signed`、`private`；`signed` 防篡改，`private` 同时加密 cookie 值 |
| `session.cookie.protection.key` | `KXED__SESSION__COOKIE__PROTECTION__KEY` | `null`；不写时从 `app.key` 按用途 `session cookie` 派生、随 `app.previous_keys` 轮换；写了只用它；`mode` 为 `signed` 或 `private` 而它与 `app.key` 都没配时预检与启动给出同一条错误；集群内必须一致；格式与长度上限见 [Session 配置](../plugins/session/README.md#config) |
| `session.cookie.protection.previous_keys` | `KXED__SESSION__COOKIE__PROTECTION__PREVIOUS_KEYS` | `[]`；显式 `session.cookie.protection.key` 轮换前的旧 key，至多 8 把，只用于验证，旧 key 签的 cookie 在同一响应里按当前 key 重签；没有显式 key 时写它被拒绝；secret，集群内必须一致 |
| `security.rate_limit.backend` | `KXED__SECURITY__RATE_LIMIT__BACKEND` | `memory`，可选 `redis`；选择规则与报错同 `cache.backend`，facade feature 为 `security-redis`。Redis 后端全集群共用一个计数，进程内后端在集群里按 `fabric.allow_process_local` 的 `rate_limit` 判定 |
| `redis.url` | `KXED__REDIS__URL` | 空串，表示不使用 Redis：`RedisPlugin` 的 start 与 ready 直接返回，不提供 `RedisPool`，写了 `backend = "redis"` 的 Session、Cache 与限流在预检与启动时失败 |
| `auth.default_guard` | `KXED__AUTH__DEFAULT_GUARD` | `user`；`AuthPlugin::with_*` 声明的 guard 名，见 [多用户体系](AUTH.md#多用户体系) |
| `auth.default_policy` | `KXED__AUTH__DEFAULT_POLICY` | `required`；未匹配 `auth.anonymous_paths` 与 `auth.required_paths` 的路径要求身份，见 [认证配置](AUTH.md#配置) |
| `auth.guard_paths` | `KXED__AUTH__GUARD_PATHS__<i>__PREFIX`、`KXED__AUTH__GUARD_PATHS__<i>__GUARD` | `[]`；`{ prefix, guard }` 列表，最长前缀选择 primary guard；环境变量用从 0 开始的下标，整体替换文件里的列表 |
| `auth.jwt.secret` | `KXED__AUTH__JWT__SECRET` | 空；单个 HS256 密钥（标准 base64，`SecretString`，Debug 与报错脱敏）的简写，只服务一个 `auth.jwt.issuers`，`AuthPlugin::new()` 不需要其他代码即可验签。与 `auth.jwt.keys` 同时设置时启动失败，报 `jwt.secret and jwt.keys are both set; keep jwt.secret for a single HS256 key, or move it into jwt.keys for RS256 and key rotation`；RS256 等非对称算法、多个 issuer 与密钥轮换写 `auth.jwt.keys`。`auth.jwt.enabled = true` 时要求 `secret` 或 `keys`，以及 `issuers` 与 `audiences`，其余 JWT 键见 [认证配置](AUTH.md#配置) |
| `auth.guards.<guard>.stateful` | `KXED__AUTH__GUARDS__<GUARD>__STATEFUL__*` | 该 guard 的认证配置，整体覆盖 `auth.stateful` |
| `auth.stateful.*` | `KXED__AUTH__STATEFUL__*` | token、session 有效期、闲置超时、容量、操作期限、清理预算和撤销保留期见 [认证配置](AUTH.md#配置) |
| `auth.stateful.remember_lifetime` | `KXED__AUTH__STATEFUL__REMEMBER_LIFETIME` | `30d`；「记住我」登录的 cookie 认证记录有效期，范围 `session_lifetime`..=`365d`，整秒，期间不按 `session_idle_timeout` 闲置过期 |
| `auth.password.hash_memory_kib`、`auth.password.hash_iterations`、`auth.password.hash_parallelism` | `KXED__AUTH__PASSWORD__HASH_MEMORY_KIB` 等 | `19456`、`2`、`1`；`PasswordVerifier::hash` 生成哈希的 Argon2id 参数，必须不超过对应的 `auth.password.max_*`，memory 至少 8 × parallelism |
| `fly.accounts.totp_key` | `KXED__FLY__ACCOUNTS__TOTP_KEY` | 可选；`FlyAccountPlugin::seaorm` 加密 TOTP 密钥用的 32 字节密钥，64 个十六进制字符；不写时从 `app.key` 按用途 `fly totp` 派生并随 `app.previous_keys` 轮换，两者都没有或格式不对时 `config check` 预检与启动都失败，报错不回显取值；全部进程与前后各次启动取同一个值；`database` 入口与 `new` 入口不读 |
| `fly.accounts.previous_totp_keys` | `KXED__FLY__ACCOUNTS__PREVIOUS_TOTP_KEYS` | `[]`；显式 `totp_key` 轮换前的旧值（64 位十六进制），只用于解开旧密文，两步验证通过时按当前 key 重新加密写回；没有 `totp_key` 时写它被拒绝；secret。删掉旧 key（这里或 `app.previous_keys` 里的）之前，等全部进程换上新 key 后运行 `fly totp rekey`，输出 `unreadable 0` 时已存密钥不再依赖旧 key，见 [Fly 账户运维命令](FLY.md#账户运维命令) |
| `fly.accounts.totp_issuer` | `KXED__FLY__ACCOUNTS__TOTP_ISSUER` | `kxed`；验证器 App 里显示的服务名，不能为空、不含控制字符 |
| `fly.accounts.challenge_lifetime` | `KXED__FLY__ACCOUNTS__CHALLENGE_LIFETIME` | `5m`；两步验证挑战有效期，范围 `30s`..=`15m` |
| `fly.accounts.max_form_bytes` | `KXED__FLY__ACCOUNTS__MAX_FORM_BYTES` | `16384`；原生账户 POST body 上限，范围 1024..=65536 bytes |
| `fly.accounts.max_credential_bytes` | `KXED__FLY__ACCOUNTS__MAX_CREDENTIAL_BYTES` | `1024`；单项凭据上限，范围 64..=4096 bytes，且不得超过 `max_form_bytes / 10` |
| `livecell.content_security_policy` | `KXED__LIVECELL__CONTENT_SECURITY_POLICY` | `REQUIRED_CSP`（`default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'`）；Livecell 与 Fly 账户路由的响应在没有 CSP 时带上它，`security.headers.content_security_policy` 不覆盖它。必须是非空合法 header 值；封死 Livecell runtime 时启动失败；过宽时启动失败：script 的生效值（`script-src-elem` 或 `script-src-attr`，回落 `script-src`，再回落 `default-src`）含 `'unsafe-eval'`、`'unsafe-inline'`、`*`、`data:`、`blob:`、`http:`、`https:` 或 host 为 `*` 的来源（如 `https://*`、`*:443`），或缺 `base-uri`、`frame-ancestors`；`img-src` 的 `data:` 不算过宽；`https://*.example.com` 这类子域通配不算过宽；自定义策略缺 `form-action` 不判过宽 |
| `livecell.assets.local_dir` | `KXED__LIVECELL__ASSETS__LOCAL_DIR` | 空串表示不覆盖；目录必须存在、可读且内容为 UTF-8，且全集群一致。目录不存在或不是目录时预检以 78 退出 |
| `livecell.assets.publish_dir` | `KXED__LIVECELL__ASSETS__PUBLISH_DIR` | 空串表示不导出；启动时把当前生效资产写成 `<hash>/<public path>`。目录不存在或不是目录时预检以 78 退出 |
| `livecell.assets.base_url` | `KXED__LIVECELL__ASSETS__BASE_URL` | 空串表示用内置 `/_livecell/assets/`；只接受站内绝对路径或 http/https 绝对 URL |
| `livecell.session_cookie.secure` | `KXED__LIVECELL__SESSION_COOKIE__SECURE` | `true`；`kxed_livecell_session` cookie 带 `Secure`，只在明文 HTTP 开发环境设为 `false`，与 `session.cookie.secure` 同样处理 |
| `livecell.recovery.enabled` | `KXED__LIVECELL__RECOVERY__ENABLED` | `auto`，可选 `true` / `false`，与 `livecell.forward.enabled` 同一取值域；`auto` 跟随运行期 membership：转发器激活时一起打开，转发不激活时单独等待本进程第一次进入集群 |
| `livecell.recovery.max_store_bytes` | `KXED__LIVECELL__RECOVERY__MAX_STORE_BYTES` | `262144`（256KiB），范围 `4096`..=`4194304`（4KiB 到 4MiB） |
| `livecell.forward.enabled` | `KXED__LIVECELL__FORWARD__ENABLED` | `auto`，可选 `true` / `false`。不为 `false` 且进程接公开连接时，`start` 期就建好转发器：启动配置声明集群时立即激活，否则在运行期第一次观察到集群时激活。激活前铸造的 page 不带 pinned tag，其他节点找不到时经 recovery 重挂。进程不接公开连接（`server.public.enabled = false` 的后台进程）时 `auto` 不建转发器；显式 `true` 而进程不接公开连接时 build 失败，预检同样报错；命令进程（`./app <command>`）例外：它总是不接公开连接，这个键在命令进程里按 `false` 处理，不必为命令另备配置；`auto` 下的跨节点上限在 build 期按可能开启校验。N=1 且为 `auto` 的进程同样输出全部 forward 指标，见 [LIVECELL.md 第 8.2 节](LIVECELL.md#82-跨节点透明代理与集群扇出) |
| `livecell.forward.timeout` | `KXED__LIVECELL__FORWARD__TIMEOUT` | `5s`，范围 `100ms`..=`30s` 且小于前端 8s 超时 |
| `livecell.forward.gone_grace` | `KXED__LIVECELL__FORWARD__GONE_GRACE` | `3s`，范围 `500ms`..=`60s` |
| `livecell.forward.stream_window` | `KXED__LIVECELL__FORWARD__STREAM_WINDOW` | `8`，范围 1..=32 |
| `livecell.forward.stream_budget_bytes` | `KXED__LIVECELL__FORWARD__STREAM_BUDGET_BYTES` | `67108864`（64MiB），范围 `1048576`..=`536870912`（1MiB 到 512MiB）；请求回复与 relay 扇出的暂存各用一份，暂存内存上限是该值的 2 倍 |
| `livecell.forward.max_in_flight` | `KXED__LIVECELL__FORWARD__MAX_IN_FLIGHT` | `256`，范围 1..=1024 |
| `livecell.forward.source_requests_per_second` | `KXED__LIVECELL__FORWARD__SOURCE_REQUESTS_PER_SECOND` | `32`，范围 1..=4096 |
| `livecell.forward.max_channels` | `KXED__LIVECELL__FORWARD__MAX_CHANNELS` | `4096`，范围 1..=65536 |
| `livecell.forward.max_attachments` | `KXED__LIVECELL__FORWARD__MAX_ATTACHMENTS` | `4096`，范围 1..=65536 |
| `livecell.forward.connection_idle_timeout` | `KXED__LIVECELL__FORWARD__CONNECTION_IDLE_TIMEOUT` | `30s`，范围 `5s`..=`300s`；连接的闲置期限：距最近一次 keepalive 或入站帧超过它的连接不再让 page 保活，跨节点转发的 attachment 也按它摘除 |
| `livecell.forward.max_pending_uploads` | `KXED__LIVECELL__FORWARD__MAX_PENDING_UPLOADS` | `256`，范围 1..=4096 |
| `livecell.uploads.prefix` | `KXED__LIVECELL__UPLOADS__PREFIX` | `uploads`，不含 `.` 或 `..` 段，集群内必须一致；对象 key 为 `<prefix>/<page>/<uuid>-<清洗后的文件名>`，返回给浏览器的 token 是 `<对象 key>/<64 位 hex MAC>`；只在 `LivecellPlugin::with_object_store_uploads()` 读取，需要 facade feature `livecell-object-store` 并注册 `ObjectStorePlugin`；没编入 feature 却写了 `livecell.uploads.*` 时启动失败 |
| `livecell.uploads.timeout` | `KXED__LIVECELL__UPLOADS__TIMEOUT` | `10s`，范围 `1s`..=`300s`；超时与存储 5xx 让 host 回 503 加 `Retry-After` |
| `livecell.uploads.direct_max_bytes` | `KXED__LIVECELL__UPLOADS__DIRECT_MAX_BYTES` | `104857600`（100MiB），范围 1..=`5368709120`（S3 单次 PUT 上限 5GiB）；`FileUpload::direct()` 单个文件的字节上限，签发授权时按申报大小检查，超出回 413，回报时按复制出的最终对象再核对一次；签发与回报可能落在不同进程，集群内必须一致；同前缀只在 `with_object_store_uploads()` 读取，自建的 `ObjectStoreUploads` 用缺省值，见 [直传对象存储](LIVECELL.md#直传对象存储) |
| `livecell.uploads.token_key` | `KXED__LIVECELL__UPLOADS__TOKEN_KEY` | 可选；签发与校验上传 token 的 MAC 密钥，与 `app.key` 同一写法（标准 base64，可带 `base64:` 前缀，空白忽略），解码后至少 32 字节；不写时从 `app.key` 按用途 `livecell upload token` 派生，随 `app.previous_keys` 轮换，旧 key 签发的 token 在它留在 `app.previous_keys` 期间仍然有效；两者都没有或过短时预检（注册了开启 `with_object_store_uploads()` 的实例时）与启动都失败，错误不回显取值；集群内必须一致且跨重启不变；secret |
| `livecell.uploads.previous_token_keys` | `KXED__LIVECELL__UPLOADS__PREVIOUS_TOKEN_KEYS` | `[]`；显式 `token_key` 轮换前的旧值，写法同 `token_key`，只用于校验旧 token，签发只用当前值；从这里删掉的 key 签发的 token 一律按 404 处理；没有 `token_key` 时写它被拒绝；集群内必须一致；secret |
| `object_store.s3.bucket` | `KXED__OBJECT_STORE__S3__BUCKET` | 必填；注册 `ObjectStorePlugin::new()` 后缺失则预检与启动都失败，需要 facade feature `object-store`（`livecell-object-store` 隐含它）；集群内必须一致 |
| `object_store.s3.region` | `KXED__OBJECT_STORE__S3__REGION` | `us-east-1`；集群内必须一致 |
| `object_store.s3.endpoint` | `KXED__OBJECT_STORE__S3__ENDPOINT` | 空串表示 AWS；S3 兼容存储写完整 URL；集群内必须一致；以 `http://` 开头而 `allow_http` 为 `false` 时 section 校验失败，报错提示设 `allow_http = true` 或改用 `https://` |
| `object_store.s3.access_key_id`、`secret_access_key` | `KXED__OBJECT_STORE__S3__ACCESS_KEY_ID`、`..__SECRET_ACCESS_KEY` | `SecretString`，Debug 与报错脱敏 |
| `object_store.s3.allow_http`、`virtual_hosted_style` | `KXED__OBJECT_STORE__S3__ALLOW_HTTP`、`..__VIRTUAL_HOSTED_STYLE` | 都是 `false` |
| `object_store.s3.timeout` | `KXED__OBJECT_STORE__S3__TIMEOUT` | `10s`，范围 `1s`..=`300s`；单次存储请求上限，含客户端重试 |
| `object_store.local.root` | `KXED__OBJECT_STORE__LOCAL__ROOT` | 空；写了这一段，`ObjectStorePlugin::new()` 改用这个本机目录、不读 `object_store.s3`，目录不存在时 start 创建；为空或与 `object_store.s3` 同时配置时预检与启动都失败；进程内数据面 `object_store`，集群里要列进 `fabric.allow_process_local` |
| `object_store.disks.<name>.s3.*`、`object_store.disks.<name>.local.root` | `KXED__OBJECT_STORE__DISKS__<NAME>__S3__BUCKET`、`..__LOCAL__ROOT` | 无；具名存储，`<name>` 只用 `a-z`、`0-9` 与 `_`，handler 用 `ctx.object_store_of("<name>")?` 取，键、缺省与校验同 `object_store.s3.*` 与 `object_store.local.root`，两段只写一段；`ObjectStorePlugin::memory()` 不读这两段，每个 disk 各用一份进程内存储；写了 `local.root` 的 disk 是进程内数据面 `object_store`；`s3.bucket`、`s3.region`、`s3.endpoint` 逐个 disk 列进集群一致键，`s3.access_key_id` 与 `s3.secret_access_key` 是 secret |
| `object_store.disks.<name>.mirror_to` | `KXED__OBJECT_STORE__DISKS__<NAME>__MIRROR_TO` | 空；写了另一个 disk 名时，写入先落本 disk，成功后同步写到那个 disk，读只走本 disk；目标必须存在、可写、不是自己、不再写 `mirror_to`，本 disk 不能是 `read_only`；各进程必须取同一值（见集群一致键），见 [镜像](../plugins/object-store/README.md#镜像) |
| `object_store.disks.<name>.mirror_policy` | `KXED__OBJECT_STORE__DISKS__<NAME>__MIRROR_POLICY` | `fail`；镜像暂不可用或分片合并结局未知时先在调用内重试 3 次，仍失败时 `fail` 返回 500 `object_store_mirror_failed`，`warn` 只写 warn 并返回成功，两者都使 `kxed_object_store_mirror_failure_total{disk}` 加 1，主存储都不回滚；只在写了 `mirror_to` 时可写；各进程必须取同一值（见集群一致键） |
| `object_store.disks.<name>.prefix` | `KXED__OBJECT_STORE__DISKS__<NAME>__PREFIX` | 空；这个 disk 的 key 都放在前缀之下，多个 disk 可以共用一个 bucket 或目录，签名 URL 同样带前缀；前缀不是隔离边界，前缀短的 disk 能改写互为前缀的另一个 disk；含空段、`.` 或 `..` 时预检与启动都失败；各进程必须取同一值（见集群一致键） |
| `object_store.disks.<name>.read_only` | `KXED__OBJECT_STORE__DISKS__<NAME>__READ_ONLY` | `false`；为 `true` 时写入、删除、复制、改名、分片上传与签写入 URL 都返回 `ObjectStoreError::ReadOnly`（500 `object_store_write_forbidden`），读与 `GET`、`HEAD` 签名照常；各进程必须取同一值（见集群一致键） |
| `object_store.default` | `KXED__OBJECT_STORE__DEFAULT` | 空；写了某个 disk 名时 `ctx.object_store()` 取这个 disk，不再读 `object_store.s3` 与 `object_store.local`（同时配置时预检与启动都失败）；名字不在 `object_store.disks` 里或与 `with_stores` 同用时同样失败；集群内必须一致 |
| `object_store.read_buffer_bytes` | `KXED__OBJECT_STORE__READ_BUFFER_BYTES` | `268435456`（256MiB），范围 `1048576`（1MiB）..=`4294967296`（4GiB），越界时预检与启动都失败；`ObjectStorePlugin` 发布的缺省存储与全部具名 disk 句柄共用的读进内存、还没被取走的段合计上限，`new()`、`with_stores(..)` 与 `memory()` 都用它，代码里同一范围的 `ObjectStorePlugin::with_read_buffer_bytes` 覆盖它；额度不够一个完整段时 `download` 与 `inline` 在发响应头之前返回 503 `object_store_busy`；N>1 时按进程计 |
| `object_store.write_buffer_bytes` | `KXED__OBJECT_STORE__WRITE_BUFFER_BYTES` | `268435456`（256MiB），范围与越界规则同 `read_buffer_bytes`；发布的全部句柄共用的分片上传缓冲与在途字节合计上限，三个构造器都用它，代码里的 `ObjectStorePlugin::with_write_buffer_bytes` 覆盖它；`ObjectWriter::write` 在 `timeout` 内等不到额度时返回 503 `object_store_busy`；N>1 时按进程计 |
| `http_client.timeout` | `KXED__HTTP_CLIENT__TIMEOUT` | `10s`，范围 `10ms`..=`300s`；一次尝试从建连到读完回包的上限，`.timeout(..)` 按调用覆盖；再与 `AppCtx::deadline()`（HTTP 请求的 `server.http.handler_timeout`、Task 的期限）的剩余时间取较短者；需要 facade feature `http-client` |
| `http_client.connect_timeout` | `KXED__HTTP_CLIENT__CONNECT_TIMEOUT` | `3s`，范围 `10ms` 到 `timeout`；建连（含 DNS 与 TLS 握手）的上限 |
| `http_client.user_agent` | `KXED__HTTP_CLIENT__USER_AGENT` | 缺省为 `kxed/` 后接 crate 版本；必须是非空的合法 header 文本，否则预检与启动都失败 |
| `http_client.max_in_flight` | `KXED__HTTP_CLIENT__MAX_IN_FLIGHT` | `128`，范围 `1`..=`65536`；本进程同时在途的出站请求上限，含读回包的时间；N>1 时按进程计 |
| `http_client.max_in_flight_response_bytes` | `KXED__HTTP_CLIENT__MAX_IN_FLIGHT_RESPONSE_BYTES` | `268435456`（256MiB），范围 `16777216`（16MiB，即单个回包上限）..=`68719476736`（64GiB）；本进程正在读入的回包字节合计上限，读完归还，等不到预算的回包在本次尝试的期限内等，等不到是 504 `http_client_timeout`；N>1 时按进程计 |
| `http_client.only_public_targets` | `KXED__HTTP_CLIENT__ONLY_PUBLIC_TARGETS` | `false`；`true` 时 `ctx.http()` 的全部请求只发往公网地址，目标解析到不可全局路由的地址（回环、私网、链路本地、ULA、CGNAT 等，IPv4 映射按内嵌的 IPv4 判定，段表见 http-client README「重定向与 SSRF」）时，没有显式调用 `only_public_targets()` 的请求返回 500 `http_client_private_upstream_denied`（配置的上游与服务间调用同样被拒），显式调用的仍是 422 `http_client_private_target_denied`；不是 bool 时预检与启动都失败 |
| `notify.batch_size` | `KXED__NOTIFY__BATCH_SIZE` | `100`，范围 `1..=1000`；一轮至多领取的待推送行数；需要 facade feature `notify` |
| `notify.delivery_concurrency` | `KXED__NOTIFY__DELIVERY_CONCURRENCY` | `8`，范围 `1..=64`；一轮里同时投递的收件人数，同一收件人仍按发送顺序逐条投递；需要 facade feature `notify` |
| `notify.lease_duration` | `KXED__NOTIFY__LEASE_DURATION` | `30s`，范围 `1s`..=`1h`；进程崩溃或冻结超过它后行由其他进程接手 |
| `notify.poll_interval` | `KXED__NOTIFY__POLL_INTERVAL` | `500ms`，范围 `10ms`..=`60s` 且短于 `notify.lease_duration` |
| `notify.max_backoff` | `KXED__NOTIFY__MAX_BACKOFF` | `1m`，范围 `notify.poll_interval`..=`1h` |
| `notify.max_attempts` | `KXED__NOTIFY__MAX_ATTEMPTS` | `10`，范围 `1..=1000`，超过后进死信 |
| `notify.dead_letter_retention` | `KXED__NOTIFY__DEAD_LETTER_RETENTION` | `7d`，范围 `1m..=365d`，死信从移入时刻起保留的时长，到期后由服务进程的 relay 分批删除 |
| `features.refresh_interval` | `KXED__FEATURES__REFRESH_INTERVAL` | `5s`，范围 `10ms`..=`10m`；服务进程重读功能开关覆盖表 `kxed_features` 的间隔；需要 facade feature `features` |
| `settings.refresh_interval` | `KXED__SETTINGS__REFRESH_INTERVAL` | `5s`，范围 `10ms`..=`10m`；服务进程重读运行期设置表 `kxed_settings` 的间隔；需要 facade feature `settings` |

表中 `cache`、`session`、`security`、`redis`、`auth`、`http_client`、`notify`、`features`、`settings` 与 `object_store` 的行是索引，完整取值与校验以 [官方插件](#官方插件) 一节所说的 plugin README 键表为准，`auth.stateful.*` 以 [认证配置](AUTH.md#配置) 为准。`object_store.*` 由 [ObjectStore plugin](../plugins/object-store/README.md) 拥有，Livecell 上传与应用 handler 共用同一个连接。`http_client.*` 由 [http-client plugin](../plugins/http-client/README.md) 拥有，`notify.*` 由 [Notify plugin](../plugins/notify/README.md) 拥有。

## 可选 feature 的配置

下列配置段在任何构建下都被认领，不会进入未认领 namespace 清单；对应 facade feature 没有编入却在配置里打开时启动失败。环境变量照常是 `KXED__` 加大写路径，例如 `KXED__SERVER__TLS__CERT_PATH`。错误只写键名与下标，不回显取值。

TLS（facade feature `tls` 或 `tls-ring`）：

| Config key | 默认值或合同 |
|---|---|
| `server.tls.enabled` | `false` |
| `server.tls.cert_path`、`server.tls.key_path` | `enabled = true` 时必填；PEM 格式，证书链第一张是叶子证书 |
| `server.tls.reload_interval` | `30s`，范围 `1s`..=`1h`；按文件内容轮询热加载 |
| `server.tls.handshake_timeout` | `10s`，范围 `100ms`..=`60s`；业务 TCP 取它与 `server.tcp.first_frame_timeout` 的较小值 |
| `server.tls.min_version` | `"1.2"`，可选 `"1.3"` |
| `server.tls.listeners.http`、`.websocket`、`.tcp` | `true`、`true`、`false`；management 端口始终明文，`server.public.enabled = false` 的进程不加载证书 |

证书热加载在 Tokio 阻塞线程池上读文件，停机时的处理见 [进程缺省行为](#进程缺省行为)。

HTTP/2（facade feature `http2`）：

| Config key | 默认值或合同 |
|---|---|
| `server.http.h2.enabled` | `false` |
| `server.http.h2.h2c` | `false`；明文 prior knowledge，要求 `enabled = true`，否则启动失败 |
| `server.http.h2.max_concurrent_streams` | `128`，范围 1..=1024 |
| `server.http.h2.max_header_list_size` | `16384`，范围 1024..=16777216 |
| `server.http.h2.initial_stream_window_size` | `1048576`，范围 65535..=16777216 |
| `server.http.h2.max_send_buffer_bytes` | `1048576`，范围 16384..=16777216；每条 stream 的发送缓冲字节上限 |
| `server.http.h2.keep_alive_interval`、`keep_alive_timeout` | `20s`，范围 `1s`..=`1h` |
| `server.http.h2.idle_timeout` | `60s`，范围 `1s`..=`24h`；在途 stream 归零持续这么久后发 GOAWAY |

响应压缩（facade feature `compression`）：

| Config key | 默认值或合同 |
|---|---|
| `server.http.compression.enabled` | `false` |
| `server.http.compression.min_bytes` | `1024`，范围 32..=16777216 |
| `server.http.compression.encodings` | `["gzip", "br", "zstd"]`；非空、不重复、只能取这三个 |
| `server.http.compression.level` | `default`，可选 `fastest`、`best` |
| `server.http.compression.content_types` | `text/`、`application/json`、`application/javascript`、`application/xml`、`image/svg+xml`、`application/wasm`；前缀匹配，不区分大小写 |

静态文件（facade feature `static-files`），namespace `static_files`，对象列表用下标写法，例如 `KXED__STATIC_FILES__MOUNTS__0__ROUTE`：

| Config key | 默认值或合同 |
|---|---|
| `static_files.mounts[].route` | 必填；字面路径前缀，以 `/` 开头，字符限 `[A-Za-z0-9/-_.~]`；不收 `/`、尾部斜杠、`//`、`.`、`..`、`{param}` 与通配；不能是 `/healthz`、`/readyz`、`/metrics` 或它们的子路径；不可重复 |
| `static_files.mounts[].dir` | 必填；canonicalize 后必须是目录，预检与启动用同一判定。N>1 时各进程的目录内容要一致 |
| `static_files.mounts[].cache_control` | `public, max-age=3600`；空字符串表示不写，非法 header 值报错 |
| `static_files.mounts[].index_html` | `false` |
| `static_files.mounts[].precompressed` | 空，可取 `gzip`、`br`、`zstd` |

静态文件在 Tokio 阻塞线程池上读取，停机时的处理见 [进程缺省行为](#进程缺省行为)。

OpenTelemetry（facade feature `otel`），namespace `telemetry`：

| Config key | 默认值或合同 |
|---|---|
| `telemetry.service_name` | `otlp.enabled = true` 时必填 |
| `telemetry.otlp.enabled` | `false` |
| `telemetry.otlp.endpoint` | `http://127.0.0.1:4318`；collector 基地址，导出时拼上 `/v1/traces`、`/v1/metrics` 与 `/v1/logs`，只收 http/https，不带 query，错误不回显 URL |
| `telemetry.otlp.protocol` | `http/protobuf`，可选 `http/json` |
| `telemetry.otlp.timeout` | `10s`，范围 `100ms`..=`60s` |
| `telemetry.otlp.headers` | 空 map；值按 `SecretString` 处理，错误不回显 |
| `telemetry.traces.enabled` | `true` |
| `telemetry.traces.sample_ratio` | `1.0`，范围 0..=1，按 `ParentBased(TraceIdRatioBased)` 采样 |
| `telemetry.metrics.enabled` | `true`；经 OTLP `/v1/metrics` 导出两项 HTTP semconv 指标与 management 端口 `/metrics` 上的全部指标（`kxed_*` 与应用 `metrics::` 埋点，名字与标签不变），`/metrics` 照旧应答 |
| `telemetry.metrics.interval` | `60s`，范围 `5s`..=`1h`；两类指标都按它推送；`LogGuard` 析构时 App 还没停机则再推送一次，这次推送最多让退出多等一个 `telemetry.otlp.timeout` |
| `telemetry.logs.enabled` | `false`；经 OTLP `/v1/logs` 导出日志，exporter、hyper、h2、reqwest 与 tower 自身的日志不导出。`traces`、`metrics`、`logs` 至少开一项，只开 logs 也合法 |
| `telemetry.logs.level` | `info`，取 `trace`、`debug`、`info`、`warn`、`error`；非法值即使导出关闭也启动失败 |

`run` 与 `supervise` 为服务进程默认安装的日志在 `otel` 构建下用 App 的 loader（`App::config` 给的，没给时是 `ConfigLoader::new()`）读取 `telemetry`，与 App 读同一份配置。不经 App 的 `kxed::logging::init()` 按 `ConfigLoader::new()` 读取。

服务端模板（facade feature `templates`），namespace `templates`：

| Config key | 默认值或合同 |
|---|---|
| `templates.dir` | `templates`；相对路径按进程工作目录解析，start 时规范化；空串让配置检查失败，目录不存在或不是目录时 start 失败；集群内必须一致，框架不同步模板文件 |
| `templates.autoreload` | `false`；`true` 要求 crate feature `autoreload`（facade `templates-autoreload`），否则 start 失败；只用于开发：后台线程每 250ms 对目录内每个文件取一次元数据，刚改过的文件读内容，渲染串行，start 时写一条 warn |

OpenAPI 文档（facade feature `openapi`），namespace `openapi`，由 `OpenApiPlugin` 读取。写法见 [`plugins/openapi/README.md`](../plugins/openapi/README.md)：

| Config key | 默认值或合同 |
|---|---|
| `openapi.path` | `/openapi.json`；以 `/` 开头、不以 `/` 结尾，只含字母、数字与 `/._~-`，不能是保留路径；错误在预检与 start 报同一条 |
| `openapi.docs_path` | 不设时不挂 API 参考页；设了另占 `<docs_path>/init.js` 与 `<docs_path>/scalar.js`，写法要求同 `path` 且不能等于它 |
| `openapi.title` | `API`；文档 `info.title`，不能为空 |
| `openapi.version` | `1.0.0`；文档 `info.version`，是接口版本，不能为空 |

请求调试记录（facade feature `inspect`），namespace `inspect`，由 `InspectPlugin` 读取。写法见 [`plugins/inspect/README.md`](../plugins/inspect/README.md)：

| Config key | 默认值或合同 |
|---|---|
| `inspect.enabled` | 不设时 debug 构建记录、release 构建不记录，release 构建要记录必须写 `true`；关闭时不提供缓冲、不挂运维端口的 `/inspect/requests` |
| `inspect.max_entries` | `1000`，范围 1..=10000；进程内环形缓冲保留的业务请求条数，满了淘汰最旧的一条；越界在预检与 start 报同一条错误，不回显取值 |

请求语言的协商设置（facade feature `i18n`，`livecell` 隐含它），namespace `i18n`，owner 是 `I18nPlugin` 与 `LivecellPlugin`，`dir` 只归 `I18nPlugin`。这一段只在编入 `i18n` 时登记，三个键都是集群一致键；只注册其中一个 plugin 即算有读者，两个都没注册时写了这一段，`config.strict` 下预检与 start 都以 `ConfigError::UnregisteredOwners` 失败（`i18n (I18nPlugin or LivecellPlugin)`）。只注册 `LivecellPlugin` 时写了 `i18n.dir`，这个键没有读者，预检与 start 都以配置错误失败，与 `config.strict` 无关：注册 `I18nPlugin`，或删掉 `i18n.dir`、页面文案经 `LivecellPlugin::with_messages` 交入。写法见 [`plugins/i18n/README.md`](../plugins/i18n/README.md)：

| Config key | 默认值或合同 |
|---|---|
| `i18n.dir` | `locales`；目录树根，下面是 `<locale>/*.ftl`，相对路径按进程工作目录解析；只在注册了 `I18nPlugin` 时生效，它注册时目录不存在、下面没有任何 `<locale>/*.ftl`、子目录名不是 BCP 47 标签或 FTL 有语法错误、重复定义时预检与 start 都失败 |
| `i18n.default_locale` | `en`；协商失败时的语言，也是缺 key 时的第一个回退语言（之后查 `en`，最后原样返回 key） |
| `i18n.supported` | `["en"]`，可写列表或逗号分隔文本；必须包含 `default_locale`，为空或不含默认语言时 section 校验失败；注册了 `I18nPlugin` 时其中的语言缺 `dir` 下的目录、注册了 `LivecellPlugin` 时缺 runtime 目录，预检与 start 都失败。`i18n.default_locale` 与它是应用里唯一的一份语言清单，`I18nPlugin`、`LivecellPlugin` 与 handler 参数 `RequestLanguage` 都按它协商 |

## 资产与代理

`livecell.assets` 的三个键在 plugin build 期解析一次，优先级是 local path > binary。资产 hash 按覆盖之后实际生效的内容重算，因此换了本地文件页面里的 URL 就变，`immutable` 缓存头仍然安全。读盘只发生一次，改了本地文件要重启进程；本地覆盖目录内容必须全集群一致，否则各节点算出的 hash 不同。只有已注册资产的 logical path 参与磁盘拼接，浏览器请求路径从头到尾不参与。

`livecell.forward.max_in_flight` 与 `source_requests_per_second` 组成的准入闸覆盖范围、限流 key 的取值顺序与令牌桶结构见 [LIVECELL.md](LIVECELL.md#82-跨节点透明代理与集群扇出)。

## 校验与错误

显式内存执行的 Cron 单轮 scan 和 transfer，以及持久 Cron 每条计划每轮推进的 occurrence 数（`TaskSettings::cron_catch_up_limit`），上限 32 是代码常量，内部按 `1..=32` 校验，不提供配置项。

`tasks.*` 的范围与字段间关系（包括持久存储要求的 `control_timeout` 不超过 `storage.lease_duration` 的三分之一）在配置加载时一次校验，错误指名公开配置键，例如 `map.per_root_in_flight must not exceed concurrency`。`App::task_concurrency` 覆盖 `tasks.concurrency` 后，`App::start()` 在注册任何 plugin 前按同一规则重新校验。

配置只读取 `KXED__*` 前缀的变量。进程环境和 `.env` 里的无前缀变量（如 `ROLE`、`POD_IP`、`NODE_ID`、`HTTP_BIND`）不参与配置，也不阻止启动。节点职责枚举 `KXED__FABRIC__ROLE` 是被拒绝的 legacy 入口，进程环境与 `.env` 中出现都会报错并给出替代配置。当前读取的 `KXED__*` 非 UTF-8 值与非法 environment/path 立即阻止 Repository 构造；框架、应用和已注册 Plugin 实际读取的 typed section 中，unknown field、validation error 和 required empty secret 阻止启动，不静默回退。没有 schema owner 认领的 namespace 按 `config.strict` 处理，见[来源与优先级](#来源与优先级)。

typed section 的字段错误默认脱敏：serde 原文可能回显输入值，诊断只保留字段 key、来源和 schema 给出的 `expected` 部分。自定义 `Deserialize` 用 `config_schema_error(reason)` 构造的拒绝原因不含输入值，会原样进入诊断，例如保留 guard 名 `system` 报 `guard name "system" is reserved for framework actors`；用 `serde::de::Error::custom` 构造的消息仍被脱敏为 `invalid value`。

这条 unknown-field fail-closed 不自动穿透 `#[serde(tag = "...")]` 内部标签枚举：serde 先把整个 map 缓冲成 `Content` 再按 variant 反序列化，未包装的 `ContentDeserializer` 不触发 `serde_ignored` 的回调，variant 内部拼错的字段会被静默忽略而不是拒绝。`ConfigSection` 的实现者要求这类 typed field 时必须自行处理：或对该枚举加 `#[serde(deny_unknown_fields)]`（要求它不与 defaults 深合并出的多余字段冲突），或用一个显式的 raw-fields struct 手写 `Deserialize` 并校验 `kind` 与随附字段的一致性。`plugins/session` 的 `SessionExpiry`/`CookieProtection` 采用这种写法，是本仓库覆盖这条边界的参照实现。

零配置 listener 只绑定 loopback。N>1 使用 wildcard listen 时必须显式配置可达 advertise，或提供 `fabric.pod_ip` 保留端口并生成地址；advertise 不得是 unspecified 或 multicast。缺 advertise 时启动报错按端点点名，例如 `fabric.cluster.bind is a wildcard address; set fabric.cluster.advertise (KXED__FABRIC__CLUSTER__ADVERTISE) or fabric.pod_ip (KXED__FABRIC__POD_IP) to the unicast address peers dial`，gossip 端点同样写出 `fabric.gossip.advertise` 与 `KXED__FABRIC__GOSSIP__ADVERTISE`。advertise 是对端回连用的地址，节点间可以经过端口映射或 NAT 网关，只要对端能按它连到本机。

seed 启动期只校验 hostname/IP、括号 IPv6 与非零端口，boot 也不查询 DNS：只有 IP seed 交给 chitchat，hostname seed 由 Fabric 自己的 seed 循环在运行时解析，本机还没有任何对端时按 gossip 间隔重解析，集群形成后每 60 秒重解析一次，只向不在成员视图里的地址发 Syn。各 seed 并发解析，每次限时 5 秒；失败、超时或解析为空计入 `kxed_fabric_seed_resolve_failure_total`，seed 转为失败时写一条 warn，恢复时写一条 info。

`fabric.node_id` 与 `fabric.generation` 必须同时省略或设置，单边设置、空值和 generation 0 均失败。成员 gossip 固定使用 chitchat `ProtocolVersion::V0`，同一执行面不得混用不兼容协议。

## 官方插件

插件特有的连接、认证、授权和安全配置由对应 [plugin README](../plugins/README.md) 维护。下面几项改变了默认行为或部署前提，完整取值与校验见各自 README：

| Config key | 默认值 | 行为 | 说明 |
|---|---|---|---|
| `security.cors.allow_origins` | `[]` | 跨源放行的来源，最多 128 个序列化 HTTP origin；`*` 只放宽 CORS 响应头，不能与 `allow_credentials` 或显式来源同时出现 | [Security](../plugins/security/README.md) |
| `security.cors.allow_credentials` | `false` | 预检与响应带 `Access-Control-Allow-Credentials: true` | [Security](../plugins/security/README.md) |
| `security.cors.allow_headers` | `["accept", "authorization", "content-type", "x-csrf-token"]` | 预检响应的 `Access-Control-Allow-Headers`，最多 64 个合法 header 名，不接受 `*`；写出时整体替换默认列表 | [Security](../plugins/security/README.md) |
| `security.cors.enforce_websocket_origin` | `true` | WebSocket upgrade 的 `Origin` 必须同源（`host[:port]` 等于 `Host`）或按字节等于 `allow_origins` 中的条目，缺 `Origin` 返回 403 | [Security](../plugins/security/README.md) |
| `security.csrf.enabled` | `true` | GET、HEAD、OPTIONS、TRACE 以外的跨站浏览器请求返回 403，按 `Sec-Fetch-Site` 与 `Origin` 判定，两者都缺而请求带 `Cookie` 头时同样 403，不需要 token；部署入口必须保留原始 `Host`。四条规则见 [SECURITY.md](../SECURITY.md) | [Security](../plugins/security/README.md) |
| `security.rate_limit.routes` | `[]` | 最多 32 档 `{ path_prefix, <速率>, burst }`，速率在 `requests_per_second`、`requests_per_minute`、`requests_per_hour` 中恰好写一个，取最长前缀的一档，叠加在全局限流之上；进程内后端按进程计数，Redis 后端全集群共用；按解码后的路径（`kxed_core::canonical_path`）匹配，`path_prefix` 不得含 `%XX` 百分号转义 | [Security](../plugins/security/README.md) |
| 限流 key 的来源 | 来源 IP | 应用可用 `SecurityPlugin::with_rate_limit_key` 把来源换成自己从请求 header 取出的 key，返回 `None` 时仍按来源 IP；闭包写在代码里，没有配置键 | [Security](../plugins/security/README.md#来源-key-与限流) |
| `security.rate_limit.backend_timeout` | `"100ms"` | `1ms..=5s`，Redis 限流后端每次判定等待 Redis 的上限，超时返回 503 | [Security](../plugins/security/README.md#集群共享限流) |
| `security.trusted_proxy.policy` | `unset` | 取 `unset`、`peer`、`forwarded_headers`。`unset` 与 `peer` 按连接对端 IP 分限流 key，带转发头的请求计入 `kxed_security_forwarded_header_ignore_total`；`forwarded_headers` 按 `security.trusted_proxy.cidrs` 从 `X-Forwarded-For` 右侧跳过可信代理取客户端地址，其次 `Forwarded` 的 `for=`，最后 `X-Real-IP`，取不到时返回 503，handler 的 `ClientIp`、Fly 登录来源、Livecell 准入与 WebSocket、SSE、流式 gRPC 的来源配额读到同一个地址。注册了 SecurityPlugin 且业务端口绑定在回环之外时必须显式写 `peer` 或 `forwarded_headers`，否则启动失败；业务端口全在回环时保持 `unset` 照常启动，但写一条 `target: "kxed::runtime"` 的 warn：同机反向代理对外服务时全部客户端共用代理 IP 的一个限流桶；写 `disabled` 启动失败 | [Security](../plugins/security/README.md) |
| `security.trusted_proxy.cidrs` | `[]` | 可信代理的 IP 或 CIDR，最多 64 项，环境变量写逗号分隔；为空时连接对端是唯一一层代理，取 `X-Forwarded-For` 最右一项；非空时连接对端不在其中的请求忽略转发头，在其中时从右向左跳过这些网段，第一个不可信地址是客户端。只能与 `policy = "forwarded_headers"` 同时写，否则预检与启动都失败；这是唯一的可信代理配置，`ClientIp` 及读它的 Fly 登录来源、Livecell 准入与 WebSocket、SSE、流式 gRPC 的来源配额都按它还原 | [SECURITY.md](../SECURITY.md) |
| `security.trusted_hosts` | `[]` | 业务端口接受的主机名，最多 64 项，环境变量写逗号分隔；精确主机名、IP 字面量或 `*.后缀`（只匹配子域名），不收 scheme、端口、路径与正则。非空时 `Host`（没有时取 URI authority）去掉端口后不在表里、缺主机名或带多个 `Host` 的请求 400 `http_host_denied`；运维端点不检查；非法条目在预检与启动时报下标，不回显原值 | [Security](../plugins/security/README.md#host-白名单) |
| `security.https_redirect.enabled` | `false` | 打开后明文请求的 GET 与 HEAD 308 到 `https://` 同主机名同路径（不带端口），其余方法 400 `http_https_required`；`trusted_proxy.policy = "forwarded_headers"` 且连接对端是可信代理时按 `X-Forwarded-Proto` 判定，否则看连接本身；运维端点不跳转 | [Security](../plugins/security/README.md#https-跳转) |
| `security.headers.content_security_policy` | 见 README | 只在响应没有 `Content-Security-Policy` 时补上，路由自带的值优先，与 `referrer_policy` 相同 | [Security](../plugins/security/README.md) |
| `database.statement_timeout` | `30s` | PostgreSQL 为 `statement_timeout`，MySQL 与 TiDB 为每条新连接的 `max_execution_time`（MySQL 只约束只读 `SELECT`），SQLite 不生效；`null` 关闭 | [SeaORM](../plugins/seaorm/README.md) |
| `database.slow_statement_threshold` | `0s` | `0s` 关闭，或 `1ms..=1m`；执行不短于它的语句写一条慢语句日志（target `sqlx::query`，带 SQL 文本，不带绑定参数） | [SeaORM](../plugins/seaorm/README.md#慢语句与数据库指标) |
| `database.slow_statement_level` | `warn` | 取 `trace`、`debug`、`info`、`warn`、`error`；阈值为 `0s` 时不生效 | [SeaORM](../plugins/seaorm/README.md#慢语句与数据库指标) |
| `database.connections.<name>.url` | 无 | 具名数据库连接，名字由小写字母、数字与下划线组成；`max_connections`、`min_connections`、`require_writable`、`sqlite_journal_mode` 可单独写，其余设置沿用 `database.*`；handler 用 `ctx.db_of(name)` 取用 | [SeaORM](../plugins/seaorm/README.md#具名连接) |
| `database.read_connection` | 无 | 只读副本所在的具名连接名，必须是 `database.connections` 的键，否则启动与 `config check` 以配置错误拒绝；设了之后 `ctx.read_db()` 返回它，同一 HTTP 请求取过 `ctx.db()` 后回到主库 | [SeaORM](../plugins/seaorm/README.md#读写分离) |
| `search.engine` | `database` | 取 `memory` 时在集群里按 `fabric.allow_process_local` 的 `search` 判定，未承认时启动失败 | [Search](../plugins/search/README.md) |

请求体上限由两层决定，生效值取较小者。`server.http.max_body_bytes`（默认 `2097152`）对全部路由生效，`Json`、`Bytes`、`String`、`Form` extractor 与直接读 `Body` 流的 handler 都受它约束。注册 SecurityPlugin 后，`security.max_body_bytes`（默认 `2097152`）在内层再约束一次。Livecell 单文件上传上限 `LivecellLimits::max_upload_bytes` 默认 2MiB。这两个值任一小于它时 `LivecellPlugin` 在 build 失败；上传上限是实例的构造参数，注册了 `LivecellPlugin` 实例时 `config check` 预检用同一判定以 78 退出，只经 `App::declare_plugin` 声明时由 build 判定；`server.http.max_body_bytes` 的错误只报键名，不报取值。三者的默认值都是 2MiB，同时注册 SecurityPlugin 与 LivecellPlugin 并都用默认值时直接通过。要上传超过 2MiB 的文件时，把三个值一起调大，入口代理的上限也同步调大：仓库的 NGINX 模板写 `client_max_body_size 2m`，Kubernetes Ingress 写 `nginx.ingress.kubernetes.io/proxy-body-size: "2m"`（ingress-nginx 默认 1m），见 [Kubernetes 部署](../deploy/k8s/README.md#ingresshttp-和-websocketl4-用-service)。

Fly 账户配置只由已注册的 `FlyAccountPlugin`，或 `FlyAccountPlugin::seaorm` 与 `FlyAccountPlugin::database` 返回的 `FlyDatabaseAccountPlugin` 读取；它要求 SessionPlugin 的 `session.cookie.http_only=true` 和 `session.cookie.path="/"`。账户路由和 service 由应用构造，合同见 [Fly](FLY.md#账户与会话)。Task 数据源与恢复语义见 [Task 存储协议](../capabilities/task/STORAGE.md)，选择由应用决定，不随进程数量自动切换。Livecell 的转发和恢复语义见 [runtime 合同](LIVECELL.md)。

示例应用的配置段由示例自己认领，例如 [fly-tenant](../examples/fly-tenant/README.md) 的 `fly_tenant.seed_password`（`KXED__FLY_TENANT__SEED_PASSWORD`，至少 12 个字符）：只有 `db seed` 读，不设时服务进程与其余命令照常运行，`db seed` 以 64 退出，报错不回显值；TOTP 密钥是 Fly 入口的 `fly.accounts.totp_key`，数据库用 `database.url`（`KXED__DATABASE__URL`）。
