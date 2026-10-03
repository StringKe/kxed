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

默认 `root` 是当前目录，`config-dir` 是 `config`，`environment` 是 `local`。`KXED_CONFIG_DIR` 和 `KXED_ENV` 可选择它们；builder 的 `root`、`config_dir`、`environment` 显式值优先。默认的 `config` 目录不存在时视为没有配置文件；由 `config_dir` 或 `KXED_CONFIG_DIR` 显式选择的目录不存在或不是目录时，加载以 `ConfigError::MissingConfigDir` 失败。所选 environment 没有对应的 `environments/<environment>` 目录时只是没有覆盖层。`ConfigLoader::testing()` 固定 environment 为 `test`，默认不读取文件、dotenv 或 process environment。文件相对路径形成 namespace：`config/server.toml` 映射 `server`，`config/plugins/mail.toml` 映射 `plugins.mail`。同一层内按 namespace 段数从少到多合并，段数相同按路径排序，因此 `config/plugins/mail.toml` 覆盖 `config/plugins.toml` 里 `[mail]` 表的同名 key，未覆盖的 key 保留。符号链接按目标读取，namespace 取链接所在路径；名字以 `.` 开头的文件和目录不读取，因此 Kubernetes Secret 与 ConfigMap 可以整卷挂载为 config-dir（其 `..data` 与 `..<时间戳>` 目录被跳过）。悬空符号链接与目录环使加载失败。

