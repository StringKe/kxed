# 请求调试记录

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

在进程内有界环形缓冲区中记录最近业务请求的路由、状态码、微秒级耗时、执行的 SeaORM SQL 语句形状/次数/耗时以及处理期间触发的 `WARN`/`ERROR` 日志，通过内网运维端口 `GET /inspect/requests`、开发态 Streamable HTTP MCP 端点 `POST /inspect/mcp` 或 Fly 后台请求记录页快速定位慢接口、N+1 查询与报错现场。

## 快速接入

在 `Cargo.toml` 开启主包 `kxed` 的 `inspect` 特性（独立组装可依赖 `kxed-plugins = { version = "0.0.13-alpha", features = ["inspect"] }`）：

```toml
[dependencies]
kxed = { version = "0.0.13-alpha", features = ["inspect"] }
```

在应用配置文件中开启内网运维监听端口（Debug 构建默认自动开启记录；生产 Release 构建需显式写 `inspect.enabled = true` 才会记录）：

```toml
[server.management]
bind = "127.0.0.1:9090"

[inspect]
max_entries = 1000
```

在应用中注册 `InspectPlugin::new()`（主包默认日志初始化已自动挂载采集 Layer）：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::inspect::InspectPlugin;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(InspectPlugin::new())
        .run()
        .await
}
```

通过运维端口筛选状态码异常或慢请求：

```bash
curl 'http://127.0.0.1:9090/inspect/requests?status=5xx&limit=20'
curl 'http://127.0.0.1:9090/inspect/requests?min_elapsed_ms=200'
```

## 核心用法

### 记录什么

仅记录业务端口上已产出响应头的真实业务请求（自动跳过 `/healthz`、`/readyz`、`/metrics` 与运维端口自身请求），绝不采集请求头（`Authorization` / `Cookie`）、Query 参数或请求体，防止敏感凭据留存内存：

| 字段 | 记录内容 |
| --- | --- |
| `id`、`started_unix_ms` | 进程内单调递增序号与请求开始毫秒时间戳 |
| `request_id` | 关联的 `x-request-id` |
| `method`、`route` | HTTP 方法与命中的路由模板（如 `/api/orders/{id}`，未匹配路由记为 `unmatched`） |
| `status`、`elapsed_ms` | 响应状态码与从准入到产出响应头的耗时（精确到微秒） |
| `statement_count`、`statement_elapsed_ms` | 本次请求经 `kxed-plugins` 执行的 SQL 总条数与累计耗时 |
| `statements` | 按 SQL 语句形状合并统计的 `{sql, count, elapsed_ms, failures}`（最多保留前 32 种形状，一眼识别 N+1 循环查询） |
| `logs`、`logs_omitted` | 请求 Span 内产生的 `WARN` 与 `ERROR` 日志（最多保留 16 条、单条 <= 512 字节，超出计入 `logs_omitted`） |

SQL 字面量自动脱敏：SeaORM 绑定参数天然不进记录；手写原生 SQL 中的内联单引号字符串、`$$..$$` 块、十六进制字面量与数字自动按数据库方言（PostgreSQL、MySQL、SQLite）替换为 `?` 占位符，单条超过 1024 字节自动截断。

### 运维端点查询参数与 Fly 面板集成

`GET /inspect/requests` 仅挂载在无认证的内网运维端口（请务必只绑定 `127.0.0.1` 或私网网卡），支持以下组合过滤参数（非法参数返回 400 `invalid_query`）：

| 查询参数 | 过滤效果 |
| --- | --- |
| `route` | 精确匹配路由模板（如 `route=/api/orders/{id}`） |
| `status` | 精确状态码（如 `404`）或大类通配（如 `5xx`、`4xx`） |
| `request_id` | 按 `x-request-id` 精准定位单次请求 |
| `min_elapsed_ms` | 仅返回总耗时不低于该毫秒数的慢请求 |
| `limit` | 返回条数上限，范围 `1..=200`（默认 `50`，按最新请求在前倒序排列） |

与 Fly 管理后台联动：同时开启 `livecell-fly` 特性时，可通过 `kxed::plugins::livecell::fly::ops::RequestsResource` 直接在运维后台页面可视化检索请求列表、展开查看 SQL 统计与告警日志（详见 [Fly 请求记录页](../../livecell/docs/FLY.md#请求记录页)）。

### 开发态运行时 MCP 端点（`POST /inspect/mcp`）

开启记录时，同一内网运维端口同时挂载无状态 JSON-RPC 2.0 Streamable HTTP 端点 `POST /inspect/mcp`，供 Claude Code、Cursor 等本地 AI 编码代理实时读取运行态异常与慢 SQL：

| MCP 工具名 | 作用与可选参数 |
| --- | --- |
| `inspect_requests` | 按 `route`、`status`（如 `4xx`、`5xx`、`422`）、`request_id`、`min_elapsed_ms`、`limit` 查询最近业务请求明细 |
| `inspect_errors` | 直接筛出状态码 `>= 400` 或产生了 `WARN` / `ERROR` 日志的异常请求现场（可选 `route`、`limit`） |
| `inspect_slow_sql` | 定位单次请求内重复执行同一 SQL 形状（`min_repeats`，默认 `3`，用于捕获 N+1 查询）或 SQL 总耗时超阈值（`min_elapsed_ms`，默认 `50`）的请求 |

## Config

| key | default | contract |
| --- | --- | --- |
| `inspect.enabled` | 不设 | 未设置时 Debug 构建开启、Release 构建关闭（生产临时排查需显式设为 `true`；关闭时零采集开销且不挂路由） |
| `inspect.max_entries` | `1000` | 进程内环形缓冲区保留的最大请求条数，范围 `1..=10000`（满额淘汰最旧记录） |

## 自定义日志订阅器与多实例边界

- **自建 Tracing Subscriber 注意**：使用 `App::run` 默认日志时无需额外配置；若应用自行初始化 `tracing_subscriber::registry()`，请直接挂载 `.with(kxed::plugins::inspect::layer())`（不要受 `RUST_LOG=warn` 过滤挡住底层 `TRACE` 级 SQL 事件，也不要在 Cargo 依赖图中开启 `tracing/release_max_level_*` 编译期裁剪掉 `TRACE`）。
- **单实例内存视角与容量上限**：环形缓冲仅保存在当前节点内存中（多副本部署下每个节点展示各自处理的请求，重启清空）；单条记录极端上限约 40 KiB，默认 `1000` 条典型内存占用仅数兆字节。
