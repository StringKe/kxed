# 配置参考

[参考手册](README.md)

| 问题 | 位置 |
| --- | --- |
| 单机或多实例需要哪些键 | [最少配置](#最少配置) · [进程默认行为](#进程缺省行为) |
| 哪个文件或环境变量生效 | [来源与优先级](#来源与优先级) · [取值写法](#取值写法) |
| Web 进程不领任务或 Worker 没开业务端口 | [进程角色与监听](#进程角色与监听) · [独立端口](HTTP.md#独立-http-监听) |
| 为什么启动失败 | [配置预检](#配置预检) · [键间约束](#推导默认值与键间约束) |
| 哪些键要在各节点保持一致 | [集群一致键](#集群一致键) |
| 如何管理凭据 | [加密配置文件](#加密配置文件) |
| OAuth 端点、签名密钥与令牌有效期 | [授权服务器](#oauth-授权服务器) · [子站对账](#子站对账周期) |
| 服务端渲染、资源更新与页面排错 | [Web SSR](#web-服务端渲染) · [客户端分发](#客户端分发与-native-shell) · [调试条](#页面调试条) |
| 连接池耗尽、查询慢或跨应用调用超时 | [数据库与 Redis](#数据库与-redis-连接) · [检索与分析](#检索与分析) · [Mesh](#应用间通信) |
| 查询默认值与范围 | [配置键](#配置键) · [可选功能](#可选-feature-的配置) · [插件](#官方插件) |

配置文件按段放在 `config/` 下。以 HTTP 监听地址为例，文件是 `config/server.toml`，环境变量是 `KXED__SERVER__HTTP__BIND`。完整工程见[配置教程](../guide/03-config.md)。

## 最少配置

本地开发无需配置文件。HTTP 默认监听 `127.0.0.1:8080`，Fabric 使用回环地址和随机端口。

任务存储由 `tasks.storage.backend`、连接地址和已编译的驱动共同决定。只启用 SeaORM 不能保证任务持久化。先看[任务存储的选择顺序](#任务存储的选择顺序)，再用 `about --json` 核对当前配置会选择的后端。

多实例部署先选择节点发现方式。

| 组网方式（`fabric.discovery.mode`） | 适用环境 | 必填配套键 |
|---|---|---|
| `"multicast"` | 本机双实例开发或二层局域网 | `fabric.placement.expected_nodes`（跨机另配 `fabric.psk` 与 `fabric.cluster.bind`） |
| `"storage"` | 云 VPC / EC2 / Docker Compose（复用共享 SQL 或 Redis 控制表） | `fabric.psk`、`fabric.cluster.bind = "0.0.0.0:7900"`、`fabric.advertise_cidr = "private"`、`fabric.placement.expected_nodes`、共享 `database.url` 或 `tasks.storage.url` |
| `"seeds"` | Kubernetes Headless Service 或固定种子列表 | `fabric.seeds`、`fabric.psk`、`fabric.cluster.bind`、`fabric.pod_ip`（或 `advertise_cidr`）、`fabric.placement.expected_nodes` |

再按部署环境检查监听地址、共享存储和密钥。

| 部署拓扑 | 必填配置键 | 原因 |
|---|---|---|
| 单实例，绑定公网地址 | `server.http.bind`、`server.management.bind`、注册 `SecurityPlugin`、设 `security.trusted_proxy.policy` 与 `KXED_ENV`（如 `production`） | 绑定非回环地址时，运维端口要单独绑定，还要注册安全插件并声明代理策略。未设 `KXED_ENV` 却读到了默认 `local` 环境的覆盖配置时，启动被拒绝 |
| 多实例，同机部署 | 各实例不同的 `server.http.bind`，以及同一份 `config/fabric.toml`（设 `fabric.discovery.mode = "multicast"` 或 `"seeds"` 搭配 `fabric.seeds`，并设 `fabric.placement.expected_nodes`）与共享任务存储（`tasks.storage.url` 或共享 SQL `database.url`） | 用 `multicast` 时不必给每个实例写 `cluster.bind` 与 `seeds`。框架按 `expected_nodes` 计算多数派（quorum） |
| 多实例，跨机器 / 云 VPC 部署 | 同一份配置文件设 `fabric.psk`（至少 32 字节）、`fabric.cluster.bind = "0.0.0.0:7900"`、`fabric.advertise_cidr`（如 `"private"` 或 `"10.0.0.0/8"` 自动选取本机私网网卡单播 IP），搭配 `fabric.discovery.mode = "storage"` 或 `"seeds"` + `fabric.seeds` | 跨机通信必须加密，所以要配 `fabric.psk`。宣告地址按网段从网卡选取，对端可从共享存储发现，不用逐台注入 `POD_IP` 与 `SEEDS` 环境变量 |
| 多实例且启用了内存默认后端的插件（含无 Fabric 多副本或拆分 `web`/`worker`） | 开启 `cluster-backends` feature，注册 `RedisPlugin` 并设 `redis.url`，把用到的 `session`、`cache`、`security.rate_limit`、`reliable_push`、`state_machine` 等 `backend` 设为 `redis`（或按需走 SQL / S3，或显式写入 `fabric.allow_process_local`）；无 Fabric 多副本需设 `server.multi_process = true` | 进程内数据在各进程之间不共享。既没换成共享后端、也没显式放行时拒绝启动 |

不使用 Cookie 的服务需要跳过安全插件检查时，先核对[安全边界](../../SECURITY.md#公网暴露检查与运维端口隔离)。生产部署时显式指定环境。启用公开连接的 release 构建如果隐式读取了默认环境的覆盖层，即使绑定回环也会被拒绝。

`cluster-backends` 一次启用 Redis 和相关存储驱动，也可以只开启所需的驱动。多实例的后端选择见[扩容步骤](../how-to/SCALING.md#扩容步骤)。

## 进程角色与监听

在 `config/server.toml` 的顶层写 `role = "web"`、`role = "worker"` 或 `role = "all"`，以及无 Fabric 集群多副本时的 `multi_process = true`。放到 `[http]` 以下会变成错误的字段。角色和单项开关的组合见[进程能力表](SPEC.md#103-配置派生能力)，四种进程拓扑组合与切换步骤见[角色与多进程拓扑](../how-to/SCALING.md#四种进程拓扑组合与切换)。

| 需要的行为 | 配置和验证 |
| --- | --- |
| 接收请求，把任务交给其他进程 | 选 `web` 并使用共享任务存储。`App::crons` 声明保留展示元信息但不推进调度；把同一队列的执行端设为 `worker` 或启用了任务执行的 `all`，确认任务状态发生变化 |
| 无 Fabric 集群的 ALB 多副本部署 | 为 `role = "all"` 副本设 `server.multi_process = true`（`web`/`worker` 自动生效）。预检和启动会拒绝进程内存储，`livecell.recovery.enabled = "auto"` 时页面恢复随之开启 |
| 关闭业务入口，保留探针 | 选 `worker` 或关闭 `server.public.enabled`。没有专门的管理监听时，HTTP 主地址仍提供探针。配置独立管理监听且未继承 HTTP 套接字时，进程跳过主地址绑定 |
| 只在 Worker 进程开放内部方法 | 给独立服务调用 `with_worker_only()`，地址选回环。仅将 `all` 的公开开关关闭不会触发这项策略 |
| 主端口和内部端口接受不同大小的请求 | 对独立服务设置 `with_max_body_bytes` 或写入命名监听配置。代码优先。用[两个边界请求](../guide/32-jsonrpc-listener.md#验证)确认生效值，另查全进程在途预算 |

先用 `./app routes --json` 看可列出的路由，再对实际端口发请求。动态挂载项和独立应用路由需要单独核对。`./app drain` 需要管理监听上的任务控制接口，只有探针时不能使用。

## 配置预检

在应用目录执行以下命令。预检不会启动插件、绑定端口或连接数据库。

```bash
./app config check
./app config check --json
./app config show server
```

| 目标 | 用法 |
| --- | --- |
| 检查指定环境 | 传 `--env <name>`。预检通过退出 0，否则退出 78（`EX_CONFIG`） |
| 识别启动失败 | 正式启动在插件 `build` 前做相同校验。遇到配置错误以 78 退出，发布脚本收到退出码 78 应停止重启 |
| 读取报告 | `--json` 输出[报告字段](#报告格式)。Rust 中用 `App::check_config()` 获取 `ConfigReport` |
| 查合并值 | `./app config show [<namespace>]`。加 `--all` 显示未修改的默认值。段名不存在时列出可用名称并退出 64 |

`App::http_bind`、`ws_bind`、`management_bind`、`task_concurrency`、`udp_idle_timeout` 覆盖环境变量，文本报告用 `note:` 标记来源。是否启用独立监听还取决于路由与连接配置。

输出会自动遮盖敏感信息。

- 声明过的密钥字段显示 `<redacted>`，按 `#[serde(alias = "..")]` 别名写的键也一样。声明方式有三种：
  - 字段类型为 `Secret` 或 `SecretString`。
  - 字段标了 `#[config(secret)]`。
  - 外层标了 `#[config(secret_keys = ["provider.api_key"])]`，用来声明嵌套字段，支持 `disks.*.s3.secret_access_key` 通配。
- 没有声明的字段按名称判断，只遮盖字符串，数字与布尔原样显示：
  - 字段名以 `password`、`passwd`、`pwd`、`pass`、`secret`、`psk`、`token`、`credential`、`apikey`、`secretkey`、`privkey`、`accesskey`、`passphrase`、`authorization`、`bearer`、`dsn` 结尾。
  - 对字段名或两个相邻字段拼成的名字，去掉末尾的 `base64`、`b64`、`pem`、`hex` 或复数 `s`，再检查下列后缀。

| 用途 | 自动遮盖的后缀 |
| --- | --- |
| 凭据 | `api_key`、`private_key`、`secret_key`、`access_key`、`client_key`、`auth_key` |
| 签名和加密 | `signing_key`、`encryption_key`、`app_key`、`master_key`、`hmac_key`、`protection_key` |
| 会话和轮换 | `session_key`、`cookie_key`、`token_key`、`totp_key`、`previous_key`、`key_base` |

`key`、`cache_key`、`sort_key` 默认可见，用它们保存密钥时必须显式标注。`key` 带编码后缀时（如 `key_base64`）会遮盖。

连接串与 URL 里的凭据同样显示为 `<redacted>`，包括 `user:pass@host` 的密码、`https://TOKEN@host` 的整段令牌、字符串里 `password=..` 的值，以及查询参数 `key`、`sig`、`signature` 的值。

### 报告格式

`./app config check` 按以下顺序逐行输出预检报告：

| 输出行前缀 | 含义 |
|---|---|
| `config check: PASS` 或 `config check: FAIL` | 第一行给出总结论 |
| `environment: <environment>` | 本次加载生效的环境名（配置文件读取失败时无此行） |
| `file: <path>` | 按加载顺序列出实际读入的每个配置文件 |
| `error: <message>` | 发现的配置或路由冲突错误；只要出现任意一行 `error:` 就会在打印完全部错误后以 78 退出 |
| `hint: <message>` | 不会阻止启动的风险提示（例如 `residents.call_timeout` 短于冷接管窗口） |
| `unclaimed: <namespace>` | 配置文件或环境变量里写了、但没有任何代码认领的顶层配置段名 |
| `cluster_consistent: <key> <fingerprint>` | 集群各节点必须一致的配置键及其取值哈希指纹，见[集群一致键](#集群一致键) |
| `name:` | 当前二进制注册的全部 `#[task]`、`#[dispatch]`、`#[event]`、`#[on(E, durable)]`、`#[resident]` 及消息名称清单 |

`error:` 与 `name:` 行的用法：

- `error:` 一次列出全部登记冲突：重复调用单值 setter、占用框架保留路径、重复 WebSocket 路由、HTTP 路由冲突、定时任务重名以及 CLI 子命令重名。正式启动遇到第一条就停。
- `name:` 标出名字的来源。没写 `name = ".."` 的声明标记为 `derived`，名字随函数或类型名变化。写了的标记为 `explicit`，有别名时附带 `aliases=<a,b>`。
- 持久化的后台任务与事件按名字寻找处理函数，改名后存量记录会找不到处理函数。发版前对比新旧二进制的 `name:` 输出就能发现，详见 [SPEC 第 7.12 节](SPEC.md#712-跨进程名字与改名)。

### 检查项

预检与正式启动共用同一套校验逻辑，以下任一检查不通过均输出 `error:` 并以 78 退出：

| 检查项 | 不通过的情况 |
|---|---|
| `App` 构建器参数 | 单值 setter 重复调用；`App::version` 长度、`App::task_concurrency` 或 `App::udp_idle_timeout` 超出允许范围 |
| 路由与监听定义 | 业务路由占用 `/healthz`、`/readyz`、`/metrics`；HTTP 或 WebSocket 路由冲突、路径漏写前导 `/`、空路由组挂中间件或 `App::routes` 闭包 panic；具名 TCP/UDP 监听重名或帧长越出 `1..=MAX_TCP_FRAME_LEN` |
| 路由授权声明 | 顶层调用了 `require_route_auth_decls()`，但有 HTTP 路由缺声明、动作 ID 为空或公开理由为空，见[声明授权意图](HTTP.md#声明授权意图) |
| 监听端口重复 | 本进程即将绑定的 HTTP、独立 WebSocket、运维端口及业务 TCP/UDP 落在了相同协议、相同字面 IP 与相同非 0 端口上 |
| 静态目录与 TLS 证书 | `static_files.mounts[*].dir`、`static_files.spa.dir` 或 `static_files.spas[*].dir` 不存在或不可读，或入口 `index` 缺失。`(host, route)` 重复、写了禁用后缀，或 `mounts` 与业务路由、SPA 与应用 `fallback` 冲突。TLS 证书读取失败或公私钥不匹配 |
| 公网暴露安全门禁 | 对外服务端口绑定非回环地址时，漏配 `SecurityPlugin`、`server.management.bind` 或 `security.trusted_proxy.policy`，或未设 `KXED_ENV` 误读了 `local` 环境配置 |
| Livecell 跨节点转发 | 注册了 `LivecellPlugin` 且设了 `livecell.forward.enabled = true`，但当前进程关闭了公开连接（`server.public.enabled = false`） |
| 配置段对应的插件未注册 | 配置文件里写了某个插件的配置，但 `App` 既没注册该插件，也没用 `App::uses_config` 声明自用（`config.strict = false` 时降级为 warn），见 [section 的归属](#section-的归属) |
| 插件自身配置校验 | 已注册插件实例的 `Plugin::check_config` 或按类型声明插件的 `Plugin::check_type_config` 返回错误，见 [plugin 配置错误](#plugin-配置错误) |
| 插件依赖关系 | 同一插件注册两次；插件 `require` 的前置插件或 `require_capability` 缺失、存在多个提供者，或插件依赖成环 |
| Resident 托管约束 | 开启了 Resident 托管（`residents.hosting.enabled = true`），却关掉了后台任务执行面（`tasks.execution.enabled = false`） |
| 多实例本地存储拦截 | 配置了 `fabric.seeds`、开启了 `fabric.discovery.mode` 组网、设了 `server.multi_process = true` 或以拆分角色（`server.role = "web"` / `"worker"`）运行时，本地数据面仍在使用未经 `fabric.allow_process_local` 显式放行的单机实现 |
| 未知顶层配置段 | `config.strict = true`（默认）时出现任何无代码认领的配置段，防止键名拼写错误被静默忽略 |
| 日志格式与过滤规则 | `KXED_LOG_FORMAT` 不是 `text` 或 `json`，或 `RUST_LOG` / `App::logging` 过滤表达式语法错误（使用 `App::without_logging()` 时跳过） |
| 错误上报采样率 | `App::report_sample` 传入的采样率不在 `0..=1` 范围内或非有限浮点数 |

路由与端口冲突的常见报错细节：

- 同一路径重复注册相同方法，或同一位置的路径参数命名不同（如 `/notes/{id}` 与 `/notes/{note}`）时，报 `conflicting HTTP route <path>: <原因>`。合入底层 `CoreRouter` 时冲突，报 `conflicting http router: <原因>`。
- 路径漏写开头的 `/` 时报 `path "<path>" must start with '/'`。
- `Router::group` 的非空前缀必须以 `/` 开头且不以 `/` 结尾。分组冲突报 `conflicting route group <prefix>: <原因>`。
- 挂了 `layer` 的分组不能注册 WebSocket，也不能没有 HTTP 路由，后者报 `route group <prefix> has a layer but no routes`。
- `App::routes` 内发生 panic 时报 `App::routes panicked: <panic 原文>`。
- 端口比对时，IP 按字面文本比较。`0.0.0.0:8080` 与 `127.0.0.1:8080` 在预检不算重复，启动绑定时由操作系统裁决。端口号 `0` 由系统随机分配，也不算重复。
- 独立的 `server.websocket.bind` 只在注册了 WebSocket 路由时参与比对。两个没单独指定地址的 `App::tcp` 共用默认的 `server.tcp.bind`，会被预检拦下。

### 不在预检范围的项

预检不连接数据库、不绑定宿主机网卡，也不运行 `App::plugins_with` 里的异步连库闭包。以下问题只能在正式启动（`start`）或收到首个请求时发现：

- 宿主机端口已被其他进程占用，或同端口 `0.0.0.0` 与具体 IP 的绑定冲突。
- 插件在启动阶段动态挂载的路由冲突（经 `http_transform` 或 `WsRoutes` 动态注入的路由）。
- 在 `App::plugins_with` 异步闭包内构造的插件的实例级检查。例如连接 SQLite 后才能确认是否为内存库，`FlyAccountPlugin` 的路由与 `with_panels` 面板角色也要等构造后才能检查。不需要连库的插件（如 `SecurityPlugin`、`LivecellPlugin`）直接用 `App::plugin` 注册即可纳入预检。
- 只调了 `App::declare_plugin::<P>()` 声明类型，却忘了用 `App::plugin` 或 `App::plugins_with` 实际注册实例（启动时报 `App::declare_plugin declared ... but the App does not register it`）。
- 外部存储连通性、目录创建与磁盘写权限（如创建 `object_store.local.root` 目录、校验 `livecell.assets.publish_dir` 写权限、写出 `server.addr_file`、校验定时任务存储可用性）。TLS 证书与静态目录由容器挂载时，在容器启动入口带着真实挂载卷执行预检，不要在镜像构建阶段跑。
- 未配置 `fabric.seeds` 且未开启 `fabric.discovery.mode` 的单机节点在运行中途被其他节点拉入集群时的本地存储检查。
- 收到首个请求才触发的两项配置缺失（返回 500）：未用 `App::webhook::<S>()` 预登记的 Webhook 来源缺少密钥，以及多参数路由上 `Found<E>` 未指明绑定哪个路径参数（见 [路由模型绑定](../../crates/plugins/docs/SEAORM.md#路由模型绑定)）。

### plugin 配置错误

插件的配置校验按是否依赖插件构造参数分为三层：

| 校验层 | 校验内容 | 预检何时执行 |
|---|---|---|
| 配置段自身校验 | 单段内的字段格式与取值范围（如 `session.cookie.protection.key` 长度与编码） | 只要插件已注册或声明且配置了该段，预检即执行 |
| `Plugin::check_type_config` | 跨配置段、但无需插件实例参数即可判定的规则 | 用 `App::plugins_with` 或 `App::declare_plugin::<P>()` 声明类型时也会执行 |
| `Plugin::check_config` | 需要结合插件构造器参数一起判定的规则（只读配置，不连外部服务） | 用 `App::plugin(实例)` 直接注册时在预检和启动前各跑一次 |

官方插件内置的主要预检规则：

- `SeaOrmPlugin`：检查 `database.url` 必填，并核对编译期注册的 `#[audit]` 实体主键类型与 `audit.actor_id_type` 一致。
- `SessionPlugin`：使用内存后端时，校验 `(session.memory.max_entries + session.memory.max_anonymous_entries) × session.max_record_bytes` 总上限不超过 256 MiB（默认值 `(12288 + 4096) × 16384` 刚好占满，调大一项需调小另一项，见 [Session 配置](../../crates/plugins/docs/SESSION.md#config)）。
- `AuthPlugin` 与 `FlyAccountPlugin`：启用会话认证时，Session Cookie 必须开启 HTTP-only 且 `path=/`。登录页、插件登记的匿名路径与账户公开路由不能被 `auth.required_paths` 设成必须登录。挂接内置 Cedar 授权时，还会核对策略与存储配置。
- `CachePlugin` 与 `SearchPlugin`：Cache 选 `redis` 后端时要求至少配置 `cache.time_to_live` 或 `cache.time_to_idle` 之一；`search.sync.enabled = true` 时要求注册 `SearchPlugin::with_sync`。
- `ObjectStorePlugin`：校验默认存储（`object_store.local` 与 `object_store.s3` 二选一）及具名 `object_store.disks.<name>.*` 的名称、前缀、读写缓冲区范围与 `mirror_to` 镜像目标合法性。
- `LivecellPlugin`、`TemplatesPlugin` 与 `I18nPlugin`：检查模板目录、多语言 FTL 目录与静态覆盖目录是否存在且合法，并校验 CSP 安全头与多语言列表。
- `LivecellPlugin` 另外核对请求体上限与 handler 超时，条件见[键间约束](#推导默认值与键间约束)。开启对象存储上传时还会校验 `livecell.uploads` 与密钥。

### 进程内数据面的集群判定

满足以下任一条件时，服务进程在预检与启动阶段由 `ProcessTopology` 检查进程内数据面。一次性 CLI 命令进程跳过这项检查。

- 配置了 `fabric.seeds`。
- 开启了 `fabric.discovery.mode`（`"seeds"` / `"multicast"` / `"storage"`）。
- 设置了 `server.multi_process = true`。
- 使用拆分角色 `server.role = "web"` / `"worker"`。

单机内存和本地目录在进程之间不共享。用到它们又没在 `fabric.allow_process_local` 中放行时，报错并拒绝启动。

- 受检查的数据面有 13 个：`session`、`cache`、`rate_limit`、`task_storage`、`search`、`auth`、`object_store`、`reliable_push`、`ledger`、`state_machine`、`batch_ingest`、`identity`、`domain_events`（共享替代方案见[进程内数据的判定](../how-to/SCALING.md#进程内数据的判定)）。
- 每个插件按当前配置，报告自己是否用了单机内存或本地目录。例如 `session.backend` 默认是 `memory`，只注册 `RedisPlugin` 而不改 `session.backend = "redis"` 仍算进程内数据。
- 通过 `with_store` / `with_backend` 等显式注入的后端同样检查。注入 `MemoryDomainEventStore`、`MemoryIdentityStore`、`MemoryWebhookOutboxStore`、`MemoryDeliveryStore`、`MemoryPush`、`MemoryLedgerStore` 或 `LocalWalStore` 都会被拒绝。
- 启动时是单进程、运行中途才被其他实例拉进 Fabric 集群的节点不在预检范围内。入网后会打印 warn 日志并置降级指标。

### section 的归属

框架通过「命名空间认领」与「读取归属」两步检查，防止写错配置键名或配了插件参数却忘了注册插件：

- 命名空间认领：所有编译进当前二进制的 `#[derive(ConfigSection)]` 都会自动认领各自的配置段名，`ConfigRepository::get::<T>(path)` 读取过的路径也算认领。既无结构体认领也未读取的顶层段名（例如把 `server` 拼成 `servr`）会被列为 `unclaimed` 并拦截启动。
- 应用自有配置段（未标 `owners`）：预检与正式启动都会自动加载并运行校验函数，必填字段缺失立即报错。
- 插件专属配置段（标了 `#[config(owners = [P])]`）：
  - 插件 `P` 已注册或声明且写了配置值时，框架自动执行校验；插件未注册且没写配置值时静默跳过。
  - 若配置文件里写了该段的值，但所属插件都没注册，应用也没调用 `App::uses_config` 声明自用、没在 `App::config_rule` 或 `App::provide_with` 的闭包里读过它，`config.strict = true` 时会报 `ConfigError::UnregisteredOwners` 拒绝启动（设为 `false` 时仅打 warn）。
  - 多个插件共用同一配置段时，可在另一 crate 用 `kxed_core::config_section!(T, owners = [P])` 追加归属（见 [PLUGIN 第 8 节](../../crates/core/docs/PLUGIN.md#8-typed-configsection)），注册其中任意一个插件即算有效。

### 要连库才能构造的 plugin

`./app config check` 只会拦截 `App::run()` 内部流程，`main` 函数里写在 `App::new()...run()` 之前的代码仍会无条件执行。因此**不要在 `main` 开头手动连数据库**，应按依赖类型选用对应的组装入口：

| 组件类型 | 推荐注册入口 | 预检行为 |
|---|---|---|
| 不需要连外部服务的插件（如 `SecurityPlugin`、`LivecellPlugin`） | `App::plugin(实例)` | 预检完整执行实例级 `check_config` |
| 需要先连数据库才能构造的插件 | `App::plugins_with(\|config\| async { Ok((p1, p2)) })` | 预检跳过异步闭包，只跑类型级检查；正式启动在配置校验通过后才连库构造（数据库迁移请交给 `SeaOrmPlugin::from_connection(db).migrate::<Migrator>(lock)`） |
| 仅由配置构造的业务客户端（如邮件发送器） | `App::provide_with(\|config\| Ok(..))` | 同步执行，预检与正式启动各跑一次，重复注入同一类型在预检即报错 |
| 跨字段业务配置约束（如禁止生产环境用测试密钥） | `App::config_rule(\|config\| { .. Ok(()) })` | 同步执行，预检与正式启动各跑一次 |
| 入站 Webhook 验签来源 | `App::webhook::<S>()` | 预检与正式启动都会按 `S::SCHEME` 校验 `webhooks.<name>` 密钥格式 |
| 应用直接读取某插件的配置结构体（不注册该插件） | `App::uses_config::<DatabaseConfig>()` | 让预检校验该配置段，且不报「插件未注册」错误 |

其他辅助入口：底层拆装需要提前声明插件类型时可用 `App::declare_plugin::<P>()`（正式启动仍须提供实例，见 [Fly 的账户与会话](../../crates/livecell/docs/FLY.md#账户与会话)）；在本仓库内开发验证可用 `cargo xtask config-check <package> [--env <environment>]` 一键编译并运行预检。

### 集群一致键

多实例集群中，部分配置键在每台机器上必须完全相同。`config check` 会在 `cluster_consistent:` 行打印这些键的 16 位十六进制 blake3 指纹（不暴露密钥明文；未配置时按默认值计算；带 `*` 的通配键按实际配置的条目逐项展开，未写子键按 `null` 计）：

| 键 | 各节点不一致时的后果 |
|---|---|
| `fabric.cluster.id` | 节点之间拒绝互相入网 |
| `fabric.discovery.mode`、`fabric.discovery.multicast_addr` | 各实例按不同方式（`"none"` / `"seeds"` / `"multicast"` / `"storage"`）寻找对端，或监听不同组播地址，组不成同一个集群 |
| `fabric.membership.backend` | 部分节点走 chitchat UDP gossip、部分节点走静态成员列表，各节点看到的成员不一致 |
| `fabric.placement.quorum`、`fabric.placement.expected_nodes` | 各节点按不同多数派计算放置视图，网络分区时两侧可能同时选出主节点（各节点须统一只写 `expected_nodes` 或同时写 `quorum`） |
| `residents.placement.lease_renew_interval`、`residents.placement.lease_duration`、`residents.placement.claim_grace`、`residents.placement.release_timeout`、`residents.placement.max_redirects`、`residents.placement.claim_concurrency`、`residents.call_timeout`、`residents.capacity.instances` | 故障接管等待窗口计算不一致，可能导致同一有状态实体在两台机器上同时激活，见 [RESIDENT 第 6 节](../../crates/runtime/docs/RESIDENT.md#6-接管门控) |
| `app.key`、`app.previous_keys`、`app.url`、`app.name`、`app.slug` | 各节点签发的 Token、签名 URL、加密数据、Cookie 名称或应用级 Redis/Task 命名空间前缀不一致，导致跨节点验签失败或读写错位。Livecell 页面的访问者标识 `data-livecell-viewer` 也由 `app.key` 派生，不一致时跨节点的草稿和标签栏记录对不上 |
| `tasks.storage.namespace`、`tasks.storage.table_prefix` | 各节点读写不同的任务命名空间或 SQL 表前缀，互相看不到对方提交的任务 |
| `identity.backend`、`identity.table_prefix`、`identity.default_realm` | 各节点读写不同的身份存储后端、表前缀或默认 Realm，导致登录态与主体查询分裂 |
| `tasks.cron.misfire_grace` | 定时任务补跑宽限期取决于恰好由哪台节点推进，行为不可预期 |
| `tasks.routes.*` | 同一任务在不同节点进入不同队列，队列暂停与并发限制只管住部分节点 |
| `dispatch.timeout` | 执行节点按本机超时截断调用，导致调用方超时预期漂移 |
| `presence.single_connection` | 仅部分节点踢掉同用户的旧连接 |
| `presence.max_owner_routes` | 接收端按本机上限拒收对端发来的在线路由快照 |
| `session.cookie.name`、`session.cookie.protection.mode`、`session.cookie.protection.key`、`session.cookie.protection.previous_keys` | 跨节点访问时读不出或验不过会话 Cookie，用户随机掉线 |
| `cache.redis.prefix` | 各节点读写不同的 Redis 键前缀，缓存互不可见 |
| `otp.key_prefix` | 各节点读写不同命名空间的验证码记录与冷却锁，跨节点校验失效 |
| `security.rate_limit.backend`、`security.rate_limit.requests_per_second`、`security.rate_limit.burst`、`security.rate_limit.routes` | 部分节点单机计数、部分走 Redis，或按不同速率和突发配额争抢同一计数器 |
| `audit.actor_id_type`、`audit.actor_id_length` | 审计字段列类型与实际写入的操作者 ID 格式冲突 |
| `templates.dir` | 同一页面在不同节点读取不同目录的模板 |
| `i18n.dir`、`i18n.default_locale`、`i18n.supported` | 同一请求落到不同节点返回不同语言或翻译文案 |
| `object_store.s3.bucket`、`object_store.s3.region`、`object_store.s3.endpoint` | 一台节点上传的文件在另一台节点找不到 |
| `object_store.default` | 各节点 `ctx.object_store()` 指向不同存储后端，跨节点读写失联 |
| `object_store.disks.*.mirror_to`、`object_store.disks.*.mirror_policy` | 同名存储盘在部分节点做镜像而部分不做，或镜像失败时返回结果不一致 |
| `object_store.disks.*.prefix` | 同名存储盘在各节点拼接不同前缀，跨节点读不到文件 |
| `object_store.disks.*.read_only` | 同名存储盘在一台节点可写，在另一台节点报 500 `object_store_write_forbidden` |
| `object_store.disks.*.s3.bucket`、`object_store.disks.*.s3.region`、`object_store.disks.*.s3.endpoint` | 同名存储盘在各节点连向不同桶或端点 |
| `livecell.uploads.prefix` | 上传文件对象前缀不一致，跨节点读取失败 |
| `livecell.uploads.direct_max_bytes` | 一台节点签发的直传许可在另一台节点回调校验时因上限更小而被拒删 |
| `livecell.uploads.token_key`、`livecell.uploads.previous_token_keys` | 一台节点签发的上传令牌在另一台节点校验失败，下载返回 404 |

自定义配置段如需加入指纹比对，可在结构体上标注 `#[config(cluster_consistent = ["key"])]`。运维排查时还需注意以下几点：

- 集群运行期间，各节点通过 gossip 持续比对一致键摘要。发现不一致会累加 `kxed_fabric_cluster_consistent_mismatch_total`，持续 15 分钟触发 `KxedFabricClusterConsistentMismatched` 告警，但不会断开节点连接。
- 扩缩容滚动期间 `expected_nodes` 短暂不同属正常现象。多机比对脚本见 [扩容指南](../how-to/SCALING.md)。
- 以下几项指纹覆盖不到，仍要各节点一致：
  - `residents.deactivate_timeout` 默认由公式推导。手动配置时全集群填相同值。
  - `fabric.psk` 只在[密钥轮换](../../crates/runtime/docs/FABRIC-TRANSPORT.md#密钥轮换)期间允许新旧并存。
  - 模板与静态资源目录的指纹只比对路径字符串，文件内容靠同一份发布制品保证一致。
  - `webhooks.<name>.secret` 的来源名在运行期确定，靠统一分发配置保证一致。

## 推导默认值与键间约束

部分配置键不填时，框架按关联配置推导默认值。手动填写时必须满足下表约束，否则拒绝启动并指出冲突的键名：

| 配置键 | 自动推导的默认值 | 手动配置时的约束 |
|---|---|---|
| `tasks.control_timeout` | min(`1s`, `tasks.storage.lease_duration` / 3) | 不得超过 `lease_duration` 的 1/3 |
| `tasks.storage.poll_interval` | min(`100ms`, `tasks.storage.lease_duration` / 3) | 不得超过 `lease_duration` 的 1/3 |
| `residents.deactivate_timeout` | min(`2s`, `residents.call_timeout`, 生效停机窗口的 80% 减 `call_timeout`) | 不大于 `call_timeout`，且 `call_timeout + deactivate_timeout` 不超过 `max(server.shutdown.timeout, 12s)` 的 80%（默认 `9s 600ms`） |
| `fabric.placement.quorum` | 未组网时取 `1`，配置了 `seeds` 或开启 `discovery.mode`（`"seeds"` / `"multicast"` / `"storage"`）时取 `expected_nodes / 2 + 1` | 必须是 `expected_nodes` 的严格多数派 |
| `fabric.gossip.bind` | 与 `fabric.cluster.bind` 同 IP，端口号加 1 | 当 cluster 端口为 `65535` 时必须手动指定 |
| `server.connections.max_per_source` | min(`256`, `server.connections.max`) | 不得超过 `server.connections.max` |
| `server.http.max_in_flight_body_bytes` | max(`64MiB`, `server.http.max_body_bytes`, 各 `server.http.listeners.<name>.max_body_bytes`, `server.http.grpc.max_message_bytes`) | 不得小于 `max_body_bytes`、各具名监听 `max_body_bytes` 与 `grpc.max_message_bytes` |
| `server.http.listeners.<name>.bind` | 无（须在代码 `HttpListenerService::with_bind_addr` 或本键显式指定） | 名称限 `[a-z0-9_]`（1..=64 字符），开启公网时必须有同名 `App::http_listener` 或插件 `register_http_listener` 注册；启用 `with_loopback_only(true)`、`with_allow_when_public_disabled(true)` 或 `with_worker_only()` 时须为回环地址 |
| `server.http.listeners.<name>.max_body_bytes` | 沿用 `server.http.max_body_bytes` | 范围 `1..=1073741824`，且不得大于 `server.http.max_in_flight_body_bytes`；代码 `HttpListenerService::with_max_body_bytes` 优先 |
| `server.tcp.listeners.<name>.bind` | 沿用 `server.tcp.bind` | 代码里必须有同名 `App::tcp` 注册（UDP 同理） |

其他跨配置段的联动要求：

- 二进制包含 `#[resident]` 声明且 `residents.hosting.enabled = true`（默认）时，必须保持 `tasks.execution.enabled = true`。否则预检与启动均失败，错误信息以 `residents.hosting.enabled requires tasks.execution.enabled` 开头。只转发请求、不托管实体的网关节点设 `residents.hosting.enabled = false`。
- `server.http.max_body_bytes` 与 `security.max_body_bytes` 都不能小于 Livecell 的 `max_upload_bytes`。
- 开启 `server.http.grpc.streaming = true` 时必须同时开启 `server.http.h2.enabled = true`。
- `server.http.handler_timeout` 不能小于 Livecell 的 `command_timeout` 加 100ms（超时摘页的判定余量），否则 `config check` 与启动都失败。反向代理的读超时应大于 `server.http.handler_timeout`。见 [Livecell 宿主超时层次](../../crates/plugins/docs/LIVECELL-HOST.md#超时层次)。
- `tasks.map.per_root_in_flight` 不能超过 `tasks.concurrency`。
- `residents.placement.release_timeout` 必须小于 `call_timeout` 与接管窗口。
- Session、Cache 或限流任一后端设为 `redis` 时必须配置非空的 `redis.url`。

## 来源与优先级

用同一组参数执行预检、查看和启动，避免命令进程与服务读取不同目录。`--config-dir` 指定配置目录，`--env` 选择环境，`--env-file` 替换基础 `.env` 文件。

```bash
./app --config-dir ./config --env-file ./app.env --env production config check
```

命令假设这些文件和环境已准备好。`ConfigLoader::env_file` 显式路径优先于 `KXED_ENV_FILE`，相对路径从加载器根目录解析，指定的文件缺失会报错。环境专属的 `.env.<环境名>` 仍从原工作目录读取。`setup`、`install` 和 `service` 中声明的同名选项用于生成服务定义，选择本次加载的文件时把选项放在子命令前。

下面从低到高排列各层。同名字段由更高层覆盖。

```mermaid
flowchart TD
    s0["1. Section 字段默认值 (含 with_section_default)"] --> s1["2. 代码默认值 ConfigLoader::with_default"]
    s1 --> s2["3. 基础配置目录 config/**/*.toml"]
    s2 --> s3["4. 环境配置目录 config/environments/<KXED_ENV>/**/*.toml"]
    s3 --> s4["5. 加密凭据文件 config/credentials/<KXED_ENV>.toml.enc"]
    s4 --> s5["6. 基础环境文件（默认 .env）"]
    s5 --> s6["7. 工作目录环境文件 .env.<KXED_ENV>"]
    s6 --> s7["8. 凭据目录 CREDENTIALS_DIRECTORY"]
    s7 --> s8["9. 进程环境 KXED__* 与文件指针 KXED__*_FILE"]
    s8 --> s9["10. 代码强制覆盖 ConfigLoader::with_override"]
```

合并与环境选择规则：

- 嵌套表按字段逐层合并。标量与数组（包括空数组 `[]`）整体替换低层的值，不按下标拼接。
- `KXED_CONFIG_DIR` 和 `KXED_ENV` 依次读取 `ConfigLoader` 显式设置、进程环境、`.env`、默认值。环境默认 `local`。
- `ConfigLoader::new()` 先查工作目录的 `./config`，找不到再查可执行文件旁的 `config`。部署时不要用 `env!("CARGO_MANIFEST_DIR")` 固定编译机路径。
- 在 `.env.<环境名>` 里指定目录或环境会触发 `ConfigError::EnvironmentSelector`。
- 相对配置目录的路径就是配置段前缀，例如 `config/server.toml` 对应 `server` 段，`config/plugins/mail.toml` 对应 `plugins.mail` 段。深层子文件后合并，会覆盖 `config/plugins.toml` 里的 `[mail]` 表。
- `.` 开头的隐藏文件与 Kubernetes 挂载产生的 `..data` 目录自动跳过。
- `ConfigLoader::testing()` 固定环境为 `test`，不读任何外部文件与环境变量。
- `ConfigLoader::with_section_default(path, value)` 替换结构体字段的缺省值，替换后不算「已显式配置」。

常见目录与环境文件缺失时的处理方式：

| 场景 | 框架行为 |
|---|---|
| 默认候选目录都不存在 | 跳过目录内的 TOML 层，仍加载环境文件、凭据目录、进程环境与代码覆盖 |
| 显式指定了 `KXED_CONFIG_DIR`（或 `config_dir`），但目录不存在 | 报 `ConfigError::MissingConfigDir` 拒绝启动 |
| 显式指定了 `KXED_ENV`（如 `production`），`config/` 存在，但对应的 `environments/<env>`、`credentials/<env>.toml.enc` 与 `.env.<env>` 全都不存在 | 报 `ConfigError::MissingEnvironment`（`config environment "<env>" selected but <path> does not exist`），防止环境名拼错静默回退 |
| 未指定环境（默认 `local`）或测试模式（`test`）缺少对应环境目录 | 正常启动，不强制要求存在环境子目录 |
| `.env` 文件里写了非 `KXED__` 开头的普通变量（如 `RUST_LOG`、`DATABASE_URL`） | 框架不读取也不注入进程环境，仅把变量名记入启动日志的 `dotenv_ignored` 字段 |

例如把 `SERVER` 写成 `SERVR`，默认的 `config.strict = true` 会触发 `ConfigError::UnclaimedNamespaces`。请修正拼写或为新配置声明 `ConfigSection`。段内未知字段始终报错。

### 从文件注入单个配置值

[加载器](../../crates/core/src/config/loader.rs)先合并两份环境文件，再读取凭据目录、进程环境和代码强制覆盖。选择文件来源时注意下面的区别。

| 来源 | 写法和读取规则 |
| --- | --- |
| 凭据目录 | `ConfigLoader::credentials_dir` 优先于进程变量 `CREDENTIALS_DIRECTORY`。仅读取目录顶层以 `KXED__` 开头的常规文件，文件名是环境变量名，内容是值 |
| 进程文件指针 | 设置 `KXED__MAIL__SMTP__PASSWORD_FILE` 为文件路径，读取的值写入 `mail.smtp.password`。同名直接变量非空时会报 `ConfigError::EnvFileConflict`。直接变量为空时可使用文件 |
| 路径型配置 | `KXED__SERVER__ADDR_FILE` 是输出监听地址的路径，加载器不会把它指向的文件当成凭据来读 |
| 加密配置主密钥 | 主密钥另有查找顺序，见[加密配置文件](#加密配置文件)。`KXED_CREDENTIALS_KEY_FILE` 只用一个下划线分隔前缀 |

[凭据文件](../../crates/core/src/config/secret_files.rs)须为 UTF-8，单个最多 64 KiB。读取时只去掉末尾的一次换行，包括 CRLF。文件指针为空、目标缺失、内容超限或编码错误都会导致加载失败。文件注入的配置键会脱敏。用 `./app config check` 核对配置是否通过，用 `./app config show` 确认来源生效时不要打印原始文件内容。

## 加密配置文件

将数据库密码、第三方 API 密钥等加密存放在 `<config-dir>/credentials/<environment>.toml.enc`。部署时把主密钥与密文分开管理。加载器按以下顺序查找主密钥。

1. 代码显式调用 `ConfigLoader::credentials_key`。
2. 进程环境中的 `KXED_CREDENTIALS_KEY`。
3. 进程环境中的 `KXED_CREDENTIALS_KEY_FILE` 指向的文件。
4. 凭据目录中名为 `KXED_CREDENTIALS_KEY` 的文件。

普通配置的文件指针冲突规则不适用于主密钥。若同时提供直接主密钥和主密钥文件，先使用直接值。指定了文件却读取失败时会报错。

解密后的明文是一份完整的 TOML 配置文件，顶层表名直接对应各个配置段：

```toml
[app]
key = "base64 of 64 random bytes"

[database]
url = "postgres://app:secret@db/app"
```

密钥生成与安全边界：

- 主密钥至少 64 字节，用 `openssl rand 64 | base64 | tr -d '\n'` 生成，通过进程环境变量 `KXED_CREDENTIALS_KEY`（或代码 `ConfigLoader::credentials_key`）传入。写在 `.env` 文件里的 `KXED_CREDENTIALS_KEY` 会被忽略。
- 密文是单行 base64url 的 AES-256-GCM 封装，明文上限 49119 字节。它与环境名绑定，把 `production.toml.enc` 直接改名为 `staging.toml.enc` 会解密失败。
- 加密文件内的所有键值在 `./app config show` 中都显示为 `<redacted>`。

| 异常情况 | 启动与预检行为 |
|---|---|
| 加密文件不存在 | 正常跳过，无需提供 `KXED_CREDENTIALS_KEY` |
| 加密文件存在，所有来源都没有提供主密钥 | 报 `ConfigError::Credentials`（`KXED_CREDENTIALS_KEY is not set`），拒绝启动 |
| 密钥不是合法标准 base64 或解码后不足 64 字节 | 报 `ConfigError::Credentials`，错误消息不回显密钥内容 |
| 密文被篡改、密钥不匹配或文件名环境被偷换 | 统一报 `ConfigError::Credentials`（`cannot be decrypted`），不区分具体原因 |
| 解密出的文本不是合法 UTF-8 或 TOML 语法错误 | 报 `ConfigError::Credentials`，只提示行列号，不打印明文 |

日常查看与更新凭据使用以下两条内置离线命令（加 `--env production` 指定环境，明文只走标准输入输出，不落临时明文文件）：

| 命令 | 用途 |
|---|---|
| `./app credentials show` | 解密当前环境的凭据文件并原样输出到 stdout（`--json` 输出 JSON 字符串）；文件缺失或解密失败以 78 退出 |
| `./app credentials update [--rekey]` | 从 stdin 读取整份 TOML，校验语法后加密并原子替换原文件（自动创建 `credentials/` 目录）；空输入或交互式终端直接回车以 64 退出 |

向现有加密文件追加一段新密钥（先解密到变量，成功后再管道写回，更新完跑一次 `config check` 核对字段）：

```bash
current="$(./app --env production credentials show)" && { printf '%s\n' "$current"; printf '\n[stripe]\nsecret_key = "%s"\n' "$STRIPE_SECRET_KEY"; } | ./app --env production credentials update
```

轮换 `KXED_CREDENTIALS_KEY` 主密钥（用旧密钥读出，换新密钥加 `--rekey` 重加密）：

```bash
current="$(KXED_CREDENTIALS_KEY="$OLD_KEY" ./app --env production credentials show)" && printf '%s\n' "$current" | KXED_CREDENTIALS_KEY="$NEW_KEY" ./app --env production credentials update --rekey
```

## 启动日志

服务启动时会打印一条 `target: "kxed::config"` 的 INFO 日志 `configuration loaded`。排查「为什么改了配置没生效」时先看这行日志，它列出所有实际读取的来源，不打印配置值：

| 日志字段 | 含义 |
|---|---|
| `environment` | 当前生效的环境名（如 `local`、`production`） |
| `environment_source` | 环境名来自哪里：`builder`、`process`、`dotenv` 或 `default` |
| `config_dir` | 实际读取的配置目录路径；目录不存在或禁用文件加载时为 `none` |
| `files` | 按合并顺序列出实际读入的全部 TOML 文件（相对 `config_dir`） |
| `dotenv` | 实际读入的 `.env` 与 `.env.<environment>` 文件路径 |
| `dotenv_ignored` | `.env` 文件里因缺少 `KXED__` 前缀而被忽略的变量名列表 |
| `credentials` | 实际读入的加密凭据文件路径；未启用时为 `none` |

代码中也可通过 `ConfigRepository::sources() -> &ConfigSources` 读取同一份来源记录。

## 进程缺省行为

以下汇总应用进程的运行时默认设置，日常开发无需改动，部署调优或定制日志时按表查阅：

| 项目 | 默认行为 | 如何调整 |
|---|---|---|
| `main` 入口 | `#[kxed::main] async fn main() -> kxed::Result<()>` 自建多线程 Tokio 运行时，退出后最多等待 2 秒回收后台阻塞线程 | 保持默认；仅不启动 `App` 的独立小工具才用 `kxed::tokio::main` |
| `kxed::Result<T>` | 等价于 `Result<T, Box<dyn std::error::Error + Send + Sync>>`，仅用于 `main` 与组装函数，不进入 `prelude` | 业务函数照常使用标准库 `Result<T, AppErr>` |
| 应用版本号 | 默认为空 | 写 `App::new().version(env!("CARGO_PKG_VERSION"))`，版本号会写入启动日志与 `kxed_build_info{app_version}` 指标 |
| 默认监听端口 | HTTP 绑 `127.0.0.1:8080`。Fabric 未配 `fabric.cluster.bind` 和 `fabric.seeds` 时取 `127.0.0.1:0`，避免同机端口冲突；只配了 `fabric.seeds` 时绑 `127.0.0.1:7900`（TCP）与 `7901`（UDP）。业务 TCP/UDP 注册后才监听 | 修改下方 [配置键](#配置键) 中的对应 `bind` 项 |
| Panic 隔离策略 | 单个请求 handler 发生 panic 时会被捕获并转为 500 响应或关闭当前连接，进程继续运行 | 不要在 `Cargo.toml` 的 `[profile.*]` 中设置 `panic = "abort"`，否则任一 panic 会直接终止整个进程 |

日志输出、按天轮转与错误上报规则：

- 服务进程与 CLI 命令进程的日志区别：
  - 服务进程（`run()` / `supervise()`）：默认级别 `info`（由 `RUST_LOG` 控制），默认格式 `text`（设 `KXED_LOG_FORMAT=json` 切换 JSON），非阻塞写入 stdout（缓冲 8192 行，写满丢弃新行并累加 `kxed_log_line_drop_total`）。
  - 命令进程（`./app <command>`）：日志同步写往 stderr（把干净的 stdout 留给命令输出），默认级别 `warn`，传 `-v` / `-vv` 可切为 `info` / `debug`。
  - 用 `.logging(Logging::new().filter("info,kxed_runtime::task=debug"))` 调整过滤条件。`.layer(my_layer)` 接入采集器，`.without_logging()` 由应用初始化 subscriber。见[日志命名](../maintainers/NAMING.md#7-指标告警日志与-span)。
- 机器上没有外部日志收集器时，写 `.logging(Logging::from_env()?.file("/var/log/orders", LogRotation::Daily).max_files(14))` 改为按天写本地文件。文件在 UTC 零点切分，名为 `<程序名>.<YYYY-MM-DD>.log`。
- 日志文件默认保留 7 份，含正在写的一份，只清理同名程序前缀的旧日志。目录不可写或 `max_files(0)` 时启动报 `LoggingError::File`。
- `App::report_errors(reporter)` 收集 HTTP 5xx、捕获的 panic、失败或丢失的任务、死信和订阅者错误。应用主动捕获的错误用 `ctx.report(&error)` 上报。没有注册时，失败的任务写一条 `error` 日志，见[没有注册回调时的日志](ERROR-REPORTING.md#没有注册回调时的日志)。
- 报告只含错误码、源码位置、`request_id` 和 `trace_id`。`dont_report(["conflict"])` 忽略指定错误码，`report_sample(0.5)` 设置采样率。见[错误报告](ERROR-REPORTING.md)。
- 插件托管池 `PluginTasks::spawn_blocking` 到停机时限就放弃等待。直接调 `tokio::task::spawn_blocking` 或 `tokio::fs`（含静态文件与 TLS 证书热重载）时，如果卡在慢盘 I/O 上，退出时最多额外等待 2 秒后强制结束（见 [SPEC 第 13 节](SPEC.md#13-生命周期)）。

## 取值写法

配置文件与环境变量中四类常见数据类型的写法规范如下：

| 数据类型 | 正确写法 |
|---|---|
| 字节大小 | 必须写纯整数字节数（如 `67108864`），不支持 `"64MiB"` 这类带单位的字符串 |
| 时间长度 | 写带单位的字符串，如 `"500ms"`、`"5s"`、`"5m"`、`"30d"`。旧键若明确注明整数单位，按该节的类型写入 |
| 普通数组 | TOML 里写 `["a", "b"]`；环境变量里用英文逗号分隔，如 `10.0.0.0/8,127.0.0.0/8` |
| 对象数组 | TOML 里写 `[[mounts]]` 数组表；环境变量里用从 `0` 连续递增的下标，如 `KXED__AUTH__GUARD_PATHS__0__PREFIX=/admin` |

环境变量写数组时的注意事项：

- 逗号分隔列表会自动去掉每项首尾空格，空字符串解析为空数组 `[]`。不能出现连续逗号或末尾逗号（如 `a,,b` 会报 `list elements must not be empty`）。元素自身包含逗号时改用 `__0`、`__1` 下标写法。
- 对象数组下标必须从 `0` 开始连续递增，跳号会报 `list indices must be contiguous from 0`；环境变量给出的数组会整体替换配置文件里的同名数组。

## 配置键

环境变量名统一把配置键的点号 `.` 换成双下划线 `__` 并转为大写，前缀为 `KXED__`（即 `KXED__<NAMESPACE>__<PATH>`）。所有来源的值都会按目标字段的 Rust 类型严格解析：

- 布尔字段支持不区分大小写的 `true` / `false`、`1` / `0`、`on` / `off`、`yes` / `no`；整数字段与浮点字段接受对应数字或数字字符串；字符串字段保留原始文本（如 `"01"` 或 `"1.10"` 不会被截断前导零或末尾零）。
- 把小数传给整数字段、或把 `2` 传给布尔字段都会报错并拒绝启动，不会四舍五入或强转。自定义 `Deserialize` 若使用 `deserialize_any` 或无标签枚举，需兼容字符串形态的输入。

### `app.*` 与 `webhooks.*`

| Config key | Environment key | 默认值或合同 |
|---|---|---|
| `app.key` | `KXED__APP__KEY` | 未设置；标准 base64 编码，可带 `base64:` 前缀，解码后至少 64 字节。用作 `Crypto`、`Signer`、签名/加密 Cookie 及派生子密钥的主密钥（见 [密钥派生](CRYPTO.md#密钥派生)）。集群内必须一致 |
| `app.previous_keys` | `KXED__APP__PREVIOUS_KEYS` | `[]`；密钥轮换期间保留的旧主密钥列表（逗号分隔），仅用于解密和验签；配置此项时必须同时设有 `app.key` |
| `app.url` | `KXED__APP__URL` | 未设置；站点对外公开的 `http://` 或 `https://` 根地址，`sign_url` 凭此拼接完整链接（不信请求 `Host` 头），未配时返回站内相对路径 |
| `app.name` | `KXED__APP__NAME` | 未设置（trim 后 1..=128 字节）；应用名，未配 `app.slug` 时用它派生机器前缀，规则见表后。集群内必须一致 |
| `app.slug` | `KXED__APP__SLUG` | 未设置（1..=32 字节 `[a-z0-9_]`，首尾非 `_`）；显式指定应用的机器前缀，优先级高于 `app.name`，用途见表后。集群内必须一致 |
| `webhooks.<name>.secret` | `KXED__WEBHOOKS__<NAME>__SECRET` | 未设置；第三方入站 Webhook 的验签密钥（`standard_webhooks` 自动剥除 `whsec_` 后解码 base64，其余按原文字节做 HMAC，见 [加密与签名](SPEC.md#加密与签名)）；除 `kxed` 自有格式外必填，各进程须配同一值 |
| `webhooks.<name>.previous_secrets` | `KXED__WEBHOOKS__<NAME>__PREVIOUS_SECRETS` | `[]`；Webhook 密钥轮换过渡期的旧密钥列表，仅用于验签，配置此项时必须同时设有 `secret` |

- 没配 `app.key` 时，调用加密接口返回 500 `app_key_missing`。`app` 段归框架保留。
- 从 `app.name` 派生前缀时，纯 ASCII 的名字转成 `[a-z0-9_]` 并截到 32 字节。含非 ASCII 字符的名字在末尾加 8 位 blake3 哈希，避免同域碰撞。
- 机器前缀用于 Cookie 名、Session/Cache/Task/OTP/Push/Batch 等的默认前缀及 `prefixed_key`。Cookie 名里的 `__Host-`/`__Secure-` 仍排在最前。

### `server.*`、`dispatch.*`、`health_checks.*`、`config.*` 与 `presence.*`

| Config key | Environment key | 默认值或合同 |
|---|---|---|
| `server.role` | `KXED__SERVER__ROLE` | 默认 `"all"`。`"web"` 禁用任务执行、Cron 调度与存储清理，`"worker"` 关闭业务入口，见[进程角色与监听](#进程角色与监听)。两者都会触发[进程内数据面检查](#进程内数据面的集群判定) |
| `server.multi_process` | `KXED__SERVER__MULTI_PROCESS` | `false`（生产环境有时必须显式写明，见表后）；设为 `true` 表示应用有多个副本但没有 Fabric 集群，如 ALB 后多实例 `role = "all"`。此时触发[进程内数据面检查](#进程内数据面的集群判定)，`livecell.recovery.enabled = "auto"` 也会开启页面恢复 |
| `server.public.enabled` | `KXED__SERVER__PUBLIC__ENABLED` | `true`。关闭后不接收主端口业务请求、WebSocket、业务 TCP 或 UDP。内部监听另按[绑定策略](HTTP.md#独立-http-监听)判断 |
| `server.http.bind` | `KXED__SERVER__HTTP__BIND` | `127.0.0.1:8080` |
| `server.http.max_in_flight` | `KXED__SERVER__HTTP__MAX_IN_FLIGHT` | `4096`，范围 `1..=65536`；单实例并发处理的 HTTP 请求上限（handler 等数据库或任务入队期间一直占用名额） |
| `server.http.max_body_bytes` | `KXED__SERVER__HTTP__MAX_BODY_BYTES` | `2097152`（2MiB），范围 `1..=1073741824`；HTTP 请求体上限，超限回 413；与 `security.max_body_bytes` 取较小值，且不得小于 Livecell 上传上限 |
| `server.http.max_in_flight_body_bytes` | `KXED__SERVER__HTTP__MAX_IN_FLIGHT_BODY_BYTES` | 未设置时取 max(`67108864`（64MiB）, `max_body_bytes`, 各 `listeners.<name>.max_body_bytes`, `grpc.max_message_bytes`)，范围 `1..=68719476736`（64GiB）；全进程在途请求体内存总预算，耗尽回 503 `http_request_body_budget_exhausted` |
| `server.http.body_idle_timeout` | `KXED__SERVER__HTTP__BODY_IDLE_TIMEOUT` | `30s`，范围 `> 0` 且 `<= 1h`，不得大于 `body_timeout` |
| `server.http.body_timeout` | `KXED__SERVER__HTTP__BODY_TIMEOUT` | `5m`，范围 `> 0` 且 `<= 1h`；读取完整请求体的总时限 |
| `server.http.write_idle_timeout` | `KXED__SERVER__HTTP__WRITE_IDLE_TIMEOUT` | `60s`，范围 `> 0` 且 `<= 1h`；向客户端写响应的空闲超时 |
| `server.http.handler_timeout` | `KXED__SERVER__HTTP__HANDLER_TIMEOUT` | `30s`，范围 `> 0` 且 `<= 1h`；业务 handler 返回响应头的时限（不含读请求体耗时），超时返回 504 并断开连接、累加 `kxed_http_handler_timeout_total`；不得小于 Livecell 的 `command_timeout` 加 100ms |
| `server.http.access_log.enabled` | `KXED__SERVER__HTTP__ACCESS_LOG__ENABLED` | `true`；为每个业务请求打印一条 `target: "kxed::access"` 的访问日志（探针与 `/metrics` 不打），`route` 是路由模板，没有匹配时为 `unmatched` |
| `server.http.slow_request_threshold` | `KXED__SERVER__HTTP__SLOW_REQUEST_THRESHOLD` | `0s`（关闭），范围 `1ms..=60s`；耗时超过此阈值的业务请求打印 WARN 慢请求日志（同一路由每 10 秒最多打一条） |
| `server.http.allow_without_security` | `KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY` | `false`；设为 `true` 允许绑定非回环地址时不注册 `SecurityPlugin`（启动仍会打印 warn，详见 [SECURITY.md](../../SECURITY.md)） |
| `server.http.listeners.<name>.bind` | `KXED__SERVER__HTTP__LISTENERS__<NAME>__BIND` | 无默认回退；名称限 `[a-z0-9_]`（1..=64 字符），供 `App::http_listener` 或插件 `register_http_listener` 绑定独立 HTTP 端口，代码 `HttpListenerService::with_bind_addr` 优先 |
| `server.http.listeners.<name>.max_body_bytes` | `KXED__SERVER__HTTP__LISTENERS__<NAME>__MAX_BODY_BYTES` | 默认沿用 `server.http.max_body_bytes`，范围 `1..=1073741824`；单独覆盖该独立 HTTP 监听的单次请求体字节上限，不影响主端口，代码 `HttpListenerService::with_max_body_bytes` 优先 |
| `server.websocket.bind` | `KXED__SERVER__WEBSOCKET__BIND` | 空（默认与 HTTP 共用端口升级连接） |
| `server.websocket.read_idle_timeout` | `KXED__SERVER__WEBSOCKET__READ_IDLE_TIMEOUT` | `60s`，范围 `1s..=24h`；超时无入站帧关闭连接，服务端每 `min(15s, read_idle_timeout / 4)` 自动发 Ping 保活 |
| `server.addr_file` | `KXED__SERVER__ADDR_FILE` | `null`；配置路径后，就绪时将各监听器实际绑定的端口与 PID 以 JSON 原子写入该文件（适合绑 `:0` 随机端口时由 `AddrFile::read` 读回） |
| `server.slow_poll_threshold` | `KXED__SERVER__SLOW_POLL_THRESHOLD` | `100ms`（`0s` 关闭），范围 `1ms..=60s`；异步任务单次轮询阻塞超过该时长时，累加 `kxed_handler_slow_polls_total{surface}` 并记录 `warn`，用来定位卡住异步线程的同步调用。日志字段见表后 |
| `server.http.grpc.streaming` | `KXED__SERVER__HTTP__GRPC__STREAMING` | `false`；开启后流式 gRPC 请求不受单次 `handler_timeout`、`body_timeout` 与总 `max_body_bytes` 限制，要求开启 `server.http.h2.enabled = true` |
| `server.http.grpc.max_message_bytes` | `KXED__SERVER__HTTP__GRPC__MAX_MESSAGE_BYTES` | `4194304`（4MiB），范围 `1..=1073741824`；gRPC 单条消息体积上限（非流式超限回 413，流式超限回 `grpc-status: 8`） |
| `server.tcp.bind` | `KXED__SERVER__TCP__BIND` | `127.0.0.1:9443`；业务具名 TCP 监听器的默认地址（未调 `App::tcp` 注册时不绑定） |
| `server.tcp.listeners.<name>.bind` | `KXED__SERVER__TCP__LISTENERS__<NAME>__BIND` | 默认沿用 `server.tcp.bind`；名称限 `[a-z0-9_]`（1..=64 字符），必须有同名 `App::tcp` 注册，代码 `with_bind_addr` 优先 |
| `server.tcp.first_frame_timeout` | `KXED__SERVER__TCP__FIRST_FRAME_TIMEOUT` | `10s`，范围 `100ms..=10m`；首次调用 `Tcp::recv` 等待完整首帧的超时时间 |
| `server.tcp.read_idle_timeout` | `KXED__SERVER__TCP__READ_IDLE_TIMEOUT` | `5m`，范围 `1s..=24h`；后续调用 `Tcp::recv` 等待入站帧的空闲超时 |
| `server.udp.bind` | `KXED__SERVER__UDP__BIND` | `127.0.0.1:9444`；业务具名 UDP 监听器的默认地址（未调 `App::udp` 注册时不绑定） |
| `server.udp.listeners.<name>.bind` | `KXED__SERVER__UDP__LISTENERS__<NAME>__BIND` | 默认沿用 `server.udp.bind`；命名与注册校验规则同 TCP |
| `server.udp.idle_timeout` | `KXED__SERVER__UDP__IDLE_TIMEOUT` | `30s`，范围 `> 0` 且 `<= 1h` |
| `server.udp.max_bindings` | `KXED__SERVER__UDP__MAX_BINDINGS` | `4096`，范围 `1..=262144`；UDP 在线对端绑定表容量上限 |
| `server.connections.max` | `KXED__SERVER__CONNECTIONS__MAX` | `4096`，范围 `1..=262144`；WebSocket、业务 TCP、SSE 与流式 gRPC 共用的全进程长连接总数上限 |
| `server.connections.max_per_source` | `KXED__SERVER__CONNECTIONS__MAX_PER_SOURCE` | 未设置时取 `min(256, connections.max)`，范围 `1..=connections.max`；单个客户端 IP（IPv6 按 `/64` 网段）允许建立的长连接上限，超限回 429 `source_busy` |
| `server.shutdown.drain_delay` | `KXED__SERVER__SHUTDOWN__DRAIN_DELAY` | `5s`，范围 `0s..=120s`；收到 SIGTERM 后先让 `/readyz` 返回 503 并继续接纳请求的缓冲期，等网关摘除节点后再停止接新流量（见 [SPEC 第 13 节](SPEC.md#13-生命周期)） |
| `server.shutdown.timeout` | `KXED__SERVER__SHUTDOWN__TIMEOUT` | `12s`，范围 `1s..=300s`；插件停机总预算（覆盖 `begin_drain`、`drain` 与 `shutdown`，各子排空窗口均受总剩余时间限制） |
| `server.shutdown.http_drain` | `KXED__SERVER__SHUTDOWN__HTTP_DRAIN` | `5s`，范围 `100ms..=300s`；停止接新流量后等待在途 HTTP 请求处理完毕的窗口 |
| `server.shutdown.connection_drain` | `KXED__SERVER__SHUTDOWN__CONNECTION_DRAIN` | `3s`，范围 `0s..=300s`；与 `http_drain` 同时起算，等待长连接在途帧处理完后发送关闭帧的窗口 |
| `server.shutdown.task_drain` | `KXED__SERVER__SHUTDOWN__TASK_DRAIN` | `3s`，范围 `0s..=300s`；等待本机在途后台任务完成的最大排空窗口（受总预算扣减后置预留约束） |
| `server.connections.exempt_sources` | `KXED__SERVER__CONNECTIONS__EXEMPT_SOURCES` | `["127.0.0.0/8", "::1/128"]`；不受单来源连接数配额限制的白名单网段（走四层代理且未透传真实 IP 时需把代理网段加进来） |
| `server.management.bind` | `KXED__SERVER__MANAGEMENT__BIND` | 空；独立绑定内部运维端口以隔离 `/healthz`、`/readyz`、`/metrics`、`/stat` 与调试路由，公网暴露业务端口时必填（见 [运维端口](../../deploy/README.md#运维端口)） |
| `dispatch.timeout` | `KXED__DISPATCH__TIMEOUT` | `5s`，范围 `100ms..=10m`；`#[dispatch]` 远程函数调用超时时间，集群内必须一致 |
| `health_checks.interval` | `KXED__HEALTH_CHECKS__INTERVAL` | `10s`，范围 `100ms..=1h`；`App::health_check` 自定义就绪探测的执行间隔 |
| `health_checks.timeout` | `KXED__HEALTH_CHECKS__TIMEOUT` | `5s`，范围 `10ms..=interval`；单次自定义就绪探测超时上限 |
| `health_checks.failure_threshold` | `KXED__HEALTH_CHECKS__FAILURE_THRESHOLD` | `3`，范围 `1..=100`；连续失败多少次后将 `/readyz` 置为 503（恢复只需成功一次） |
| `config.strict` | `KXED__CONFIG__STRICT` | `true`；遇到无人认领的未知顶层配置段时拒绝启动（设为 `false` 仅打印 warn） |
| `presence.single_connection` | `KXED__PRESENCE__SINGLE_CONNECTION` | `false`；设为 `true` 时同一用户新连接上线会自动踢掉旧连接（WebSocket 关闭码 4002 `session_replaced`），集群内必须一致 |
| `presence.max_owner_routes` | `KXED__PRESENCE__MAX_OWNER_ROUTES` | `8192`，范围 `1..=262144`；单节点持有的不同在线用户路由上限，集群内必须一致 |

- 生产环境（`KXED_ENV=production` / `prod`）以 `server.role = "all"` 运行且未启用 Fabric 组网时，必须把 `server.multi_process` 显式写成 `true` 或 `false`。省略时 `config check` 与启动都报错。
- 慢轮询日志带 `surface`、`handler` 与 `elapsed_ms`。`handler` 的写法按来源区分：插件写 `<插件>/<任务或阶段>`，HTTP 写路由模板，其余写任务、事件或常驻实体名。

### 任务存储的选择顺序

如果应用注入 `App::task_store`，`about --json` 的 `task_storage` 显示 `custom`。使用内置后端时按下表选择。`not opened` 表示当前配置和声明不会打开任务队列。该命令只解析配置和注册信息，不检查数据库连通性。

| `tasks.storage.backend` | 选择顺序与失败条件 |
| --- | --- |
| `memory` | 始终使用本进程内存，即使还写了 `tasks.storage.url`。重启后记录丢失 |
| `redis` 或 `valkey` | 先用 `tasks.storage.url`，未写时取 `redis.url`。需要 `task-redis` 和有效的 [Redis 或 Valkey 地址](../../crates/runtime/docs/TASK-REDIS.md) |
| `sql` 或 `database` | 依次检查显式任务 URL、可复用的业务库、`task-sqlite` 提供的默认文件。没有可用的 SQL 地址时启动失败 |
| 未设置 | 显式任务 URL 决定后端。未设置 URL 时先尝试复用业务库，再选 `task-sqlite` 提供的 `sqlite://kxed-tasks.sqlite?mode=rwc`。两者都不具备时使用进程内存 |

要复用 `database.url`，须同时编入匹配的 SeaORM 和任务 SQL 驱动，例如 `seaorm-postgres` 与 `task-postgres`。内存 SQLite 的不同连接池无法共用同一个库。复用业务库时，如果程序未声明 `#[task]` 或 `#[on(E, durable)]`，框架只使用共享维护表，不会因此打开任务队列。需要显式打开时，设置 `tasks.storage.url`。详见[任务存储接入](../../crates/runtime/docs/TASK-STORAGE.md#facade-配置)。

### `tasks.*`

| Config key | Environment key | 默认值或合同 |
|---|---|---|
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | `true`；设为 `false` 时本节点只提交任务，不执行后台任务与 `#[dispatch]` 函数 |
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | `true`；控制本节点是否参与定时任务（Cron）调度 |
| `tasks.concurrency` | `KXED__TASKS__CONCURRENCY` | `64`，范围 `1..=4096`；本节点同时执行的后台任务并发上限 |
| `tasks.ready.items` | `KXED__TASKS__READY__ITEMS` | `1024`，范围 `1..=u32::MAX`；内存任务模式待执行队列条数上限 |
| `tasks.ready.bytes` | `KXED__TASKS__READY__BYTES` | `67108864`（64MiB），范围 `1..=u32::MAX`；内存待执行队列载荷总字节上限 |
| `tasks.scheduled.items` | `KXED__TASKS__SCHEDULED__ITEMS` | `4096`，范围 `1..=4096`（`MAX_TASK_SCHEDULED_CAPACITY_LIMIT`）；内存延时任务条数上限 |
| `tasks.scheduled.bytes` | `KXED__TASKS__SCHEDULED__BYTES` | `134217728`（128MiB），范围 `1..=u32::MAX`；内存延时任务载荷总字节上限 |
| `tasks.scheduled.horizon` | `KXED__TASKS__SCHEDULED__HORIZON` | `30d`，最大 `365d`（`MAX_TASK_SCHEDULED_HORIZON_LIMIT`）；延时任务允许推迟的最远跨度 |
| `tasks.results.items` | `KXED__TASKS__RESULTS__ITEMS` | `4096`，范围 `1..=u32::MAX`；内存模式保留的任务执行结果条数上限 |
| `tasks.results.bytes` | `KXED__TASKS__RESULTS__BYTES` | `134217728`（128MiB），范围 `1..=u32::MAX`；内存模式任务结果总字节上限 |
| `tasks.results.ttl` | `KXED__TASKS__RESULTS__TTL` | `5m`，范围 `> 0` 且 `<= 24h`；任务完成后执行结果的保留时长 |
| `tasks.idempotency.items` | `KXED__TASKS__IDEMPOTENCY__ITEMS` | `4096`，范围 `1..=u32::MAX`；内存模式幂等键记录条数上限 |
| `tasks.idempotency.key_bytes` | `KXED__TASKS__IDEMPOTENCY__KEY_BYTES` | `1048576`（1MiB），范围 `1..=u32::MAX`；内存模式幂等键总字节上限 |
| `tasks.cron.schedules` | `KXED__TASKS__CRON__SCHEDULES` | `1024`，范围 `1..=1024`；内存模式活跃定时计划上限 |
| `tasks.cron.occurrences` | `KXED__TASKS__CRON__OCCURRENCES` | `1024`，范围 `1..=1024`；内存模式已触发待结算是次上限 |
| `tasks.cron.resume_fence` | `KXED__TASKS__CRON__RESUME_FENCE` | `3s`，不低于 `1s`（`MIN_TASK_CRON_RESUME_FENCE`）；调度心跳停顿超过该时长后先冻结本地计划再向对端核对 |
| `tasks.cron.misfire_grace` | `KXED__TASKS__CRON__MISFIRE_GRACE` | `1m`（非零）；`CronMisfire::Skip` 计划落后当前时钟在此宽限期内仍补跑，超出则跳过；集群内必须一致 |
| `tasks.cron.generation` | `KXED__TASKS__CRON__GENERATION` | `0`（自动取编译时刻秒数）；回退到上一版本二进制后，库内记录的代次更高。要让旧版的 `App::cron` 计划覆盖这些记录，手动设为当前时间戳（见 [TASK 第 5 节](../../crates/runtime/docs/TASK.md#5-trigger-和-cron-occurrence)） |
| `tasks.map.child_items` | `KXED__TASKS__MAP__CHILD_ITEMS` | `4096`，范围 `1..=u32::MAX`；Map/MapReduce 全局子任务条数上限 |
| `tasks.map.child_payload_bytes` | `KXED__TASKS__MAP__CHILD_PAYLOAD_BYTES` | `134217728`（128MiB），不超过 `map.total_bytes` |
| `tasks.map.child_result_items` | `KXED__TASKS__MAP__CHILD_RESULT_ITEMS` | `4096`，范围 `1..=u32::MAX` |
| `tasks.map.child_result_bytes` | `KXED__TASKS__MAP__CHILD_RESULT_BYTES` | `134217728`（128MiB），不超过 `map.total_bytes` |
| `tasks.map.per_root_children` | `KXED__TASKS__MAP__PER_ROOT_CHILDREN` | `1024`，不超过 `map.child_items`；单个父任务可拆出的子任务数上限 |
| `tasks.map.per_root_in_flight` | `KXED__TASKS__MAP__PER_ROOT_IN_FLIGHT` | `32`，不超过 `per_root_children` 与 `tasks.concurrency`；单个父任务同时在途的子任务上限 |
| `tasks.map.per_root_bytes` | `KXED__TASKS__MAP__PER_ROOT_BYTES` | `67108864`（64MiB），不超过 `map.total_bytes` |
| `tasks.map.total_bytes` | `KXED__TASKS__MAP__TOTAL_BYTES` | `268435456`（256MiB），范围 `1..=u32::MAX`；Map/MapReduce 全局内存预算 |
| `tasks.map.reorder_window` | `KXED__TASKS__MAP__REORDER_WINDOW` | `64`，范围 `per_root_in_flight..=per_root_children` |
| `tasks.admission_timeout` | `KXED__TASKS__ADMISSION_TIMEOUT` | `1s`，范围 `> 0` 且 `<= 60s`（`MAX_TASK_ADMISSION_TIMEOUT_LIMIT`）；提交任务等待队列或存储接纳的超时上限 |
| `tasks.control_timeout` | `KXED__TASKS__CONTROL_TIMEOUT` | 未设置时取 min(`1s`, `lease_duration` / 3)；后台续租、领取、结算与跨节点查询的单次超时（见 [Task 存储合同](../../crates/runtime/docs/TASK-STORAGE.md)） |
| `tasks.remote_execute_timeout` | `KXED__TASKS__REMOTE_EXECUTE_TIMEOUT` | `5s`，最大 `24h`（`MAX_TASK_REMOTE_EXECUTE_TIMEOUT_LIMIT`）；无显式 deadline 的任务转发到远端节点执行的默认时限 |
| `tasks.slow_threshold` | `KXED__TASKS__SLOW_THRESHOLD` | `0s`（关闭），范围 `1ms..=24h`；单次任务执行超过该时长打印 WARN 慢任务日志（可用 `#[task(slow = "5s")]` 按任务覆盖） |
| `tasks.storage.backend` | `KXED__TASKS__STORAGE__BACKEND` | 默认自动选择。可选 `memory`、`sql`、`redis` 及其[别名](#任务存储的选择顺序) |
| `tasks.storage.url` | `KXED__TASKS__STORAGE__URL` | SQL 或 Redis/Valkey 地址。显式后端要求协议匹配，`memory` 忽略此值。留空时按[存储选择顺序](#任务存储的选择顺序)处理 |
| `tasks.storage.namespace` | `KXED__TASKS__STORAGE__NAMESPACE` | `kxed`（配了 `app.name`/`app.slug` 且未显式设置时默认 `<slug>`；1..=128 个字母、数字或 `._-`）；多应用共用任务库时必须隔离；集群内必须一致 |
| `tasks.storage.max_connections` | `KXED__TASKS__STORAGE__MAX_CONNECTIONS` | `4`，范围 `1..=256`；任务存储独立连接池上限 |
| `tasks.storage.startup_timeout` | `KXED__TASKS__STORAGE__STARTUP_TIMEOUT` | `10s`，范围 `> 0` 且 `<= 300s`；启动时任务存储建连、健康检查与声明名称扫描的总时限 |
| `tasks.storage.connect_timeout` | `KXED__TASKS__STORAGE__CONNECT_TIMEOUT` | `5s`，范围 `> 0` 且 `<= 300s`；单条存储连接的建连超时 |
| `tasks.storage.lease_duration` | `KXED__TASKS__STORAGE__LEASE_DURATION` | `30s`，范围 `1ms..=24h`（至少为 `control_timeout` 的 3 倍）；持久任务执行租约有效期，节点崩溃超时后由其他节点接管 |
| `tasks.storage.poll_interval` | `KXED__TASKS__STORAGE__POLL_INTERVAL` | 未设置时取 min(`100ms`, 租期 / 3)；空闲时轮询共享存储新任务与控制状态的间隔（本机提交会立即唤醒） |
| `tasks.dead_letter_retention` | `KXED__TASKS__DEAD_LETTER_RETENTION` | `7d`，范围 `1m..=365d`；标了 `#[task(dead_letter)]` 的失败死信保留时长 |
| `tasks.queues.default_concurrency` | `KXED__TASKS__QUEUES__DEFAULT_CONCURRENCY` | 未设置时跟随 `tasks.concurrency`，范围 `1..=tasks.concurrency`；未单独配额的命名队列默认并发上限 |
| `tasks.queues.<name>.concurrency` | `KXED__TASKS__QUEUES__<NAME>__CONCURRENCY` | 配置该队列时必填，范围 `1..=tasks.concurrency`（最多配 16 个已声明队列） |
| `tasks.queues.<name>.consume` | `KXED__TASKS__QUEUES__<NAME>__CONSUME` | `true`；设为 `false` 时本节点不从共享存储拉取该队列的任务 |
| `tasks.routes.<task>` | `KXED__TASKS__ROUTES__<TASK>` | 空表；将指定名称的普通任务改投到另一已声明队列（覆盖代码里的 `#[task(queue = "..")]`），各节点须配同一值（见[集群一致键](#集群一致键)） |

### `fabric.*`、`event.*` 与 `residents.*`

| Config key | Environment key | 默认值或合同 |
|---|---|---|
| `fabric.allow_process_local` | `KXED__FABRIC__ALLOW_PROCESS_LOCAL` | `[]`；集群、开启 `server.multi_process` 或拆分 `web`/`worker` 角色时允许继续使用单机本地实现的白名单（可选值：`session`、`cache`、`rate_limit`、`task_storage`、`search`、`auth`、`object_store`、`reliable_push`、`ledger`、`state_machine`、`batch_ingest`、`identity`、`domain_events`，见 [SPEC 第 3.2 节](SPEC.md#32-官方插件和请求-pipeline)） |
| `fabric.cluster.id` | `KXED__FABRIC__CLUSTER__ID` | `kxed`；集群标识名，名字相同的节点才会互相组网，集群内必须一致 |
| `fabric.cluster.bind` | `KXED__FABRIC__CLUSTER__BIND` | 空：未配 `cluster.bind` 且未配 `seeds` 时取 `127.0.0.1:0` 免冲突，配置了 `seeds` 时默认绑 `127.0.0.1:7900` |
| `fabric.cluster.advertise` | `KXED__FABRIC__CLUSTER__ADVERTISE` | 默认按 `bind`、`pod_ip` 或 `advertise_cidr` 推导；监听 `0.0.0.0` 时须由三者之一给出单播地址 |
| `fabric.gossip.bind` | `KXED__FABRIC__GOSSIP__BIND` | `null`（默认取 `cluster.bind` 同 IP 且端口号加 1，如 `127.0.0.1:7901`；cluster 端口为 `65535` 时必填） |
| `fabric.gossip.advertise` | `KXED__FABRIC__GOSSIP__ADVERTISE` | 默认按 `gossip.bind`、`pod_ip` 或 `advertise_cidr` 推导 |
| `fabric.seeds` | `KXED__FABRIC__SEEDS` | 空列表；集群内对端 gossip 地址或内网多记录域名列表（如 `["app.internal:7901"]`，静态列表含本机地址时自动跳过本机） |
| `fabric.pod_ip` | `KXED__FABRIC__POD_IP` | 空；Kubernetes 下通过 Downward API 注入 Pod 单播 IP，自动推导两个 `advertise` 地址 |
| `fabric.advertise_cidr` | `KXED__FABRIC__ADVERTISE_CIDR` | `null`；可填 `"private"`（匹配 RFC 1918 / RFC 4193 私网地址）或子网 CIDR（如 `"10.0.0.0/8"`）。监听 `0.0.0.0` 时，从本机启用的网卡里选取唯一匹配的单播地址作为 `advertise`。命中零个或多个地址时拒绝启动 |
| `fabric.discovery.mode` | `KXED__FABRIC__DISCOVERY__MODE` | `null`（省略时按 `seeds` 推导：有 `seeds` 归入 `"seeds"`，否则 `"none"`）；可选 `"none"`（显式单实例，不可配 `seeds`）、`"seeds"`（必填 `fabric.seeds`）、`"multicast"`（本机或局域网加密 UDP 组播）、`"storage"`（云 VPC 复用共享 SQL/Redis 控制表），集群内必须一致 |
| `fabric.discovery.multicast_addr` | `KXED__FABRIC__DISCOVERY__MULTICAST_ADDR` | `"239.255.77.88:7901"`；`discovery.mode = "multicast"` 使用的组播地址与非零端口，集群内必须一致 |
| `fabric.membership.backend` | `KXED__FABRIC__MEMBERSHIP__BACKEND` | `"chitchat"`；维护集群成员列表的方式：`"chitchat"`（默认，加密 UDP gossip）或 `"static"`（固定节点列表、无 UDP，适合受限网络与 StatefulSet），集群内必须一致 |
| `fabric.node_id` | `KXED__FABRIC__NODE_ID` | 空；稳定节点标识，须与 `fabric.generation` 同时省略或同时设置 |
| `fabric.generation` | `KXED__FABRIC__GENERATION` | 空；正整数，配置固定 `node_id` 时每次进程重启必须严格递增 |
| `fabric.placement.expected_nodes` | `KXED__FABRIC__PLACEMENT__EXPECTED_NODES` | 空；部署的目标节点总数，用于推导多数派 quorum。配置 `fabric.seeds` 或开启 `fabric.discovery.mode`、又没写 `fabric.placement.quorum` 时必填。集群内必须一致 |
| `fabric.placement.quorum` | `KXED__FABRIC__PLACEMENT__QUORUM` | `null`（自动按 `expected_nodes / 2 + 1` 推导，单机无 `seeds` 时为 `1`）；集群内必须一致 |
| `fabric.detector.phi_threshold` | `KXED__FABRIC__DETECTOR__PHI_THRESHOLD` | `8.0`，范围 `> 0` 且 `<= 64.0`；故障检测器判定节点失联的灵敏度阈值 |
| `fabric.detector.gossip_interval` | `KXED__FABRIC__DETECTOR__GOSSIP_INTERVAL` | `500ms`，范围 `50ms..=5s`；节点间交换成员心跳状态的周期 |
| `fabric.detector.dead_node_grace` | `KXED__FABRIC__DETECTOR__DEAD_NODE_GRACE` | `1h`，范围 `1m..=24h`；已下线节点记录的清理保留期 |
| `fabric.detector.deletion_grace` | `KXED__FABRIC__DETECTOR__DELETION_GRACE` | `15m`，范围 `1m..=dead_node_grace + 10m`（`dead_node_grace` 短于 `5m` 时须同步调小此项） |
| `event.handler_timeout` | `KXED__EVENT__HANDLER_TIMEOUT` | `30s`；进程内与全节点广播事件订阅函数的执行超时（超时取消并记 `kxed_event_handler_timeout_total{name}`；持久订阅归 Task 超时管理） |
| `event.max_hops` | `KXED__EVENT__MAX_HOPS` | `8`，范围 `1..=32`；事件链的最大跳数，超过后发布失败（见 [级联跳数](../../crates/runtime/docs/EVENT.md#级联跳数与处理超时)） |
| `fabric.session.retire_timeout` | `KXED__FABRIC__SESSION__RETIRE_TIMEOUT` | `3s`，范围 `100ms..=60s`；运行期替换旧节点连接时的排空等待上限 |
| `fabric.psk` | `KXED__FABRIC__PSK` | 空；跨机通信共享密钥（UTF-8 至少 32 字节），监听或宣告非回环地址时必填（见 [安全说明](../../SECURITY.md#fabricpsk-的安全属性)） |
| `fabric.psk_accept` | `KXED__FABRIC__PSK_ACCEPT` | 空；不停机轮换 `fabric.psk` 过渡期额外接受的第二把密钥（见 [密钥轮换](../../crates/runtime/docs/FABRIC-TRANSPORT.md#密钥轮换)） |
| `residents.hosting.enabled` | `KXED__RESIDENTS__HOSTING__ENABLED` | `true`；本节点是否承载 `#[resident]` 有状态实体 |
| `residents.capacity.instances` | `KXED__RESIDENTS__CAPACITY__INSTANCES` | `16384`，范围 `1..=262144`；单节点同时常驻内存的 Resident 实例上限，集群内必须一致 |
| `residents.capacity.mailbox` | `KXED__RESIDENTS__CAPACITY__MAILBOX` | `64`，范围 `1..=4096`；单个 Resident 实例的排队消息数上限 |
| `residents.capacity.mailbox_bytes` | `KXED__RESIDENTS__CAPACITY__MAILBOX_BYTES` | `67108864`（64MiB），范围 `65536..=1073741824`（1GiB）；全进程 Resident 消息队列总字节预算 |
| `residents.capacity.id_bytes` | `KXED__RESIDENTS__CAPACITY__ID_BYTES` | `8388608`（8MiB），范围 `256..=268435456`（256MiB）；全进程活跃 Resident ID 字符串总字节预算 |
| `residents.call_timeout` | `KXED__RESIDENTS__CALL_TIMEOUT` | `7500ms`，范围 `> 0` 且 `<= 60s`；单次 Resident 调用超时上限，集群内必须一致 |
| `residents.activate_timeout` | `KXED__RESIDENTS__ACTIVATE_TIMEOUT` | `5s`，范围 `> 0` 且 `<= 60s`；Resident 初始化激活钩子的超时上限 |
| `residents.deactivate_timeout` | `KXED__RESIDENTS__DEACTIVATE_TIMEOUT` | 未设置时取 min(`2s`, `call_timeout`, 生效停机窗口的 80% 减 `call_timeout`)，显式上限 `30s` 且 `call_timeout + deactivate_timeout` 不超过 `max(server.shutdown.timeout, 12s)` 的 80%（缺省窗口下为 `9s 600ms`） |
| `residents.idle_timeout` | `KXED__RESIDENTS__IDLE_TIMEOUT` | `5m`，最大 `24h`（`0s` 表示永不因空闲卸载）；作为未写 `idle` 属性的 `#[resident]` 默认值 |
| `residents.placement.lease_renew_interval` | `KXED__RESIDENTS__PLACEMENT__LEASE_RENEW_INTERVAL` | `500ms`，范围 `50ms..=5s`；集群内必须一致 |
| `residents.placement.lease_duration` | `KXED__RESIDENTS__PLACEMENT__LEASE_DURATION` | `3s`，范围 `<= 60s` 且 `>= 4 * lease_renew_interval`；集群内必须一致 |
| `residents.placement.claim_grace` | `KXED__RESIDENTS__PLACEMENT__CLAIM_GRACE` | `1s`，上限 `30s`；接管门控宽限期（时序约束见 [RESIDENT.md 第 6 节](../../crates/runtime/docs/RESIDENT.md#6-接管门控)），集群内必须一致 |
| `residents.placement.release_timeout` | `KXED__RESIDENTS__PLACEMENT__RELEASE_TIMEOUT` | `1s`，上限 `60s` 且小于 `call_timeout` 与接管跨度；集群内必须一致 |
| `residents.placement.max_redirects` | `KXED__RESIDENTS__PLACEMENT__MAX_REDIRECTS` | `3`，范围 `0..=8`；跨节点调用遇到归属迁移时的最大转发跳数，集群内必须一致 |
| `residents.placement.claim_concurrency` | `KXED__RESIDENTS__PLACEMENT__CLAIM_CONCURRENCY` | `4`，范围 `1..=64`；冷接管向对端发起释放探测的并发上限，集群内必须一致 |
| `residents.call_retry.max_attempts` | `KXED__RESIDENTS__CALL_RETRY__MAX_ATTEMPTS` | 节点切换等短时不可用时的总尝试次数，范围 `1..=16`。默认 `3` 包含首次调用，最多再试 2 次。`1` 表示不重试 |
| `residents.call_retry.initial_backoff` | `KXED__RESIDENTS__CALL_RETRY__INITIAL_BACKOFF` | `50ms`，范围 `1ms..=5s`；首次重试退避等待时间 |
| `residents.call_retry.max_backoff` | `KXED__RESIDENTS__CALL_RETRY__MAX_BACKOFF` | `400ms`，范围 `1ms..=30s` 且不小于 `initial_backoff` |

### 认证、会话、缓存与 Livecell（`audit.*`、`cache.*`、`session.*`、`auth.*`、`fly.*`、`livecell.*`）

| Config key | Environment key | 默认值或合同 |
|---|---|---|
| `auth.sync.mode` | `KXED__AUTH__SYNC__MODE` | 默认 `"standalone"`。启用 `auth-sync` 后可选 `"hub"` 或 `"spoke"`，见[授权同步](../../crates/plugins/docs/AUTH-SYNC.md) |
| `auth.sync.hub_peer` | `KXED__AUTH__SYNC__HUB_PEER` | 未指定时子站使用 `"hub"` 作为 Mesh 对端名 |
| `auth.sync.require_manifest_registered` | `KXED__AUTH__SYNC__REQUIRE_MANIFEST_REGISTERED` | 默认 `false`。开启后，子站在总台接受清单之前保持未就绪 |
| `audit.actor_id_type` | `KXED__AUDIT__ACTOR_ID_TYPE` | `bigint`，可选 `uuid`、`varchar`；全应用 `#[audit]` 表的操作者 ID 列类型，须与用户表主键匹配（见 [审计字段](AUDIT.md)），集群内必须一致 |
| `audit.actor_id_length` | `KXED__AUDIT__ACTOR_ID_LENGTH` | `64`，范围 `1..=255`；`actor_id_type = "varchar"` 时的列长度上限，集群内必须一致 |
| `cache.max_capacity_bytes`、`cache.max_entries` | `KXED__CACHE__MAX_CAPACITY_BYTES`、`KXED__CACHE__MAX_ENTRIES` | 普通缓存与进程内排行榜默认各有 64 MiB 权重额度，普通缓存最多 65536 项 |
| `cache.backend` | `KXED__CACHE__BACKEND` | `memory`，可选 `redis`（选 `redis` 需开启 `cache-redis` 或 `cluster-backends` 并配置 `redis.url`） |
| `cache.redis.prefix` | `KXED__CACHE__REDIS__PREFIX` | `default`（配了 `app.name`/`app.slug` 且未显式设置时默认 `<slug>`；1..=64 个可打印 ASCII，不含空白与 `:`）；Redis 缓存键前缀，集群内必须一致 |
| `cache.redis.max_value_bytes` | `KXED__CACHE__REDIS__MAX_VALUE_BYTES` | `1048576`（1MiB），范围 `1..=16777216`；单条缓存值上限，超限返回 `ValueTooLarge` 并淘汰旧值 |
| `cache.redis.generation_refresh_interval` | `KXED__CACHE__REDIS__GENERATION_REFRESH_INTERVAL` | `1s`，范围 `100ms..=60s`；跨节点同步全量清空代数（`invalidate_all`）的轮询间隔 |
| `session.expiry.kind`、`session.expiry.duration` | `KXED__SESSION__EXPIRY__KIND`、`KXED__SESSION__EXPIRY__DURATION` | 默认 `on_inactivity` 和 `24h`。按不活动时长计算到期时间 |
| `session.max_record_bytes`、`session.backend_timeout` | `KXED__SESSION__MAX_RECORD_BYTES`、`KXED__SESSION__BACKEND_TIMEOUT` | 默认 16384 字节、`5s`。Cookie 后端另有限制，见[会话](../../crates/plugins/docs/SESSION.md) |
| `session.memory.max_entries`、`session.memory.max_anonymous_entries` | `KXED__SESSION__MEMORY__MAX_ENTRIES`、`KXED__SESSION__MEMORY__MAX_ANONYMOUS_ENTRIES` | 内存后端最多 12288 条，其中匿名会话最多 4096 条 |
| `session.anonymous.ttl`、`session.always_save` | `KXED__SESSION__ANONYMOUS__TTL`、`KXED__SESSION__ALWAYS_SAVE` | 匿名记录默认保留 1 小时，默认不会强制每次保存 |
| `session.backend` | `KXED__SESSION__BACKEND` | `memory`，可选 `redis`、`database`、`cookie`（AEAD 加密客户端会话：强制密钥、拒 `plaintext`/`signed`、`max_record_bytes` 默认 `2048` 上限 `2800`；见 [Session 配置](../../crates/plugins/docs/SESSION.md#config)） |
| `session.cookie.partitioned` | `KXED__SESSION__COOKIE__PARTITIONED` | `false`；开启 CHIPS 分区 Cookie（要求同时配置 `session.cookie.same_site = "none"` 与 `session.cookie.secure = true`） |
| `session.cookie.protection.mode` | `KXED__SESSION__COOKIE__PROTECTION__MODE` | `plaintext`，可选 `signed`（防篡改签名）、`private`（加密隐藏内容）；集群内必须一致 |
| `session.cookie.protection.key` | `KXED__SESSION__COOKIE__PROTECTION__KEY` | `null`（默认从 `app.key` 自动派生）；单独指定 Cookie 保护密钥时填写，集群内必须一致 |
| `session.cookie.protection.previous_keys` | `KXED__SESSION__COOKIE__PROTECTION__PREVIOUS_KEYS` | `[]`；显式配置 `protection.key` 时的轮换旧密钥列表（最多 8 把），集群内必须一致 |
| `security.rate_limit.backend` | `KXED__SECURITY__RATE_LIMIT__BACKEND` | `memory`，可选 `redis`（需 `security-redis` 或 `cluster-backends`）；集群内必须一致 |
| `redis.url` | `KXED__REDIS__URL` | 空串（不启用连接池）；当 Session、Cache 或限流选用 `redis` 后端时必填 |
| `auth.backend`、`auth.redis_key_prefix` | `KXED__AUTH__BACKEND`、`KXED__AUTH__REDIS_KEY_PREFIX` | 状态默认保存在内存中。使用 Redis 时可指定独立键前缀 |
| `auth.anonymous_paths`、`auth.required_paths` | `KXED__AUTH__ANONYMOUS_PATHS`、`KXED__AUTH__REQUIRED_PATHS` | 均为 `[]`。按最长前缀判定匿名或必须登录 |
| `auth.passthrough_paths` | `KXED__AUTH__PASSTHROUGH_PATHS` | `[]`。匹配路径跳过凭据提取，由下游自行验证 |
| `auth.max_bearer_bytes` | `KXED__AUTH__MAX_BEARER_BYTES` | `8192`。限制 Bearer 令牌大小 |
| `auth.policies_dir`、`auth.principal_type` | `KXED__AUTH__POLICIES_DIR`、`KXED__AUTH__PRINCIPAL_TYPE` | 策略目录和主体类型均未指定。未覆盖主体类型时使用 guard 名 |
| `auth.audit_decisions` | `KXED__AUTH__AUDIT_DECISIONS` | 默认 `true`，记录授权决策 |
| `auth.default_guard` | `KXED__AUTH__DEFAULT_GUARD` | `user`；默认使用的用户认证体系名（见 [多用户体系](../../crates/plugins/docs/AUTH.md#多用户体系)） |
| `auth.default_policy` | `KXED__AUTH__DEFAULT_POLICY` | `required`；未列入匿名白名单的路由默认要求登录（见 [认证配置](../../crates/plugins/docs/AUTH.md#配置)） |
| `auth.guard_paths` | `KXED__AUTH__GUARD_PATHS__<i>__PREFIX`、`KXED__AUTH__GUARD_PATHS__<i>__GUARD` | `[]`；按路由前缀切换认证 guard 的映射列表 `{ prefix, guard }` |
| `auth.jwt.secret` | `KXED__AUTH__JWT__SECRET` | 空；单把 HS256 对称密钥的简写入口（多密钥轮换或 RS256 改用 `auth.jwt.keys`，两者不可同设） |
| `auth.guards.<guard>.stateful` | `KXED__AUTH__GUARDS__<GUARD>__STATEFUL__*` | 单独覆盖指定 guard 的有状态令牌与会话参数 |
| `auth.stateful.*` | `KXED__AUTH__STATEFUL__*` | 有状态 Token 与登录会话的有效期、闲置超时及容量设置，完整列表见 [认证配置](../../crates/plugins/docs/AUTH.md#配置) |
| `auth.stateful.remember_lifetime` | `KXED__AUTH__STATEFUL__REMEMBER_LIFETIME` | `30d`，范围 `session_lifetime..=365d`；勾选「记住我」时的登录会话有效期（期间免除闲置超时） |
| `auth.password.hash_memory_kib`、`auth.password.hash_iterations`、`auth.password.hash_parallelism` | `KXED__AUTH__PASSWORD__HASH_MEMORY_KIB` 等 | `19456`、`2`、`1`；Argon2id 密码哈希计算参数，不得超过对应的 `auth.password.max_*` |
| `fly.default_timezone` | `KXED__FLY__DEFAULT_TIMEZONE` | 可选（默认 `"UTC"`）；Fly 面板默认的业务展示时区，经 `FlyAccountPlugin` 传给 `Panel`。启动时按内置 IANA tzdb 校验，旧别名转成标准名（如 `PRC` -> `Asia/Shanghai`） |
| `fly.pinned_timezones` | `KXED__FLY__PINNED_TIMEZONES` | `[]`；Fly 顶栏时区切换器置顶展示的 IANA 时区列表（逐项校验并自动归一化去重），配置后由 `TimezoneSwitcher::from_config` 与 `Panel` 自动继承 |
| `fly.accounts.force_password_change_on_reset` | `KXED__FLY__ACCOUNTS__FORCE_PASSWORD_CHANGE_ON_RESET` | `false`。开启后重置密码要求用户改密 |
| `fly.accounts.require_totp`、`fly.accounts.protected_usernames` | `KXED__FLY__ACCOUNTS__REQUIRE_TOTP`、`KXED__FLY__ACCOUNTS__PROTECTED_USERNAMES` | 默认不强制 TOTP，受保护用户名列表为空。见 [Fly 账户](../../crates/livecell/docs/FLY.md) |
| `fly.accounts.totp_key` | `KXED__FLY__ACCOUNTS__TOTP_KEY` | 可选（64 位十六进制，即 32 字节）；`FlyAccountPlugin::seaorm` 加密两步验证密钥用，省略时从 `app.key` 自动派生 |
| `fly.accounts.previous_totp_keys` | `KXED__FLY__ACCOUNTS__PREVIOUS_TOTP_KEYS` | `[]`；显式 `totp_key` 轮换前的旧密钥列表（详见 [Fly 账户运维命令](../../crates/livecell/docs/FLY.md#账户运维命令)） |
| `fly.accounts.totp_issuer` | `KXED__FLY__ACCOUNTS__TOTP_ISSUER` | `kxed`；手机验证器 App 扫码后展示的服务名称 |
| `fly.accounts.challenge_lifetime` | `KXED__FLY__ACCOUNTS__CHALLENGE_LIFETIME` | `5m`，范围 `30s..=15m`；密码通过后等待输入两步验证码的有效期 |
| `fly.accounts.max_form_bytes` | `KXED__FLY__ACCOUNTS__MAX_FORM_BYTES` | `16384`，范围 `1024..=65536`；Fly 登录与账户表单请求体字节上限 |
| `fly.accounts.max_credential_bytes` | `KXED__FLY__ACCOUNTS__MAX_CREDENTIAL_BYTES` | `1024`，范围 `64..=4096` 且不超过 `max_form_bytes / 10`；单个密码或用户名输入字节上限 |
| `fly.accounts.tenancy` | `KXED__FLY__ACCOUNTS__TENANCY` | `"single"`；租户模式。`"single"` 只用一个默认组织，启动时没有就自动创建，并隐藏租户相关界面（见表后）。`"multi"` 开启多租户 |
| `fly.accounts.min_password_chars` | `KXED__FLY__ACCOUNTS__MIN_PASSWORD_CHARS` | 可选（默认 `12`，范围 `1..=256`）；Fly 账户开户、注册、改密与重置密码的最短字符数。低于 `12` 只能用于 `KXED_ENV=local` 且 debug 构建，否则 `config check` 与启动都报错 |
| `fly.accounts.dev_login.username`、`fly.accounts.dev_login.password` | `KXED__FLY__ACCOUNTS__DEV_LOGIN__USERNAME`、`KXED__FLY__ACCOUNTS__DEV_LOGIN__PASSWORD` | 可选（默认关闭）；打开 `/account/login` 时自动预填用户名与密码。只能用于 `KXED_ENV=local` 且 debug 构建，否则报错。`password` 登记为 `secret_keys`，`FlyDevLoginConfig` 的 `Debug` 输出显示 `[REDACTED]` |
| `fly.accounts.sso.login_url` | `KXED__FLY__ACCOUNTS__SSO__LOGIN_URL` | 可选；Spoke 未登录时跳转的总台登录地址，支持静态 URL 或 `{host}`、`{scheme}` 占位符（如 `http://{host}:18000/account/login`）。展开 `{host}` 前先按 `allowed_redirect_hosts` 校验请求主机 |
| `fly.accounts.sso.allowed_redirect_hosts` | `KXED__FLY__ACCOUNTS__SSO__ALLOWED_REDIRECT_HOSTS` | `[]`；SSO 回跳与 `{host}` 展开的白名单，支持域名、`*.example.com`、IPv4/IPv6。`KXED_ENV=local` 下还支持 CIDR（如 `192.168.0.0/16`）与 `"private"`（范围见表后），其他环境写这两种会报错 |
| `fly.accounts.sso.revocation.mode` | `KXED__FLY__ACCOUNTS__SSO__REVOCATION__MODE` | `"auto"`。启用 Mesh 时向 Hub 核对吊销，退出时请求结束 Hub 会话；未启用时只警告。`mesh` 要求 Mesh 可用，`off` 仅用于无 Mesh 的单机测试。Hub 失联时的处理见表后 |
| `livecell.command_transport` | `KXED__LIVECELL__COMMAND_TRANSPORT` | `"http"`。可选 `"websocket"`，连接尚未建立时仍使用 HTTP |
| `livecell.push_transport` | `KXED__LIVECELL__PUSH_TRANSPORT` | `"sse"`。可选 `"websocket"`、`"webtransport"`，或用 `"none"` 关闭推送。见[传输方式](../../crates/livecell/docs/LIVECELL.md#4-transport-合同) |
| `livecell.content_security_policy` | `KXED__LIVECELL__CONTENT_SECURITY_POLICY` | `REQUIRED_CSP`；Livecell 页面的默认安全头，禁止放开内联脚本或缺少 `base-uri` / `frame-ancestors` |
| `livecell.assets.local_dir` | `KXED__LIVECELL__ASSETS__LOCAL_DIR` | 空串（使用内置前端资源）；指定本地目录覆盖前端资源时目录必须存在且为 UTF-8，多节点部署时目录内容须保持一致 |
| `livecell.assets.publish_dir` | `KXED__LIVECELL__ASSETS__PUBLISH_DIR` | 空串（不导出）；指定已存在目录后，启动时自动导出带内容哈希前缀的静态资源供 CDN 托管 |
| `livecell.assets.base_url` | `KXED__LIVECELL__ASSETS__BASE_URL` | 空串（默认走 `/_livecell/assets/`）；CDN 或自定义静态前缀 URL |
| `livecell.session_cookie.secure` | `KXED__LIVECELL__SESSION_COOKIE__SECURE` | `true`；未显式配置且 `app.url` 为 `http://` 时自动省略 `Secure`，也可在本地纯 HTTP 调试时显式设为 `false` |
| `livecell.recovery.enabled` | `KXED__LIVECELL__RECOVERY__ENABLED` | `auto`，可选 `true` / `false`；节点切换或重启后，浏览器带着状态快照原地重挂页面。`auto` 在 Fabric 集群、`server.role = "web"` 或 `server.multi_process = true` 时开启。单进程 `role = "all"` 要在重启后免重载时设 `true` |
| `livecell.recovery.max_store_bytes` | `KXED__LIVECELL__RECOVERY__MAX_STORE_BYTES` | `262144`（256KiB），范围 `4096..=4194304`（4KiB..=4MiB）；单页可恢复状态快照体积上限 |
| `livecell.forward.enabled` | `KXED__LIVECELL__FORWARD__ENABLED` | `auto`，可选 `true` / `false`；多实例下将落到非持有节点的请求透明代理到页面持有节点（见 [LIVECELL.md 第 8.2 节](../../crates/livecell/docs/LIVECELL.md#82-跨节点透明代理与集群扇出)） |
| `livecell.forward.timeout` | `KXED__LIVECELL__FORWARD__TIMEOUT` | `5s`，范围 `100ms..=30s` 且须小于前端 8s 超时 |
| `livecell.forward.gone_grace` | `KXED__LIVECELL__FORWARD__GONE_GRACE` | `3s`，范围 `500ms..=60s` |
| `livecell.forward.stream_window` | `KXED__LIVECELL__FORWARD__STREAM_WINDOW` | `8`，范围 `1..=32` |
| `livecell.forward.stream_budget_bytes` | `KXED__LIVECELL__FORWARD__STREAM_BUDGET_BYTES` | `67108864`（64MiB），范围 `1048576..=536870912`（请求转发与广播扇出各用一份预算） |
| `livecell.forward.max_in_flight` | `KXED__LIVECELL__FORWARD__MAX_IN_FLIGHT` | `256`，范围 `1..=1024`；跨节点并发转发请求上限 |
| `livecell.forward.source_requests_per_second` | `KXED__LIVECELL__FORWARD__SOURCE_REQUESTS_PER_SECOND` | `32`，范围 `1..=4096`；单客户端来源每秒转发速率上限 |
| `livecell.forward.max_channels` | `KXED__LIVECELL__FORWARD__MAX_CHANNELS` | `4096`，范围 `1..=65536` |
| `livecell.forward.max_attachments` | `KXED__LIVECELL__FORWARD__MAX_ATTACHMENTS` | `4096`，范围 `1..=65536` |
| `livecell.forward.connection_idle_timeout` | `KXED__LIVECELL__FORWARD__CONNECTION_IDLE_TIMEOUT` | `30s`，范围 `5s..=300s`；连接无心跳与入站帧超过此时长后停止为页面续命 |
| `livecell.forward.max_pending_uploads` | `KXED__LIVECELL__FORWARD__MAX_PENDING_UPLOADS` | `256`，范围 `1..=4096` |
| `livecell.uploads.prefix` | `KXED__LIVECELL__UPLOADS__PREFIX` | `uploads`（禁含 `.` 或 `..` 段）；对象存储中的上传键前缀，集群内必须一致 |
| `livecell.uploads.timeout` | `KXED__LIVECELL__UPLOADS__TIMEOUT` | `10s`，范围 `1s..=300s`；单次上传写存储超时，超时回 503 加 `Retry-After` |
| `livecell.uploads.direct_max_bytes` | `KXED__LIVECELL__UPLOADS__DIRECT_MAX_BYTES` | `104857600`（100MiB），范围 `1..=5368709120`（5GiB）；浏览器直传对象存储单文件上限（见 [直传对象存储](../../crates/livecell/docs/LIVECELL.md#直传对象存储)），集群内必须一致 |
| `livecell.uploads.token_key` | `KXED__LIVECELL__UPLOADS__TOKEN_KEY` | 可选（base64，至少 32 字节），省略时从 `app.key` 派生；上传令牌签名密钥，集群内必须一致 |
| `livecell.uploads.previous_token_keys` | `KXED__LIVECELL__UPLOADS__PREVIOUS_TOKEN_KEYS` | `[]`；显式 `token_key` 轮换前的旧密钥列表，仅用于验签旧令牌，集群内必须一致 |

- `fly.accounts.tenancy = "single"` 时，隐藏顶栏租户切换器、个人账户页 Tenants 卡片、403 无权页切换租户按钮与多租户管理页。
- SSO 的 `cookie_domain` 留空时，如果 `next` 指向其他 Host，Hub 先把它改写成当前请求的 Host。改写后仍不合法就回到本 Hub 的默认落点。
- SSO 白名单里的 `"private"` 匹配 `localhost`、`127.0.0.0/8`、`::1`、RFC 1918、`100.64.0.0/10`（Tailscale 使用的网段）、IPv6 ULA 与链路本地地址。
- Hub 失联且缓存过期时，按 `on_hub_unavailable` 处理。默认 `fail_closed`，受保护页面返回 503，保留 Cookie 且不跳转。`fail_open` 则放行。
- 页面恢复的共享密钥由 `app.key` 派生。`auto` 已开启而缺少 `app.key` 时会告警，各进程改用随机密钥，跨节点恢复校验会失败。

#### 子站对账周期

[AuthSyncConfig](../../crates/plugins/src/auth/sync/mod.rs) 中的 `reconcile_interval_secs` 沿用以秒为单位的整数写法。子站默认每 30 秒对账，运行时至少间隔 1 秒。环境变量用 `KXED__AUTH__SYNC__RECONCILE_INTERVAL_SECS`，文件中按下例写入 `config/auth.toml`。

```toml
[sync]
mode = "spoke"
hub_peer = "hub"
reconcile_interval_secs = 30
require_manifest_registered = true
```

启用清单就绪检查前，确认总台已能接收子站的清单。应用入口地址随 `AppAuthzManifest` 登记。对端连接、超时和帧大小由 Mesh 管理。

### 应用间通信

[Mesh](../../crates/plugins/docs/MESH.md)在不同应用间经独立私网端口建立双向连接。`fabric.*` 管理同一应用的实例，两者的密钥、对端和地址各自配置。下表的环境变量均以 `KXED__MESH__` 开头。

| 配置键 | 默认值 | 用途与限制 |
| --- | --- | --- |
| `mesh.enabled` | `false` | 注册 `MeshPlugin` 后显式启用；启用时 `mesh.bind` 与 `mesh.peers` 不能同时为空 |
| `mesh.bind` | 未设置 | 独立私网 TCP 监听地址（`SocketAddr`），与业务 HTTP 和管理端口隔离；支持 `:0` 随机端口 |
| `mesh.listen_in_worker` | `false` | `worker` 角色默认跳过 `mesh.bind` 仅保留出站拨号；设为 `true` 时在 `worker` 角色也绑定监听 |
| `mesh.path` | `"/_mesh/v1"` | 独立监听器上的 WebSocket 精确升级路径；非匹配路径返回 `404`，非 WS GET 返回 `426` |
| `mesh.psk`、`mesh.previous_psks` | 未设置、`[]` | 启用时提供至少 32 字节的共享密钥。旧密钥只用于握手验签，支持零停机轮转 |
| `mesh.allow_peers`、`mesh.allow_ips` | `[]` | 分别限制对端 `app.slug` 与来源 IP/CIDR；`allow_ips` 在 TCP 层按内核 `peer_addr` 判定，不采信转发头 |
| `mesh.require_tls`、`mesh.tls_ca_pem` | `false`、未设置 | 强制 TLS（出站禁 `ws://`，配 `mesh.bind` 时须启用 `mesh.tls.enabled`）；按需为出站添加自定义 PEM 根证书 |
| `mesh.tls.enabled`、`mesh.tls.cert_path`、`mesh.tls.key_path` | `false`、未设置 | 独立监听器原生服务端 TLS 开关与 PEM 证书链/私钥路径；启用时两路径必填并在预检校对配对 |
| `mesh.e2e_mode` | `"preferred"` | 应用层 ChaCha20-Poly1305 端到端加密协商策略：`off`、`preferred` 或 `required` |
| `mesh.dial_timeout`、`mesh.handshake_timeout` | `"5s"` | 出站建链超时与入站可选 TLS/WS/Hello 握手总超时 |
| `mesh.heartbeat_interval`、`mesh.reconnect_backoff` | `"10s"`、`"500ms"` | 心跳周期与断线重连初始退避（Equal Jitter 指数退避上限 `30s`） |
| `mesh.default_call_timeout`、`mesh.dns_refresh_interval` | `"10s"`、`"30s"` | 默认调用/扇出期限，以及 `dial_mode = "all"` 下的周期 DNS 对账间隔 |
| `mesh.max_frame_bytes` | `65536` | 单帧允许 `1024..=65536` 字节。较大的权限清单应按协议分块 |
| `mesh.max_in_flight`、`mesh.max_connections` | `256` | 单连接在途请求上限、TCP 层并发入站连接上限 |
| `mesh.stream_initial_credits` | `32` | 新流初始可发送的帧数，必须大于零 |
| `mesh.compression_threshold_bytes` | `1024` | 达到阈值且压缩后更小时启用 Deflate 压缩（先压缩后加密），`0` 关闭 |
| `mesh.instance_id` | 未设置 | 本实例通告的标识（`1..=128` 字节可见非空白 ASCII），省略时自动生成 UUIDv4 |
| `mesh.peers.<slug>.urls`、`mesh.peers.<slug>.connections` | `[]`、`1` | 目标 `ws://`/`wss://` 地址列表与每端点并发连接数（`1..=16`） |
| `mesh.peers.<slug>.dial_mode`、`mesh.peers.<slug>.e2e_mode` | `"failover"`、未设置 | 拨号拓扑（`failover` 故障转移池或 `all` 静态 IP/DNS 全记录直连，上限 64）与按对端覆盖的 E2E 策略 |

### 存储与集成（`object_store.*`、`http_client.*`、`notify.*`、`settings.*`、`client_meta.*`、`reliable_push.*`、`ledger.*`）

| Config key | Environment key | 默认值或合同 |
|---|---|---|
| `object_store.s3.bucket` | `KXED__OBJECT_STORE__S3__BUCKET` | 必填（使用默认 S3 存储时）；桶名称，集群内必须一致 |
| `object_store.s3.region` | `KXED__OBJECT_STORE__S3__REGION` | `us-east-1`；S3 区域名，集群内必须一致 |
| `object_store.s3.endpoint` | `KXED__OBJECT_STORE__S3__ENDPOINT` | 空串（默认 AWS S3）；连接 MinIO / R2 等兼容服务时填完整 URL（填 `http://` 需同时设 `allow_http = true`），集群内必须一致 |
| `object_store.s3.access_key_id`、`object_store.s3.secret_access_key` | `KXED__OBJECT_STORE__S3__ACCESS_KEY_ID`、`..__SECRET_ACCESS_KEY` | S3 访问密钥对（自动按 `SecretString` 脱敏） |
| `object_store.s3.allow_http`、`object_store.s3.virtual_hosted_style` | `KXED__OBJECT_STORE__S3__ALLOW_HTTP`、`..__VIRTUAL_HOSTED_STYLE` | 都是 `false` |
| `object_store.s3.timeout` | `KXED__OBJECT_STORE__S3__TIMEOUT` | `10s`，范围 `1s..=300s`；单次对象存储操作（含重试）的总时限 |
| `object_store.local.root` | `KXED__OBJECT_STORE__LOCAL__ROOT` | 空；填写本地目录路径后改用本地磁盘存储（不可与 `object_store.s3` 同设；多实例使用需挂载共享盘并列入 `fabric.allow_process_local`） |
| `object_store.disks.<name>.s3.*`、`object_store.disks.<name>.local.root` | `KXED__OBJECT_STORE__DISKS__<NAME>__S3__BUCKET`、`..__LOCAL__ROOT` | 无；额外配置的具名存储盘（通过 `ctx.object_store_of("<name>")?` 取用），每个盘在 `s3` 与 `local` 中二选一 |
| `object_store.disks.<name>.mirror_to` | `KXED__OBJECT_STORE__DISKS__<NAME>__MIRROR_TO` | 空；填入另一具名盘名称后，写完本盘会同步双写到目标盘（见 [镜像](../../crates/plugins/docs/OBJECT-STORE.md#镜像)），各节点须配同一值（见[集群一致键](#集群一致键)） |
| `object_store.disks.<name>.mirror_policy` | `KXED__OBJECT_STORE__DISKS__<NAME>__MIRROR_POLICY` | `fail`，可选 `warn`；镜像写入重试 3 次仍失败时是返回 500 还是仅打印 warn（主盘均不回滚），各节点须配同一值（见[集群一致键](#集群一致键)） |
| `object_store.disks.<name>.prefix` | `KXED__OBJECT_STORE__DISKS__<NAME>__PREFIX` | 空；为该盘所有对象键自动添加目录前缀（多个具名盘可借此共用同一个 Bucket），各节点须配同一值（见[集群一致键](#集群一致键)） |
| `object_store.disks.<name>.read_only` | `KXED__OBJECT_STORE__DISKS__<NAME>__READ_ONLY` | `false`；设为 `true` 时禁止一切写入与删除操作（写操作回 500 `object_store_write_forbidden`），各节点须配同一值（见[集群一致键](#集群一致键)） |
| `object_store.default` | `KXED__OBJECT_STORE__DEFAULT` | 空；填入某个具名盘名称后，`ctx.object_store()` 默认返回该盘（不可再配顶层 `s3` 或 `local`），集群内必须一致 |
| `object_store.read_buffer_bytes` | `KXED__OBJECT_STORE__READ_BUFFER_BYTES` | `268435456`（256MiB），范围 `1048576..=4294967296`（1MiB..=4GiB）；本进程流式下载在途缓冲总上限，耗尽回 503 `object_store_busy` |
| `object_store.write_buffer_bytes` | `KXED__OBJECT_STORE__WRITE_BUFFER_BYTES` | `268435456`（256MiB），范围同上；本进程分片上传在途缓冲总上限，耗尽回 503 `object_store_busy` |
| `http_client.timeout` | `KXED__HTTP_CLIENT__TIMEOUT` | `10s`，范围 `10ms..=300s`；出站 HTTP 请求单次总超时（自动受外层请求或任务剩余期限截断） |
| `http_client.connect_timeout` | `KXED__HTTP_CLIENT__CONNECT_TIMEOUT` | `3s`，范围 `10ms..=timeout`；DNS 解析加 TCP/TLS 握手超时上限 |
| `http_client.user_agent` | `KXED__HTTP_CLIENT__USER_AGENT` | 默认为 `kxed/<crate版本>`；不能为空且须为合法 HTTP 头字符 |
| `http_client.max_in_flight` | `KXED__HTTP_CLIENT__MAX_IN_FLIGHT` | `128`，范围 `1..=65536`；本进程同时在途的出站 HTTP 请求数上限 |
| `http_client.max_in_flight_response_bytes` | `KXED__HTTP_CLIENT__MAX_IN_FLIGHT_RESPONSE_BYTES` | `268435456`（256MiB），范围 `16777216..=68719476736`（16MiB..=64GiB）；本进程正在接收的出站响应体内存总上限 |
| `http_client.only_public_targets` | `KXED__HTTP_CLIENT__ONLY_PUBLIC_TARGETS` | `false`；设为 `true` 时全局禁止访问回环、私网、链路本地等内网地址，防 SSRF |
| `notify.batch_size` | `KXED__NOTIFY__BATCH_SIZE` | `100`，范围 `1..=1000`；通知后台转发器单轮拉取的待发送条数上限 |
| `notify.delivery_concurrency` | `KXED__NOTIFY__DELIVERY_CONCURRENCY` | `8`，范围 `1..=64`；同时向多少个不同收件人并发投递（同一收件人内部保持严格顺序） |
| `notify.lease_duration` | `KXED__NOTIFY__LEASE_DURATION` | `30s`，范围 `1s..=1h`；待发通知行领取租约时长 |
| `notify.poll_interval` | `KXED__NOTIFY__POLL_INTERVAL` | `500ms`，范围 `10ms..=60s` 且短于 `notify.lease_duration` |
| `notify.max_backoff` | `KXED__NOTIFY__MAX_BACKOFF` | `1m`，范围 `notify.poll_interval..=1h`；投递失败重试的最大退避间隔 |
| `notify.max_attempts` | `KXED__NOTIFY__MAX_ATTEMPTS` | `10`，范围 `1..=1000`；超出最大尝试次数后移入通知死信表 |
| `notify.dead_letter_retention` | `KXED__NOTIFY__DEAD_LETTER_RETENTION` | `7d`，范围 `1m..=365d`；通知死信保留时长 |
| `settings.refresh_interval` | `KXED__SETTINGS__REFRESH_INTERVAL` | `5s`，范围 `10ms..=10m`。设置组和功能开关共用此刷新间隔。 |
| `client_meta.ip.database` | `KXED__CLIENT_META__IP__DATABASE` | 必填（开启 `client-meta-ip` feature 时）；本地离线 GeoIP MMDB 数据库文件路径 |
| `client_meta.ip.update.url` | `KXED__CLIENT_META__IP__UPDATE__URL` | 空串（不自动更新，按 secret 脱敏）；开启 `client-meta-update` 并注册 `HttpClientPlugin` 时定时拉取新库的下载地址 |
| `client_meta.ip.update.interval` | `KXED__CLIENT_META__IP__UPDATE__INTERVAL` | `24h`，范围 `10ms..=365d`；自动下载更新 IP 库的间隔 |
| `reliable_push.backend` | `KXED__RELIABLE_PUSH__BACKEND` | `memory`（单机内存）、`database`（别名 `sql`，需 `reliable-push-sql` feature 与 `SeaOrmPlugin`）或 `redis`（别名 `valkey`，需 `reliable-push-redis` feature 与 `RedisPlugin`） |
| `reliable_push.retention` | `KXED__RELIABLE_PUSH__RETENTION` | `1024`，范围 `1..=100000`；每个订阅主题缓存的最近事件条数，供客户端断线重连按序号补发 |
| `reliable_push.ttl` | `KXED__RELIABLE_PUSH__TTL` | `24h`，大于 `0`；保留事件日志的存活时长，过期条不再参与补发（Redis 按秒取 `EXPIRE`，至少 1 秒） |
| `reliable_push.key_prefix` | `KXED__RELIABLE_PUSH__KEY_PREFIX` | `kxed:push:`（配了 `app.name`/`app.slug` 且未显式设置时默认 `<slug>:push:`；非空）；Redis 后端键前缀 |
| `ledger.backend` | `KXED__LEDGER__BACKEND` | `memory`（默认）、`wal`（本机日志与快照）或 `sql`（需 `ledger-sql` feature 与 `SeaOrmPlugin`） |
| `ledger.wal_dir` | `KXED__LEDGER__WAL_DIR` | `./data/ledger-wal`；`ledger.backend = "wal"` 时的本地目录，不可为空 |
| `ledger.table_prefix` | `KXED__LEDGER__TABLE_PREFIX` | 未设置；SQL 后端的表名前缀，非法值在预检和启动时拒绝 |
| `ledger.batch_size` | `KXED__LEDGER__BATCH_SIZE` | `64`，范围 `1..=4096`；单分片攒批提交的请求批数上限 |
| `ledger.batch_wait` | `KXED__LEDGER__BATCH_WAIT` | `2ms`，范围 `0ms..=5s`；攒批等待窗口时长 |
| `ledger.hot_window_limit` | `KXED__LEDGER__HOT_WINDOW_LIMIT` | `100000`，范围 `0..=10000000`；单分片热窗口保留单据上限，`0` 为不限 |
| `ledger.max_linked_chain` | `KXED__LEDGER__MAX_LINKED_CHAIN` | `64`，范围 `1..=1024`；单条 `LINKED` 原子链最大笔数 |
| `domain_events.enabled` | `KXED__DOMAIN_EVENTS__ENABLED` | `true`；是否启用后台 Outbox Relay 与事件投递 |
| `domain_events.poll_interval` | `KXED__DOMAIN_EVENTS__POLL_INTERVAL` | `1s`，须大于 `0`；Outbox Relay 轮询兜底间隔 |
| `domain_events.lease_duration` | `KXED__DOMAIN_EVENTS__LEASE_DURATION` | `30s`，须大于 `0`；Outbox 行多实例抢占租约时长 |
| `domain_events.batch_size` | `KXED__DOMAIN_EVENTS__BATCH_SIZE` | `64`，须大于 `0`；单轮 Relay 抢占批大小 |
| `domain_events.relay_concurrency` | `KXED__DOMAIN_EVENTS__RELAY_CONCURRENCY` | `8`，须大于 `0`；单轮 Relay 跨顺序键分组的并发投递数（单轮内同一顺序键按 `id` 串行投递；顺序口径见[领域事件](../../crates/plugins/docs/DOMAIN-EVENTS.md)） |
| `domain_events.max_attempts` | `KXED__DOMAIN_EVENTS__MAX_ATTEMPTS` | `8`，须大于 `0`；投递失败进入死信前的最大尝试次数 |
| `domain_events.base_backoff` | `KXED__DOMAIN_EVENTS__BASE_BACKOFF` | `500ms`；失败指数退避基数 |
| `domain_events.max_backoff` | `KXED__DOMAIN_EVENTS__MAX_BACKOFF` | `60s`；失败指数退避上限 |
| `domain_events.default_replay_limit` | `KXED__DOMAIN_EVENTS__DEFAULT_REPLAY_LIMIT` | `500`，须大于 `0`；历史事件重放单次默认条数上限 |
| `domain_events.instance_id` | `KXED__DOMAIN_EVENTS__INSTANCE_ID` | 空（默认自动生成唯一租约持有者标识）；显式指定 Relay 租约持有者 ID |
| `domain_events.routes.<event_name>` | 无 | `[]`；事件名（`"*"` 匹配全部事件）到目标 `consumer_group` 与 Mesh `target_peer` 的路由表，仅支持在 `.toml` 配置文件声明 |
| `domain_events.cleanup.enabled` | `KXED__DOMAIN_EVENTS__CLEANUP__ENABLED` | `false`；是否启用领域事件三张表（Outbox / Inbox / Watermark）后台按期分批清理 |
| `domain_events.cleanup.interval` | `KXED__DOMAIN_EVENTS__CLEANUP__INTERVAL` | `5m`，须大于 `0`；两轮清理扫描之间的周期间隔 |
| `domain_events.cleanup.batch_size` | `KXED__DOMAIN_EVENTS__CLEANUP__BATCH_SIZE` | `1000`，须大于 `0`；单次删除批次的行数上限 |
| `domain_events.cleanup.max_batches_per_round` | `KXED__DOMAIN_EVENTS__CLEANUP__MAX_BATCHES_PER_ROUND` | `100`，须大于 `0`；单轮清理连续执行的最大批次数，用于限制单次持锁时长 |
| `domain_events.cleanup.batch_interval` | `KXED__DOMAIN_EVENTS__CLEANUP__BATCH_INTERVAL` | `100ms`；相邻删除批次之间的限速停顿，用于首次大积压清理时削峰 |
| `domain_events.cleanup.lease_duration` | `KXED__DOMAIN_EVENTS__CLEANUP__LEASE_DURATION` | `60s`，须大于 `0`；多实例清理互斥租约时长 |
| `domain_events.cleanup.outbox_retention` | `KXED__DOMAIN_EVENTS__CLEANUP__OUTBOX_RETENTION` | 空（不清理）；已发送 Outbox 记录保留期，只删除 `status = 'sent'`，死信与未发送永不删除 |
| `domain_events.cleanup.inbox_retention` | `KXED__DOMAIN_EVENTS__CLEANUP__INBOX_RETENTION` | 空（不清理）；已处理 Inbox 幂等记录保留期，须长于发布方最长重试与人工重放窗口 |
| `domain_events.cleanup.watermark_retention` | `KXED__DOMAIN_EVENTS__CLEANUP__WATERMARK_RETENTION` | 空（默认不清理）；长时间未更新的实体版本水位保留期，需由应用显式配置打开 |

重点配置项补充说明：

- 并发上传总流量超过 64MiB 时，按「并发上传数 × `max_body_bytes`」调大 `server.http.max_in_flight_body_bytes`。
- 调大 `server.connections.max` 时，建议同步调大 `presence.max_owner_routes`。单节点 topic 订阅关系上限自动按 `connections.max × 16` 放大，见 [LIMITS 第 1 节](LIMITS.md#1-有界资源)。
- 环境变量加载时统一转为小写，因此带大写字母或点号 `.` 的任务名与队列名只能写在 `.toml` 配置文件里。只含小写字母、数字和下划线 `_` 的名字在两处都能配。
- 监听或宣告地址离开回环时，`fabric.psk` 至少 32 字节。轮换用的 `fabric.psk_accept` 需要主密钥，也至少 32 字节，且不能与主密钥相同。见[滚动轮换](../../SECURITY.md#fabricpsk-的安全属性)。
- `auth.jwt.secret` 与 `auth.jwt.keys` 同时设置时报 `jwt.secret and jwt.keys are both set; keep jwt.secret for a single HS256 key, or move it into jwt.keys for RS256 and key rotation`。
- 复用 SQLite 业务库跑后台任务时，业务连接池与任务连接池会争用同一把文件写锁（见 [BENCH 的 S27](../../benchmark/docs/BENCH.md#39-性能面)）。写入并发高时，单独指定 `tasks.storage.url` 拆成两个库文件，或换 PostgreSQL/Redis。
- 插件的全部配置键在[各插件手册](#官方插件)中。

## 可选 feature 的配置

先从[能力表](CAPABILITIES.md)确认需要编译的特性，再检查应用实际注册的插件。内置配置中的可选开关与插件独有配置段检查方式不同。看到未认领的配置段时，先核对[配置归属](#section-的归属)，再检查拼写。

- [TLS](#tls-加密监听) · [HTTP/2](#http2) · [响应压缩](#http-响应压缩) · [静态文件](#静态文件托管)
- [OpenAPI](#openapi-接口文档) · [Procedure](#procedure-传输与跨端转发) · [遥测](#opentelemetry-遥测导出) · [调试记录](#近期请求调试记录)
- [模板](#服务端-html-模板) · [多语言](#多语言文案协商) · [设备解析](#设备与浏览器解析)
- [一次性验证码](#一次性验证码) · [业务状态机](#业务状态机) · [共识](#复制状态机与共识插件) · [预聚合](#增量预聚合引擎) · [批量写入](#高吞吐有界攒批写入) · [电子表格](#电子表格导入导出)
- [SMTP](#smtp-邮件发送) · [IMAP](#imap-邮件接收) · [POP3](#pop3-邮件接收)

### 一次性验证码

启用 `auth-otp`，注册 [OtpPlugin](../../crates/plugins/docs/OTP.md)。默认存储依赖缓存。多实例要让签发和校验访问同一个存储并用相同前缀。在 `config/otp.toml` 直接写字段，例如 `default_lifetime = "5m"`。

| 键 | 默认值 | 约束和用途 |
| --- | --- | --- |
| `otp.key_prefix` | `"kxed:otp"` | 1 至 128 字节可见 ASCII，不能含空白 |
| `otp.default_lifetime` | `"5m"` | 默认有效期，1 秒至 24 小时 |
| `otp.default_cooldown` | `"60s"` | 同一用途和目标的默认冷却时间，上限 24 小时。设为 `"0s"` 关闭默认冷却 |
| `otp.default_max_attempts` | `5` | 单条验证码允许的失败次数，`1..=100` |
| `otp.default_code_len` | `6` | 纯数字验证码位数，`4..=128` |

### 业务状态机

使用 [StateMachinePlugin](../../crates/plugins/docs/STATE-MACHINE.md) 在业务状态之间转换。`StateMachinePlugin::new()` 读取内置后端配置。使用 `StateMachinePlugin::adapter(custom)` 时，必须同时去掉配置文件和环境变量中的 `state_machine.backend`，即使写成默认值也会在预检时失败。

| 键 | 默认值 | 约束和用途 |
| --- | --- | --- |
| `state_machine.backend` | `"memory"` | 单进程内存、`"database"`（别名 `"sql"`）、`"redis"`（别名 `"valkey"`）。按后端启用对应驱动和插件 |
| `state_machine.backend_timeout` | `"5s"` | 一次存储操作的预算，`1ms..=5m` |
| `state_machine.max_history_per_entity` | `256` | 内存和 Redis 为每个实体保留的历史条数，`1..=10000` |
| `state_machine.redis_key_prefix` | `"kxed:sm"` | Redis 键前缀，1 至 128 字节，不能含空白 |

### OAuth 授权服务器

本节配置本应用签发的令牌。登录外部平台请看[第三方登录](../../crates/plugins/docs/OAUTH.md)。配置示例、客户端注册和令牌校验见[授权服务器](../../crates/plugins/docs/OAUTH-PROVIDER.md)。

| 配置键 | 默认值 | 用途 |
| --- | --- | --- |
| `oauth_provider.enabled`、`oauth_provider.backend` | `false`、`memory` | 是否启用签发服务及其存储方式 |
| `oauth_provider.redis_key_prefix` | 未设置 | 为 Redis 存储指定键前缀 |
| `oauth_provider.issuer`、`oauth_provider.path_prefix` | 空字符串、`/oauth2` | 签发方标识和端点前缀。启用时填入客户端实际访问的签发方地址 |
| `oauth_provider.revocation_status_path` | 未设置 | 可选的撤销状态查询路径 |
| `oauth_provider.allow_insecure_http` | `false` | 控制是否允许非 HTTPS 地址，开发环境按需启用 |
| `oauth_provider.access_token_format` | `jwt` | 可选择 `opaque`。单个客户端可覆盖 |
| `oauth_provider.signing_key`、`oauth_provider.previous_signing_keys` | 未设置、`[]` | 当前签名密钥和轮换期间保留的旧密钥。核对 JWK 的 `kid` |
| `oauth_provider.code_lifetime` | `60s` | 授权码有效期 |
| `oauth_provider.access_token_lifetime`、`oauth_provider.id_token_lifetime` | 各 `5m` | 访问令牌和 ID 令牌分别计时 |
| `oauth_provider.refresh_token_lifetime` | `7d` | 刷新令牌有效期 |
| `oauth_provider.device_code_lifetime`、`oauth_provider.device_poll_interval` | `10m`、`5s` | 设备码有效期与轮询间隔 |
| `oauth_provider.logout_token_lifetime`、`oauth_provider.clock_skew` | `2m`、`60s` | 登出令牌有效期和时钟偏差容忍度 |
| `oauth_provider.scopes_supported` | `openid`、`profile`、`email`、`phone`、`offline_access` | 服务端支持的权限范围。还要核对客户端允许申请的范围 |
| `oauth_provider.clients` | `[]` | 静态客户端配置。启动时写入存储，避免同时从配置和后台维护同一条记录 |
| `oauth_provider.dynamic_registration.enabled` | `false` | 动态注册另配初始访问令牌、允许的范围和授权方式 |
| `oauth_provider.protected_resource.enabled` | `false` | 启用后按资源地址与权限范围提供受保护资源元数据 |

### 页面调试条

开启 `debug-bar` 并注册 `DebugBarPlugin`。先确认环境和查看权限，再决定是否记录参数。权限、激活和查询见[调试条手册](../../crates/plugins/docs/DEBUG-BAR.md)。

| 配置键 | 默认值 | 用途 |
| --- | --- | --- |
| `debug_bar.enabled`、`debug_bar.endpoint` | `false`、`/_debug` | 是否采集并挂载路由、调试 API 和资源前缀 |
| `debug_bar.activation` | `cookie` | 通过签名 Cookie 激活，`always` 仍要求查看者获准 |
| `debug_bar.allow_anonymous_in_dev` | `false` | 开发环境可选的匿名查看权限，多个匿名请求共用同一标识 |
| `debug_bar.record_sql_params` | `false` | 是否请求记录 SQL 参数，另受环境与脱敏限制 |
| `debug_bar.max_traces`、`debug_bar.ttl` | `200`、`10m` | 当前进程保留的记录数和存活时间 |
| `debug_bar.max_bytes_per_trace` | `262144` | 单条记录的估算字节预算 |
| `debug_bar.max_spans`、`debug_bar.max_entries_per_panel` | `512`、`256` | 单条记录的 span 数和每个面板的事件数上限 |
| `debug_bar.slow_sql`、`debug_bar.duplicate_sql_threshold` | `50ms`、`3` | 标记慢查询和重复查询的阈值 |
| `debug_bar.large_html_bytes` | `262144` | 标记大 HTML 页面的字节阈值 |

### Web 服务端渲染

[Web SSR](../../crates/plugins/docs/WEB-SSR.md) 使用前端构建产物。目录、来源和路由范围要与构建参数一致。运行预算还包含等待并发名额的时间。

| 配置键 | 默认值 | 用途 |
| --- | --- | --- |
| `web_ssr.dir`、`web_ssr.origin`、`web_ssr.mount_path` | 目录和来源未指定，挂载在 `/` | 站点产物目录、站点对外来源和应用内路径，可通过构造器设置 |
| `web_ssr.max_concurrency`、`web_ssr.max_queued` | `4`、并发数的 4 倍 | 同时渲染与等待中的请求分别计数。队列上限为 `0` 时，满载即拒绝 |
| `web_ssr.render_timeout` | `2s` | 单次渲染预算。排队或执行耗尽预算返回 `504` |
| `web_ssr.pool_size` | `0` | 自动选择 JS 运行时池大小，详见[运行时隔离与限额](../../crates/plugins/docs/WEB-SSR.md) |
| `web_ssr.max_memory_bytes`、`web_ssr.max_stack_bytes` | `67108864`、`524288` | 单个运行时的内存和栈限制。调试构建未覆盖时提高栈限制 |
| `web_ssr.max_calls_per_render` | `32` | 每个页面经宿主桥调用过程的次数上限 |
| `web_ssr.dev_vite_client` | 未设置 | 开发期使用的 Vite 客户端 |
| `web_ssr.csp_nonce_header`、`web_ssr.csp_policy` | `false`、未设置 | 是否附加含 nonce 的响应策略和策略模板 |
| `web_ssr.anonymous_cache_control` | 未设置 | 设置匿名页缓存策略，已有身份、下发 Cookie 或页面自行设置时另行处理 |

### 站点挂载

[站点挂载](../../crates/plugins/docs/SITE-MOUNT.md) 按主机名从对象存储提供站点产物。缓存目录在各节点本地；主机映射由应用保存并通过注册表写入各节点。

| 配置键 | 默认值 | 用途 |
| --- | --- | --- |
| `site_mount.cache_dir` | `storage/site-cache` | 本机产物缓存目录，启动时创建，不能为空 |
| `site_mount.fallback_host` | 空 | 未登记主机名使用的兜底主机，须已在注册表登记；留空时直接返回 404 |

### 客户端分发与 Native Shell

同一应用可以同时服务[通用资源分发](../../crates/plugins/docs/DELIVERY.md)与 [Native Shell](../../crates/plugins/docs/NSH.md)。要共享分发服务，在 NSH 的构造器上开启共享。独立模式各自配置签名密钥。

| 配置键 | 默认值 | 用途 |
| --- | --- | --- |
| `delivery.prefix`、`delivery.public_base_url` | `/_delivery`、未设置 | 发布与吊销路由前缀，生成对外资源链接时的基础地址 |
| `nsh.prefix` | `/_nsh` | NSH 兼容路由前缀 |
| `nsh.web_mount_path` | 未设置 | 静态站点或开发代理的挂载位置 |
| `nsh.web_dist_dir`、`nsh.web_dev_proxy_url` | 未设置 | 选择静态产物目录或本地开发服务器 |

两个插件的签名配置沿用 `signing_key_base64` 字段。使用 `KXED__DELIVERY__SIGNING_KEY_BASE64` 或 `KXED__NSH__SIGNING_KEY_BASE64` 注入。核对清单时还要验证对应的分离签名与资源摘要，不能只检查下载请求的状态码。

### 数据库与 Redis 连接

优先区分建连、从池里取得连接、等待语句和归还连接。逐项放宽前核对连接数、上游期限与数据库负载。具名连接、读写分离和事务超时见 [SeaORM](../../crates/plugins/docs/SEAORM.md)。副本读取和断线重连见 [Redis](../../crates/plugins/docs/REDIS.md)。

| 配置键 | 默认值 | 用途 |
| --- | --- | --- |
| `database.min_connections`、`database.max_connections` | `1`、`20` | 连接池的最小和最大连接数。多实例按每个池分别计算 |
| `database.startup_timeout`、`database.acquire_timeout` | `10s`、`5s` | 启动建连与等待取得连接的期限 |
| `database.idle_timeout`、`database.max_lifetime` | `10m`、`30m` | 空闲连接和存活过久的连接回收条件 |
| `database.health_check_interval`、`database.health_check_timeout`、`database.health_check_failure_threshold` | `30s`、`2s`、`3` | 探测周期、单次期限和连续失败阈值 |
| `database.release_ping_timeout` | 未设置 | 未指定时取健康检查与取得连接期限中的较大值 |
| `database.require_writable` | `false` | 要求连接到可写节点时启用，防止写请求落到只读节点 |
| `database.sqlx_logging` | `false` | 是否启用 SQLx 日志 |
| `database.sqlite_journal_mode` | 未设置 | SQLite 日志模式。同机多进程共享数据库文件时核对 `wal` |
| `redis.pool_size` | `8` | Redis 连接池大小 |
| `redis.startup_timeout`、`redis.connect_timeout`、`redis.command_timeout` | `10s`、`5s`、`5s` | 启动、连接和命令的期限 |
| `redis.health_check_interval`、`redis.health_check_timeout`、`redis.health_check_failure_threshold` | `30s`、`2s`、`3` | 检查周期、超时与失败阈值 |
| `redis.max_command_buffer_len` | `10000` | 客户端命令缓冲区上限 |
| `redis.reconnect_max_attempts` | `0` | 默认持续尝试重连。设置有限次数时要准备处理耗尽后的停机 |
| `redis.reconnect_initial_backoff`、`redis.reconnect_max_backoff`、`redis.reconnect_backoff_base` | `100ms`、`30s`、`2` | 重连等待起点、上限和增长基数 |
| `redis.replica.lazy_connections`、`redis.replica.primary_fallback`、`redis.replica.ignore_reconnection_errors` | 均为 `true` | 启用副本读取后，分别控制按需连接、回退主节点和副本重连错误处理 |

### 检索与分析

[检索](../../crates/plugins/docs/SEARCH.md)默认从数据库查询，外部搜索引擎需要相应的编译特性和连接配置。[分析查询](../../crates/plugins/docs/ANALYTICS.md)另有结果集和执行预算。

| 配置键 | 用途 |
| --- | --- |
| `search.default_limit`、`search.max_limit` | 每次检索默认返回 20 条，配置的上限默认是 1000 条 |
| `search.postgres_text_search_config` | PostgreSQL 文本检索配置，默认 `simple` |
| `search.elasticsearch.*`、`search.opensearch.*` | 指定搜索集群、索引与认证参数 |
| `search.meilisearch.*`、`search.typesense.*` | 按所选后端设置地址、凭据与索引或集合 |
| `search.analytics.*`、`search.clickhouse.*`、`search.lake.*` | 分别配置分析连接、ClickHouse 和数据湖查询 |

### TLS 加密监听

启用 `tls` 或 `tls-ring`。

| Config key | 默认值或合同 |
|---|---|
| `server.tls.enabled` | `false` |
| `server.tls.cert_path`、`server.tls.key_path` | `enabled = true` 且未开启 `acme.enabled` 时必填；PEM 格式默认兜底证书链（首张为叶子证书）与私钥路径 |
| `server.tls.certs` | `[]`；多域名 SNI 证书列表，每项包含 `domains`（精确域名或单层泛域名 `*.example.com`）、`cert_path` 与 `key_path`，按「精确 -> 泛域名 -> 默认证书」选证并随 `reload_interval` 热重载 |
| `server.tls.client_ca_path` | `null`；可选 mTLS 客户端根 CA 证书束（PEM）。配置后，HTTP/WebSocket/TCP TLS 监听启用客户端证书双向认证，运维端口始终明文。适用于外置 WAF/CDN 回源，如 Cloudflare Authenticated Origin Pulls |
| `server.tls.http_redirect_bind` | `null`（如 `"0.0.0.0:80"`）；仅在 `enabled = true` 时生效，另开一个明文 HTTP 监听。它优先应答 `GET /.well-known/acme-challenge/<token>`，其余 `GET`/`HEAD` 校验 `Host` 后返回 `308` 跳转 HTTPS，非 `GET`/`HEAD` 返回 `400` |
| `server.tls.acme.enabled` | `false`；需同时开启 `tls-acme` feature，启用内置 ACME（HTTP-01 / DNS-01）自动签发与续期，允许省略手动 `cert_path`/`key_path` |
| `server.tls.acme.domains` | `[]`；`acme.enabled = true` 时必填，待自动签发证书的域名列表（`challenge = "http-01"` 仅支持精确域名，`challenge = "dns-01"` 支持 `*.example.com` 泛域名） |
| `server.tls.acme.email` | `null`；可选 ACME 账户联系邮箱 |
| `server.tls.acme.directory` | `"letsencrypt"`，可选 `"letsencrypt-staging"`、`"zerossl"` 或自定义 `http(s)://` ACME directory URL |
| `server.tls.acme.cache_dir` | `"acme-cache"`；持久化 ACME 账户凭证与证书缓存的目录 |
| `server.tls.acme.renew_before` | `"30d"`，范围 `1s..=365d`；证书距到期不足该时长时触发后台续期并无损热切换 |
| `server.tls.acme.challenge` | `"http-01"`，可选 `"dns-01"`；`http-01` 要求配置 `http_redirect_bind` 且拒绝泛域名，`dns-01` 无需 `http_redirect_bind` 且支持泛域名 |
| `server.tls.acme.dns.provider` | `null`；`challenge = "dns-01"` 时必填，可选 `"cloudflare"` 或 `"webhook"` |
| `server.tls.acme.dns.api_token` | `null`；支持经 `KXED__SERVER__TLS__ACME__DNS__API_TOKEN_FILE` 注入（日志与报错脱敏）；`provider = "cloudflare"` 时必填，`provider = "webhook"` 时可选（非空则附加 `Authorization: Bearer <token>`） |
| `server.tls.acme.dns.zone_id` | `null`；Cloudflare 可选 Zone ID，未填时按域名逐级自动查询 Cloudflare Zone |
| `server.tls.acme.dns.api_base_url` | `null`；Cloudflare 可选 API 基址覆盖（默认 `https://api.cloudflare.com/client/v4`，需为 `http(s)://` URL，便于测试或代理） |
| `server.tls.acme.dns.webhook_url` | `null`；`provider = "webhook"` 时必填，需为合法 `http(s)://` URL，以 `POST` JSON `{"action":"present"\|"cleanup","domain","fqdn","value"}` 写入与清理 TXT 记录 |
| `server.tls.acme.dns.propagation_wait` | `"10s"`，范围 `0s..=5m`；写入 `_acme-challenge.<domain>` TXT 记录后等待 DNS 传播再通知 ACME 校验的时长 |
| `server.tls.reload_interval` | `30s`，范围 `1s..=1h`；后台轮询证书文件变更并无损热重载的间隔 |
| `server.tls.handshake_timeout` | `10s`，范围 `100ms..=60s`；TLS 握手超时（业务 TCP 取它与 `first_frame_timeout` 的较小值） |
| `server.tls.min_version` | `"1.2"`，可选 `"1.3"` |
| `server.tls.key_exchange_policy` | `"hybrid_preferred"`，可选 `"hybrid_only"`、`"classic"`；各取值的行为见表后 |
| `server.tls.listeners.http`、`.websocket`、`.tcp` | 分别为 `true`、`true`、`false`（运维端口始终保持明文） |

`server.tls.key_exchange_policy` 的取值：

- `hybrid_preferred` 在 `tls`（aws-lc-rs）下优先协商 `X25519MLKEM768`，并保留经典 ECDHE 回退。
- `hybrid_only` 只允许混合后量子密钥交换，要求同时开启 `tls` 与 `min_version = "1.3"`。
- `classic` 只保留经典 ECDHE。

开启 TLS 后，如果没用 `tls` 构建、`min_version` 不是 `"1.3"` 或选了 `classic`，`config check` 会输出一条后量子就绪提示，不阻止启动。

### HTTP/2

启用 `http2`。

| Config key | 默认值或合同 |
|---|---|
| `server.http.h2.enabled` | `false` |
| `server.http.h2.h2c` | `false`；明文 HTTP/2（Prior Knowledge），开启时要求 `enabled = true` |
| `server.http.h2.max_concurrent_streams` | `128`，范围 `1..=1024` |
| `server.http.h2.max_header_list_size` | `16384`，范围 `1024..=16777216` |
| `server.http.h2.initial_stream_window_size` | `1048576`，范围 `65535..=16777216` |
| `server.http.h2.max_send_buffer_bytes` | `1048576`，范围 `16384..=16777216`；单条流发送缓冲上限 |
| `server.http.h2.keep_alive_interval`、`keep_alive_timeout` | 均为 `20s`，范围 `1s..=1h` |
| `server.http.h2.idle_timeout` | `60s`，范围 `1s..=24h`；连接上无活跃流持续此时长后发送 GOAWAY 关闭 |

### HTTP 响应压缩

启用 `compression`。

| Config key | 默认值或合同 |
|---|---|
| `server.http.compression.enabled` | `false` |
| `server.http.compression.min_bytes` | `1024`，范围 `32..=16777216`；小于此字节数的响应不压缩 |
| `server.http.compression.encodings` | `["gzip", "br", "zstd"]`；非空无重复子集 |
| `server.http.compression.level` | `default`，可选 `fastest`、`best` |
| `server.http.compression.content_types` | 默认压缩 `text/`、`application/json`、`application/javascript`、`application/xml`、`image/svg+xml`、`application/wasm` 前缀 |

### 静态文件托管

启用 `static-files`，环境变量下标如 `KXED__STATIC_FILES__MOUNTS__0__ROUTE`。

| Config key | 默认值或合同 |
|---|---|
| `static_files.mounts[].route` | 必填；以 `/` 开头的字面路径前缀（不能为根 `/`、不能带尾部斜杠或参数通配，不可占用保留运维路径） |
| `static_files.mounts[].dir` | 必填；本地可读目录路径，多节点部署时目录内文件须一致 |
| `static_files.mounts[].cache_control` | `public, max-age=3600`（设为空串则不自动添加该响应头） |
| `static_files.mounts[].index_html` | `false`；访问目录路径时是否自动返回目录下的 `index.html` |
| `static_files.mounts[].precompressed` | 空，可选 `gzip`、`br`、`zstd`；是否优先直发同目录预压缩好的文件 |
| `static_files.spa.dir` | 未设（不启用）；SPA 产物根目录（如 `vite build` 的 `dist`），设置即启用，目录不存在或不可读启动失败，多节点部署时目录内文件须一致 |
| `static_files.spa.index` | `index.html`；相对 `dir` 的入口文件路径，必须存在于 `dir` 内且可读，否则启动失败 |
| `static_files.spa.immutable` | `["assets/**"]`；相对 `dir`、不带前导 `/` 的 glob 列表（`*`、`?` 不跨 `/`，`**` 跨目录，大小写敏感）。命中的文件及其预压缩变体返回 `Cache-Control: public, max-age=31536000, immutable`，其余文件（含 `index.html`）返回 `no-cache` 并以 blake3 内容哈希作为 ETag。规则命中 `index` 入口时启动失败 |
| `static_files.spa.api_prefixes` | `["/_rpc", "/_livecell"]`；必须以 `/` 开头且不能为 `/`，这些前缀下未命中业务路由的请求固定返回 404，不回退 `index.html` |
| `static_files.spa.csp` | 空串；留空时对 SPA 响应写入默认 CSP（`default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data:; font-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'`），不改变业务路由全局 `default-src 'none'` |
| `static_files.spa.precompressed` | 空，可选 `gzip`、`br`、`zstd`；是否优先直发同目录预压缩好的文件 |
| `static_files.spa.clean_urls` | `false`；是否启用伪静态探测（按顺序查找 `<rel>.html` 与 `<rel>/index.html`，经符号链接边界校验） |
| `static_files.spa.fallback_extensions` | 空；允许回退到 `index` 的末段扩展名白名单（以 `.` 开头、后接 1..=15 位 ASCII 字母数字，拒绝 `.js`/`.css`/`.json`/`.wasm`/图片/字体/音视频等静态资源后缀） |
| `static_files.spa.navigation_accept_any` | `false`；为 `true` 时，`Accept` 缺失或含 `*/*` 的 `GET`/`HEAD` 访问站点根与末段不含 `.` 的路径也回退 `index`，供链接预览与广告审核爬虫使用。末段带扩展名的路径仍只认 `text/html`，`api_prefixes` 下照旧 404 |
| `static_files.spas[].route` | `/`；以 `/` 开头的字面路径前缀（不能含 `..` 或空白，非根自动去尾斜杠）；与 `static_files.spa` 合并后 `(host, route)` 必须唯一 |
| `static_files.spas[].host` | 未设；可选域名绑定（规范化为小写，不含协议/路径/端口/通配符/空白），支持不同域名挂同一 `route` |
| `static_files.spas[].dir` | 必填；该 SPA 产物根目录，不存在或不可读启动失败，多节点部署时目录内文件须一致 |
| `static_files.spas[].index` | `index.html`；相对 `dir` 的入口文件路径，必须存在于 `dir` 内且可读 |
| `static_files.spas[].immutable` | `["assets/**"]`；相对该 SPA 内部路径的 glob 列表，命中时返回 `public, max-age=31536000, immutable`（与 `static_files.spa.immutable` 规则一致） |
| `static_files.spas[].api_prefixes` | `["/_rpc", "/_livecell"]`；必须以 `/` 开头且不能为 `/`，命中时固定返回 404，不转给其他 SPA |
| `static_files.spas[].csp` | 空串；留空时写入默认 SPA CSP，不改变业务路由全局 `default-src 'none'` |
| `static_files.spas[].precompressed` | 空，可选 `gzip`、`br`、`zstd`；是否优先直发同目录预压缩好的文件 |
| `static_files.spas[].clean_urls` | `false`；是否启用伪静态探测（`<rel>.html` 与 `<rel>/index.html`） |
| `static_files.spas[].fallback_extensions` | 空；允许回退到 `index` 的末段扩展名白名单（与 `static_files.spa.fallback_extensions` 校验规则一致） |
| `static_files.spas[].navigation_accept_any` | `false`；与 `static_files.spa.navigation_accept_any` 行为一致，非根子 SPA 精确无尾斜杠路径的 308 补尾斜杠同样适用 |

- 产物在根目录且文件名带内容哈希时，`immutable` 可写 `["assets/**", "*.*.js", "chunk.*/**"]` 这类规则。
- 开启 `navigation_accept_any` 后，前端 `fetch` 访问不存在的无扩展名路径会得到 200 HTML，不是 404。

### OpenTelemetry 遥测导出

启用 `otel`。

| Config key | 默认值或合同 |
|---|---|
| `telemetry.service_name` | `otlp.enabled = true` 时必填 |
| `telemetry.otlp.enabled` | `false` |
| `telemetry.otlp.endpoint` | `http://127.0.0.1:4318`；OTLP 收集器根地址（自动拼接 `/v1/traces`、`/v1/metrics`、`/v1/logs`） |
| `telemetry.otlp.protocol` | `http/protobuf`，可选 `http/json` |
| `telemetry.otlp.timeout` | `10s`，范围 `100ms..=60s` |
| `telemetry.otlp.headers` | 空表；附加请求头（值按密钥脱敏保护） |
| `telemetry.traces.enabled` | `true` |
| `telemetry.traces.sample_ratio` | `1.0`，范围 `0..=1`；链路采样率 |
| `telemetry.metrics.enabled` | `true`；导出 HTTP 语义指标与 `/metrics` 全部指标（原 `/metrics` 端点照常工作） |
| `telemetry.metrics.interval` | `60s`，范围 `5s..=1h`；指标定期推送间隔 |
| `telemetry.logs.enabled` | `false`；是否通过 OTLP 导出业务日志（自动过滤底层传输库自身日志） |
| `telemetry.logs.level` | `info`，可选 `trace`、`debug`、`info`、`warn`、`error` |

### 服务端 HTML 模板

启用 `templates`。

| Config key | 默认值或合同 |
|---|---|
| `templates.dir` | `templates`；模板根目录，不能为空且目录必须存在，集群内必须一致 |
| `templates.sites` | 默认 `{}`。按站点覆盖模板配置，见[模板](../../crates/plugins/docs/TEMPLATES.md) |
| `templates.autoreload` | `false`；开发期设为 `true` 需同时开启 `templates-autoreload` feature，每 250ms 扫描热更新模板 |

### OpenAPI 接口文档

启用 `openapi`，见 [`crates/plugins/docs/OPENAPI.md`](../../crates/plugins/docs/OPENAPI.md)。

| Config key | 默认值或合同 |
|---|---|
| `openapi.path` | `/openapi.json`；OpenAPI JSON 描述文件的挂载路径 |
| `openapi.docs_path` | 未设置（不挂网页）；设置路径（如 `"/docs"`）后自动挂载交互式 API 文档页 |
| `openapi.title` | `API`；文档标题，不能为空 |
| `openapi.lang` | 参考页的 HTML 语言标签，省略时使用 `en` |
| `openapi.favicon` | 参考页图标地址，省略时不插入图标链接 |
| `openapi.version` | `1.0.0`；接口文档版本号，不能为空 |

### Procedure 传输与跨端转发

内置 `ProcedurePlugin`，见 [Procedure 参考](PROCEDURE.md)。

| Config key | 默认值或合同 |
|---|---|
| `rpc.min_api_version` | `1`（不可写 `0`）。显式版本低于下限时拒绝 Procedure 调用，错误码为 `rpc_upgrade_required`。REST、统一 RPC、JSON-RPC、gRPC 与 MCP 使用 `X-Kxed-Api`，WebSocket 和 TCP 使用调用帧的 `api_version`。未提供版本的客户端保持兼容。 |
| `rpc.remote` | 未设置（全部本机执行）；填入远端 `http://` 或 `https://` 地址并开启 `procedure-client` feature 后，非本地前缀的调用自动转发过去 |
| `rpc.local` | `[]`；配置了 `rpc.remote` 时保留在本机执行的名称前缀列表（如 `["fs."]`），无匹配 procedure 时报 `rpc_placement_conflict` |

### 近期请求调试记录

启用 `inspect`，见 [`crates/plugins/docs/INSPECT.md`](../../crates/plugins/docs/INSPECT.md)。

| Config key | 默认值或合同 |
|---|---|
| `inspect.enabled` | 未设置时 debug 构建默认开启、release 构建默认关闭（release 需显式写 `true` 才在运维端口挂载 `/inspect/requests`） |
| `inspect.max_entries` | `1000`，范围 `1..=10000`；内存环形缓冲区最多保留的最近请求条数 |

### 多语言文案协商

启用 `i18n`，`livecell` 已自动包含，见 [`crates/plugins/docs/I18N.md`](../../crates/plugins/docs/I18N.md)。

| Config key | 默认值或合同 |
|---|---|
| `i18n.dir` | `locales`；存放 `<locale>/*.ftl` 翻译文件的根目录（仅注册 `I18nPlugin` 时生效；只用 `LivecellPlugin` 时请勿配置此项，改用 `with_messages`），集群内必须一致 |
| `i18n.default_locale` | `en`；请求语言未命中支持列表时的回退默认语言，集群内必须一致 |
| `i18n.supported` | `["en"]`；全应用统一支持的语言标签列表（必须包含 `default_locale`），集群内必须一致 |
| `i18n.cookie_name`、`i18n.auto_reload` | 未设置 Cookie 名，文件自动重载默认关闭。语言协商与回退见[多语言](../../crates/plugins/docs/I18N.md) |
| `i18n.db.refresh_interval` | 启用 `i18n-db` 后，数据库文案默认每 `60s` 刷新 |
| `i18n.sites` | 默认 `{}`。按站点覆盖语言配置 |
| `i18n.negotiation` | `"accept_language"`；语言协商策略：`accept_language`（默认，向后兼容）、`default_first`（忽略 `Accept-Language`，仅认路径/Query、Cookie 与用户偏好，否则回退 `default_locale`）或 `explicit_only`（仅认路径/Query 与显式 Cookie，否则严格使用 `default_locale`） |

### 复制状态机与共识插件

启用 `consensus`，见 [`crates/plugins/docs/CONSENSUS.md`](../../crates/plugins/docs/CONSENSUS.md)。

| Config key | 默认值或合同 |
|---|---|
| `consensus.mode` | `"standalone"`；运行模式：`"standalone"`（单机零配置直通）或 `"cluster"`（多节点 Raft 集群） |
| `consensus.node_id` | `1`；本节点稳定数字 ID（必须 `>= 1`） |
| `consensus.listen_addr` | `null`；共识节点间私网 TCP 监听地址，`cluster` 模式必填 |
| `consensus.peers` | `[]`；对等节点列表 `[{ id, addr }]`，不可包含自身或重复 ID |
| `consensus.data_dir` | `null`；顺序追加 WAL 与快照目录；`cluster` 模式未注入自定义 `LogStore` 时必填 |
| `consensus.psk` | 默认 `null`。`cluster` 模式必须提供非空预共享密钥，单机模式可省略，显式提供时也不能为空。`config show` 脱敏显示 |
| `consensus.heartbeat_interval` | `"100ms"`；Leader 心跳发送间隔（必须 `> 0`） |
| `consensus.election_timeout_min` | `"300ms"`；最小随机选举超时（必须大于 `heartbeat_interval`） |
| `consensus.election_timeout_max` | `"600ms"`；最大随机选举超时（必须 `>= election_timeout_min`） |
| `consensus.snapshot_threshold` | `1000`；触发自动快照压缩的已应用日志条数（`0` 关闭自动快照） |
| `consensus.snapshot_chunk_bytes` | `262144`；大快照流式传输分片大小，范围 `1..=8388608` |
| `consensus.max_batch_size` | `256`；单次批量日志复制与组提交条数上限，范围 `1..=65536` |
| `consensus.rpc_timeout` | `"1s"`；单次节点间共识 RPC 超时（必须 `> 0`） |
| `consensus.proposal_timeout` | `"5s"`；客户端写提案与 ReadIndex 线性一致读超时（必须 `> 0`） |
| `consensus.dedup_capacity` | `10000`；客户端 `(client_id, request_seq)` 幂等去重表容量上限（最大 `1000000`） |

### 增量预聚合引擎

启用 `rollups`，见 [`crates/plugins/docs/ROLLUPS.md`](../../crates/plugins/docs/ROLLUPS.md)。

| Config key | 默认值或合同 |
|---|---|
| `rollups.table_prefix` | `"kxed_"`；账本表名前缀（最多 32 字节，仅允许 `[a-z0-9_]` 且非空时以字母开头） |
| `rollups.tick_interval` | `"5m"`；实时刻度间隔，范围 `1s..=1h` |
| `rollups.offset_duration` | `"15s"`；刻度过后延迟开轮偏移，范围 `0s..=tick_interval` |
| `rollups.rescan_hour` | `3`；每晚自动重扫纠偏的 UTC 小时，范围 `0..=23` |
| `rollups.rescan_days` | `9`；每晚自动重扫覆盖的近 N 天，范围 `1..=90` |
| `rollups.max_rows_per_tx` | `20000`；单写事务最多写入的汇总变更行数，范围 `1..=200000` |
| `rollups.max_recompute_bytes` | `67108864`（64MiB）；单批切片重算估算内存上限，范围 `4096..=2147483648` |
| `rollups.mark_retention` | `"48h"`；待重算切片标记的保留时长，范围 `1m..=30d` |
| `rollups.mark_lookback` | `"2m"`；读取待重算标记时向水位线前多看的时长，范围 `0s..=1h` |
| `rollups.gc_lifetime` | `"10m"`；快照 GC 保留窗口，范围 `2m..=7d` |
| `rollups.rebuild_delay` | `"10m"`；排期按天重算时的延迟保护时长，范围 `0s..=1h` |
| `rollups.crash_pause_duration` | `"24h"`；单日连续崩溃触发熔断后的暂停时长，范围 `1m..=7d` |
| `rollups.crash_limit` | `3`；单日连续崩溃熔断阈值，范围 `1..=100` |
| `rollups.write_guard_mode` | `"warn"`；来源表写入护栏模式，可选 `"off"`、`"warn"`、`"enforce"` |
| `rollups.tidb_as_of_enabled` | `true`；TiDB 后端是否启用 `AS OF TIMESTAMP` 历史快照读 |
| `rollups.scheduler_enabled` | `true`；服务进程是否启动后台刻度与按天工作循环 |

### 电子表格导入导出

启用 `spreadsheet`，见 [`crates/plugins/docs/SPREADSHEET.md`](../../crates/plugins/docs/SPREADSHEET.md)。

| Config key | 默认值或合同 |
|---|---|
| `spreadsheet.max_sync_bytes` | `2097152`（2MiB）；同步导入允许的最大源文件字节数，范围 `1024..=67108864` |
| `spreadsheet.max_sync_rows` | `1000`；同步导入允许的最大数据行数，范围 `1..=max_import_rows` |
| `spreadsheet.max_decompressed_bytes` | `67108864`（64MiB）；XLSX/ODS 压缩容器解压总字节上限，范围 `65536..=1073741824` |
| `spreadsheet.max_compression_ratio` | `100`；压缩容器允许的最大解压倍率，须 `>= 2` |
| `spreadsheet.max_columns` | `256`；单张工作表允许读取的最大列数，范围 `1..=1024` |
| `spreadsheet.max_import_rows` | `100000`；单次完整读取允许的最大数据行数，须 `>= max_sync_rows` |
| `spreadsheet.max_export_rows` | `10000`；同步流式导出允许的最大行数，须 `>= 1` |
| `spreadsheet.batch_size` | `200`；批量导入每批提交的行数，范围 `1..=10000` |
| `spreadsheet.export_page_size` | `500`；游标分页流式导出每页拉取的记录数，范围 `1..=10000` |
| `spreadsheet.write_bom` | `true`；CSV 输出是否写入 UTF-8 BOM |
| `spreadsheet.sanitize_formulas` | `true`；文本单元格是否默认启用公式注入防护 |
| `spreadsheet.download_url_lifetime` | `"1h"`；异步产物与错误回执签名下载链接有效期，范围 `1s..=7d` |

### SMTP 邮件发送

启用 `mail` 并注册 [MailPlugin](../../crates/plugins/docs/MAIL.md)。三个协议共用 `config/mail.toml` 时，分别写在 `[smtp]`、`[imap]` 和 `[pop3]` 表中。若拆为 `config/mail/smtp.toml` 等文件，直接写字段。文件路径已提供配置段前缀。

| 配置键 | 默认值与限制 |
|---|---|
| `mail.smtp.smtp_host` | `"127.0.0.1"`。SMTP 服务器主机名或 IP（1..=255 可见 ASCII） |
| `mail.smtp.smtp_port` | `587`。SMTP 服务器端口，范围 `1..=65535` |
| `mail.smtp.username` | 未设置。SMTP 认证用户名，须与 `mail.smtp.password` 或 `mail.smtp.oauth2_access_token` 配套 |
| `mail.smtp.password` | 未设置。SMTP 认证密码，环境变量为 `KXED__MAIL__SMTP__PASSWORD`。按 `SecretString` 脱敏，禁含 CR/LF/NUL |
| `mail.smtp.auth_mechanism` | `"password"`。SMTP 认证机制，可选 `"password"`（PLAIN/LOGIN）或 `"xoauth2"` |
| `mail.smtp.oauth2_access_token` | 未设置。SMTP XOAUTH2 访问令牌（`SecretString`），`auth_mechanism = "xoauth2"` 时必填 |
| `mail.smtp.from_address` | 未设置。默认发件人邮箱，未设时每封 `MailMessage` 须显式指定发件人 |
| `mail.smtp.from_name` | 未设置。默认发件人展示名，仅在同时配置 `mail.smtp.from_address` 时有效 |
| `mail.smtp.tls_mode` | `"starttls"`。SMTP TLS 加密模式，可选 `"starttls"`、`"implicit"`、`"none"` |
| `mail.smtp.allow_insecure_plaintext` | `false`。设为 `true` 才允许向非回环地址使用 `tls_mode = "none"` |
| `mail.smtp.connect_timeout` | `"5s"`。建立 TCP/TLS 连接与启动探测超时，范围 `100ms..=5m` |
| `mail.smtp.send_timeout` | `"30s"`。单封邮件发送总超时，范围 `connect_timeout..=10m` |
| `mail.smtp.max_recipients` | `50`。单封邮件允许的最大收件人总数（`to + cc + bcc`），范围 `1..=1000` |
| `mail.smtp.max_attachment_bytes` | `20971520`（20MiB）。单封邮件附件总字节上限，范围 `0..=104857600`（`0` 禁止附件） |
| `mail.smtp.pool_max_connections` | `10`。SMTP 连接池最大并发连接数，范围 `1..=256` |
| `mail.smtp.pool_min_idle_connections` | `0`。SMTP 连接池最小空闲连接数，须 `<= pool_max_connections` |
| `mail.smtp.pool_idle_timeout` | `"60s"`。SMTP 空闲连接回收前的最长闲置时间，范围 `1s..=1h` |
| `mail.smtp.verify_on_startup` | `false`。是否在插件 `ready` 阶段发起 SMTP NOOP 连通性校验 |
| `mail.smtp.helo_domain` | 未设置。自定义 EHLO/HELO 域名（1..=255 非空白字符） |

### IMAP 邮件接收

启用 `mail-imap`，用 `ctx.imap()?` 收取邮件。环境变量示例为 `KXED__MAIL__IMAP__HOST`。

| 配置键 | 默认值与限制 |
|---|---|
| `mail.imap.host` | `"127.0.0.1"`。IMAP 服务器主机名或 IP（1..=255 可见 ASCII） |
| `mail.imap.port` | `993`。IMAP 服务器端口，范围 `1..=65535` |
| `mail.imap.username` | 未设置。IMAP 认证用户名，配置密码或 OAuth2 令牌时必填 |
| `mail.imap.password` | 未设置。IMAP `LOGIN` 密码（`SecretString`，与 `oauth2_token` 互斥） |
| `mail.imap.oauth2_token` | 未设置。IMAP `AUTHENTICATE XOAUTH2` 令牌（`SecretString`，与 `password` 互斥） |
| `mail.imap.tls_mode` | `"implicit"`。TLS 加密模式，可选 `"implicit"`、`"starttls"`、`"none"`（默认只准回环地址） |
| `mail.imap.allow_insecure_plaintext` | `false`。设为 `true` 才允许向非回环地址使用 `tls_mode = "none"` |
| `mail.imap.connect_timeout` | `"5s"`。建立 TCP/TLS 连接与启动探测超时，范围 `100ms..=5m` |
| `mail.imap.operation_timeout` | `"30s"`。单次 IMAP 命令执行总超时，范围 `connect_timeout..=10m` |
| `mail.imap.idle_timeout` | `"29m"`。单轮 `IDLE` 推送等待超时，范围 `1s..=29m` |
| `mail.imap.max_message_bytes` | `26214400`（25MiB）。单封邮件最大原始字节数，范围 `1..=104857600` |
| `mail.imap.max_fetch_batch` | `50`。`fetch_since_uid` 单批拉取邮件上限，范围 `1..=500` |
| `mail.imap.verify_on_startup` | `false`。是否在插件 `ready` 阶段发起 IMAP `NOOP` 连通性校验 |

### POP3 邮件接收

启用 `mail-pop3`，用 `ctx.pop3()?` 收取邮件。环境变量示例为 `KXED__MAIL__POP3__HOST`。

| 配置键 | 默认值与限制 |
|---|---|
| `mail.pop3.host` | `"127.0.0.1"`。POP3 服务器主机名或 IP（1..=255 可见 ASCII） |
| `mail.pop3.port` | `995`。POP3 服务器端口，范围 `1..=65535` |
| `mail.pop3.username` | 未设置。POP3 认证用户名，配置密码或 OAuth2 令牌时必填 |
| `mail.pop3.password` | 未设置。POP3 `USER/PASS` 密码（`SecretString`，与 `oauth2_token` 互斥） |
| `mail.pop3.oauth2_token` | 未设置。POP3 `AUTH XOAUTH2` 令牌（`SecretString`，与 `password` 互斥） |
| `mail.pop3.tls_mode` | `"implicit"`。TLS 加密模式，可选 `"implicit"`、`"starttls"`（STLS）、`"none"`（默认只准回环地址） |
| `mail.pop3.allow_insecure_plaintext` | `false`。设为 `true` 才允许向非回环地址使用 `tls_mode = "none"` |
| `mail.pop3.connect_timeout` | `"5s"`。建立 TCP/TLS 连接与启动探测超时，范围 `100ms..=5m` |
| `mail.pop3.operation_timeout` | `"30s"`。单次 POP3 命令执行总超时，范围 `connect_timeout..=10m` |
| `mail.pop3.max_message_bytes` | `20971520`（20MiB）。单封邮件最大原始字节数，超限在 `LIST` 阶段提前拒绝，范围 `1..=20971520` |
| `mail.pop3.max_fetch_batch` | `50`。`fetch_new_since` 单批拉取邮件上限，范围 `1..=1000` |
| `mail.pop3.verify_on_startup` | `false`。是否在插件 `ready` 阶段发起 POP3 `NOOP` 连通性校验 |

### 设备与浏览器解析

启用 `client-meta-device` / `client-meta-update`，见 [`crates/plugins/docs/DEVICE.md`](../../crates/plugins/docs/DEVICE.md)。

| Config key | 默认值或合同 |
|---|---|
| `client_meta.device.rules_path` | 未设置；外部 JSON 规则快照文件路径，未配时仅使用内置默认规则 |
| `client_meta.device.max_ua_bytes` | `1024`；单条 User-Agent 送入正则匹配前的截断字节上限，范围 `64..=16384` |
| `client_meta.device.cache_capacity` | `16384`；进程内有界 LRU 解析缓存容量，范围 `0..=1000000`（`0` 关闭缓存） |
| `client_meta.device.builtin_fallback` | `true`；加载外部规则后未命中的维度是否回退内置默认规则 |
| `client_meta.device.update.url` | 空串；外部规则快照热更新地址（按敏感凭据脱敏，须以 `https://` 或 `http://` 开头） |
| `client_meta.device.update.interval` | `"24h"`；后台轮询拉取外部规则间隔，范围 `10ms..=365d` |
| `client_meta.device.update.timeout` | `"30s"`；单次拉取外部规则快照的 HTTP 超时，范围 `100ms..=5m` |
| `client_meta.device.update.sha256` | 未设置；可选 64 位十六进制 SHA-256 校验值，不匹配的快照将被拒绝 |
| `client_meta.device.update.max_rules_bytes` | `16777216`（16MiB）；远程规则快照允许的最大响应体字节数，范围 `1024..=67108864`（64MiB） |

### 高吞吐有界攒批写入

启用 `batch-ingest` / `batch-ingest-redis`，见 [`crates/plugins/docs/BATCH-INGEST.md`](../../crates/plugins/docs/BATCH-INGEST.md)。

| Config key | 默认值或合同 |
|---|---|
| `batch_ingest.backend` | `"memory"`；缓冲后端，可选 `"memory"`（进程内内存）、`"disk_spool"`（本地磁盘 Spool）或 `"redis"`（需 `batch-ingest-redis`） |
| `batch_ingest.max_batch_items` | `500`；单批最大条目数触发阈值，范围 `1..=100000` |
| `batch_ingest.max_batch_bytes` | `1048576`（1MiB）；单批最大估算字节触发阈值，范围 `64..=268435456` |
| `batch_ingest.flush_interval` | `"500ms"`；最长等待刷批周期，范围 `1ms..=5m` |
| `batch_ingest.max_buffered_items` | `10000`；内存管道缓冲条目上限，范围 `max_batch_items..=10000000` |
| `batch_ingest.max_buffered_bytes` | `33554432`（32MiB）；内存管道缓冲字节上限，范围 `max_batch_bytes..=2147483648` |
| `batch_ingest.backpressure` | `"reject"`；队列满载背压策略，可选 `"reject"`（立即拒绝）或 `"wait"`（限时等待） |
| `batch_ingest.wait_timeout` | `"5s"`；`backpressure = "wait"` 时的最长等待时长，范围 `1ms..=5m` |
| `batch_ingest.max_retries` | `3`；整批落盘瞬态失败最大重试次数，范围 `0..=20` |
| `batch_ingest.initial_backoff` | `"100ms"`；失败重试初始退避时长，范围 `0ms..=1m` |
| `batch_ingest.max_backoff` | `"5s"`；失败重试最大退避时长，范围 `initial_backoff..=10m` |
| `batch_ingest.isolate_poisoned` | `true`；批量永久失败时是否二分拆批隔离毒丸条目并转入死信回调 |
| `batch_ingest.dead_letter_policy` | `"log_and_drop"`；无死信接收器时对不可恢复条目的处理策略，可选 `"log_and_drop"`（记错并确认）或 `"require_sink"`（启动预检强制配置死信且 Redis 拒绝无死信 `XACK`） |
| `batch_ingest.drain_timeout` | `"15s"`；停机排空阶段等待剩余内存缓冲刷盘的最大时长，范围 `100ms..=10m` |
| `batch_ingest.redis_key_prefix` | `"kxed:batch_ingest:"`（配了 `app.name`/`app.slug` 且未显式设置时默认 `"<slug>:batch_ingest:"`）；Redis Streams 键前缀（1..=128 字节无空白） |
| `batch_ingest.redis_stream_max_len` | `100000`；Redis Streams 近似保留条数上限，范围 `1..=10000000` |
| `batch_ingest.redis_consumer_group` | `"kxed-batch-ingest"`；Redis Streams 消费者组名称（1..=64 字节无空白） |
| `batch_ingest.redis_claim_idle_timeout` | `"30s"`；消费者故障后 `XAUTOCLAIM` 接管挂起消息的闲置超时，范围 `100ms..=1h` |
| `batch_ingest.redis_poll_interval` | `"100ms"`；Redis 消费者拉取轮询间隔，范围 `10ms..=30s` |

选择 `disk_spool` 后，在每条管道的 [BatchPipelineOptions](../../crates/plugins/src/batch_ingest/config/options.rs) 里提供 `DiskSpoolOptions` 和持久目录，并为记录配置编解码器。默认采用 JSONL。使用 SQLite WAL 还要启用 `seaorm-sqlite` 并指定 `DiskSpoolMode::Sqlite`。

磁盘追加会等到写入完成。内存水位、`wait_timeout` 和调用者的截止时间都不能限制磁盘用量或这次写入的等待时间。为目录单独设置容量告警，重启后先检查积压。下游按业务标识去重，详见[磁盘恢复与部分确认](../../crates/plugins/docs/BATCH-INGEST.md)。

## 资产与代理

Livecell 前端静态资产在插件构建阶段解析一次，本地覆盖目录优先于编译内置资产：

- 所有静态资产 URL 都带内容哈希，浏览器按 `immutable` 长期缓存。用 `livecell.assets.local_dir` 替换本地文件后哈希随之改变，浏览器不会读到旧文件。
- 磁盘文件只在进程启动时读取一次，更新覆盖文件后需重启进程。集群各节点的覆盖目录内容必须一致。
- 只有框架已登记的资产逻辑路径会参与本地文件读取。浏览器发来的 URL 路径不会拼接成磁盘路径，因此无法穿越目录。

跨节点透明代理的并发与按源限流细节见 [LIVECELL.md 第 8.2 节](../../crates/livecell/docs/LIVECELL.md#82-跨节点透明代理与集群扇出)。

## 校验与错误

配置有问题时，加载与校验立即报错并拒绝启动，不会回退到其他值继续运行：

- 配置键只从 `KXED__*` 环境变量读取，不带前缀的普通环境变量（如 `PORT`、`POD_IP`、`NODE_ID`）一律忽略。
- 被读取的配置段里出现拼错的未知字段、越界数值或空的必填密钥时，拒绝启动。错误提示只打印配置键名、文件来源与期望类型，不打印填错的敏感值。
- Rust 的 `#[serde(tag = "...")]` 枚举反序列化时会绕过外层未知字段检查。业务自定义此类配置枚举时加上 `#[serde(deny_unknown_fields)]`，枚举内部拼错的字段才会报错。
- 多实例绑定 `0.0.0.0` 时，其他节点必须知道可拨号的地址。设置 `fabric.cluster.advertise`、`fabric.pod_ip` 或 `fabric.advertise_cidr` 之一。`gossip` 同理。
- `fabric.seeds` 填入域名时，启动期只校验格式，不等 DNS。运行期在后台并发解析，每轮限时 5 秒，入网后每 60 秒刷新一次。解析失败计入 `kxed_fabric_seed_resolve_failure_total`。
- 每条 Cron 计划每轮最多推进 32 次到期触发（`cron_catch_up_limit`），这个值不能配置。

## 官方插件

配置只覆盖插件声明的配置段。跨站应用的后台链接由 `AppAuthzManifest.admin_url` 随[授权清单](../../crates/plugins/docs/AUTH-SYNC.md)登记。要调整侧栏入口时，核对发布清单的应用和读取清单的总台。

各官方插件的完整参数表维护在 [官方插件总表](../../crates/plugins/docs/README.md) 对应的插件文档中。例如统一身份的 `identity.*` 见[身份插件的顶层配置键](../../crates/plugins/docs/IDENTITY.md#顶层配置键)。下表汇总最常改动的跨站安全、可信代理与数据库读写分离配置：

| Config key | 默认值 | 作用说明 | 详细文档 |
|---|---|---|---|
| `security.cors.allow_origins` | `[]` | 允许跨域访问的前端 Origin 列表（最多 128 项；填 `["*"]` 时不可同时开启 `allow_credentials`） | [HTTP 安全](../../crates/plugins/docs/HTTP-SECURITY.md) |
| `security.cors.exempt_path_prefixes` | `[]` | 跳过 CORS 的非根路径前缀，最多 64 项，按路径段匹配，无法规范化时不豁免。命中后不添加 `Vary: Origin` 和 `Access-Control-Allow-*`，适用于带内容哈希的静态目录。启用 `WebSsrPlugin` 时自动豁免其静态子目录 | [HTTP 安全](../../crates/plugins/docs/HTTP-SECURITY.md) |
| `security.cors.exempt_paths` | `[]` | 跳过 CORS 的非根规范精确路径，最多 64 项。仅精确匹配，命中后不添加 `Vary: Origin` 和 `Access-Control-Allow-*`，适用于 `/sw.js`、`/manifest.webmanifest` 等根目录静态单文件（启用 `WebSsrPlugin` 时自动豁免） | [HTTP 安全](../../crates/plugins/docs/HTTP-SECURITY.md) |
| `security.cors.allow_credentials` | `false` | 跨域请求是否允许携带 Cookie 与认证头（返回 `Access-Control-Allow-Credentials: true`） | [HTTP 安全](../../crates/plugins/docs/HTTP-SECURITY.md) |
| `security.cors.allow_headers` | `["accept", "authorization", "content-type", "x-csrf-token"]` | 跨域预检允许的请求头白名单（不支持 `*`，配置后整体替换默认列表） | [HTTP 安全](../../crates/plugins/docs/HTTP-SECURITY.md) |
| `security.cors.enforce_websocket_origin` | `true` | 校验 WebSocket 握手 `Origin` 必须与 `Host` 同源或命中 `allow_origins`，缺失或不匹配回 403 | [HTTP 安全](../../crates/plugins/docs/HTTP-SECURITY.md) |
| `security.cors.websocket_origin_exempt_paths` | `[]` | 豁免 WebSocket `Origin` 校验的非根规范精确路径列表（最多 64 项，仅精确匹配） | [HTTP 安全](../../crates/plugins/docs/HTTP-SECURITY.md) |
| `security.csrf.enabled` | `true` | 基于现代浏览器 `Sec-Fetch-Site` 与 `Origin` 头自动拦截跨站写请求（无需表单隐藏 token，反向代理须保留原始 `Host` 头） | [HTTP 安全](../../crates/plugins/docs/HTTP-SECURITY.md) |
| `security.rate_limit.routes` | `[]` | 按路由前缀定制分档限流 `{ path_prefix, requests_per_second/minute/hour, burst, on_backend_failure? }`（最多 32 档），集群内必须一致 | [HTTP 安全](../../crates/plugins/docs/HTTP-SECURITY.md) |
| 限流识别键来源 | 客户端 IP | 如需按 API Key 或请求头限流，可在代码调 `SecurityPlugin::with_rate_limit_key` 自定义提取闭包 | [HTTP 安全](../../crates/plugins/docs/HTTP-SECURITY.md#来源-key-与限流) |
| `security.rate_limit.backend_timeout` | `"100ms"` | Redis 共享限流每次判定的超时上限（范围 `1ms..=5s`），超时按 `on_backend_failure` 处置 | [HTTP 安全](../../crates/plugins/docs/HTTP-SECURITY.md#集群共享限流) |
| `security.rate_limit.on_backend_failure` | `"local"` | Redis 共享 HTTP 限流故障/超时时的降级策略：`local`（退回本机同额度限流，连续失败自动短路并定时试探恢复）或 `reject`（503）；防爆破 `RateLimiter` 仍严格 fail-closed | [HTTP 安全](../../crates/plugins/docs/HTTP-SECURITY.md#集群共享限流) |
| `security.trusted_proxy.policy` | `unset` | 客户端真实 IP 采信策略：`peer` 只看直连 IP，`forwarded_headers` 从代理转发头还原真实 IP（公网绑定时必填其一） | [HTTP 安全](../../crates/plugins/docs/HTTP-SECURITY.md) |
| `security.trusted_proxy.cidrs` | `[]` | 可信反向代理网段列表（最多 1024 项，仅 `policy = "forwarded_headers"` 时可设，从右向左剥除可信代理还原真实 `ClientIp`） | [SECURITY.md](../../SECURITY.md) |
| `security.trusted_proxy.trust_forwarded_host` | `false` | 是否在命中可信代理时采信经校验的 `X-Forwarded-Host` 作为对外权威主机（默认关闭、严格 fail-closed，仅 `policy = "forwarded_headers"` 可开启） | [CDN 契约](../../deploy/CDN-REVERSE-PROXY-CONTRACT.md) |
| `security.trusted_proxy.origin_secrets` | `[]` | 多值回源校验密钥列表（最多 16 项，支持与 `origin_secret` 并存实现零停机轮换，配合 `origin_secret_header` 使用） | [CDN 契约](../../deploy/CDN-REVERSE-PROXY-CONTRACT.md) |
| `security.trusted_hosts` | `[]` | 允许访问的 `Host` 域名白名单（支持精确域名或 `*.example.com`），不匹配回 400 `http_host_denied` | [HTTP 安全](../../crates/plugins/docs/HTTP-SECURITY.md#host-白名单) |
| `security.https_redirect.enabled` | `false` | 开启后将明文 HTTP 的 GET/HEAD 请求 308 重定向到 `https://`，其余明文写方法回 400 `http_https_required` | [HTTP 安全](../../crates/plugins/docs/HTTP-SECURITY.md#https-跳转) |
| `security.headers.hsts_on_http` | `false` | 是否允许在明文 HTTP 响应上也下发 HSTS（默认遵守 RFC 6797 仅在 HTTPS 响应下发） | [HTTP 安全](../../crates/plugins/docs/HTTP-SECURITY.md) |
| `security.headers.csp_preset` | `null`（等价 `strict`） | 全站默认 CSP 预设模板（`strict` / `ssr` / `miniapp`），未显式配置 `content_security_policy` 时生效 | [HTTP 安全](../../crates/plugins/docs/HTTP-SECURITY.md) |
| `security.headers.content_security_policy` | 见 README | 显式全局默认 CSP 响应头（优先于 `csp_preset` 与插件代码预设；若具体路由如 Livecell 已自带 CSP 头则优先保留路由自带值） | [HTTP 安全](../../crates/plugins/docs/HTTP-SECURITY.md) |
| `database.auto_migrate` | `all` | 启动期自动迁移的角色策略（`AutoMigrateMode`）：`all` 全角色执行、`worker_only` 仅 `all`/`worker` 执行（`web` 跳过主库与具名库 DDL）、`off` 服务进程均跳过改由 `migrate up` 独占执行；不影响 CLI 迁移命令 | [SeaORM](../../crates/plugins/docs/SEAORM.md#业务表迁移) |
| `database.statement_timeout` | `30s` | 单条 SQL 语句服务端执行超时（PostgreSQL 设 `statement_timeout`，MySQL/TiDB 设 `max_execution_time`，`null` 关闭） | [SeaORM](../../crates/plugins/docs/SEAORM.md) |
| `database.slow_statement_threshold` | `0s` | 慢 SQL 日志阈值（`0s` 关闭，范围 `1ms..=1m`，超过时记录 SQL 形状但不打印绑定参数值） | [SeaORM](../../crates/plugins/docs/SEAORM.md#慢语句与数据库指标) |
| `database.slow_statement_level` | `warn` | 慢 SQL 日志级别（可选 `trace`、`debug`、`info`、`warn`、`error`） | [SeaORM](../../crates/plugins/docs/SEAORM.md#慢语句与数据库指标) |
| `database.connections.<name>.url` | 无 | 配置额外的具名数据库连接池（业务代码通过 `ctx.db_of(name)` 获取） | [SeaORM](../../crates/plugins/docs/SEAORM.md#具名连接) |
| `database.read_connection` | 无 | 指定某个具名连接作为只读从库，调 `ctx.read_db()` 读取。同一请求调过主库 `ctx.db()` 后，之后的读取也走主库，避免读到从库的旧数据 | [SeaORM](../../crates/plugins/docs/SEAORM.md#读写分离) |
| `search.engine` | `database` | 全文检索引擎（设为 `memory` 且多实例部署时需列入 `fabric.allow_process_local`） | [检索与分析](../../crates/plugins/docs/SEARCH.md) |

常见跨层配合提示：

- 开启 `forwarded_headers` 后，框架按 `X-Forwarded-For` -> `Forwarded` -> `X-Real-IP` 顺序还原唯一 `ClientIp`，限流、连接配额与登录审计都用这个地址。
- 应用绑在 `127.0.0.1`、由本机 Nginx 反代，却保持 `policy = "unset"` 时，所有外部用户共用 `127.0.0.1` 的限流桶。启动会打印 warn 提醒。
- 上传大文件时按最小限制排查。依次检查[前置网关](../../deploy/k8s/README.md)、`server.http.max_body_bytes`、`security.max_body_bytes` 和 `LivecellLimits::max_upload_bytes`。后三项默认均为 2 MiB。
- 仓库内演示工程各自声明独立配置段，例如 [fly-tenant](../../examples/fly-tenant/README.md) 使用 `fly_tenant.seed_password`（`KXED__FLY_TENANT__SEED_PASSWORD`，仅 `db seed` 命令读取）。
