# kxed-plugin-security

`kxed-plugin-security` 使用 Tower HTTP 组件提供 body limit、timeout、CORS、sensitive header、security response header 与有界 rate limit，并同时覆盖 HTTP 和独立 WebSocket graph。

```toml
[dependencies]
kxed-core = "0.1"
kxed-plugin-security = "0.1"
```

应用可直接注册 `SecurityPlugin`，也可以启用 `kxed` 的 `security` feature 后使用 `kxed::plugins::security` 便利 re-export。

## Config

| key | default | contract |
|---|---:|---|
| `security.body_limit_bytes` | `1048576` | `1..=1073741824` |
| `security.request_timeout_ms` | `30000` | `1..=300000` |
| `security.rate_limit.requests_per_second` | `100` | `1..=1000000` |
| `security.rate_limit.burst` | `200` | `1..=1000000` |
| `security.cors.allow_origins` | `[]` | 最多 128 个 WHATWG URL 序列化形式的 HTTP origin（小写 `scheme://host[:port]`，省略默认端口，没有尾部 `/`、path、query 与 fragment；IPv4 写完整点分十进制，IPv6 写压缩形式，IDN 写 punycode，host 不含百分号编码），每个最多 2048 bytes；不符合时启动失败并在错误中给出应写的形式 |
| `security.cors.allow_credentials` | `false` | 不能与 wildcard origin 组合 |
| `security.cors.enforce_websocket_origin` | `false` | 为 `true` 时要求 `allow_origins` 非空且非 wildcard |
| `security.trusted_proxy.policy` | `disabled` | `disabled` 或 `forwarded_headers` |
| `security.trusted_proxy.rate_key_buckets` | `4096` | `1..=65536` |

HSTS、CSP、`X-Content-Type-Options` 和 `Referrer-Policy` 位于 `security.headers`。每个配置值最多 8192 bytes，必须是合法 HTTP header；HSTS 必须包含正数 `max-age`，`X-Content-Type-Options` 固定为 `nosniff`。HSTS、CSP 与 `X-Content-Type-Options` 覆盖 handler 写入的同名 header；`Referrer-Policy` 只在响应没有该 header 时写入，路由可以为单个响应设置更严格的策略，例如 Fly 账户页的 `no-referrer`。

`forwarded_headers` 只适用于部署入口已经删除客户端伪造 header 并写入可信来源地址的环境。相关 header 合计最多解析 2048 bytes；`X-Forwarded-For`、`X-Real-IP` 与 `Forwarded` 都缺失或都解析不出 IP 时返回 503，不回落到连接对端地址，避免入口配置失效后全部请求共用代理 IP 一个 key。来源 hash 到固定 bucket 数，限制 rate limiter key 基数。`disabled` 不读取来源 header，使用单个 process key；直接暴露应用 listener 时保持该模式，其速率是整个 public graph 的合并上限。

## HTTP graph

Plugin 在 singleton `HttpStage::Security` 注册一次 transform，同时覆盖公开 HTTP 和独立 WebSocket upgrade graph。body limit、rate limit、timeout、CORS、response header 与 sensitive header marking 都在 startup 构建，请求热路径不扫描 plugin registry。

`security.request_timeout_ms` 从请求进入 security 层开始计时，覆盖 rate limit、读取请求体与 handler 的全部时间；超时时请求被取消并返回 503；handler 已轮换并创建了新 session id 时，这个 503 带上 session 层经 `kxed_core::DeadlineSetCookie` 登记的新 id cookie，同一 cookie 上的其他登录不因超时失效。请求体此时可能还没读完，副作用也可能已提交，因此不用 408：浏览器会在复用连接上自动重发收到 408 的请求，包括 POST。它通常比 `server.http.body_timeout`（默认 5m）短，装了 SecurityPlugin 的路由上，上传耗时超过它的请求先得到这个 503；需要接收大请求体的部署按「`body_limit_bytes` 除以客户端最低上传速率」调大它。

`allow_origins` 为空时不安装 `CorsLayer`。非空时，只有同时带 `Origin` 与 `Access-Control-Request-Method` 的 OPTIONS 预检由 Security stage 直接应答，不进入路由，也不消耗 rate limit token；其他 OPTIONS 请求照常经过 rate limit 并进入应用路由。`CorsLayer` 只决定响应头，不拒绝请求；浏览器的 WebSocket 握手根本不走 CORS，所以 `allow_origins` 本身不构成 upgrade 的来源门禁。打开 `security.cors.enforce_websocket_origin` 后，带 `Connection: Upgrade` 与 `Upgrade: websocket` 且 `Origin` 不在 allowlist 的请求在 CORS 之前直接返回 403；没有 `Origin` 头的非浏览器客户端与普通 HTTP 请求不受影响。保持关闭时，跨源 WebSocket 防护依赖 session cookie 的 `SameSite=strict` 或业务自己在 ws handler 里校验 `Origin`。

每次拒绝计入 `kxed_security_reject_total{reason}`：`body_limit` 是请求体超过 `security.body_limit_bytes` 的 413（按 Content-Length 直接拒绝，或读 body 时超限），handler 自己返回的 413 不计入，`rate_limit` 是 429，带 `Retry-After` 与 `x-ratelimit-after`，值是按整秒向上取整的等待时长，至少 1，`timeout` 是 handler 超时的 503，`forwarded_header` 是 `forwarded_headers` 策略下来源 header 超预算或无法解析的 503，`websocket_origin` 是跨源 WebSocket upgrade 的 403。拒绝只计数不逐条写日志，避免日志量随攻击流量放大。Plugin start 把 `SecurityMetrics` 发布到 `AppState`，`rejects(reason)` 读单个计数，`render_metrics()` 输出五个 reason 的 Prometheus text，零值也输出。启用 kxed facade 的 `security` feature 时固定 renderer 把它写进 `/metrics`；直接依赖本 package 的 host 自行把 `render_metrics()` 接到自己的 exporter。

operations graph 不经过该 transform。TLS termination、CSRF、OIDC 和全局 edge abuse control 不属于这个 package。

API 文档：https://docs.rs/kxed-plugin-security
