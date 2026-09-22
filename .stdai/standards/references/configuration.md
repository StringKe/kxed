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
| `server.management.bind` | `KXED__SERVER__MANAGEMENT__BIND` | 空；配置后 `/healthz`、`/readyz`、`/metrics` 移到该端口 |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | `true` |
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | `true` |
| `tasks.concurrency` | `KXED__TASKS__CONCURRENCY` | `64`，范围 1..=4096 |
| `tasks.scheduled.items` | `KXED__TASKS__SCHEDULED__ITEMS` | `4096`，上限 4096 |
| `tasks.scheduled.horizon` | `KXED__TASKS__SCHEDULED__HORIZON` | `30d`，大于 0 且不超过 `365d` |
| `tasks.admission_timeout` | `KXED__TASKS__ADMISSION_TIMEOUT` | `1s`，大于 0 且不超过 `60s` |
| `tasks.control_timeout` | `KXED__TASKS__CONTROL_TIMEOUT` | `1s`，只约束无参的 `drain`/`shutdown`，不截断 lifecycle 窗口 |
| `tasks.remote_execute_timeout` | `KXED__TASKS__REMOTE_EXECUTE_TIMEOUT` | `5s`，大于 0 且不超过 `24h` |
| `fabric.cluster.bind` | `KXED__FABRIC__CLUSTER__BIND` | `127.0.0.1:7900` |
| `fabric.gossip.bind` | `KXED__FABRIC__GOSSIP__BIND` | `127.0.0.1:7901` |
| `fabric.seeds` | `KXED__FABRIC__SEEDS` | 空 |
| `fabric.placement.quorum` | `KXED__FABRIC__PLACEMENT__QUORUM` | `1`；`fabric.seeds` 非空时必须 ≥ 2，为空时必须为 1 |
| `fabric.psk` | `KXED__FABRIC__PSK` | 空，至少 8 字符；只加端点准入，边界与轮换见 `SECURITY.md` |
| `livecell.forward.trusted_proxy` | `KXED__LIVECELL__FORWARD__TRUSTED_PROXY` | `disabled`，可选 `forwarded_headers`，与 `security.trusted_proxy.policy` 对齐 |
| `livecell.assets.local_dir` | `KXED__LIVECELL__ASSETS__LOCAL_DIR` | 空串表示不覆盖；目录须存在、可读、UTF-8，且全集群一致 |
| `livecell.assets.publish_dir` | `KXED__LIVECELL__ASSETS__PUBLISH_DIR` | 空串表示不导出；写成 `<hash>/<public path>` |
| `livecell.assets.base_url` | `KXED__LIVECELL__ASSETS__BASE_URL` | 空串表示用内置 `/_livecell/assets/`；只接受站内绝对路径或 http/https 绝对 URL |

## Resident

`residents` 是 typed section，字段拼接后由 `ResidentSettings::validate` 校验，错误只含字段名，不回显配置值。

| Config key | Environment key | 默认值 |
|---|---|---|
| `residents.hosting.enabled` | `KXED__RESIDENTS__HOSTING__ENABLED` | `true`；`false` 时本进程不发布 `resident_hosting`，只能作为调用方 |
| `residents.capacity.instances` | `KXED__RESIDENTS__CAPACITY__INSTANCES` | `16384`，范围 1..=262144 |
| `residents.capacity.mailbox` | `KXED__RESIDENTS__CAPACITY__MAILBOX` | `64`，范围 1..=4096 |
| `residents.capacity.id_bytes` | `KXED__RESIDENTS__CAPACITY__ID_BYTES` | `8388608`（8 MiB），范围 1..=256 MiB |
| `residents.call_timeout` | `KXED__RESIDENTS__CALL_TIMEOUT` | `5s`，大于 0 且不超过 `60s` |
| `residents.activate_timeout` | `KXED__RESIDENTS__ACTIVATE_TIMEOUT` | `5s`，大于 0 且不超过 `60s` |
| `residents.deactivate_timeout` | `KXED__RESIDENTS__DEACTIVATE_TIMEOUT` | `2s`，大于 0、不超过 `30s` 且不大于 `call_timeout` |
| `residents.idle_timeout` | `KXED__RESIDENTS__IDLE_TIMEOUT` | `5m`，不超过 `24h`；`0s` 表示常驻。只对省略 `idle` 的 `#[resident]` 声明生效 |
| `residents.placement.lease_tick` | `KXED__RESIDENTS__PLACEMENT__LEASE_TICK` | `500ms`，范围 `50ms`..=`5s` |
| `residents.placement.lease_ttl` | `KXED__RESIDENTS__PLACEMENT__LEASE_TTL` | `3s`，不超过 `60s` 且 ≥ 4 × `lease_tick` |
| `residents.placement.claim_grace` | `KXED__RESIDENTS__PLACEMENT__CLAIM_GRACE` | `1s`，不超过 `30s` |
| `residents.placement.release_timeout` | `KXED__RESIDENTS__PLACEMENT__RELEASE_TIMEOUT` | `1s`，大于 0、不超过 `60s` 且小于 `call_timeout` |
| `residents.placement.max_redirects` | `KXED__RESIDENTS__PLACEMENT__MAX_REDIRECTS` | `3`，范围 0..=8 |

## Fail closed

旧的扁平环境变量和职责枚举入口被明确拒绝。非法、非 UTF-8 或未知 typed field 在启动期失败，包括需要 config-rs 强制转换的取值（`bool` 写成 `1`/`0`/`on`/`off`、数字写成字符串）。`residents.*` 越界或跨字段矛盾拒绝启动；`fabric.placement.quorum` 与 `fabric.seeds` 配对不合法拒绝启动；`tasks.*` 越过上表上限拒绝启动。声明了 `#[resident]` 时 `residents.hosting.enabled = true` 与 `tasks.execution.enabled = false` 的组合拒绝启动。同时装载 Livecell 与官方 `SecurityPlugin` 时，CSP 未放行 script/style/connect 或 `security.body_limit_bytes` 小于 Livecell 的 `max_upload_bytes` 也拒绝启动。secret 使用 `SecretString` 等 `secrecy` 类型；框架错误、`Debug` 和运行时日志不得输出 secret、JWT、cookie、业务 payload、body 或 uid 原值。

运行期与本机发布相同放置视图指纹的成员数（含本机）低于 `fabric.placement.quorum` 时，本进程的 Resident 与 Cron 放置 degraded：不创建 Cron occurrence、不发起 handoff，Resident 调用返回 `Unavailable`。发布 `resident_hosting` 的进程连续 degraded 超过 30 秒后 `/readyz` 返回 503。

零配置时全部 listener 绑定 loopback、seeds 为空、quorum 为 1，可直接作为 N=1 backend。N>1 只需为相同 binary 配置可信私网 bind、advertise 和 seeds，并把 `fabric.placement.quorum` 设为 `N/2 + 1`（2 进程为 2，此时无容错）。
