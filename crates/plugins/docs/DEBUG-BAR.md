# 页面调试条与全框架 Trace（`debug_bar`）

[官方插件](README.md)

`DebugBarPlugin` 把当前查看者的请求耗时、SQL、渲染与插件事件汇总到页面底部。先检查请求响应头 `X-Kxed-Debug-Id`，再按编号查看详情。要查当前进程的跨请求记录，可使用独立的 [Inspect](INSPECT.md)。

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["debug-bar"] }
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

启用 `debug-bar` 后，`kxed::logging` 会挂载采集层。自行组装 `tracing_subscriber::Registry` 时需调用 `.with(kxed::plugins::debug_bar::layer())`。缺少这一层时会记录启动警告，Span 和日志面板也会缺少数据。

在开发机上启用插件，并为已登录的查看者配置下文的访问权限。

```toml
# config/debug_bar.toml
enabled = true
activation = "cookie"
```

1. 用已获授权的浏览器打开业务页面。在同源页面发送 `POST /_debug/activate`，确认返回 `{"active":true}` 并签发 `kxed_debug` Cookie。
2. 刷新页面，检查业务请求的 `X-Kxed-Debug-Id`。再发 `GET /_debug/traces`，核对列表中的编号、路径和耗时。调试端点自身不参与采集。
3. 调试结束后发送 `POST /_debug/deactivate`。若需立即移除已留存的记录，再发送 `DELETE /_debug/traces`。停用 Cookie 不会删除已有记录。

下面的浏览器控制台片段只在当前站点激活调试条。将路径中的前缀换成应用配置的端点。

```js
const response = await fetch('/_debug/activate', {
  method: 'POST',
  headers: { 'X-Kxed-Debug-Action': 'activate' },
})
if (!response.ok) throw new Error(String(response.status))
console.log(await response.json())
```

## 配置项（`[debug_bar]`）

| 键 | 默认值 | 说明 |
| --- | --- | --- |
| `debug_bar.enabled` | `false` | 关闭时不挂请求中间件，不注册调试端点 |
| `debug_bar.endpoint` | `"/_debug"` | 端点与前端模块挂载前缀。须以 `/` 开头、不能以 `/` 结尾，不能含空格 |
| `debug_bar.activation` | `"cookie"` | `cookie` 要求受权查看者激活。`always` 对受权请求持续采集，清除 Cookie 不改变此策略 |
| `debug_bar.allow_anonymous_in_dev` | `false` | 开启后，开发环境允许匿名查看，也会放行未获授权器批准的已登录查看者。共享环境慎用 |
| `debug_bar.record_sql_params` | `false` | 只在开发环境显式开启时记录最多 32 个 SQL 绑定参数 |
| `debug_bar.max_traces` | `200` | 全局内存环形缓冲最大保留条数（`1..=2000`） |
| `debug_bar.max_bytes_per_trace` | `262144` | 单条 trace 估算字节上限，4096 到 2097152 |
| `debug_bar.max_spans` | `512` | 单条 trace 最多采集的 Span 数，1 到 4096 |
| `debug_bar.max_entries_per_panel` | `256` | 单条 trace 每个面板最多保留的事件数，1 到 2048 |
| `debug_bar.ttl` | `"10m"` | 单条 trace 在内存中的存活时长，必须大于零 |
| `debug_bar.slow_sql` | `"50ms"` | 慢 SQL 预警阈值 |
| `debug_bar.duplicate_sql_threshold` | `3` | 同模板 SQL 重复次数预警阈值，至少为 2。用于定位可能的 N+1 查询 |
| `debug_bar.large_html_bytes` | `262144` | HTML 响应体积预警阈值字节数 |

## 安全边界与隔离

### 谁可以查看

插件把 `local`、`dev`、`development` 和 `test` 视为开发环境，忽略大小写。其他环境启用插件时，必须提供 `Authorizer` 或 `DebugBarPlugin::with_access_check`。此时打开 `allow_anonymous_in_dev` 会导致启动失败。

