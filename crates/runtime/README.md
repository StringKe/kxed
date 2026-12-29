# kxed-runtime

在 [`kxed` 主包](../kxed/README.md) 里，查询、任务、事件、在线推送和常驻对象可以一起使用。自行组装运行时时，`kxed-runtime` 默认不启用任何特性。按 [Cargo.toml](Cargo.toml) 选择需要的模块。

## 按工作类型选接口

| 场景 | 选择 | 需要预先决定 |
| --- | --- | --- |
| 客户端等待返回值或事件流 | [Procedure](../../docs/reference/PROCEDURE.md) | 是否对外开放、输入约束与调用身份 |
| 在请求结束后独立完成工作 | [Task](docs/TASK.md) · [定时计划](docs/TASK.md#暂停和恢复计划) | 是否需要持久化、重试时如何去重 |
| 多个消费者分别处理同一事实 | [Event](docs/EVENT.md) | 允许丢失、需要确认，还是每个订阅独立持久化 |
| 向当前在线用户或房间发送消息 | [Presence](docs/PRESENCE-GUIDE.md) | 是否还需要离线补发，如何处理部分节点不可达 |
| 要求同一业务键串行执行 | [Resident](docs/RESIDENT.md) | 实例被回收或接管后，如何恢复状态与防止旧实例覆盖 |

## 按包选择特性

| 需要做什么 | Feature | 参考 |
| --- | --- | --- |
| 声明查询、写入或订阅 | `procedure` | [Procedure](../../docs/reference/PROCEDURE.md) |
| 将过程转发到远端 | `procedure-client` 包含 `procedure` 和 `http-client` | [过程调用](../../docs/reference/PROCEDURE.md) |
| 实现接收外部调用和凭据的宿主适配器 | `procedure-host` 包含 `procedure`。仓库对启用方有白名单 | [依赖方向](../../docs/maintainers/LAYOUT.md) |
| 提交后台任务、定时执行或编排子任务 | `task` | [Task](docs/TASK.md) |
| 将任务写入 SQL | `task-sqlite`、`task-postgres` 或 `task-mysql`，均含 `task-sql` 和 `task` | [持久化与事务](docs/TASK-STORAGE.md) |
| 用 Redis 或 Valkey 存任务 | `task-redis` 含 `task`，启用 TLS 选 `task-redis-tls` | [Redis 接入](docs/TASK-REDIS.md) |
| 通知订阅者 | `event` | [投递模式与重试](docs/EVENT.md) |
| 查询用户在线状态、推送消息或广播 | `presence` | [接入](docs/PRESENCE-GUIDE.md) · [投递结果](docs/PRESENCE.md) |
| 按实体串行处理请求、故障后接管 | `resident` | [Resident](docs/RESIDENT.md) |
| 维护成员、建立节点间会话 | `fabric` | [路由与队列](docs/FABRIC.md) · [握手与密钥轮换](docs/FABRIC-TRANSPORT.md) |
| 实现节点间安全通道和对等连接池 | `cluster-transport`，也随 `fabric` 开启 | [节点传输](docs/FABRIC-TRANSPORT.md) |

`event`、`presence` 和 `resident` 自动启用 `fabric`。模块路径为 `kxed_runtime::<模块名>`，如 `kxed_runtime::presence`。

## 其他 feature

| Feature | 用途 |
| --- | --- |
| `http-client` | `http_client::client_builder` 和 `build_client` 构造出站客户端。`OutboundHttpOptions` 默认建连超时 10 秒，不跟随重定向。总超时由外层或 `with_timeout` 指定。`with_protocol_retry(ProtocolRetryPolicy::Never)` 可关闭底层协议重试 |
| `redis-script` | `redis_script::LuaScript` 支持给定脚本摘要或首次使用时在本机计算。优先执行 `EVALSHA`，遇 `NOSCRIPT` 改用 `EVAL` |
| `tls-client`、`tls-client-ring`、`tls-client-aws-lc-rs` | 生成 TLS 配置，选择加密库 |
| `aws-lc-rng` | 由用到 aws-lc 的特性自动打开，应用无需直接选择。主包启动时据此提前初始化加密随机源 |
| `testing` | 启用运行时和 `kxed-core` 的测试接口 |
| `fuzz` | 暴露模糊测试入口 |

对用户提供的 URL 发请求时，业务应用请用[出站 HTTP 插件](../plugins/docs/HTTP-CLIENT.md)配置目标访问策略、限额与超时。底层客户端构造器只负责连接选项。

[文档](../../docs/README.md) · [仓库](https://github.com/StringKe/kxed) · [主包](https://crates.io/crates/kxed)
