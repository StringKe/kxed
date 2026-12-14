# kxed-runtime

应用从 [`kxed` 主包](../kxed/README.md) 接入。自行组装运行时时，`kxed-runtime` 默认不启用任何 feature，按需在 [Cargo.toml](Cargo.toml) 选择模块。

| 需要做什么 | Feature | 参考 |
| --- | --- | --- |
| 声明查询、写入或订阅 | `procedure` | [Procedure](../../docs/reference/PROCEDURE.md) |
| 把过程暴露给外部调用方，或经 `RpcRouter` 转发到远端 | `procedure-host` 或 `procedure-client`，两者均含 `procedure` | [过程调用](../../docs/reference/PROCEDURE.md) |
| 提交后台任务、定时执行或编排子任务 | `task` | [Task](docs/TASK.md) |
| 将任务写入 SQL | `task-sqlite`、`task-postgres` 或 `task-mysql`，均含 `task-sql` 和 `task` | [持久化与事务](docs/STORAGE.md) |
| 用 Redis 或 Valkey 存任务 | `task-redis` 含 `task`，启用 TLS 选 `task-redis-tls` | [Redis 接入](docs/REDIS.md) |
| 通知订阅者 | `event` | [投递模式与重试](docs/EVENT.md) |
| 查询用户在线状态、推送消息或广播 | `presence` | [接入](docs/PRESENCE-GUIDE.md) · [投递结果](docs/PRESENCE.md) |
| 按实体串行处理请求、故障后接管 | `resident` | [Resident](docs/RESIDENT.md) |
| 维护成员、建立节点间会话 | `fabric` | [路由与队列](docs/FABRIC.md) · [握手与密钥轮换](docs/FABRIC-TRANSPORT.md) |

`event`、`presence` 和 `resident` 自动启用 `fabric`。模块路径为 `kxed_runtime::<模块名>`，如 `kxed_runtime::presence`。

## 其他 feature

| Feature | 用途 |
| --- | --- |
| `http-client` | 构造出站 HTTP 客户端 |
| `redis-script` | 优先执行 `EVALSHA`，遇 `NOSCRIPT` 改用 `EVAL` |
| `tls-client`、`tls-client-ring`、`tls-client-aws-lc-rs` | 生成 TLS 配置，选择加密库 |
| `testing` | 启用运行时和 `kxed-core` 的测试接口 |
| `fuzz` | 暴露模糊测试入口 |

[文档](../../docs/README.md) · [仓库](https://github.com/StringKe/kxed) · [主包](https://crates.io/crates/kxed)
