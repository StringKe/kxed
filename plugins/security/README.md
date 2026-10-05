# kxed-plugin-security

`kxed-plugin-security` 使用 Tower HTTP 组件提供 body limit、有界 rate limit 与按路径分档的限流、CORS、WebSocket Origin 校验、CSRF 拒绝、sensitive header 与 security response header，并同时覆盖 HTTP 和独立 WebSocket graph。

```toml
[dependencies]
kxed-core = "0.1"
kxed-plugin-security = "0.1"
```

这是发布到 crates.io 之后的写法；发布前改用 git 依赖，见[仓库 README 快速开始](../../README.md#快速开始)。

应用可直接注册 `SecurityPlugin`，也可以启用 `kxed` 的 `security` feature 后使用 `kxed::plugins::security` 便利 re-export。

| package feature | facade feature | 作用 |
|---|---|---|
| 无 | `security` | `SecurityPlugin::new()`，限流在进程内计数 |
| `redis` | `security-redis` | 增加 `SecurityPlugin::redis()`，限流计数存在 `RedisPlugin` 的 Redis 里，见 [集群共享限流](#集群共享限流) |

## Config

| key | default | contract |
|---|---:|---|
| `security.body_limit_bytes` | `1048576` | `1..=1073741824`；同时是 axum extractor 的上限 |
| `security.rate_limit.requests_per_second` | `100` | `1..=1000000`，每个来源 key 的全局速率 |
| `security.rate_limit.burst` | `200` | `1..=1000000` |
| `security.rate_limit.routes` | `[]` | 最多 32 档；每档 `path_prefix`（以 `/` 开头，最多 256 bytes，不含 `?`、`#`、空白与控制字符，不重复）、`requests_per_second` 与 `burst`（均为 `1..=1000000`） |
| `security.rate_limit.redis_timeout` | `"100ms"` | `1ms..=5s`；`SecurityPlugin::redis()` 每次限流判定等待 Redis 的上限 |
| `security.rate_limit.per_process_in_cluster` | `false` | 承认 `SecurityPlugin::new()` 在集群中按进程计数；未承认时已在集群中的进程启动失败 |
| `security.cors.allow_origins` | `[]` | 最多 128 个 WHATWG URL 序列化形式的 HTTP origin（小写 `scheme://host[:port]`，省略默认端口，没有尾部 `/`、path、query 与 fragment；IPv4 写完整点分十进制，IPv6 写压缩形式，IDN 写 punycode，host 不含百分号编码），每个最多 2048 bytes；不符合时启动失败并在错误中给出应写的形式 |
| `security.cors.allow_credentials` | `false` | 不能与 wildcard origin 组合 |
| `security.cors.enforce_websocket_origin` | `true` | 校验 WebSocket upgrade 的 `Origin` |
| `security.csrf.enabled` | `true` | 拒绝浏览器发起的跨站写请求 |
| `security.trusted_proxy.policy` | `disabled` | `disabled` 或 `forwarded_headers` |
| `security.trusted_proxy.rate_key_buckets` | `4096` | `1..=65536`，来源 key 的 bucket 数 |

配置项写错时启动失败，错误写出完整键名，例如 `rate_limit.routes[1].path_prefix`。

HSTS、CSP、`X-Content-Type-Options` 和 `Referrer-Policy` 位于 `security.headers`。每个配置值最多 8192 bytes，必须是合法 HTTP header；HSTS 必须包含正数 `max-age`，`X-Content-Type-Options` 固定为 `nosniff`。HSTS、CSP 与 `X-Content-Type-Options` 覆盖 handler 写入的同名 header；`Referrer-Policy` 只在响应没有该 header 时写入，路由可以为单个响应设置更严格的策略，例如 Fly 账户页的 `no-referrer`。

## 来源 key 与限流

限流按来源 key 计数，来源 IP hash 到 `security.trusted_proxy.rate_key_buckets` 个 bucket，limiter 的 key 基数因此有上限。

| `trusted_proxy.policy` | 来源 | 取不到时 |
|---|---|---|
| `disabled` | 连接对端 IP（kxed host 为 HTTP 与独立 WebSocket listener 注入的 `ConnectInfo<SocketAddr>`），不读任何代理 header | host 没有注入 `ConnectInfo` 时全部请求共用一个 key |
| `forwarded_headers` | 只信任一层代理：`X-Forwarded-For` 的最右一项；没有该 header 时依次取 `X-Real-IP` 与 `Forwarded` 最后一个元素的 `for=` | 返回 503，不回落到连接对端，避免入口配置失效后全部请求共用代理 IP 一个 key |

`forwarded_headers` 只适用于部署入口已经删除客户端伪造 header 并写入可信来源地址的环境；三个来源 header 合计最多解析 2048 bytes，超出按取不到处理。直接暴露应用 listener 时保持 `disabled`。

全局限流对每个请求先扣一次。`security.rate_limit.routes` 再按路径前缀叠加一档：`/login` 覆盖 `/login` 与 `/login/totp`，不覆盖 `/loginx`；以 `/` 结尾的前缀覆盖其下全部路径；多档都匹配时只取最长前缀的一档。分档与全局共用同一个来源 key。`SecurityPlugin::new()` 在进程内计数，N 个副本时整个部署的实际上限是配置值的 N 倍。集群中必须选 `SecurityPlugin::redis()`，或设 `security.rate_limit.per_process_in_cluster = true` 显式承认按进程计数：

| 情况 | 行为 |
|---|---|
| 启动时进程已在集群中（配置了 Fabric seeds），未承认 | start 失败，错误写出 `security.rate_limit.per_process_in_cluster` 与 `SecurityPlugin::redis()` 两条出路 |
| 启动时进程已在集群中，已承认 | 正常启动，写一条 warn，`kxed_security_rate_limit_process_local_clustered` 为 1 |
| 启动时单进程，运行期才被其他节点加入 | 进程已在服务，不再失败；写一条 warn，gauge 置 1，告警规则据此提示 |

`SecurityPlugin::redis()` 忽略 `per_process_in_cluster`，gauge 保持 0。

## 集群共享限流

`SecurityPlugin::redis()` 把全局与分档的计数放进 `RedisPlugin` 的 Redis，集群内所有进程扣同一个计数，配置值就是整个部署的上限。它要求注册 `RedisPlugin`，缺少时启动失败。

| 项目 | 行为 |
|---|---|
| 算法 | GCRA，与进程内 governor 相同：每秒 `requests_per_second` 个，最多 `burst` 个同时到达 |
| 原子性 | 一个 Lua 脚本同时检查全局与命中的分档，任一档超限时都不扣，返回需要等待的时间 |
| 时钟 | 取 Redis 服务器的 `TIME`，各进程时钟偏差不影响计数 |
| key | `kxed:security:rate:{<来源 IP>}:<档>`，全局档写 `*`，分档写 `path_prefix`；来源 IP 是 hash tag，Redis Cluster 下同一请求的各档在同一个 slot。key 按来源 IP 原文区分，不像进程内那样先 hash 到 `rate_key_buckets` 个 bucket，计数回满（理论到达时刻）后约 1 毫秒过期 |
| Redis 出错或超过 `redis_timeout` | 返回带 `Retry-After: 1` 的 503，计 `rate_backend`。放行会让每个进程各自不受限，因此拒绝；Redis 故障期间公开路由全部 503，Redis 要按业务依赖对待；`deploy/observability/prometheus-overload.yaml` 的 `KxedSecurityRateBackendFailing` 在它持续 5 分钟时告警 |

每个请求多一次 Redis 往返（`EVALSHA`），延迟随 Redis 距离增加。

## HTTP graph

Plugin 在 singleton `HttpStage::Security` 注册一次 transform，同时覆盖公开 HTTP 和独立 WebSocket upgrade graph。全部 layer 都在 startup 构建，请求热路径不扫描 plugin registry。由内到外依次是 body limit、分档限流、全局限流、`body_limit` 计数、CSRF、CORS、WebSocket Origin、响应头与 sensitive header marking：被 CSRF 或 Origin 拒绝的请求不消耗限流 token，403、413 与 429 都带安全响应头。

`security.body_limit_bytes` 同时装成 `axum::extract::DefaultBodyLimit`，`Bytes`、`Json` 等 extractor 的上限跟随它；路由自己设置的 `DefaultBodyLimit` 在内层，仍然优先。kxed host 的 `server.http.max_body_bytes`（默认 2 MiB）在外层对全部请求按字节计数，生效上限取两者较小值，调大本值超过 2 MiB 时要同时调大 host 的值。整条 handler 的执行期限由 kxed host 的 `server.http.handler_timeout` 约束，不属于本 package。

`allow_origins` 为空时不安装 `CorsLayer`。非空时，只有同时带 `Origin` 与 `Access-Control-Request-Method` 的 OPTIONS 预检由 Security stage 直接应答，不进入路由，也不消耗 rate limit token；其他 OPTIONS 请求照常经过 rate limit 并进入应用路由。`CorsLayer` 只决定响应头，不拒绝请求。

## WebSocket Origin 与 CSRF

浏览器的 WebSocket 握手不走 CORS，跨源页面可以带着用户 cookie 发起 upgrade。两道门禁按同一规则判定来源：`Origin` 的 host 与端口等于请求的 `Host`（缺 `Host` 时取 URI authority）即为同源，不比较 scheme，入口代理终止 TLS 时 `https://` 页面打到 `http` 应用仍算同源；或者 `Origin` 按字节等于 `allow_origins` 中的某一项。`allow_origins = ["*"]` 只放宽 CORS 响应头，不放宽这两道门禁。部署入口必须把原始 `Host` 转给应用。

| 门禁 | 适用请求 | 放行 | 拒绝 |
|---|---|---|---|
| `security.cors.enforce_websocket_origin` | 带 `Connection: Upgrade` 与 `Upgrade: websocket` 的请求 | `Origin` 同源或在 allowlist | 缺 `Origin` 或跨源：403，计 `websocket_origin` |
| `security.csrf.enabled` | GET、HEAD、OPTIONS、TRACE 以外的方法 | 见下表 | 其余：403，计 `csrf` |

CSRF 对非安全方法按顺序判定：

1. 有 `Sec-Fetch-Site`：值为 `same-origin` 或 `none` 放行；否则 `Origin` 在 allowlist 放行；其余 403。
2. 没有 `Sec-Fetch-Site`、有 `Origin`：`Origin` 同源或在 allowlist 放行；其余 403。
3. 两者都没有、请求不带 `Cookie` 头：放行，这是 Bearer token、API key 等非浏览器客户端。
4. 两者都没有、请求带 `Cookie` 头：403。

非浏览器 WebSocket 客户端需要发送与 `Host` 同源的 `Origin`；带 cookie 的非浏览器 HTTP 客户端（脚本、测试工具）同样要发送同源 `Origin`。CSRF 判定无状态，不需要 token：浏览器发起的跨站写请求一定带 `Sec-Fetch-Site` 或 `Origin`。第 4 条不按 cookie 名判定，因为会话 cookie 名由 session、Livecell 等各 plugin 各自配置，按名单判定会漏；代价是不发送 `Origin` 的旧浏览器同源表单会被拒绝。GET 等安全方法不经过 CSRF 判定，handler 不应在这些方法里产生副作用。要让任意来源的浏览器页面跨站写入的公开 API 需要关闭 `security.csrf.enabled`，并且不能依赖 cookie 认证。

## Metrics

每次拒绝计入 `kxed_security_reject_total{reason}`，拒绝只计数不逐条写日志，避免日志量随攻击流量放大。

| reason | 响应 | 条件 |
|---|---|---|
| `body_limit` | 413 | 请求体超过 `security.body_limit_bytes`（按 Content-Length 直接拒绝，或读 body 时超限）；handler 自己返回的 413 不计入 |
| `rate_limit` | 429 | 全局或分档限流；带 `Retry-After` 与 `x-ratelimit-after`，值是按整秒向上取整的等待时长，至少 1 |
| `forwarded_header` | 503 | `forwarded_headers` 策略下来源 header 超预算或无法解析 |
| `websocket_origin` | 403 | WebSocket upgrade 缺 `Origin` 或跨源 |
| `csrf` | 403 | 跨站写请求 |
| `rate_backend` | 503 | `SecurityPlugin::redis()` 的 Redis 出错或超过 `security.rate_limit.redis_timeout`；带 `Retry-After: 1` |

另有 gauge `kxed_security_rate_limit_process_local_clustered`：`SecurityPlugin::new()` 所在进程处于集群中时为 1，否则为 0（见「来源 key 与限流」）。

Plugin start 把 `SecurityMetrics` 发布到 `AppState`，`rejects(reason)` 读单个计数，`process_local_clustered()` 读 gauge，`render_metrics()` 输出带 `# HELP` 的全部 reason 与 gauge，零值也输出。`SecurityReject` 标为 `#[non_exhaustive]`，以后增加 reason 不破坏下游 match。启用 kxed facade 的 `security` feature 时固定 renderer 把它写进 `/metrics`；直接依赖本 package 的 host 自行把 `render_metrics()` 接到自己的 exporter。

operations graph 不经过该 transform。TLS termination、OIDC 和按身份或 guard 分档的配额不属于这个 package。

API 文档：https://docs.rs/kxed-plugin-security
