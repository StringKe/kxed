# 配置参考

本文维护框架配置的来源、优先级、默认值和校验边界。初次配置应用见 [上手教程](GUIDE.md#7-配置)，部署操作见 [部署指南](../deploy/README.md)。

`ConfigLoader` 使用 `config-rs`、`dotenvy`、`serde_ignored` 与 `secrecy`，一次性构造不可变 `ConfigRepository`。框架、官方 plugin 和业务 plugin 都实现 `ConfigSection`，以 namespace 提供默认值、typed deserialization 和启动期 `validate()`；每个 namespace 只有一个完整 schema owner，不能用多个 partial section 分别消费同一 namespace。解析结果按 Rust type 缓存为 `Arc<T>`。`AppCtx::config<T>()` 与 `Running::config<T>()` 读取同一个 Repository。

## 来源与优先级

覆盖优先级从低到高固定为：

```text
ConfigLoader::with_default
-> <config-dir>/**/*.toml
-> <config-dir>/environments/<environment>/**/*.toml
-> <root>/.env
-> <root>/.env.<environment>
-> process KXED__* environment
-> ConfigLoader::with_override
```

各层之间表逐层合并，数组与标量整值覆盖：高层写出的数组（包括空数组 `[]`）替换低层与 section 默认值里的整个数组，不按下标合并。每层与每个 section 默认值按值树一次载入，加载时间与条目数成线性。

默认 `root` 是当前目录，`config-dir` 是 `config`，`environment` 是 `local`。`KXED_CONFIG_DIR` 和 `KXED_ENV` 选择它们，优先级从高到低是 builder 的 `config_dir`、`environment` 显式值、进程环境变量、`<root>/.env` 里的同名键、默认值。`.env.<environment>` 由 environment 决定，所以它不能再写这两个键，出现时以 `ConfigError::EnvironmentSelector` 拒绝启动。

| 条件 | 行为 |
|---|---|
| 默认的 `config` 目录不存在 | 视为没有配置文件 |
| `config_dir` 或 `KXED_CONFIG_DIR` 显式选择的目录不存在或不是目录 | `ConfigError::MissingConfigDir`，启动失败 |
| environment 由 builder、进程 `KXED_ENV` 或 `.env` 的 `KXED_ENV` 显式选择，config-dir 存在，但 `environments/<environment>` 目录与 `<root>/.env.<environment>` 文件都不存在 | `ConfigError::MissingEnvironment`（`config environment "<env>" selected but <path> does not exist`），拼错的 `KXED_ENV` 因此在启动时暴露 |
| 默认的 `local`，或 `ConfigLoader::testing()` 固定的 `test` | 不检查对应目录是否存在 |
| config-dir 整个不存在 | environment 只作为标签，不检查 |
| dotenv 文件里不以 `KXED__` 开头的键（如 `RUST_LOG`、`DATABASE_URL`），选择器 `KXED_ENV`、`KXED_CONFIG_DIR` 除外 | 不读取、不报错，键名列入启动日志的 `dotenv_ignored` |

`ConfigLoader::testing()` 固定 environment 为 `test`，默认不读取文件、dotenv 或 process environment。文件相对路径形成 namespace：`config/server.toml` 映射 `server`，`config/plugins/mail.toml` 映射 `plugins.mail`。同一层内按 namespace 段数从少到多合并，段数相同按路径排序，因此 `config/plugins/mail.toml` 覆盖 `config/plugins.toml` 里 `[mail]` 表的同名 key，未覆盖的 key 保留。符号链接按目标读取，namespace 取链接所在路径；名字以 `.` 开头的文件和目录不读取，因此 Kubernetes Secret 与 ConfigMap 可以整卷挂载为 config-dir（其 `..data` 与 `..<时间戳>` 目录被跳过）。悬空符号链接与目录环使加载失败。

没有任何 `ConfigSection` 认领的顶层 namespace 默认让启动失败。例如拼错第一段的 `KXED__SERVR__HTTP__BIND` 不属于任何 schema，放行就会带着默认值静默运行。`App::start()` 在全部 plugin boot 完成后用 `ConfigRepository::unclaimed_namespaces()` 枚举这类 namespace，以 `ConfigError::UnclaimedNamespaces`（`config namespaces have no schema owner: <list>; fix the key or set config.strict = false`）失败并回滚已启动的 plugin。文件、`.env`、进程环境与 override 写入的 namespace 一律适用。

- 业务 section 要在 `App::start` 之前经 `RuntimeConfig::repository().section::<T>()` 读取，或由 plugin 在 build 期读取，namespace 才算已认领。
- `ConfigRepository::get::<T>(path)` 读过的路径也算已认领；同一张表里拼错的兄弟键仍被报出。
- 点分 namespace（`plugins.mail`）只认领自己的子树，`plugins.mial` 这类同级拼错按完整路径报告。
- `config.strict = false`（`KXED__CONFIG__STRICT=false`）时改为每个 namespace 写一条 `target: "kxed::config"` 的 warn，不拒绝启动。
- 这项检查不覆盖已认领 namespace 内部的 unknown field，那条路径仍按[校验与错误](#校验与错误)fail closed，不受 `config.strict` 影响。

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

同样的信息经 `ConfigRepository::sources() -> &ConfigSources` 读取。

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
| `server.public.enabled` | `KXED__SERVER__PUBLIC__ENABLED` | `true` |
| `server.http.bind` | `KXED__SERVER__HTTP__BIND` | `127.0.0.1:8080` |
| `server.http.max_in_flight` | `KXED__SERVER__HTTP__MAX_IN_FLIGHT` | `4096`，范围 1..=65536；名额覆盖整个 handler，handler 在 Task 准入排队（最长 `tasks.admission_timeout`）或等待 SeaORM 连接池时仍占着名额，下游变慢时先耗尽的是这个上限 |
| `server.http.max_body_bytes` | `KXED__SERVER__HTTP__MAX_BODY_BYTES` | `2097152`（2MiB），范围 1..=1073741824；全部 HTTP 路由的请求体字节上限，含直接读 `Body` 流的 handler，超限返回 413；与 `security.body_limit_bytes` 同时存在时取较小值；装载 Livecell 时小于 `LivecellLimits::max_upload_bytes` 则启动失败 |
| `server.http.body_idle_timeout` | `KXED__SERVER__HTTP__BODY_IDLE_TIMEOUT` | `30s`，范围大于 0 且不超过 `1h`，不大于 `body_timeout` |
| `server.http.body_timeout` | `KXED__SERVER__HTTP__BODY_TIMEOUT` | `5m`，范围大于 0 且不超过 `1h` |
| `server.http.write_idle_timeout` | `KXED__SERVER__HTTP__WRITE_IDLE_TIMEOUT` | `60s`，范围大于 0 且不超过 `1h` |
| `server.http.handler_timeout` | `KXED__SERVER__HTTP__HANDLER_TIMEOUT` | `30s`，范围大于 0 且不超过 `1h`；从准入起算到 handler 返回响应头，等待请求体的时间不计入。到期返回 504 并带 `connection: close`，handler 可能已执行；经 `kxed_core::DeadlineSetCookie` 登记的 Set-Cookie 仍随 504 下发；计入 `kxed_http_handler_timeout_total` |
| `server.websocket.bind` | `KXED__SERVER__WEBSOCKET__BIND` | 空，使用 HTTP upgrade |
| `server.websocket.read_idle_timeout` | `KXED__SERVER__WEBSOCKET__READ_IDLE_TIMEOUT` | `60s`，范围 `1s`..=`24h`；任何入站帧都重置计时，到期关闭连接；服务端每 `min(15s, read_idle_timeout / 4)` 发一次 Ping；计入 `kxed_connection_read_timeout_total{protocol="websocket",reason="read_idle"}` |
| `server.tcp.bind` | `KXED__SERVER__TCP__BIND` | `127.0.0.1:9443`；没有注册 `on_tcp` 时不绑定 |
| `server.tcp.first_frame_timeout` | `KXED__SERVER__TCP__FIRST_FRAME_TIMEOUT` | `10s`，范围 `100ms`..=`10m`；只在 handler 调用 `Tcp::recv` 等待第一帧时计时，到期关闭连接，`recv` 返回 `None` |
| `server.tcp.read_idle_timeout` | `KXED__SERVER__TCP__READ_IDLE_TIMEOUT` | `5m`，范围 `1s`..=`24h`；只在 handler 调用 `Tcp::recv` 等待入站数据时计时，到期关闭连接；两项计入 `kxed_connection_read_timeout_total{protocol="tcp",reason="first_frame"\|"read_idle"}` |
| `server.udp.bind` | `KXED__SERVER__UDP__BIND` | `127.0.0.1:9444`；没有注册 `on_udp` 时不绑定 |
| `server.udp.idle_timeout` | `KXED__SERVER__UDP__IDLE_TIMEOUT` | `30s`，范围大于 0 且不超过 `1h` |
| `server.udp.max_bindings` | `KXED__SERVER__UDP__MAX_BINDINGS` | `4096`，范围 1..=262144；UDP Presence binding 上限，当前值见 `kxed_udp_binding_limit` 与 `kxed_udp_bindings`，超限拒绝计入 `kxed_udp_binding_admission_reject_total{reason}` |
| `server.connections.max` | `KXED__SERVER__CONNECTIONS__MAX` | `4096`，范围 1..=262144；WebSocket 与业务 TCP 共用的全进程连接上限，满时 upgrade 返回 503，见 `kxed_connection_limit` 与 `kxed_connections_open`。它不调整 Presence 的单进程 route 上限 `presence.max_owner_routes`，调大连接数时按需一并调大 |
| `server.connections.max_per_source` | `KXED__SERVER__CONNECTIONS__MAX_PER_SOURCE` | 未设置时取 `min(256, connections.max)`；显式设置时范围 1..=`connections.max`。IPv4 按单个地址、IPv6 按 /64 计数；超额时 WebSocket upgrade 返回 429，业务 TCP 直接关闭连接，计入 `kxed_connection_admission_reject_total{reason="source_busy"}` |
| `server.connections.exempt_sources` | `KXED__SERVER__CONNECTIONS__EXEMPT_SOURCES` | `["127.0.0.0/8", "::1/128"]`；IP 或 CIDR 列表，来自这些网段的连接不受按来源配额约束。经反向代理或 L4 负载均衡接入时，所有连接都来自代理地址，必须把代理网段写进来；错误只报键名与下标，不回显取值 |
| `server.management.bind` | `KXED__SERVER__MANAGEMENT__BIND` | 空，配置时独立绑定运维端口，将 `/healthz`、`/readyz`、`/metrics` 与公网业务端口物理隔离；未配置且 HTTP 绑定在 loopback 之外时，启动写 warn 提示运维端点在业务端口上无认证公开 |
| `dispatch.timeout` | `KXED__DISPATCH__TIMEOUT` | `5s`，范围 `100ms`..=`10m`；`#[dispatch]` 调用方的期限，执行侧按本机同一配置截断，所以集群内各进程必须一致；收到解不开或 identity、version 与本机不符的调用时按 schema mismatch 返回 503（确定未执行），计入 `kxed_dispatch_schema_mismatch_total{reason="decode"\|"identity"\|"version"}` |
| `config.strict` | `KXED__CONFIG__STRICT` | `true`；未认领的 namespace 让启动失败，`false` 时只写 warn，见[来源与优先级](#来源与优先级) |
| `presence.single_connection` | `KXED__PRESENCE__SINGLE_CONNECTION` | `false`；`true` 时每个进程的 `PresencePlugin` 在 `start` 打开单登录，同一 uid 的新 bind 关闭其余连接，同一份配置保证全部进程一致；`presence` 段的未知键让启动失败 |
| `presence.max_owner_routes` | `KXED__PRESENCE__MAX_OWNER_ROUTES` | `8192`，范围 1..=262144；单进程持有的 canonical route（不同 uid）上限，超过时新 uid 的 `bind` 返回 `Busy`。接收端用同一个值校验对端快照的 count，超过时拒收整份快照，所以集群内全部进程必须配置相同的值 |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | `true`；为 `false` 时本进程不执行 Task，也不作为 `#[dispatch]` 的执行进程 |
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | `true`；显式内存模式的 Cron 在进程间交接 seen 窗口计入 `kxed_task_cron_seen_transfer_total{outcome="applied"\|"stale"\|"unknown"\|"failed"}`，放置面不可用而推迟的判定计入 `kxed_task_cron_placement_unavailable_total` |
| `tasks.concurrency` | `KXED__TASKS__CONCURRENCY` | `64`，范围 1..=4096 |
| `tasks.ready.items` | `KXED__TASKS__READY__ITEMS` | `1024`，范围 1..=`u32::MAX` |
| `tasks.ready.bytes` | `KXED__TASKS__READY__BYTES` | `67108864`（64MiB），范围 1..=`u32::MAX`，按 encoded payload 的精确长度计费 |
| `tasks.scheduled.items` | `KXED__TASKS__SCHEDULED__ITEMS` | `4096`，范围 1..=`kxed::MAX_TASK_SCHEDULED_CAPACITY_LIMIT`（当前 4096） |
| `tasks.scheduled.bytes` | `KXED__TASKS__SCHEDULED__BYTES` | `134217728`（128MiB），范围 1..=`u32::MAX`，按 encoded payload 的精确长度计费 |
| `tasks.scheduled.horizon` | `KXED__TASKS__SCHEDULED__HORIZON` | `30d`，大于 0、不超过 `kxed::MAX_TASK_SCHEDULED_HORIZON_LIMIT`（365d）且 Instant/SystemTime 加法不溢出 |
| `tasks.results.items` | `KXED__TASKS__RESULTS__ITEMS` | `4096`，范围 1..=`u32::MAX` |
| `tasks.results.bytes` | `KXED__TASKS__RESULTS__BYTES` | `134217728`（128MiB），范围 1..=`u32::MAX`，按 encoded result 的精确长度计费 |
| `tasks.results.ttl` | `KXED__TASKS__RESULTS__TTL` | `5m`，大于 0 且不超过 `24h` |
| `tasks.idempotency.items` | `KXED__TASKS__IDEMPOTENCY__ITEMS` | `4096`，范围 1..=`u32::MAX`，仅 fresh keyed Task 计费 |
| `tasks.idempotency.key_bytes` | `KXED__TASKS__IDEMPOTENCY__KEY_BYTES` | `1048576`（1MiB），范围 1..=`u32::MAX`，按 idempotency key UTF-8 精确长度计费 |
| `tasks.cron.schedules` | `KXED__TASKS__CRON__SCHEDULES` | `1024`，范围 1..=1024 |
| `tasks.cron.occurrences` | `KXED__TASKS__CRON__OCCURRENCES` | `1024`，范围 1..=1024 |
| `tasks.cron.resume_fence` | `KXED__TASKS__CRON__RESUME_FENCE` | `3s`，不低于 `kxed::MIN_TASK_CRON_RESUME_FENCE`（1s）；调度器 1s 心跳间隔超过它即判定本进程停摆，全部 schedule 先失效再向对端探针确认 |
| `tasks.map.child_items` | `KXED__TASKS__MAP__CHILD_ITEMS` | `4096`，范围 1..=`u32::MAX` |
| `tasks.map.child_payload_bytes` | `KXED__TASKS__MAP__CHILD_PAYLOAD_BYTES` | `134217728`（128MiB），范围 1..=`u32::MAX` 且不超过 `map.total_bytes` |
| `tasks.map.child_result_items` | `KXED__TASKS__MAP__CHILD_RESULT_ITEMS` | `4096`，范围 1..=`u32::MAX` |
| `tasks.map.child_result_bytes` | `KXED__TASKS__MAP__CHILD_RESULT_BYTES` | `134217728`（128MiB），范围 1..=`u32::MAX` 且不超过 `map.total_bytes` |
| `tasks.map.per_root_children` | `KXED__TASKS__MAP__PER_ROOT_CHILDREN` | `1024`，范围 1..=`u32::MAX` 且不超过 `map.child_items` |
| `tasks.map.per_root_in_flight` | `KXED__TASKS__MAP__PER_ROOT_IN_FLIGHT` | `32`，范围 1..=`u32::MAX`，且不超过 `map.per_root_children` 与 `tasks.concurrency` |
| `tasks.map.per_root_bytes` | `KXED__TASKS__MAP__PER_ROOT_BYTES` | `67108864`（64MiB），范围 1..=`u32::MAX` 且不超过 `map.total_bytes` |
| `tasks.map.total_bytes` | `KXED__TASKS__MAP__TOTAL_BYTES` | `268435456`（256MiB），范围 1..=`u32::MAX` |
| `tasks.map.reorder_window` | `KXED__TASKS__MAP__REORDER_WINDOW` | `64`，范围 `map.per_root_in_flight`..=`map.per_root_children` |
| `tasks.admission_timeout` | `KXED__TASKS__ADMISSION_TIMEOUT` | `1s`，大于 0 且不超过 `kxed::MAX_TASK_ADMISSION_TIMEOUT_LIMIT`（60s） |
| `tasks.control_timeout` | `KXED__TASKS__CONTROL_TIMEOUT` | `1s`，大于 0、能转换为当前平台可表示的 `Instant` deadline 且不超过 `tasks.storage.lease_duration` 的三分之一；就是 [Task 存储合同](../capabilities/task/STORAGE.md) 里的 `control_deadline`：持久 Task 的单次后台存储调用（续租、领取、开始与重试检查点、终态提交、Cron 扫描与推进、图协调写入、关联取消、结果批量读取与停机 release）以它为期限，超时按 `Unavailable` 重试，慢盘下是最先撞到的期限；同时约束无参的 `TaskService::drain`/`shutdown`、跨进程 status/result/cancel 的单次 ask 期限，以及退出时远端 tracker join 的下限；不截断 lifecycle 给的退出窗口 |
| `tasks.remote_execute_timeout` | `KXED__TASKS__REMOTE_EXECUTE_TIMEOUT` | `5s`，大于 0 且不超过 `kxed::MAX_TASK_REMOTE_EXECUTE_TIMEOUT_LIMIT`（24h）；只在任务既没有 deadline 也没有声明 attempt 超时时使用：协调端等待远端应答的时限先取 attempt 超时，其次取 deadline 的剩余时间；接收端执行 handler 的时限取 context deadline 与请求携带的 attempt 期限中较早的一个 |
| `tasks.storage.url` | `KXED__TASKS__STORAGE__URL` | `sqlite://kxed-tasks.sqlite?mode=rwc`，最多 8192 字节；SQL 对应驱动或 `task-redis` 支持 `redis://`、`valkey://`，TLS 追加 `task-redis-rustls`；见 [存储运行要求](../capabilities/task/REDIS.md)。scheme 受支持但本次构建没开对应 feature 时启动报 `TaskStoreError::FeatureDisabled`，错误写出 kxed-task feature 与 facade feature 名（如 `task-postgres`、`task-mysql`、`task-redis-rustls`）；不认识的 scheme 报 `UnsupportedBackend`。应用没有任何 Task 声明时默认 assembly 不打开 Task 存储 |
| `tasks.storage.namespace` | `KXED__TASKS__STORAGE__NAMESPACE` | `kxed`，1..=128 个 ASCII 字母、数字或 `._-` |
| `tasks.storage.max_connections` | `KXED__TASKS__STORAGE__MAX_CONNECTIONS` | `4`，范围 1..=256 |
| `tasks.storage.startup_timeout` | `KXED__TASKS__STORAGE__STARTUP_TIMEOUT` | `10s`，大于 0 且不超过 300s；覆盖自建连接的初始化与健康检查，也是注入存储在 start 时健康检查的预算 |
| `tasks.storage.connect_timeout` | `KXED__TASKS__STORAGE__CONNECT_TIMEOUT` | `5s`，大于 0 且不超过 300s |
| `tasks.storage.lease_duration` | `KXED__TASKS__STORAGE__LEASE_DURATION` | `30s`，范围 1ms 到 24h；持久 TaskService 要求至少为 `tasks.control_timeout` 的三倍 |
| `tasks.storage.poll_interval` | `KXED__TASKS__STORAGE__POLL_INTERVAL` | `100ms`，大于 0 且不超过租期的三分之一；约束空闲存储扫描和控制状态轮询，本机接纳或执行槽位释放会立即唤醒领取；执行中的任务和已确认的 linked 取消监听不按它轮询，取消与终态经完成提示发现，提示丢失时由续租或租期兜底查询发现 |
| `tasks.storage.allow_process_local_in_cluster` | `KXED__TASKS__STORAGE__ALLOW_PROCESS_LOCAL_IN_CLUSTER` | `false`；进程处于集群而 `tasks.storage.url` 是相对路径或内存 SQLite 时，每个进程各有一份 Task 队列与结果，框架写一次 warn 并把 `kxed_task_storage_degraded` 置 1；`true` 表示显式承认这种按进程分裂，不写 warn，gauge 保持 0 |
| `fabric.cluster_id` | `KXED__FABRIC__CLUSTER_ID` | `kxed` |
| `fabric.cluster.bind` | `KXED__FABRIC__CLUSTER__BIND` | `127.0.0.1:7900` |
| `fabric.cluster.advertise` | `KXED__FABRIC__CLUSTER__ADVERTISE` | 从 bind 或 pod IP 推导 |
| `fabric.gossip.bind` | `KXED__FABRIC__GOSSIP__BIND` | `127.0.0.1:7901` |
| `fabric.gossip.advertise` | `KXED__FABRIC__GOSSIP__ADVERTISE` | 从 bind 或 pod IP 推导 |
| `fabric.seeds` | `KXED__FABRIC__SEEDS` | 空字符串或空 list 表示无 seed |
| `fabric.pod_ip` | `KXED__FABRIC__POD_IP` | Kubernetes downward API 来源 |
| `fabric.node_id` | `KXED__FABRIC__NODE_ID` | 与 generation 同时省略或设置 |
| `fabric.generation` | `KXED__FABRIC__GENERATION` | 正整数，稳定 identity 每次重启严格递增 |
| `fabric.placement.quorum` | `KXED__FABRIC__PLACEMENT__QUORUM` | `1`；`fabric.seeds` 非空时必须 `>= 2`，为空时必须为 `1`；不超过集群成员上限 32。seeds 为空的进程被其他进程当作 seed 拉进集群而 quorum 仍为 1 时，第一次观察到远端成员写一条 warn |
| `fabric.placement.expected_nodes` | `KXED__FABRIC__PLACEMENT__EXPECTED_NODES` | 空；给出时必须 `>= 1`，且要求 `expected_nodes >= quorum` 与 `quorum * 2 > expected_nodes` |
| `fabric.detector.phi_threshold` | `KXED__FABRIC__DETECTOR__PHI_THRESHOLD` | `8.0`，范围大于 0 且不超过 `64.0` |
| `fabric.detector.gossip_interval` | `KXED__FABRIC__DETECTOR__GOSSIP_INTERVAL` | `500ms`，范围 `50ms`..=`5s` |
| `fabric.detector.dead_node_grace` | `KXED__FABRIC__DETECTOR__DEAD_NODE_GRACE` | `1h`，范围 `1m`..=`24h` |
| `fabric.session.retire_deadline` | `KXED__FABRIC__SESSION__RETIRE_DEADLINE` | `3s`，范围 `100ms`..=`60s`；只约束运行期被替换 session 的 drain，不影响关停时长 |
| `fabric.psk` | `KXED__FABRIC__PSK` | 空；配置时至少 32 字节（按 UTF-8 字节计，常量 `kxed_fabric::MIN_PSK_BYTES`），过短报 `fabric.psk must be at least 32 bytes`，不回显取值。`fabric.cluster.bind`、`fabric.gossip.bind` 或解析后的 `fabric.cluster.advertise`、`fabric.gossip.advertise` 任一不是回环地址时必须配置（`0.0.0.0` 这类通配 bind 不算回环），否则 `from_var_results`、`from_settings` 与 `validate_for_boot` 都报 `fabric.psk is required when Fabric binds or advertises a non-loopback address`。四个端点都在回环（`127.0.0.0/8`、`::1`、v4-mapped 回环）时可以不配，此时用回环默认 key 走同一条加密路径，与任何配置的 PSK 都不互通。PSK 用于 Fabric TCP 的 Noise 握手与 record 层加密、gossip datagram 的 AEAD 封装，节点间路径可以经过 DNAT/SNAT，见 [安全说明](../SECURITY.md) |
| `residents.hosting.enabled` | `KXED__RESIDENTS__HOSTING__ENABLED` | `true` |
| `residents.capacity.instances` | `KXED__RESIDENTS__CAPACITY__INSTANCES` | `16384`，范围 1..=262144 |
| `residents.capacity.mailbox` | `KXED__RESIDENTS__CAPACITY__MAILBOX` | `64`，范围 1..=4096 |
| `residents.capacity.mailbox_bytes` | `KXED__RESIDENTS__CAPACITY__MAILBOX_BYTES` | 字节数整数；默认 `67108864`（64MiB），范围 `65536`..=`1073741824`（1GiB），全进程 mailbox 排队与处理中调用的编码字节预算 |
| `residents.capacity.id_bytes` | `KXED__RESIDENTS__CAPACITY__ID_BYTES` | 字节数整数，不接受 `8MiB` 这类字符串；默认 `8388608`（8MiB），范围 `256`..=`268435456`（256MiB），下界是 `ResidentId` 的最大长度 |
| `residents.call_timeout` | `KXED__RESIDENTS__CALL_TIMEOUT` | `5s`，范围大于 0 且不超过 `60s` |
| `residents.activate_timeout` | `KXED__RESIDENTS__ACTIVATE_TIMEOUT` | `5s`，范围大于 0 且不超过 `60s` |
| `residents.deactivate_timeout` | `KXED__RESIDENTS__DEACTIVATE_TIMEOUT` | `2s`，范围大于 0 且不超过 `30s`，不大于 `call_timeout`；`call_timeout + deactivate_timeout` 不得超过 `9s 600ms`（12s 停机窗口减两个一成预留），否则启动失败 |
| `residents.idle_timeout` | `KXED__RESIDENTS__IDLE_TIMEOUT` | `5m`，不超过 `24h`，`0s` 常驻；只对省略 `idle` 的 `#[resident]` 声明生效，声明里写了 `idle` 就以声明值为准 |
| `residents.placement.lease_tick` | `KXED__RESIDENTS__PLACEMENT__LEASE_TICK` | `500ms`，范围 `50ms`..=`5s` |
| `residents.placement.lease_ttl` | `KXED__RESIDENTS__PLACEMENT__LEASE_TTL` | `3s`，不超过 `60s` 且 `>= 4 * lease_tick` |
| `residents.placement.claim_grace` | `KXED__RESIDENTS__PLACEMENT__CLAIM_GRACE` | `1s`，不超过 `30s`；`lease_ttl + claim_grace` 不短于不握手下界（默认 4.5s）时，sweep 撤销时限加 `call_timeout` 加 `deactivate_timeout` 必须严格短于接管跨度，否则启动失败，见 [RESIDENT.md 第 6 节](RESIDENT.md#6-接管门控) |
| `residents.placement.release_timeout` | `KXED__RESIDENTS__PLACEMENT__RELEASE_TIMEOUT` | `1s`，不超过 `60s`，且小于 `call_timeout` 与接管跨度（`docs/RESIDENT.md` 第 6 节，默认 7.5s） |
| `residents.placement.max_redirects` | `KXED__RESIDENTS__PLACEMENT__MAX_REDIRECTS` | `3`，范围 0..=8 |
| `residents.placement.claim_concurrency` | `KXED__RESIDENTS__PLACEMENT__CLAIM_CONCURRENCY` | `4`，范围 1..=64 |
| `residents.call_retry.attempts` | `KXED__RESIDENTS__CALL_RETRY__ATTEMPTS` | `3`，范围 1..=16；`1` 表示不重试 |
| `residents.call_retry.initial_backoff` | `KXED__RESIDENTS__CALL_RETRY__INITIAL_BACKOFF` | `50ms`，范围 `1ms`..=`5s` |
| `residents.call_retry.max_backoff` | `KXED__RESIDENTS__CALL_RETRY__MAX_BACKOFF` | `400ms`，范围 `1ms`..=`30s`，且不小于 `initial_backoff` |
| `audit.actor_id_type` | `KXED__AUDIT__ACTOR_ID_TYPE` | `bigint`，可选 `uuid`、`varchar`；全应用审计 `*_by_id` 列的统一类型，应与用户表主键一致，见 [审计字段](AUDIT.md) |
| `audit.actor_id_length` | `KXED__AUDIT__ACTOR_ID_LENGTH` | `64`，范围 1..=255，只在 `varchar` 时决定列长度与 subject 上限 |
| `cache.allow_process_local_in_cluster` | `KXED__CACHE__ALLOW_PROCESS_LOCAL_IN_CLUSTER` | `false`；`true` 表示显式承认进程内 cache 语义 |
| `session.allow_process_local_in_cluster` | `KXED__SESSION__ALLOW_PROCESS_LOCAL_IN_CLUSTER` | `false`；`true` 表示显式承认每进程 session 语义 |
| `auth.default_guard` | `KXED__AUTH__DEFAULT_GUARD` | `user`；`AuthPlugin::with_*` 声明的 guard 名，见 [多用户体系](AUTH.md#多用户体系) |
| `auth.default_policy` | `KXED__AUTH__DEFAULT_POLICY` | `required`；未匹配 `auth.anonymous_paths` 与 `auth.required_paths` 的路径要求身份，见 [认证配置](AUTH.md#配置) |
| `auth.guard_paths` | `KXED__AUTH__GUARD_PATHS__<i>__PREFIX`、`KXED__AUTH__GUARD_PATHS__<i>__GUARD` | `[]`；`{ prefix, guard }` 列表，最长前缀选择 primary guard；环境变量用从 0 开始的下标，整体替换文件里的列表 |
| `auth.guards.<guard>.stateful` | `KXED__AUTH__GUARDS__<GUARD>__STATEFUL__*` | 该 guard 的认证配置，整体覆盖 `auth.stateful` |
| `auth.stateful.*` | `KXED__AUTH__STATEFUL__*` | token、session 有效期、闲置超时、容量、操作期限、清理预算和撤销保留期见 [认证配置](AUTH.md#配置) |
| `fly.accounts.challenge_ttl` | `KXED__FLY__ACCOUNTS__CHALLENGE_TTL` | `5m`；第二因素挑战有效期，范围 `30s`..=`15m` |
| `fly.accounts.max_form_bytes` | `KXED__FLY__ACCOUNTS__MAX_FORM_BYTES` | `16384`；原生账户 POST body 上限，范围 1024..=65536 bytes |
| `fly.accounts.max_credential_bytes` | `KXED__FLY__ACCOUNTS__MAX_CREDENTIAL_BYTES` | `1024`；单项凭据上限，范围 64..=4096 bytes，且不得超过 `max_form_bytes / 10` |
| `fly.accounts.trusted_proxy` | `KXED__FLY__ACCOUNTS__TRUSTED_PROXY` | `disabled`；Fly 登录限流的来源判定。`disabled` 只用连接对端地址；`forwarded_headers` 取 `X-Forwarded-For` 最右一项，只支持单层可信代理，只有入口代理会改写这个 header 时才开启；其他取值让启动失败 |
| `livecell.assets.local_dir` | `KXED__LIVECELL__ASSETS__LOCAL_DIR` | 空串表示不覆盖；目录必须存在、可读且内容为 UTF-8，且全集群一致 |
| `livecell.assets.publish_dir` | `KXED__LIVECELL__ASSETS__PUBLISH_DIR` | 空串表示不导出；启动时把当前生效资产写成 `<hash>/<public path>` |
| `livecell.assets.base_url` | `KXED__LIVECELL__ASSETS__BASE_URL` | 空串表示用内置 `/_livecell/assets/`；只接受站内绝对路径或 http/https 绝对 URL |
| `livecell.session_cookie.secure` | `KXED__LIVECELL__SESSION_COOKIE__SECURE` | `true`；`kxed_livecell_session` cookie 带 `Secure`，只在明文 HTTP 开发环境设为 `false`，与 `session.cookie.secure` 同样处理 |
| `livecell.recovery.mode` | `KXED__LIVECELL__RECOVERY__MODE` | `auto`，可选 `true` / `false`；`auto` 跟随运行期 membership：转发器激活时一起打开，转发不激活时单独等待本进程第一次进入集群 |
| `livecell.recovery.max_store_bytes` | `KXED__LIVECELL__RECOVERY__MAX_STORE_BYTES` | `262144`（256KiB），范围 `4096`..=`4194304`（4KiB 到 4MiB） |
| `livecell.forward.enabled` | `KXED__LIVECELL__FORWARD__ENABLED` | `auto`，可选 `true` / `false`。不为 `false` 且进程接公开连接时，`start` 期就建好转发器：启动配置声明集群时立即激活，否则在运行期第一次观察到集群时激活。激活前铸造的 page 不带 pinned tag，其他节点找不到时经 recovery 重挂。显式 `true` 而进程不接公开连接时 build 失败；`auto` 下的跨节点上限在 build 期按可能开启校验。N=1 且为 `auto` 的进程同样输出全部 forward 指标，见 [LIVECELL.md 第 8.2 节](LIVECELL.md#82-跨节点透明代理与集群扇出) |
| `livecell.forward.timeout` | `KXED__LIVECELL__FORWARD__TIMEOUT` | `5s`，范围 `100ms`..=`30s` 且小于前端 8s 超时 |
| `livecell.forward.gone_grace` | `KXED__LIVECELL__FORWARD__GONE_GRACE` | `3s`，范围 `500ms`..=`60s` |
| `livecell.forward.stream_window` | `KXED__LIVECELL__FORWARD__STREAM_WINDOW` | `8`，范围 1..=32 |
| `livecell.forward.stream_budget_bytes` | `KXED__LIVECELL__FORWARD__STREAM_BUDGET_BYTES` | `67108864`（64MiB），范围 `1048576`..=`536870912`（1MiB 到 512MiB）；请求回复与 relay 扇出的暂存各用一份，暂存内存上限是该值的 2 倍 |
| `livecell.forward.max_inflight` | `KXED__LIVECELL__FORWARD__MAX_INFLIGHT` | `256`，范围 1..=1024 |
| `livecell.forward.source_rps` | `KXED__LIVECELL__FORWARD__SOURCE_RPS` | `32`，范围 1..=4096 |
| `livecell.forward.max_channels` | `KXED__LIVECELL__FORWARD__MAX_CHANNELS` | `4096`，范围 1..=65536 |
| `livecell.forward.max_attachments` | `KXED__LIVECELL__FORWARD__MAX_ATTACHMENTS` | `4096`，范围 1..=65536 |
| `livecell.forward.connection_ttl` | `KXED__LIVECELL__FORWARD__CONNECTION_TTL` | `30s`，范围 `5s`..=`300s` |
| `livecell.forward.max_pending_uploads` | `KXED__LIVECELL__FORWARD__MAX_PENDING_UPLOADS` | `256`，范围 1..=4096 |
| `livecell.forward.trusted_proxy` | `KXED__LIVECELL__FORWARD__TRUSTED_PROXY` | `disabled`，可选 `forwarded_headers`；语义与 `security.trusted_proxy.policy` 对齐 |

## 资产与代理

`livecell.assets` 的三个键在 plugin build 期解析一次，优先级是 local path > binary。资产 hash 按覆盖之后实际生效的内容重算，因此换了本地文件页面里的 URL 就变，`immutable` 缓存头仍然安全。读盘只发生一次，改了本地文件要重启进程；本地覆盖目录内容必须全集群一致，否则各节点算出的 hash 不同。只有已注册资产的 logical path 参与磁盘拼接，浏览器请求路径从头到尾不参与。

`livecell.forward.max_inflight`、`source_rps` 与 `trusted_proxy` 组成的准入闸覆盖范围、限流 key 的取值顺序与令牌桶结构见 [LIVECELL.md](LIVECELL.md#82-跨节点透明代理与集群扇出)。

## 校验与错误

显式内存执行的 Cron 单轮 scan、catch-up 和 transfer 的上限 32 是代码常量，内部按 `1..=32` 校验，不提供配置项。

`tasks.*` 的范围与字段间关系（包括持久存储要求的 `control_timeout` 不超过 `storage.lease_duration` 的三分之一）在 `RuntimeConfig` 读取时一次校验，错误指名公开配置键，例如 `map.per_root_in_flight must not exceed concurrency`。`App::task_concurrency` 覆盖 `tasks.concurrency` 后，`App::start()` 在注册任何 plugin 前按同一规则重新校验。

配置只读取 `KXED__*` 前缀的变量。进程环境和 `.env` 里的无前缀变量（如 `ROLE`、`POD_IP`、`NODE_ID`、`HTTP_BIND`）不参与配置，也不阻止启动。节点职责枚举 `KXED__FABRIC__ROLE` 是被拒绝的 legacy 入口，进程环境与 `.env` 中出现都会报错并给出替代配置。当前读取的 `KXED__*` 非 UTF-8 值与非法 environment/path 立即阻止 Repository 构造；RuntimeConfig 和已注册 Plugin 实际读取的 typed section 中，unknown field、validation error 和 required empty secret 阻止启动，不静默回退。没有 schema owner 认领的 namespace 按 `config.strict` 处理，见[来源与优先级](#来源与优先级)。

typed section 的字段错误默认脱敏：serde 原文可能回显输入值，诊断只保留字段 key、来源和 schema 给出的 `expected` 部分。自定义 `Deserialize` 用 `config_schema_error(reason)` 构造的拒绝原因不含输入值，会原样进入诊断，例如保留 guard 名 `system` 报 `guard name "system" is reserved for framework actors`；用 `serde::de::Error::custom` 构造的消息仍被脱敏为 `invalid value`。

这条 unknown-field fail-closed 不自动穿透 `#[serde(tag = "...")]` 内部标签枚举：serde 先把整个 map 缓冲成 `Content` 再按 variant 反序列化，未包装的 `ContentDeserializer` 不触发 `serde_ignored` 的回调，variant 内部拼错的字段会被静默忽略而不是拒绝。`ConfigSection` 的实现者要求这类 typed field 时必须自行处理：或对该枚举加 `#[serde(deny_unknown_fields)]`（要求它不与 defaults 深合并出的多余字段冲突），或用一个显式的 raw-fields struct 手写 `Deserialize` 并校验 `kind` 与随附字段的一致性。`plugins/session` 的 `SessionExpiry`/`CookieProtection` 采用这种写法，是本仓库覆盖这条边界的参照实现。

零配置 listener 只绑定 loopback。N>1 使用 wildcard listen 时必须显式配置可达 advertise，或提供 `fabric.pod_ip` 保留端口并生成地址；advertise 不得是 unspecified 或 multicast。advertise 是对端回连用的地址，节点间可以经过端口映射或 NAT 网关，只要对端能按它连到本机。seed 启动期只校验 hostname/IP、括号 IPv6 与非零端口，boot 也不查询 DNS：只有 IP seed 交给 chitchat，hostname seed 由 Fabric 自己的 seed 循环在运行时解析，本机还没有任何对端时按 gossip 间隔重解析，集群形成后每 60 秒重解析一次，只向不在成员视图里的地址发 Syn。各 seed 并发解析，每次限时 5 秒；失败、超时或解析为空计入 `kxed_fabric_seed_resolve_failed_total`，seed 转为失败时写一条 warn，恢复时写一条 info。`fabric.node_id` 与 `fabric.generation` 必须同时省略或设置，单边设置、空值和 generation 0 均失败。成员 gossip 固定使用 chitchat `ProtocolVersion::V0`，同一执行面不得混用不兼容协议。

## 官方插件

插件特有的连接、认证、授权和安全配置由对应 [plugin README](../plugins/README.md) 维护。下面几项改变了默认行为或部署前提，完整取值与校验见各自 README：

| Config key | 默认值 | 行为 | 说明 |
|---|---|---|---|
| `security.cors.enforce_websocket_origin` | `true` | WebSocket upgrade 的 `Origin` 必须同源（`host[:port]` 等于 `Host`）或按字节等于 `allow_origins` 中的条目，缺 `Origin` 返回 403 | [Security](../plugins/security/README.md) |
| `security.csrf.enabled` | `true` | GET、HEAD、OPTIONS、TRACE 以外的跨站浏览器请求返回 403，按 `Sec-Fetch-Site` 与 `Origin` 判定，不需要 token；部署入口必须保留原始 `Host` | [Security](../plugins/security/README.md) |
| `security.rate_limit.routes` | `[]` | 最多 32 档 `{ path_prefix, requests_per_second, burst }`，取最长前缀的一档，叠加在全局限流之上；`SecurityPlugin::new()` 按进程计数，`SecurityPlugin::redis()` 全集群共用 | [Security](../plugins/security/README.md) |
| `security.rate_limit.redis_timeout` | `"100ms"` | `1ms..=5s`，`SecurityPlugin::redis()` 每次限流判定等待 Redis 的上限，超时返回 503 | [Security](../plugins/security/README.md#集群共享限流) |
| `security.trusted_proxy.policy` | `disabled` | `disabled` 按连接对端 IP 分限流 key；`forwarded_headers` 取 `X-Forwarded-For` 最右一项，只支持单层可信代理 | [Security](../plugins/security/README.md) |
| `database.statement_timeout` | `30s` | PostgreSQL 为 `statement_timeout`，MySQL 与 TiDB 为每条新连接的 `max_execution_time`（MySQL 只约束只读 `SELECT`），SQLite 不生效；`null` 关闭 | [SeaORM](../plugins/seaorm/README.md) |
| `search.allow_process_local_in_cluster` | `false` | 只对 `search.engine = memory` 生效；`true` 时 N>1 不拒绝启动，也不写降级告警 | [Search](../plugins/search/README.md) |

请求体上限由两层决定，生效值取较小者。`server.http.max_body_bytes`（默认 `2097152`）对全部路由生效，`Json`、`Bytes`、`String`、`Form` extractor 与直接读 `Body` 流的 handler 都受它约束。注册 SecurityPlugin 后，`security.body_limit_bytes`（默认 `1048576`）在内层再约束一次。Livecell 单文件上传上限 `LivecellLimits::max_upload_bytes` 默认 2MiB。这两个值任一小于它时进程启动失败，`server.http.max_body_bytes` 的错误只报键名，不报取值。要上传超过 2MiB 的文件时，把三个值一起调大。

Fly 账户配置只由已注册的 `FlyAccountPlugin` 读取；它要求 SessionPlugin 的 `session.cookie.http_only=true` 和 `session.cookie.path="/"`。账户路由和 service 由应用构造，合同见 [Fly](FLY.md#账户与会话)。Task 数据源与恢复语义见 [Task 存储协议](../capabilities/task/STORAGE.md)，选择由应用决定，不随进程数量自动切换。Livecell 的转发和恢复语义见 [runtime 合同](LIVECELL.md)。
