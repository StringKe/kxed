# 页面调试条与全框架 Trace（`debug_bar`）

`DebugBarPlugin` 提供嵌入式页面调试条与插件自报 trace 聚合能力：关闭态零采集、零堆分配；开启态经 fail-closed 权限门禁与签名 `HttpOnly` Cookie 激活，在页底 Shadow DOM 调试条展示首屏请求与后续 Livecell、WS、SSE 交互的耗时、SQL、渲染及各插件自报面板。

## 快速接入

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["debug-bar"] }
```

<!-- 不编译：应用入口示例片段，需在完整 kxed 工程中构建 -->
```rust,ignore
use kxed::plugins::debug_bar::DebugBarPlugin;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().plugin(DebugBarPlugin::new()).run().await
}
```

开启 `debug-bar` feature 后，`kxed::logging` 会自动挂载 `kxed::plugins::debug_bar::layer()`；自行组装 `tracing_subscriber::Registry` 的应用需手动调用 `.with(kxed::plugins::debug_bar::layer())`。

## 配置项（`[debug_bar]`）

| 键 | 默认值 | 说明 |
| --- | --- | --- |
| `debug_bar.enabled` | `false` | 全局总开关；为 `false` 时不挂中间件、不暴露端点且零分配跳过 |
| `debug_bar.endpoint` | `"/_debug"` | 调试端点与同源前端模块挂载前缀 |
| `debug_bar.activation` | `"cookie"` | 激活模式：`"cookie"`（需受权查看者显式激活签名 `HttpOnly` Cookie）或 `"always"` |
| `debug_bar.allow_anonymous_in_dev` | `false` | 仅限 `local` / `dev` 环境显式允许未登录调试；非开发环境设为 `true` 拒绝启动 |
| `debug_bar.record_sql_params` | `false` | 仅非生产环境且显式设为 `true` 时记录经脱敏后的 SQL 绑定参数 |
| `debug_bar.max_traces` | `200` | 全局内存环形缓冲最大保留条数（`1..=2000`） |
| `debug_bar.max_bytes_per_trace` | `262144` | 单条 trace 估算字节上限（默认 256 KiB） |
| `debug_bar.max_spans` | `512` | 单条 trace 最多采集的 Span 数量 |
| `debug_bar.max_entries_per_panel` | `256` | 单条 trace 每个面板最多保留的事件数 |
| `debug_bar.ttl` | `"10m"` | 单条 trace 在内存缓冲中的存活时长 |
| `debug_bar.slow_sql` | `"50ms"` | 慢 SQL 预警阈值 |
| `debug_bar.duplicate_sql_threshold` | `3` | 同模板 SQL 重复次数预警阈值（自动标记 N+1） |
| `debug_bar.large_html_bytes` | `262144` | HTML 响应体积预警阈值字节数 |

## 安全边界与隔离

- 非 `local` / `dev` 环境开启 `debug_bar.enabled = true` 时，必须已注册 `Authorizer`（默认校验 Cedar 动作 `Debug::Action::"Inspect"`，资源 `Debug::"bar"`）或通过 `DebugBarPlugin::with_access_check` 提供只读鉴权回调，否则启动阶段 fail-closed 拒绝。
- `DebugStore` 每条记录强制绑定 `owner_subject`；查看者仅能查询或清空本人的 trace，跨查看者读取 `GET /_debug/traces/{id}` 一律返回 `404`。
- 所有字段、SQL 模板、Cookie、Header 与 URL 在写入会话前统一经过 `kxed::debug_trace::redact` 脱敏，不留存凭据或 Cookie 明文。
- 页面注入采用零内联脚本的同源 ES 模块与 Shadow DOM，严格遵守 `script-src 'self'`（以及 `web_ssr` 的 CSP nonce）。

## 端点清单（以默认前缀 `/_debug` 为例）

| 方法与路径 | 说明 |
| --- | --- |
| `GET /_debug/traces` | 查询本人最近的 trace 摘要列表（`?limit=30`）与当前 Cookie 激活状态 |
| `DELETE /_debug/traces` | 清空本人的内存 trace 缓冲（须带同源 `Origin` / `Sec-Fetch-Site: same-origin` 或 `X-Requested-With` 头） |
| `GET /_debug/traces/{id}` | 读取本人的单条完整 trace 详情，非本人归属返回 `404` |
| `POST /_debug/activate` | 为当前受权查看者签发绑定 `owner_subject` 的 `HttpOnly` 激活 Cookie（同源 CSRF 校验） |
| `POST /_debug/deactivate` | 清除当前查看者的激活 Cookie（同源 CSRF 校验） |
| `GET /_debug/i18n` | 返回前端三语词典（`?locale=en\|zh-CN\|hi`） |
| `GET /_debug/assets/*` | 提供同源前端模块与样式（`kxed-debug.js`、`panels.js`、`kxed-debug.css`） |

## 面板清单

内置与官方插件共提供 13 个面板（按顺序）：`timeline`（含 HTTP 请求与响应摘要）、`business`（Procedure / Task / Mesh）、`sql`、`livecell`、`web_ssr`、`cedar`、`cache`、`redis`、`session`、`http_client`、`outbox`、`i18n`、`logs`。未启用的插件不注册对应面板。

## 插件自报 Trace 能力

任意官方插件或业务插件均可在 `Plugin::build` 中通过 `ctx.register_trace_contributor(...)` 注册实现 `TraceContributor` 的结构体，声明自己的 `TracePanelDescriptor`（含声明式列格式或自定义前端渲染器 `window.KxedDebug.registerPanel`）并在请求路径中调用 `kxed::debug_trace::record_with(...)` 上报事件；未接入的插件不受任何影响。
