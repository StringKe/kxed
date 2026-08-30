---
type: references
name: configuration
description: ConfigLoader 优先级链、环境变量映射、关键默认值与 fail-closed 行为
applyTo:
  - "crates/core/**"
  - "deploy/**"
  - "config/**"
---

`ConfigLoader` 基于 `config-rs` 与 `dotenvy` 组装不可变 `ConfigRepository`，是框架、官方 plugin 和业务 plugin 的唯一配置入口。typed `ConfigSection` 提供 namespace、默认值和启动期校验，解析后按类型缓存。不增加平行的扁平环境变量解析。

## 优先级

从低到高：

```text
ConfigLoader::with_default
-> config/**/*.toml
-> config/environments/<KXED_ENV>/**/*.toml
-> .env
-> .env.<KXED_ENV>
-> process KXED__* environment
-> ConfigLoader::with_override
```

默认环境是 `local`，`KXED_ENV` 选择环境目录，`KXED_CONFIG_DIR` 选择配置目录；也可通过 builder 显式设置 `root`、`config_dir` 和 `environment`。文件路径形成 namespace：`config/server.toml` 是 `server`，`config/plugins/mail.toml` 是 `plugins.mail`。环境变量用双下划线映射层级。

## 关键默认值

| Config key | Environment key | 默认值 |
|---|---|---|
| `server.public.enabled` | `KXED__SERVER__PUBLIC__ENABLED` | `true` |
| `server.http.bind` | `KXED__SERVER__HTTP__BIND` | `127.0.0.1:8080` |
| `server.http.max_in_flight` | `KXED__SERVER__HTTP__MAX_IN_FLIGHT` | `4096`，范围 1..=65536 |
| `server.websocket.bind` | `KXED__SERVER__WEBSOCKET__BIND` | 空，使用 HTTP upgrade |
| `server.tcp.bind` | `KXED__SERVER__TCP__BIND` | `127.0.0.1:9443` |
| `server.udp.bind` | `KXED__SERVER__UDP__BIND` | `127.0.0.1:9444` |
| `server.udp.idle_timeout` | `KXED__SERVER__UDP__IDLE_TIMEOUT` | `30s`，大于 0 且不超过 `1h` |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | `true` |
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | `true` |
| `tasks.concurrency` | `KXED__TASKS__CONCURRENCY` | `64`，范围 1..=4096 |
| `fabric.cluster.bind` | `KXED__FABRIC__CLUSTER__BIND` | `127.0.0.1:7900` |
| `fabric.gossip.bind` | `KXED__FABRIC__GOSSIP__BIND` | `127.0.0.1:7901` |
| `fabric.seeds` | `KXED__FABRIC__SEEDS` | 空 |

## Fail closed

旧的扁平环境变量和职责枚举入口被明确拒绝。非法、非 UTF-8 或未知 typed field 在启动期失败。secret 使用 `SecretString` 等 `secrecy` 类型；框架错误、`Debug` 和运行时日志不得输出 secret、JWT、cookie、业务 payload、body 或 uid 原值。

零配置时全部 listener 绑定 loopback、seeds 为空，可直接作为 N=1 backend。N>1 只需为相同 binary 配置可信私网 bind、advertise 和 seeds。
