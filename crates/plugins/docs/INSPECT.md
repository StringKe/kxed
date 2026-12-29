# 排查慢请求

[官方插件](README.md)

用 `GET /inspect/requests` 按请求编号、状态或路由查当前进程最近的请求、SQL 和告警。记录保存在内存中，重启后清空。要从业务页面查看本人的记录，使用[页面调试条](DEBUG-BAR.md)。

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["inspect"] }
```

运维端口没有认证。只绑定回环或受限私网地址。调试构建默认采集，发布构建需在 `inspect.toml` 中加 `enabled = true`。监听地址写在 `server.toml` 的 `[management]` 中。

```toml
# config/server.toml
[management]
bind = "127.0.0.1:9090"
```

```toml
# config/inspect.toml
max_entries = 1000
```

注册 `InspectPlugin`。使用默认日志时，`App::run` 会挂载采集层。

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

先向业务端口发送请求。再从运维端口查询最近 20 条 5xx 和耗时至少 200 毫秒的请求。

```bash
curl 'http://127.0.0.1:9090/inspect/requests?status=5xx&limit=20'
curl 'http://127.0.0.1:9090/inspect/requests?min_elapsed_ms=200'
```

响应中 `capacity` 是容量，`recorded` 是当前记录数，`requests` 按时间从新到旧排列。列表为空时，先去掉筛选条件，并检查请求是否落在当前节点。

## 查看请求记录

### 记录什么

耗时从请求准入算到响应头产生。探针 `/healthz`、`/readyz`、`/metrics` 和运维请求不计入。采集器不保存请求头、查询参数或请求体。

| 字段 | 记录内容 |
| --- | --- |
| `id`、`started_unix_ms` | 进程内递增序号、请求开始时间（Unix 毫秒） |
| `request_id` | 关联的 `x-request-id` |
| `method`、`route` | HTTP 方法、路由模板。未匹配时为 `unmatched` |
| `status`、`elapsed_ms` | HTTP 状态码、耗时毫秒数（微秒精度） |
| `statement_count`、`statement_elapsed_ms` | 插件执行的 SQL 条数和累计耗时 |
| `statements` | 按语句结构合并的 `{sql, count, elapsed_ms, failures}`，最多 32 种 |
| `logs`、`logs_omitted` | 请求内的 WARN、ERROR，最多 16 条，每条 512 字节。额外条数计入 `logs_omitted` |

同一条 SQL 的 `count` 很高时，检查是否在循环里逐条查询。记录不含绑定参数。原生 SQL 中的单引号字符串、`$$…$$`、十六进制和数字会按数据库方言替换成 `?`，单条截到 1024 字节。

### 运维端点查询参数与 Fly 面板集成

可以组合筛选条件。参数非法时返回 400 `invalid_query`。

| 查询参数 | 过滤效果 |
| --- | --- |
| `route` | 精确匹配路由模板（如 `route=/api/orders/{id}`） |
| `status` | 精确状态码（如 `404`）或大类通配（如 `5xx`、`4xx`） |
| `request_id` | 按 `x-request-id` 精准定位单次请求 |
| `min_elapsed_ms` | 仅返回总耗时不低于该毫秒数的慢请求 |
| `limit` | 返回条数，默认 50，允许 1 到 200 |

在 Fly 中启用 `livecell-fly` 并挂载 `kxed::plugins::livecell::fly::ops::RequestsResource`，可从[请求记录页](../../livecell/docs/FLY.md#请求记录页)查看 SQL 和日志。

### 开发态运行时 MCP 端点（`POST /inspect/mcp`）

采集开启后，同一运维端口提供无状态的 JSON-RPC 2.0 接口。开启采集的发布构建也会注册它。此接口独立于 [Procedure MCP](RPC-MCP.md)，访问范围由运维端口的网络边界决定。

接口支持 `initialize`、`ping`、`tools/list` 和 `tools/call`。初始化响应声明协议版本 `2025-06-18`。请求体上限为 64 KiB，省略 `id` 的通知返回 202。工具查询的 `limit` 默认 20，允许 1 到 200，和 HTTP 列表默认的 50 条不同。

| MCP 工具名 | 作用与可选参数 |
| --- | --- |
| `inspect_requests` | 参数同 `GET /inspect/requests` |
| `inspect_errors` | 状态码至少 400，或存在 WARN、ERROR 日志。可按 `route` 和 `limit` 筛选 |
| `inspect_slow_sql` | SQL 失败、同类语句次数达到 `min_repeats`（默认 3），或累计 SQL 耗时达到 `min_elapsed_ms`（默认 50） |
| `inspect_panels` | 已注册的面板描述和最近的面板记录。可按 `request_id` 和 `limit` 筛选 |

以下调用查询最近 5 条包含错误或告警的记录。运维地址需与实际绑定一致。

```bash
curl -sS -H 'Content-Type: application/json' \
  --data '{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"inspect_errors","arguments":{"limit":5}}}' \
  'http://127.0.0.1:9090/inspect/mcp'
```

先检查顶层 `error`，再看 `result.isError`。成功时可直接读取 `result.structuredContent`。参数错误可能出现在工具的文本结果。参见[运维 MCP 测试](../tests/inspect/integration/mcp.rs)。

## 配置

| 键 | 默认 | 含义 |
| --- | --- | --- |
| `inspect.enabled` | 随构建模式 | 显式关闭时停止采集并移除查询路由 |
| `inspect.max_entries` | `1000` | 每进程保留 1 到 10000 条，写满后淘汰最旧记录 |

## 自定义日志订阅器与多实例边界

- 缺少 SQL 记录时，检查自建订阅器是否挂载 `.with(kxed::plugins::inspect::layer())`。运行时过滤和编译期日志级别都要保留 TRACE。
- 多副本部署时按节点查询。单条记录最多约 40 KiB，一次查询最多约 8 MiB。
