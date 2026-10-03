# kxed-plugin-redis

`kxed-plugin-redis` 是基于 Fred 的官方 Redis 与 Valkey plugin，管理 pool、timeout、reconnect、health probe 和 shutdown。

```toml
[dependencies]
kxed-core = "0.1"
kxed-plugin-redis = { version = "0.1", features = ["rustls-ring"] }
```

这是发布到 crates.io 之后的写法；发布前改用 git 依赖，见[仓库 README 快速开始](../../README.md#快速开始)。

本 plugin 依赖的 Fred 带有 kxed 仓库 [`third_party/`](../../third_party/README.md) 里的补丁：调用方已放弃的命令在断线重连后不再写出，command channel 满时不再泄漏排队计数。Cargo 只读取根 workspace 的 `[patch.crates-io]`，下游应用要在自己的根 `Cargo.toml` 写上同一行，否则拿到的是 crates.io 原版 Fred，上面两条保证不成立：

```toml
[patch.crates-io]
fred = { git = "https://github.com/StringKe/kxed.git" }
```

同时用到 SQL 存储或 SeaORM 的应用还要加 `sqlx-core` 一行，完整片段与原因见[仓库 README 的依赖补丁](../../README.md#依赖补丁)。

可选 features 包含 `rustls`、`rustls-ring`、`sentinel`、`replicas` 和 `unix-sockets`。`replicas` 同时解锁 Fred 的 `Pool::replicas()` 读入口与 `redis.replica.*` 读偏好配置。`rediss` 与 `valkeys` scheme 在没有编译 TLS feature 时配置校验失败，错误写出需要开启的 feature（facade `redis-rustls` 或 `redis-rustls-ring`），不能退化为明文连接；`redis+unix` 与 `valkey+unix` 缺 `unix-sockets` 时同样写出 facade feature `redis-unix-sockets`。应用可直接注册 `RedisPlugin`，`kxed::plugins::redis` 只是便利 re-export。

`rustls` 用 aws-lc-rs 作为 rustls 的 crypto provider，`rustls-ring` 用 ring；两者同时开启时用 ring。plugin 在建立 TLS 配置时显式传入所选 provider，不调用 `CryptoProvider::install_default`，不依赖也不修改进程级默认 provider，因此依赖图里同时出现 aws-lc-rs 与 ring（例如 facade 经 sea-orm 固定编入 ring）时 start 不会 panic。应用其他组件若依赖进程级默认 provider，仍由应用自己安装。

Task 的 Redis 存储只接受 standalone 实例；本 plugin 的 cluster 与 sentinel scheme 有配置解析覆盖，仓库没有真实 cluster 或 sentinel 拓扑的测试轮次。

## Config

`redis.url` 使用 `SecretString`，startup、health 和 shutdown 错误不会输出 URL 或 credentials。这些错误保留 Fred 的 error kind 与原文，用来区分网络、认证、TLS 与服务端拒绝；Config 与 URL 类错误可能回显节点地址，只保留 kind。配置校验只检查 URL，不读证书库。`rediss` 与 `valkeys` 的系统根证书在 start 时于阻塞线程中加载一次，受 `redis.startup_timeout` 约束，业务 pool 与 ready 阶段的探测 client 共用这次加载的 TLS connector；证书库读取失败或超时时 start 以 TLS 配置错误失败，不报告为 URL 错误。超时后后台线程仍会读完证书库，进程退出时 Tokio runtime 会等它结束。

| key | default | contract |
|---|---:|---|
| `redis.url` | `""` | 启用 plugin 时必须是 Fred 支持且不超过 8192 bytes 的 URL；错误按原因区分长度与字符、未知 scheme、缺 feature 与解析失败，只回显 scheme |
| `redis.pool_size` | `8` | `1..=256` |
| `redis.startup_timeout` | `10s` | `1ms`..=`5m`，覆盖 TLS 根证书加载、connect 与握手 |
| `redis.connection_timeout` | `5s` | `1ms`..=`5m` |
| `redis.command_timeout` | `5s` | `1ms`..=`5m` |
| `redis.health_check_interval` | `30s` | `1s`..=`24h` |
| `redis.health_check_timeout` | `2s` | `1ms`..=`5m` |
| `redis.health_failure_threshold` | `3` | `1..=100`，连续失败达到该次数才降级 readiness |
| `redis.max_command_buffer_len` | `10000` | 每个 client `1..=65536` |
| `redis.reconnect_max_attempts` | `0` | Fred 的 `0` 表示持续重连；非 `0` 时次数耗尽即终局失败 |
| `redis.reconnect_min_delay` | `100ms` | `1ms`..=`5m`，按整毫秒交给 Fred |
| `redis.reconnect_max_delay` | `30s` | `1ms`..=`5m`，且不小于最小 delay |
| `redis.reconnect_backoff_base` | `2` | `2..=16` |
| `redis.replica.lazy_connections` | `true` | 仅 `replicas` feature；懒连接副本节点 |
| `redis.replica.primary_fallback` | `true` | 仅 `replicas` feature；无可用副本时回落主节点 |
| `redis.replica.ignore_reconnection_errors` | `true` | 仅 `replicas` feature；为 `true` 时要求 `primary_fallback=true` |

时长取 humantime 文本，例如 `500ms`、`5s`；整数或带 `_ms`、`_secs` 后缀的旧键在 section 解析期报错。

`pool_size * max_command_buffer_len` 不得超过 `1048576`，防止两个独立合法值组合成失控的 process command backlog。

## State 与 lifecycle

Plugin start 建立并验证 Fred `RedisPool`，成功后才发布 state。每个 client 的 connection task 一创建就归 plugin 持有，start 在等待连接时被取消也由 shutdown 或 emergency drop 收回。连接失败、startup timeout 或 state 冲突时 abort 并 join 全部 connection task，错误只报告首因，只有 task panic 才记为回滚失败。任一 connection task 在连接确认前结束时，start 立即失败，不等满 `redis.startup_timeout`，首因取该 task 带回的 Fred 错误。

ready 阶段建立一条只用于探测的独立 Fred client（配置与 pool 相同，单连接），等待它连接时同样监视 connection task：task 在连接确认前结束时 ready 立即失败，首因取该 task 带回的 Fred 错误，ready 在等待期间被取消时该 task 随即被 abort；连接成功后执行首次 `PING`，随后由 managed health task 先探测再等待地周期检查。探测不经过业务 pool，命令排满 pool 队列时探测不会因排队超时而误降级；该 client 的 connection task 由 health task 持有，health task 退出即 abort，其重连次数耗尽同样让 plugin `fail`。

非集群部署的每次检查在 `PING` 之后再读 `INFO replication`，端点报告 `role:slave` 或 `role:replica` 时算一次失败，因为被 `REPLICAOF` 降级的旧主节点仍应答 `PING` 而写入全部返回 `READONLY`。这一轮同时强制探测 client 重连：旧主节点不断开普通连接，探测只发 `PING` 与 `INFO` 收不到 `READONLY`，只有重连才会重新解析 DNS 故障转移端点并落到新主节点；`INFO` 被 ACL 或 rename 禁用时只以 `PING` 判定。命令收到 `READONLY`、`LOADING` 或 `CLUSTERDOWN` 时 Fred 断开并重连该 client，故障转移后重新解析到新主节点。

单次失败不改变 readiness：连续失败达到 `redis.health_failure_threshold` 才把本 plugin 的 readiness 转红，随后任意一次成功立即恢复 ready。降级前的每次失败与降级本身写带 Fred 原文的 warn，降级期间的失败只写 debug，恢复写 info。降级只作用于 `/readyz`，不关闭进程 admission，也不把本进程移出 Resident 放置候选集，因此一次网络抖动只摘 LB 流量、不触发实体冷迁移。

`redis.reconnect_max_attempts` 非 `0` 且重连次数耗尽时，Fred 结束该 client 的 connection task 且不再重连；health task 在下一轮检查时以 managed task 失败退出，manager 据此 `fail` 本 plugin 并关闭 admission，由编排重启进程。readiness 只反映探测连接：业务 client 重连持续失败（例如 ACL 密码轮换后的 `WRONGPASS`、`max number of clients reached`）时 Fred 不结束 connection task，这类故障对所有实例同时成立，摘流量不能恢复；health task 每轮检查汇总上一轮以来业务 client 的连接错误，写一条带失败次数与最近一条 Fred 原文的 warn。

`redis.command_timeout` 到期只让本次命令返回超时错误，Fred 不因此断开连接。每个连接因此开启 Fred 的 unresponsive 检查：非 pub/sub、非阻塞命令在途超过 `redis.command_timeout` 仍收不到任何回复时，断开该连接并按 `redis.reconnect_*` 重连，检查间隔为该值的三分之一（至少 10ms）。不回 RST 的黑洞主节点因此在一个命令超时量级内被替换，不必等内核重传耗尽（Linux 默认约 15 分钟）。连接同时开启 TCP keepalive，空闲 15s 后每 5s 探测一次，探测次数取内核默认值。unresponsive 检查从最近一次写入开始计时，持续有新命令写入的连接会一直重置这个计时；Linux 上连接因此另设 `TCP_USER_TIMEOUT` 为 `redis.command_timeout`，已发出的数据超过该时长未被确认时由内核断开连接。其他平台没有这个 socket 选项，持续写入的黑洞连接仍由内核重传上限决定。执行时间合法地超过 `redis.command_timeout` 的命令（例如大型 Lua 脚本）会触发这次重连，需相应调大该值。

shutdown 只使用 lifecycle 总窗口的 10%（至少 250 ms，不超过剩余 deadline），其后 plugin 的 shutdown 共用剩下的期限。全部 client 都处于已连接状态时，shutdown 发送 quit 并逐个 join 每个 client 自己的 connection task。任一 client 正在重连时直接 abort 并 join 全部 connection task：重连中的 Fred router 收不到 quit 的关闭通知，也不读取命令队列。quit 失败、超时与 emergency drop 都逐个 abort，避免任何 Fred router task 脱离应用生命周期。quit 失败或超时时错误以 quit 错误为首因，abort 后回收到的 connection task panic 作为附带错误一并返回，与 start 回滚的结构一致。quit 成功后的逐个 join 与直接 abort 的路径同样不丢结局：首个失败 task 的错误作首因，其余每个 task 的失败、panic 或 join 超时都作为附带错误返回。直接 package consumer 从 `AppState` 取得公开的 `RedisPool`，命令编码、reconnect 和 protocol 行为继续由 Fred 提供。

## 测试

默认测试连接仓库内的仿造服务端。真实服务端用例 `a_real_server_serves_commands_through_the_plugin_pool` 读 `KXED_TEST_REDIS_URL`，运行 `cargo test --locked -p kxed-plugin-redis --all-features --test real_server -- --ignored`。

API 文档：https://docs.rs/kxed-plugin-redis