| 请求条件 | 查看权限与记录归属 |
| --- | --- |
| 配置了 `with_access_check` | 回调优先，返回 `Some(owner_subject)` 放行，`None` 拒绝。应用要为需要隔离的查看者返回不同的值 |
| 已登录，配置了授权器 | 默认检查动作 `Debug::Action::"Inspect"` 与资源 `Debug::"bar"`。通过后按 `guard:subject` 保存 |
| 已登录，开发环境没有授权器 | 按已登录身份放行，无需打开匿名开关 |
| 开发环境打开匿名开关，未设自定义回调 | 未登录请求共用 `dev:anonymous`，彼此可见记录。已登录请求即使授权器未批准也会放行，但仍按本人的 `guard:subject` 隔离 |

签名 Cookie 决定是否采集。查询列表、读取详情、加载资源和清空记录仍会逐次检查查看权限。未授权访问端点返回 403，查询其他归属或不存在的编号返回 404。Cookie 有效期 8 小时，设置 `HttpOnly`、`SameSite=Lax`，开发环境以外还设置 `Secure`。

有应用密钥环时，从当前密钥派生签名密钥。未提供时使用实例随机密钥，重启或切换实例可能需重新激活。记录只保存在当前实例的内存中。具体判断见[访问规则](../src/debug_bar/access.rs)和[隔离测试](../src/debug_bar/tests.rs)。

### 哪些信息会留下

请求 Cookie 只记录名称和长度。结构化事件、Span 和日志字段按[脱敏规则](../../core/src/debug_trace/redact.rs)过滤。SQL 模板替换部分字面值，开启参数记录后还会按值的特征过滤和截断。不要把令牌、用户隐私或原始请求体放进日志消息、事件摘要、自定义字段或 SQL 注释。自由文本会被截断，仍可能包含敏感内容。

超过面板条数、Span 或字节预算时，检查详情的 `truncated` 标记。调试条使用同源脚本模块和 Shadow DOM。响应有调试编号却看不到面板时，先检查页面 CSP 和资源请求。通用注入只处理未编码、可解析为 UTF-8、包含 `</body>` 且不超过 16 MiB 的 HTML，已有调试根节点时不会重复注入。

## 端点清单（以默认前缀 `/_debug` 为例）

| 方法与路径 | 说明 |
| --- | --- |
| `GET /_debug/traces` | 查询当前归属的最近记录和激活状态。`limit` 默认 30，限制为 1 到 200 |
| `DELETE /_debug/traces` | 清空当前归属的内存记录，返回清除数量 |
| `GET /_debug/traces/{id}` | 读取本人的单条完整 trace 详情，非本人归属返回 `404` |
| `POST /_debug/activate` | 为当前受权查看者签发绑定 `owner_subject` 的 `HttpOnly` 激活 Cookie（同源 CSRF 校验） |
| `POST /_debug/deactivate` | 清除当前查看者的激活 Cookie（同源 CSRF 校验） |
| `GET /_debug/i18n` | 返回前端三语词典（`?locale=en\|zh-CN\|hi`） |
| `GET /_debug/assets/*` | 提供同源前端模块与样式（`kxed-debug.js`、`panels.js`、`kxed-debug.css`） |

写操作优先检查 `Sec-Fetch-Site`，接受 `same-origin` 或 `none`。缺少该头时检查 `Origin` 的主机与端口是否匹配 `Host`。二者都缺失的客户端须提供 `X-Kxed-Debug-Action` 或 `X-Requested-With`，仍需通过查看权限检查。

## 面板清单

调试条自带 `timeline`（含 HTTP 请求与响应摘要）和 `logs` 两个面板。官方插件启用后注册自己的面板：`business`（Procedure / Task / Mesh）、`sql`、`livecell`、`web_ssr`、`cedar`、`cache`、`redis`、`session`、`http_client`、`outbox`、`i18n`、`security`、`settings`、`templates`、`state_machine`、`mail`、`object_store`、`webhook`、`delivery` 和 `nsh`。未启用的插件不注册对应面板。

## 插件自报 Trace 能力

在 `Plugin::build` 中用 `ctx.register_trace_contributor(...)` 注册 `TraceContributor` 实现，通过 `TracePanelDescriptor` 声明列或自定义渲染器。前端自定义渲染器用 `window.KxedDebug.registerPanel` 注册。

请求路径使用 `kxed::debug_trace::record_with(...)`。将构建摘要和字段的工作放入闭包，避免未采集时执行这些操作。可参考 [SeaORM 上报实现](../src/seaorm/trace.rs)。
