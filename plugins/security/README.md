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
| `security.cors.allow_origins` | `[]` | 最多 128 个 HTTP origin，每个最多 2048 bytes |
| `security.cors.allow_credentials` | `false` | 不能与 wildcard origin 组合 |
| `security.cors.enforce_websocket_origin` | `false` | 为 `true` 时要求 `allow_origins` 非空且非 wildcard |
| `security.trusted_proxy.policy` | `disabled` | `disabled` 或 `forwarded_headers` |
| `security.trusted_proxy.rate_key_buckets` | `4096` | `1..=65536` |

HSTS、CSP、`X-Content-Type-Options` 和 `Referrer-Policy` 位于 `security.headers`。每个配置值最多 8192 bytes，必须是合法 HTTP header；HSTS 必须包含正数 `max-age`，`X-Content-Type-Options` 固定为 `nosniff`。

`forwarded_headers` 只适用于部署入口已经删除客户端伪造 header 并写入可信来源地址的环境。相关 header 合计最多解析 2048 bytes，来源 hash 到固定 bucket 数，限制 rate limiter key 基数。`disabled` 不读取来源 header，使用单个 process key；直接暴露应用 listener 时保持该模式，其速率是整个 public graph 的合并上限。

## HTTP graph

Plugin 在 singleton `HttpStage::Security` 注册一次 transform，同时覆盖公开 HTTP 和独立 WebSocket upgrade graph。body limit、rate limit、timeout、CORS、response header 与 sensitive header marking 都在 startup 构建，请求热路径不扫描 plugin registry。

`CorsLayer` 只决定响应头，不拒绝请求；浏览器的 WebSocket 握手根本不走 CORS，所以 `allow_origins` 本身不构成 upgrade 的来源门禁。打开 `security.cors.enforce_websocket_origin` 后，带 `Connection: Upgrade` 与 `Upgrade: websocket` 且 `Origin` 不在 allowlist 的请求在 CORS 之前直接返回 403；没有 `Origin` 头的非浏览器客户端与普通 HTTP 请求不受影响。保持关闭时，跨源 WebSocket 防护依赖 session cookie 的 `SameSite=strict` 或业务自己在 ws handler 里校验 `Origin`。

operations graph 不经过该 transform。TLS termination、CSRF、OIDC 和全局 edge abuse control 不属于这个 package。

API 文档：https://docs.rs/kxed-plugin-security
