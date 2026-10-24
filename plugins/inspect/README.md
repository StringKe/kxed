# kxed-plugin-inspect

`kxed-plugin-inspect` 是官方请求调试 plugin，对应 Laravel Telescope 的请求页：tracing Layer 把最近的业务请求摘要存进进程内环形缓冲，`InspectPlugin` 在运维端口提供 `GET /inspect/requests`，开了 `livecell-fly` 时还可以挂 Fly 的请求记录页。每条摘要有路由模板、方法、状态码、耗时、`x-request-id`、该请求执行的 SQL 语句形状与耗时，以及请求处理期间的 WARN 与 ERROR 日志。

```toml
[dependencies]
kxed = { git = "https://github.com/StringKE/kxed.git", features = ["inspect"] }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../README.md#快速开始)。

## 用法

<!-- 不编译：写的是 facade 路径，plugin crate 不依赖 facade；同一用法由 crates/kxed/src/tests/http_inspect.rs 编译 -->
```rust,ignore
use kxed::plugins::inspect::InspectPlugin;
use kxed::prelude::*;

App::new()
    .management_bind("127.0.0.1:9090".parse()?)
    .plugin(InspectPlugin::new());
```

```bash
curl 'http://127.0.0.1:9090/inspect/requests?status=5xx&limit=20'
```

facade 的 `inspect` feature 让 `Logging::init`（`run` 与 `supervise` 入口安装的进程日志）自动装上 Layer。应用自己安装 subscriber 时写 `tracing_subscriber::registry().with(kxed::plugins::inspect::layer())`；不要经 `Logging::layer` 追加，那里的层套用 `RUST_LOG` 的过滤器，`RUST_LOG=warn` 时 Layer 看不到请求 span。Layer 带自己的过滤器，不随 `RUST_LOG` 变化；没有 `InspectPlugin` 在记录时，它在过滤器里挡下全部事件，事件不会构造。开启记录而进程里没装 Layer 时，start 写一条 warn。

响应状态与 SQL 语句都靠 TRACE 级事件送到 Layer。依赖图里任何 crate 打开 tracing 的 `max_level_*` 或 `release_max_level_*` feature（feature 在全图合并）把 TRACE 编译掉时，什么请求都记不下来，开启记录的 start 同样写一条 warn。

## 记录什么

一条记录在请求 span 关闭时写入，只记业务端口上产生了响应头的请求：探针、`/metrics`、运维端口上的请求与没等到响应头就被取消的请求不记。

| 字段 | 内容 |
| --- | --- |
| `id` | 本进程内递增的序号，重启后从 1 开始 |
| `request_id` | 请求的 `x-request-id`，上游沿用的 id 可能重复 |
| `method`、`route` | 方法与匹配到的路由模板（如 `/orders/{id}`），没有匹配时是 `unmatched`；不是请求路径，不含 query string |
| `status`、`elapsed_ms` | 状态码，从准入到响应头产生的毫秒数（带小数，精确到微秒） |
| `statement_count`、`statement_elapsed_ms` | 这个请求经 `kxed-plugin-seaorm` 执行的全部语句数与总耗时 |
| `statements` | 按语句形状合并的 `{sql, count, elapsed_ms, failures}`，按首次出现的顺序至多 32 种 |
| `logs`、`logs_omitted` | 请求处理期间的 WARN 与 ERROR 日志 `{level, target, message}`，至多 16 条，之后的只计数 |

请求头（含 `Authorization` 与 cookie）、请求体与 query string 都不进记录。日志正文连同字段至多 512 字节；告警原文由业务代码写出，可能含业务数据。`database.slow_statement_threshold` 打开的慢语句告警（target `sqlx::query`）带 SQL 原文，它的 `summary` 与 `db.statement` 两个字段按下文的语句形状记录；这条告警不带方言，按「事件没带方言」的规则处理。语句来自 `kxed-plugin-seaorm` 每条语句执行后在请求 span 内写的 TRACE 事件，事件带语句的方言；不经 SeaORM 的 SQL 不在统计里。

SQL 只记语句形状。SeaORM 交给数据库的是占位符形式的语句，绑定参数从不记录；手写 SQL 里内联的字面量按方言换成 `?`：

| 写法 | PostgreSQL | MySQL | SQLite |
| --- | --- | --- | --- |
| 单引号字符串 | 换成 `?`，反斜杠只在 `E'..'` 里转义 | 换成 `?`，反斜杠转义 | 换成 `?`，反斜杠不转义 |
| 双引号 | 标识符，保留 | 字符串，换成 `?` | 标识符，保留 |
| `$$..$$`、`$tag$..$tag$` | 换成 `?` | 换成 `?` | 换成 `?` |

数字与 `X'..'` 这类带前缀的字面量换成 `?`，反引号标识符与 `$1`、`?` 占位符保留，注释去掉。事件没带方言时双引号内容一律换成 `?`；单引号字符串里出现反斜杠时字面量在哪里结束取决于方言，这时写 `? ...` 并丢掉其后整段。超过 1024 字节的语句截到 1024 字节再接 ` ...`。

## 运维端点

`GET /inspect/requests` 只挂在运维端口（`server.management.bind`），不进业务端口；没有配置运维端口时它不对外提供，启动写一条 warn。运维端口不带认证，和 `/metrics` 一样只绑回环或私网地址。响应是 `{capacity, recorded, requests}`，`requests` 新的在前，每项是上表的字段加 `started_unix_ms`。

| 查询参数 | 含义 |
| --- | --- |
| `route` | 只留路由模板相同的请求 |
| `status` | 状态码（`404`）或类别（`5xx`） |
| `request_id` | 只留这个 `x-request-id` |
| `min_elapsed_ms` | 只留耗时不短于这个毫秒数的请求 |
| `limit` | 至多返回几条，1 到 200，缺省 50；上限与 `inspect.max_entries` 无关，一次响应至多约 8 MiB |

参数写错或出现别的参数时返回 400 `{"error": "invalid_query", "message": ..}`，message 写出合法写法。

## Fly 请求记录页

开了 `livecell-fly` 时，facade 在 `InspectPlugin` 开启记录的进程里把缓冲包成 `Arc<dyn RequestLog>` 放进 AppState，`kxed::plugins::livecell::fly::ops::RequestsResource` 用它列出请求、打开详情看 SQL 与告警，只对运维开放。写法见 [Fly 的请求记录页](../../docs/FLY.md#请求记录页)。

## 多进程与容量

缓冲只在本进程内存里：N>1 部署每个进程只看得到自己处理的请求，重启后清空。一个 App 只能注册一个 `InspectPlugin`，再注册一个是重复 plugin，启动失败。全局 subscriber 每进程只有一个，请求 span 也不带 App 身份：同一进程里有几个 App 各自开启记录（测试里常见）时，每个 `InspectPlugin` 都记下它启动之后本进程的每条请求，不按 App 区分；其中一个停机只停它自己的记录。每条记录至多约 40 KiB（32 种语句形状各 1 KiB，16 条日志各 512 字节），`inspect.max_entries` 的上限 10000 对应约 400 MiB；缺省 1000 条，常见请求每条远小于上限。

## Config

| key | default | contract |
| --- | --- | --- |
| `inspect.enabled` | 不设 | 不设时 debug 构建记录、release 构建不记录；release 构建要记录必须写 `true`。为 `false` 或 release 下不设时不提供缓冲、不挂路由，Layer 什么都不记；构建类型的判定见表后 |
| `inspect.max_entries` | `1000` | 环形缓冲保留的请求条数，1 到 10000，满了淘汰最旧的一条 |

构建类型按编译本 crate 时的 `debug-assertions` 判定。Cargo 把 `[profile.release]` 的取值用于依赖图里的全部 crate，`cargo build --release` 的应用里它与应用一致；在 `[profile.release.package."*"]` 或 `[profile.release.package.kxed-plugin-inspect]` 里给依赖打开 `debug-assertions` 时，本 crate 按 debug 处理，不设 `enabled` 也记录。

配置错误在 section 读取时判定，`config check` 预检与 start 报同一条错误，错误只写合法范围，不回显取值。环境变量按 `KXED__INSPECT__ENABLED` 这样的双下划线分层。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-inspect --open` 生成。