没有任何 `ConfigSection` 认领的顶层 namespace 保留为 raw config，不 fail-closed，例如拼错第一段的 `KXED__SERVR__HTTP__BIND` 不属于任何 schema，进程会静默用默认值跑起来。`App::start()` 在全部 plugin boot 完成后用 `ConfigRepository::unclaimed_namespaces()` 枚举这类 namespace 并各写一条 `target: "kxed::config"` 的 warn；点分 namespace（`plugins.mail`）只认领自己的子树，`plugins.mial` 这类同级拼错仍按完整路径报告；这只是启动期诊断，不拒绝启动，也不覆盖已认领 namespace 内部的 unknown field（那条路径仍是[校验与错误](#校验与错误)中的 fail closed）。

## 配置键

环境变量使用 `KXED__<NAMESPACE>__<PATH>`。取值一律按文本读入，由 typed section 解析：整数字段接受整数文本，浮点字段接受有限小数文本，布尔字段接受不区分大小写的 `true`/`false`、`1`/`0`、`on`/`off`、`yes`/`no`，字符串字段原样保留，`fabric.node_id` 的前导零、`1.10` 这类文本不会先被改写成数字。文本解析是唯一的类型转换，合并后的值不区分来源：TOML 文件与 builder override 里的字符串也按同一规则解析，`secure = "no"` 得到 `false`，`"10"` 写进整数字段得到 `10`，不合规则的文本 fail-closed。非字符串的类型错配（小数写进整数字段、数字写进布尔字段）一律 fail-closed，不取整也不按非零判真；整数与布尔可以写进字符串字段。`ConfigRepository::get::<T>()` 按路径读取任意 key 时使用同一套规则，同一个 key 经 section 与经 `get` 读出的结论一致。自定义 `Deserialize` 若用 `deserialize_any` 或 untagged 枚举，会看到字符串而不是数字或布尔，需要自行接受文本形式。

| Config key | Environment key | 默认值或合同 |
|---|---|---|
| `server.public.enabled` | `KXED__SERVER__PUBLIC__ENABLED` | `true` |
| `server.http.bind` | `KXED__SERVER__HTTP__BIND` | `127.0.0.1:8080` |
| `server.http.max_in_flight` | `KXED__SERVER__HTTP__MAX_IN_FLIGHT` | `4096`，范围 1..=65536 |
| `server.http.body_idle_timeout` | `KXED__SERVER__HTTP__BODY_IDLE_TIMEOUT` | `30s`，范围大于 0 且不超过 `1h`，不大于 `body_timeout` |
| `server.http.body_timeout` | `KXED__SERVER__HTTP__BODY_TIMEOUT` | `5m`，范围大于 0 且不超过 `1h` |
| `server.http.write_idle_timeout` | `KXED__SERVER__HTTP__WRITE_IDLE_TIMEOUT` | `60s`，范围大于 0 且不超过 `1h` |
| `server.websocket.bind` | `KXED__SERVER__WEBSOCKET__BIND` | 空，使用 HTTP upgrade |
| `server.tcp.bind` | `KXED__SERVER__TCP__BIND` | `127.0.0.1:9443` |
| `server.udp.bind` | `KXED__SERVER__UDP__BIND` | `127.0.0.1:9444` |
| `server.udp.idle_timeout` | `KXED__SERVER__UDP__IDLE_TIMEOUT` | `30s`，范围大于 0 且不超过 `1h` |
| `server.management.bind` | `KXED__SERVER__MANAGEMENT__BIND` | 空，配置时独立绑定运维端口，将 `/healthz`、`/readyz`、`/metrics` 与公网业务端口物理隔离 |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | `true`；为 `false` 时本进程不执行 Task，也不作为 `#[dispatch]` 的执行进程 |
| `dispatch.timeout` | `KXED__DISPATCH__TIMEOUT` | `5s`，范围 100ms..=10m；`#[dispatch]` 调用方的等待期限，也是执行侧的执行上限，集群内各进程必须设成同一个值 |
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | `true` |
| `tasks.concurrency` | `KXED__TASKS__CONCURRENCY` | `64`，范围 1..=4096 |
| `tasks.ready.items` | `KXED__TASKS__READY__ITEMS` | `1024`，范围 1..=`u32::MAX` |
| `tasks.ready.bytes` | `KXED__TASKS__READY__BYTES` | `64MiB`，范围 1..=`u32::MAX`，按 encoded payload 的精确长度计费 |
| `tasks.scheduled.items` | `KXED__TASKS__SCHEDULED__ITEMS` | `4096`，范围 1..=`kxed::MAX_TASK_SCHEDULED_CAPACITY_LIMIT`（当前 4096） |
| `tasks.scheduled.bytes` | `KXED__TASKS__SCHEDULED__BYTES` | `128MiB`，范围 1..=`u32::MAX`，按 encoded payload 的精确长度计费 |
| `tasks.scheduled.horizon` | `KXED__TASKS__SCHEDULED__HORIZON` | `30d`，大于 0、不超过 `kxed::MAX_TASK_SCHEDULED_HORIZON_LIMIT`（365d）且 Instant/SystemTime 加法不溢出 |
| `tasks.results.items` | `KXED__TASKS__RESULTS__ITEMS` | `4096`，范围 1..=`u32::MAX` |
| `tasks.results.bytes` | `KXED__TASKS__RESULTS__BYTES` | `128MiB`，范围 1..=`u32::MAX`，按 encoded result 的精确长度计费 |
| `tasks.results.ttl` | `KXED__TASKS__RESULTS__TTL` | `5m`，大于 0 且不超过 `24h` |
| `tasks.idempotency.items` | `KXED__TASKS__IDEMPOTENCY__ITEMS` | `4096`，范围 1..=`u32::MAX`，仅 fresh keyed Task 计费 |
| `tasks.idempotency.key_bytes` | `KXED__TASKS__IDEMPOTENCY__KEY_BYTES` | `1MiB`，范围 1..=`u32::MAX`，按 idempotency key UTF-8 精确长度计费 |
| `tasks.cron.schedules` | `KXED__TASKS__CRON__SCHEDULES` | `1024`，范围 1..=1024 |
| `tasks.cron.occurrences` | `KXED__TASKS__CRON__OCCURRENCES` | `1024`，范围 1..=1024 |
| `tasks.cron.resume_fence` | `KXED__TASKS__CRON__RESUME_FENCE` | `3s`，不低于 `kxed::MIN_TASK_CRON_RESUME_FENCE`（1s）；调度器 1s 心跳间隔超过它即判定本进程停摆，全部 schedule 先失效再向对端探针确认 |
| `tasks.map.child_items` | `KXED__TASKS__MAP__CHILD_ITEMS` | `4096`，范围 1..=`u32::MAX` |
| `tasks.map.child_payload_bytes` | `KXED__TASKS__MAP__CHILD_PAYLOAD_BYTES` | `128MiB`，范围 1..=`u32::MAX` 且不超过 `map.total_bytes` |
| `tasks.map.child_result_items` | `KXED__TASKS__MAP__CHILD_RESULT_ITEMS` | `4096`，范围 1..=`u32::MAX` |
| `tasks.map.child_result_bytes` | `KXED__TASKS__MAP__CHILD_RESULT_BYTES` | `128MiB`，范围 1..=`u32::MAX` 且不超过 `map.total_bytes` |
| `tasks.map.per_root_children` | `KXED__TASKS__MAP__PER_ROOT_CHILDREN` | `1024`，范围 1..=`u32::MAX` 且不超过 `map.child_items` |
| `tasks.map.per_root_in_flight` | `KXED__TASKS__MAP__PER_ROOT_IN_FLIGHT` | `32`，范围 1..=`u32::MAX`，且不超过 `map.per_root_children` 与 `tasks.concurrency` |
| `tasks.map.per_root_bytes` | `KXED__TASKS__MAP__PER_ROOT_BYTES` | `64MiB`，范围 1..=`u32::MAX` 且不超过 `map.total_bytes` |
| `tasks.map.total_bytes` | `KXED__TASKS__MAP__TOTAL_BYTES` | `256MiB`，范围 1..=`u32::MAX` |
| `tasks.map.reorder_window` | `KXED__TASKS__MAP__REORDER_WINDOW` | `64`，范围 `map.per_root_in_flight`..=`map.per_root_children` |
| `tasks.admission_timeout` | `KXED__TASKS__ADMISSION_TIMEOUT` | `1s`，大于 0 且不超过 `kxed::MAX_TASK_ADMISSION_TIMEOUT_LIMIT`（60s） |
| `tasks.control_timeout` | `KXED__TASKS__CONTROL_TIMEOUT` | `1s`，大于 0、能转换为当前平台可表示的 `Instant` deadline 且不超过 `tasks.storage.lease_duration` 的三分之一；就是 [Task 存储合同](../capabilities/task/STORAGE.md) 里的 `control_deadline`：持久 Task 的单次后台存储调用（续租、领取、开始与重试检查点、终态提交、Cron 扫描与推进、图协调写入、关联取消、结果批量读取与停机 release）以它为期限，超时按 `Unavailable` 重试，慢盘下是最先撞到的期限；同时约束无参的 `TaskService::drain`/`shutdown`、跨进程 status/result/cancel 的单次 ask 期限，以及退出时远端 tracker join 的下限；不截断 lifecycle 给的退出窗口 |
| `tasks.remote_execute_timeout` | `KXED__TASKS__REMOTE_EXECUTE_TIMEOUT` | `5s`，大于 0 且不超过 `kxed::MAX_TASK_REMOTE_EXECUTE_TIMEOUT_LIMIT`（24h）；只在任务既没有 deadline 也没有声明 attempt 超时时使用：协调端等待远端应答的时限先取 attempt 超时，其次取 deadline 的剩余时间；接收端执行 handler 的时限取 context deadline 与请求携带的 attempt 期限中较早的一个 |
| `tasks.storage.url` | `KXED__TASKS__STORAGE__URL` | `sqlite://kxed-tasks.sqlite?mode=rwc`，最多 8192 字节；SQL 对应驱动或 `task-redis` 支持 `redis://`、`valkey://`，TLS 追加 `task-redis-rustls`；见 [存储运行要求](../capabilities/task/REDIS.md) |
| `tasks.storage.namespace` | `KXED__TASKS__STORAGE__NAMESPACE` | `kxed`，1..=128 个 ASCII 字母、数字或 `._-` |
| `tasks.storage.max_connections` | `KXED__TASKS__STORAGE__MAX_CONNECTIONS` | `4`，范围 1..=256 |
| `tasks.storage.startup_timeout` | `KXED__TASKS__STORAGE__STARTUP_TIMEOUT` | `10s`，大于 0 且不超过 300s；覆盖自建连接的初始化与健康检查，也是注入存储在 start 时健康检查的预算 |
| `tasks.storage.connect_timeout` | `KXED__TASKS__STORAGE__CONNECT_TIMEOUT` | `5s`，大于 0 且不超过 300s |
| `tasks.storage.lease_duration` | `KXED__TASKS__STORAGE__LEASE_DURATION` | `30s`，范围 1ms 到 24h；持久 TaskService 要求至少为 `tasks.control_timeout` 的三倍 |
| `tasks.storage.poll_interval` | `KXED__TASKS__STORAGE__POLL_INTERVAL` | `100ms`，大于 0 且不超过租期的三分之一；约束空闲存储扫描和控制状态轮询，本机接纳或执行槽位释放会立即唤醒领取；执行中的任务和已确认的 linked 取消监听不按它轮询，取消与终态经完成提示发现，提示丢失时由续租或租期兜底查询发现 |
| `fabric.cluster_id` | `KXED__FABRIC__CLUSTER_ID` | `kxed` |
| `fabric.cluster.bind` | `KXED__FABRIC__CLUSTER__BIND` | `127.0.0.1:7900` |
| `fabric.cluster.advertise` | `KXED__FABRIC__CLUSTER__ADVERTISE` | 从 bind 或 pod IP 推导 |
| `fabric.gossip.bind` | `KXED__FABRIC__GOSSIP__BIND` | `127.0.0.1:7901` |
| `fabric.gossip.advertise` | `KXED__FABRIC__GOSSIP__ADVERTISE` | 从 bind 或 pod IP 推导 |
| `fabric.seeds` | `KXED__FABRIC__SEEDS` | 空字符串或空 list 表示无 seed |
| `fabric.pod_ip` | `KXED__FABRIC__POD_IP` | Kubernetes downward API 来源 |
| `fabric.node_id` | `KXED__FABRIC__NODE_ID` | 与 generation 同时省略或设置 |
| `fabric.generation` | `KXED__FABRIC__GENERATION` | 正整数，稳定 identity 每次重启严格递增 |
| `fabric.placement.quorum` | `KXED__FABRIC__PLACEMENT__QUORUM` | `1`；`fabric.seeds` 非空时必须 `>= 2`，为空时必须为 `1`；不超过集群成员上限 32 |
| `fabric.placement.expected_nodes` | `KXED__FABRIC__PLACEMENT__EXPECTED_NODES` | 空；给出时必须 `>= 1`，且要求 `expected_nodes >= quorum` 与 `quorum * 2 > expected_nodes` |
| `fabric.detector.phi_threshold` | `KXED__FABRIC__DETECTOR__PHI_THRESHOLD` | `8.0`，范围大于 0 且不超过 `64.0` |
| `fabric.detector.gossip_interval_ms` | `KXED__FABRIC__DETECTOR__GOSSIP_INTERVAL_MS` | `500`，范围 50..=5000 |
| `fabric.detector.dead_node_grace_secs` | `KXED__FABRIC__DETECTOR__DEAD_NODE_GRACE_SECS` | `3600`，范围 60..=86400 |
| `fabric.session.retire_deadline_ms` | `KXED__FABRIC__SESSION__RETIRE_DEADLINE_MS` | `3000`，范围 100..=60000；只约束运行期被替换 session 的 drain，不影响关停时长 |
| `fabric.psk` | `KXED__FABRIC__PSK` | 空，至少 8 字符；配置时为 Fabric TCP 握手加连接绑定的双向 MAC 质询，并给每个被解析的 gossip kv 加 keyed MAC；MAC 绑定 TCP 两端 socket 地址，节点间路径不得有 DNAT/SNAT，见 [安全说明](../SECURITY.md) |
| `residents.hosting.enabled` | `KXED__RESIDENTS__HOSTING__ENABLED` | `true` |
| `residents.capacity.instances` | `KXED__RESIDENTS__CAPACITY__INSTANCES` | `16384`，范围 1..=262144 |
| `residents.capacity.mailbox` | `KXED__RESIDENTS__CAPACITY__MAILBOX` | `64`，范围 1..=4096 |
| `residents.capacity.mailbox_bytes` | `KXED__RESIDENTS__CAPACITY__MAILBOX_BYTES` | 字节数整数；默认 `67108864`（64MiB），范围 `65536`..=`1073741824`（1GiB），全进程 mailbox 排队与处理中调用的编码字节预算 |
| `residents.capacity.id_bytes` | `KXED__RESIDENTS__CAPACITY__ID_BYTES` | 字节数整数，不接受 `8MiB` 这类字符串；默认 `8388608`（8MiB），范围 `256`..=`268435456`（256MiB），下界是 `ResidentId` 的最大长度 |
| `residents.call_timeout` | `KXED__RESIDENTS__CALL_TIMEOUT` | `5s`，范围大于 0 且不超过 `60s` |
| `residents.activate_timeout` | `KXED__RESIDENTS__ACTIVATE_TIMEOUT` | `5s`，范围大于 0 且不超过 `60s` |
| `residents.deactivate_timeout` | `KXED__RESIDENTS__DEACTIVATE_TIMEOUT` | `2s`，范围大于 0 且不超过 `30s`，不大于 `call_timeout` |
| `residents.idle_timeout` | `KXED__RESIDENTS__IDLE_TIMEOUT` | `5m`，不超过 `24h`，`0s` 常驻；只对省略 `idle` 的 `#[resident]` 声明生效，声明里写了 `idle` 就以声明值为准 |
| `residents.placement.lease_tick` | `KXED__RESIDENTS__PLACEMENT__LEASE_TICK` | `500ms`，范围 `50ms`..=`5s` |
| `residents.placement.lease_ttl` | `KXED__RESIDENTS__PLACEMENT__LEASE_TTL` | `3s`，不超过 `60s` 且 `>= 4 * lease_tick` |
| `residents.placement.claim_grace` | `KXED__RESIDENTS__PLACEMENT__CLAIM_GRACE` | `1s`，不超过 `30s` |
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
| `auth.guard_paths` | 无，只在配置文件中设置 | `[]`；`{ prefix, guard }` 列表，最长前缀选择 primary guard |
| `auth.guards.<guard>.stateful` | `KXED__AUTH__GUARDS__<GUARD>__STATEFUL__*` | 该 guard 的认证配置，整体覆盖 `auth.stateful` |
| `auth.stateful.*` | `KXED__AUTH__STATEFUL__*` | token、session 有效期、闲置超时、容量、操作期限、清理预算和撤销保留期见 [认证配置](AUTH.md#配置) |
| `fly.accounts.challenge_seconds` | `KXED__FLY__ACCOUNTS__CHALLENGE_SECONDS` | `300`；第二因素挑战有效期，范围 30..=900 秒 |
| `fly.accounts.max_form_bytes` | `KXED__FLY__ACCOUNTS__MAX_FORM_BYTES` | `16384`；原生账户 POST body 上限，范围 1024..=65536 bytes |
| `fly.accounts.max_credential_bytes` | `KXED__FLY__ACCOUNTS__MAX_CREDENTIAL_BYTES` | `1024`；单项凭据上限，范围 64..=4096 bytes，且不得超过 `max_form_bytes / 10` |
| `livecell.assets.local_dir` | `KXED__LIVECELL__ASSETS__LOCAL_DIR` | 空串表示不覆盖；目录必须存在、可读且内容为 UTF-8，且全集群一致 |
| `livecell.assets.publish_dir` | `KXED__LIVECELL__ASSETS__PUBLISH_DIR` | 空串表示不导出；启动时把当前生效资产写成 `<hash>/<public path>` |
| `livecell.assets.base_url` | `KXED__LIVECELL__ASSETS__BASE_URL` | 空串表示用内置 `/_livecell/assets/`；只接受站内绝对路径或 http/https 绝对 URL |
| `livecell.session_cookie.secure` | `KXED__LIVECELL__SESSION_COOKIE__SECURE` | `true`；`kxed_livecell_session` cookie 带 `Secure`，只在明文 HTTP 开发环境设为 `false`，与 `session.cookie.secure` 同样处理 |
| `livecell.recovery.mode` | `KXED__LIVECELL__RECOVERY__MODE` | `auto`，可选 `true` / `false`（`auto` 随 `fabric.seeds` 开启） |
| `livecell.recovery.max_store_bytes` | `KXED__LIVECELL__RECOVERY__MAX_STORE_BYTES` | `256KiB`，范围 `4KiB`..=`4MiB` |
| `livecell.forward.enabled` | `KXED__LIVECELL__FORWARD__ENABLED` | `auto`，可选 `true` / `false`（`auto` 随 `fabric.seeds` 开启） |
| `livecell.forward.timeout` | `KXED__LIVECELL__FORWARD__TIMEOUT` | `5s`，范围 `100ms`..=`30s` 且小于前端 8s 超时 |
| `livecell.forward.gone_grace` | `KXED__LIVECELL__FORWARD__GONE_GRACE` | `3s`，范围 `500ms`..=`60s` |
| `livecell.forward.stream_window` | `KXED__LIVECELL__FORWARD__STREAM_WINDOW` | `8`，范围 1..=32 |
| `livecell.forward.stream_budget_bytes` | `KXED__LIVECELL__FORWARD__STREAM_BUDGET_BYTES` | `64MiB`，范围 `1MiB`..=`512MiB`；请求回复与 relay 扇出的暂存各用一份，暂存内存上限是该值的 2 倍 |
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

配置只读取 `KXED__*` 前缀的变量。进程环境和 `.env` 里的无前缀变量（如 `ROLE`、`POD_IP`、`NODE_ID`、`HTTP_BIND`）不参与配置，也不阻止启动。节点职责枚举 `KXED__FABRIC__ROLE` 是被拒绝的 legacy 入口，进程环境与 `.env` 中出现都会报错并给出替代配置。当前读取的 `KXED__*` 非 UTF-8 值与非法 environment/path 立即阻止 Repository 构造；RuntimeConfig 和已注册 Plugin 实际读取的 typed section 中，unknown field、validation error 和 required empty secret 阻止启动，不静默回退。没有 schema owner 读取的 namespace 保留为 raw config，供应用或其他 Plugin 显式取得。

typed section 的字段错误默认脱敏：serde 原文可能回显输入值，诊断只保留字段 key、来源和 schema 给出的 `expected` 部分。自定义 `Deserialize` 用 `config_schema_error(reason)` 构造的拒绝原因不含输入值，会原样进入诊断，例如保留 guard 名 `system` 报 `guard name "system" is reserved for framework actors`；用 `serde::de::Error::custom` 构造的消息仍被脱敏为 `invalid value`。

这条 unknown-field fail-closed 不自动穿透 `#[serde(tag = "...")]` 内部标签枚举：serde 先把整个 map 缓冲成 `Content` 再按 variant 反序列化，未包装的 `ContentDeserializer` 不触发 `serde_ignored` 的回调，variant 内部拼错的字段会被静默忽略而不是拒绝。`ConfigSection` 的实现者要求这类 typed field 时必须自行处理：或对该枚举加 `#[serde(deny_unknown_fields)]`（要求它不与 defaults 深合并出的多余字段冲突），或用一个显式的 raw-fields struct 手写 `Deserialize` 并校验 `kind` 与随附字段的一致性。`plugins/session` 的 `SessionExpiry`/`CookieProtection` 采用这种写法，是本仓库覆盖这条边界的参照实现。

零配置 listener 只绑定 loopback。N>1 使用 wildcard listen 时必须显式配置可达 advertise，或提供 `fabric.pod_ip` 保留端口并生成地址；advertise 不得是 unspecified 或 multicast。配置 `fabric.psk` 时 `fabric.cluster.advertise` 还必须等于对端 socket 实际看到的地址，节点间不得经过端口映射或 NAT 网关。seed 启动期只校验 hostname/IP、括号 IPv6 与非零端口，boot 也不查询 DNS：只有 IP seed 交给 chitchat，hostname seed 由 Fabric 自己的 seed 循环在运行时解析，本机还没有任何对端时按 gossip 间隔重解析，集群形成后每 60 秒重解析一次，只向不在成员视图里的地址发 Syn。各 seed 并发解析，每次限时 5 秒；失败、超时或解析为空计入 `kxed_fabric_seed_resolve_failed_total`，seed 转为失败时写一条 warn，恢复时写一条 info。`fabric.node_id` 与 `fabric.generation` 必须同时省略或设置，单边设置、空值和 generation 0 均失败。成员 gossip 固定使用 chitchat `ProtocolVersion::V0`，同一执行面不得混用不兼容协议。

## 官方插件

插件特有的连接、认证、授权和安全配置由对应 [plugin README](../plugins/README.md) 维护。Fly 账户配置只由已注册的 `FlyAccountPlugin` 读取；它要求 SessionPlugin 的 `session.cookie.http_only=true` 和 `session.cookie.path="/"`。账户路由和 service 由应用构造，合同见 [Fly](FLY.md#账户与会话)。Task 数据源与恢复语义见 [Task 存储协议](../capabilities/task/STORAGE.md)，选择由应用决定，不随进程数量自动切换。Livecell 的转发和恢复语义见 [runtime 合同](LIVECELL.md)。
