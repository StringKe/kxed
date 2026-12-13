# 安全防护

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

统一提供请求体大小限制、全局与路由分档限流、Procedure 主体限流、Host 白名单、HTTPS 跳转、CORS、无状态 CSRF、WebSocket Origin 校验与安全响应头。

## 快速接入

在 `Cargo.toml` 开启主包 `kxed` 的 `security` 特性（多节点集群共享限流计数时改开 `security-redis` 或 `cluster-backends`；独立组装可依赖 `kxed-plugins = { version = "0.0.19-alpha", features = ["security"] }`）：

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["security"] }
```

在应用配置文件中设置代理策略、跨域白名单与敏感路由分档限流：

```toml
[security]
trusted_hosts = ["api.example.com"]

[security.trusted_proxy]
policy = "peer"

[security.cors]
allow_origins = ["https://app.example.com"]
allow_credentials = true

[[security.rate_limit.routes]]
path_prefix = "/api/auth/login"
requests_per_minute = 10
burst = 10
```

在应用中注册 `SecurityPlugin::new()`，并在业务 Procedure 上直接用 `rate_limit` 声明按用户限流：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::security::{RateQuota, SecurityPlugin};
use kxed::prelude::*;

const EXPORT_QUOTA: RateQuota = RateQuota::per_minute("reports.export", 5, 5);

#[query(name = "reports.export", rate_limit = EXPORT_QUOTA, get = "/api/reports/export")]
async fn export_report(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("exported".to_owned())
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SecurityPlugin::new())
        .run()
        .await
}
```

子 crate 独立接入最小示例：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::{AppCtx, AppErr};
use kxed_plugins::security::{RateQuota, SecurityPlugin};
use kxed_runtime::procedure::query;

const EXPORT: RateQuota = RateQuota::per_minute("reports.export", 5, 5);

#[query(name = "reports.export", rate_limit = EXPORT, get = "/api/reports/export")]
async fn export_report(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("exported".to_owned())
}

fn main() {
    let _security = SecurityPlugin::new();
}
```

## 核心用法

### handler 内按主体限流

认证之后按用户、租户或业务动作限流共用同一个 `RateLimiter`（自动跟随 `security.rate_limit.backend` 使用内存或 Redis）：

- **Procedure 声明式 `rate_limit = QUOTA`（首选）**：支持 `#[query]`、`#[mutation]` 与 `#[subscription]`；已登录调用按 `(guard, subject, tenant)` 独立计数，`public` 匿名调用按客户端 IP 计数，超限返回带 `Retry-After` 的 429 `rate_limited`（进程内嵌套 `ctx.call` 不重复扣减）。
- **手工调用 `ctx.rate_limiter()?`**：适用于原生路由，或需要按执行结果退回/清零额度的场景（如登录输错密码锁定、短信发送频控）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use axum::extract::Form;
use kxed_core::{AppCtx, AppErr, ClientIp, StatusCode};
use kxed_plugins::security::{AppCtxRateLimiter, RateQuota};

static LOGIN_FAILURES: RateQuota = RateQuota::per_minute("login-failures", 5, 5);

#[derive(serde::Deserialize)]
struct LoginForm {
    username: String,
    password: String,
}

async fn password_matches(_: &LoginForm) -> bool { true }

async fn login(ctx: AppCtx, client: ClientIp, Form(form): Form<LoginForm>) -> Result<&'static str, AppErr> {
    let username = form.username.trim().to_lowercase();
    let key = format!("{username}|{}", client.bucket());
    let limiter = ctx.rate_limiter()?;
    limiter.check(&LOGIN_FAILURES, &key).await?;
    if !password_matches(&form).await {
        return Err(AppErr::new(StatusCode::UNAUTHORIZED, "wrong credentials"));
    }
    limiter.clear(&LOGIN_FAILURES, &key).await?;
    Ok("welcome")
}
```

`RateLimiter` 操作方法速查：

| 方法 | 作用 |
|---|---|
| `check(&quota, key)` | 原子扣减 1 次，超限返回 `RateLimitError::Limited`（转 429 `rate_limited`） |
| `hit(&quota, key, cost)` | 原子扣减 `cost` 次并返回 `RateStatus`（含 `remaining()` 与 `retry_after()`） |
| `peek(&quota, key)` | 只查询剩余额度不扣减（`cost == 0` 等价于 `peek`） |
| `refund(&quota, key, count)` | 原子退回 `count` 次（共享来源配额验证成功后用它，不抹除同出口其他人的失败记录） |
| `clear(&quota, key)` | 立即清空该 key 的扣减记录，恢复满额 |

使用未认证入参（如表单用户名）拼装限流 key 时，外层路由必须同时配置 `security.rate_limit.routes` 来源分档，防止攻击者用随机字符串填满进程内计数器的 65,536 个槽位（满表返 503 `rate_limit_unavailable`）。

### Host 白名单

配置 `security.trusted_hosts` 后，最外层优先核验请求的 `Host` 头（HTTP/2 缺省时取 `:authority`），防止 Host 头注入污染同源判定与重定向地址：

- **规整与通配**：自动剥离端口与末尾 `.` 并转小写，IPv6 按规范地址比对，国际化域名写 punycode；`*.example.com` 匹配各级子域名，不匹配裸域名 `example.com`（两者都要放行时同时列出）。
- **拦截与豁免**：不匹配、缺失或多个 `Host` 头直接返回 400 `http_host_denied`（不消耗限流额度）；运维端口与 `/healthz`、`/readyz`、`/metrics` 探针豁免检查，负载均衡按内网 IP 探活不受影响。

### HTTPS 跳转

开启 `security.https_redirect.enabled = true` 后，在 Host 白名单之后拦截明文 HTTP 与 `ws://` 请求：

- **安全重定向与写请求保护**：明文 `GET` 与 `HEAD` 返回 `308 Permanent Redirect` 跳转至 `https://<规整主机名><路径与查询串>`；`POST` 等写方法直接返回 400 `http_https_required`，避免浏览器自动重发明文暴露过的请求体。
- **TLS 终止识别**：进程内启用 TLS 时自动识别 `Scheme::HTTPS`；由反向代理终止 TLS 时，须配置 `trusted_proxy.policy = "forwarded_headers"` 及代理 `cidrs`，并让代理覆盖写入 `X-Forwarded-Proto: https`。

### WebSocket Origin 与 CSRF

WebSocket 升级与浏览器非安全方法（`POST`、`PUT`、`PATCH`、`DELETE`）默认受无状态同源防线保护：

- **同源与跨域白名单**：`Origin` 的主机加端口等于 `Host`，或精确命中 `security.cors.allow_origins` 即放行（`allow_origins = ["*"]` 仅放宽响应头，绝不放宽 CSRF 与 WebSocket Origin 门禁）。
- **静态资源跳过 CORS**：配置了 `allow_origins` 时，CORS 层会给所有响应加 `Vary: Origin`，CDN 因此按 `Origin` 分裂缓存。带内容哈希的静态目录可写进 `security.cors.exempt_path_prefixes`（如 `["/assets"]`）：命中的请求不经过 CORS 层，响应不带 `Vary` 与 `Access-Control-Allow-*`，跨源 `fetch` 读不到这些资源，`<img>`、`<script>` 等普通加载不受影响。`/assets` 不覆盖 `/assetsx`，含 `..`、`//` 或编码 `/` 的路径不豁免。
- **非浏览器 WebSocket 精确路径豁免**：服务端对等长连接（不发送浏览器 `Origin` 头）可在保持 `enforce_websocket_origin = true` 的前提下通过 `security.cors.websocket_origin_exempt_paths` 豁免指定非根规范路径（最多 64 项）；已启用的 `MeshPlugin` 端点（`mesh.path`，默认 `/_mesh/v1`）在同端口部署时自动纳入豁免。豁免同时校验规范化路径与保留 ASCII 百分号转义的线缆路径精确一致，拒绝路径穿越（`..`）、百分号伪装（`/%5fmesh/v1`）、尾斜杠与前缀混淆。
- **CSRF 四步判定**：优先检查 `Sec-Fetch-Site`（`same-origin` / `none` 或白名单 `Origin` 放行），其次检查 `Origin`；两者皆无且不带 `Cookie` 头时按 API / Bearer 客户端放行，带任意 `Cookie` 头则拒绝为 403。
- **Procedure 双重防线**：携带 Cookie 调用 `POST /_rpc/{name}` 或非安全 REST 路由时，Procedure 流水线会再次核对 `AllowedOrigins`（跨站返 403 `rpc_cross_site_denied`）；即使为外部 Webhook 关闭外层 `security.csrf.enabled`（验签见 [签名与 Webhook 教程](../../../docs/guide/23-signing-webhooks.md)），Cookie 会话的业务契约依然安全。
- **同域多应用 Cookie 隔离与无服务端会话边界**：同一主域部署多个应用时，配置 `app.name` 或 `app.slug`（集群一致）即可统一隔离 Session、i18n、维护绕过与 `ScopedCookies` 的 Cookie 名称（非 ASCII 名称附 8 位 blake3 哈希防碰撞，`__Host-`/`__Secure-` 保持置顶）。选用 `session.backend = "cookie"` 时，虽然内容经 AES-256-GCM 加密且 AAD 绑定 Cookie 名，但不具备服务端即时吊销能力，高敏账号态仍应配合 `AuthPlugin` 服务端会话表或 `redis`/`database` 后端。

### 来源 key 与限流

公网监听非回环地址时，必须显式设置 `security.trusted_proxy.policy`：

| `trusted_proxy.policy` | 客户端 IP 取值来源 | 解析失败时行为 |
|---|---|---|
| `peer`（客户端直连）或 `unset`（仅限本地回环） | TCP 连接对端地址，忽略所有转发头（携带转发头计 `kxed_security_forwarded_header_ignore_total`） | 无 `ConnectInfo` 时共用单一默认键 |
| `forwarded_headers`（位于反向代理后方） | `cidrs` 为空取单层代理最右地址；`cidrs` 非空从右向左跳过可信代理网段，取首个不可信客户端地址 | 返回 503，绝不回落到代理自身 IP |

```toml
[security.trusted_proxy]
policy = "forwarded_headers"
cidrs = ["10.0.0.0/16", "172.16.0.0/12"]
```

### WAF + CDN 回源安全

将应用部署在 Cloudflare、AWS CloudFront、阿里云 WAF/CDN 或腾讯云 EdgeOne 等外置 WAF/CDN 后方时，可以同时配置自定义真实客户端 IP 头与回源秘钥头校验，防止客户端伪造来源 IP 或绕过 WAF 直连源站 IP：

```toml
[security.trusted_proxy]
policy = "forwarded_headers"
cidrs = ["173.245.48.0/20", "103.21.244.0/22"]
client_ip_header = "CF-Connecting-IP"
origin_secret_header = "X-Origin-Verify"
origin_secret = "replace-with-a-random-secret-at-least-16-bytes"
```

- **自定义客户端 IP 头（`client_ip_header`）**：支持 `CF-Connecting-IP`、`True-Client-IP`、`Ali-CDN-Real-IP`、`EO-Connecting-IP` 等由边缘节点覆盖写入的单 IP 请求头（仅在 `policy = "forwarded_headers"` 下允许配置）。仅当连接对端命中 `trusted_proxy.cidrs`（或未配置 `cidrs` 视作单跳可信代理）时，优先读取该头中的单个合法 IP；若该头不存在再回退到标准 `Forwarded` / `X-Forwarded-For` / `X-Real-IP`。若对端不在 `cidrs` 内，该头会被完全忽略并按对端 IP 限流与计数。
- **回源秘钥头校验（`origin_secret_header` + `origin_secret`）**：须成对配置，且 `origin_secret` 长度至少 16 字节（建议通过环境变量或密钥管理系统注入，勿提交明文到仓库）。运行期在最外层以常量时间字节比对核验入站业务请求的自定义回源头，缺失、多值或不匹配直接返回 `403 Forbidden`（错误码 `http_origin_verification_failed`），不消耗限流额度；同时自动将该请求头标记为敏感位，错误消息与日志绝不输出秘钥原文。
- **与 `trusted_proxy.cidrs` 配合**：建议同时启用回源秘钥头与 `trusted_proxy.cidrs`（或在网络层安全组仅放行 WAF/CDN 回源网段）形成纵深防御：即使回源网段变更或被同云租户共享，未携带有效回源秘钥的直连流量仍会被源站直接拦截。

- **网段聚合与分档溢出保护**：IPv4 按单地址、IPv6 按 `/64` 前缀聚合（handler 内用 `ClientIp` 读取同一地址）。每个请求先扣全局速率，再扣最长前缀命中的一档 `rate_limit.routes`；进程内分档表满 65,536 项后新来源自动落入 `/48`（IPv6）或 `/24`（IPv4）溢出表隔离，避免攻击者拖垮其他网段正常用户。
- **自定义网关标识**：若上游 API 网关已验签并注入可信客户端头，可调用 `SecurityPlugin::new().with_rate_limit_key(|headers| ...)` 改按该标识限流：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_plugins::security::SecurityPlugin;

let security = SecurityPlugin::new().with_rate_limit_key(|headers| {
    headers
        .get("x-authenticated-client")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
});
```

### 集群共享限流

多副本集群部署（开启了 `fabric.discovery.mode` 或配置了 `fabric.seeds`）必须开启 `security-redis`（或 `cluster-backends`）并设置 `security.rate_limit.backend = "redis"`，否则进程启动报错（除非在 `fabric.allow_process_local` 显式列出 `rate_limit` 接受单节点各自计数）：

- **单次 Lua 原子判定**：基于 Redis `TIME` 与 GCRA 算法，一次 `EVALSHA` 同时校验全局档与命中的路由分档（以来源 IP 作 `{...}` hash tag 对齐 Redis Cluster 槽位），任一超限均不扣减并返回等待秒数。
- **集群配置一致性**：`backend`、`requests_per_second`、`burst` 与 `routes` 登记为 [集群一致键](../../../docs/CONFIGURATION.md#集群一致键)，由 `config check` 校验指纹；Redis 超出 `backend_timeout` 时快速返回带 `Retry-After: 1` 的 503。

## Config

| key | default | contract |
|---|---:|---|
| `security.max_body_bytes` | `2097152` | 请求体上限 `1..=1073741824`（与 `server.http.max_body_bytes` 取较小值生效，调大超 2 MiB 需两边同调） |
| `security.rate_limit.requests_per_second` | `100` | 单来源全局每秒请求数，范围 `1..=1000000` |
| `security.rate_limit.burst` | `200` | 全局突发容量，范围 `1..=1000000` |
| `security.rate_limit.routes` | `[]` | 最多 32 档路径前缀限流，每档写唯一 `path_prefix`、`burst` 及秒/分/时三选一速率 |
| `security.rate_limit.backend` | `memory` | `memory` 或 `redis`（选 `redis` 需注册 `RedisPlugin` 并配 `redis.url`） |
| `security.rate_limit.backend_timeout` | `"100ms"` | Redis 限流单次等待上限，范围 `1ms..=5s` |
| `security.cors.allow_origins` | `[]` | 允许跨域的规范化 Origin 列表（小写无尾 `/`、省默认端口），最多 128 项 |
| `security.cors.allow_credentials` | `false` | 是否允许跨域携带凭据（禁止与 `"*"` Origin 同时开启） |
| `security.cors.enforce_websocket_origin` | `true` | 是否校验 WebSocket 升级请求的 `Origin` |
| `security.cors.exempt_path_prefixes` | `[]` | 整个绕过 CORS 层的非根规范路径前缀（最多 64 项，按段边界匹配，路径无法规范化时不豁免） |
| `security.cors.websocket_origin_exempt_paths` | `[]` | 豁免 WebSocket `Origin` 校验的非根规范精确路径列表（最多 64 项，仅精确匹配；启用 `MeshPlugin` 时自动豁免 `mesh.path`） |
| `security.cors.allow_headers` | `["accept", "authorization", "content-type", "x-csrf-token"]` | CORS 预检放行的请求头（最多 64 项，显式配置时整体替换默认四项） |
| `security.csrf.enabled` | `true` | 是否拦截浏览器跨站非安全方法写请求 |
| `security.trusted_proxy.policy` | `unset` | `unset`、`peer` 或 `forwarded_headers`（非回环监听必须显式设为后两者之一） |
| `security.trusted_proxy.rate_key_buckets` | `4096` | 进程内全局限流哈希桶数，范围 `1..=65536` |
| `security.trusted_proxy.cidrs` | `[]` | 可信反向代理 IP/CIDR 列表（最多 64 项，仅配合 `forwarded_headers` 使用） |
| `security.trusted_proxy.client_ip_header` | `null` | 外置 WAF/CDN 写入的自定义客户端 IP 头名（如 `CF-Connecting-IP`，仅配合 `forwarded_headers` 使用，缺失时回退标准转发头） |
| `security.trusted_proxy.origin_secret_header` | `null` | WAF/CDN 回源鉴权自定义请求头名（须与 `origin_secret` 成对配置） |
| `security.trusted_proxy.origin_secret` | `null` | WAF/CDN 回源鉴权共享秘钥（长度至少 16 字节，须与 `origin_secret_header` 成对配置） |
| `security.trusted_hosts` | `[]` | 允许访问的主机名白名单（最多 64 项，空列表不检查），见 [Host 白名单](#host-白名单) |
| `security.https_redirect.enabled` | `false` | 是否将明文请求 308 跳转至 HTTPS，见 [HTTPS 跳转](#https-跳转) |
| `security.headers.hsts_on_http` | `false` | 是否允许在明文 HTTP 响应上也下发 `Strict-Transport-Security`（默认遵守 RFC 6797 仅在 HTTPS 响应下发） |
| `security.headers.csp_preset` | `null`（等价 `strict`） | 内置全站默认 CSP 预设模板（`strict` / `ssr` / `miniapp`）；未显式写 `content_security_policy` 时生效 |

安全响应头子段 `security.headers` 支持配置 HSTS、`hsts_on_http`、`csp_preset`、显式 `content_security_policy`、`X-Content-Type-Options`（固定 `nosniff`）与 `Referrer-Policy`：

- **协议感知 HSTS（RFC 6797）**：默认仅在真实 TLS（`RequestScheme::Https`）或受信任代理携带 `X-Forwarded-Proto: https` 时下发 `Strict-Transport-Security`，本地 `http://localhost` 与明文 HTTP 调试响应不再触发浏览器强制升级；如需在明文 HTTP 上强制下发，可显式设置 `security.headers.hsts_on_http = true`。
- **内置 CSP 预设**：`CspPreset` 提供 `Strict`（默认纯 API 策略 `default-src 'none'; frame-ancestors 'none'; base-uri 'none'`）、`Ssr`（放行同源脚本、内联样式与 `data:` 图片）与 `Miniapp`（在 SSR 基础上允许 `https:`/`wss:` 外部资源与宿主容器嵌入）。代码侧可通过 `SecurityPlugin::new().with_csp_preset(CspPreset::Ssr)` 声明默认预设，配置优先级为「显式 `content_security_policy` > 配置 `csp_preset` > 插件 `.with_csp_preset(...)` > `Strict`」，且均仅在下游响应未自设 CSP 时补写（不覆盖 Livecell 页面自有的策略）。

## 运行期管线与指标

### HTTP graph

插件挂载在 `HttpStage::Security`，由外向内依次执行：敏感头脱敏 -> 安全响应头 -> 回源秘钥校验 -> Host 白名单 -> HTTPS 跳转 -> WebSocket Origin -> CORS（合法 `OPTIONS` 预检在此直接应答，不扣限流） -> CSRF -> 全局与分档限流 -> 流式请求体字节截断。被前序安全门禁拦截的非法请求不会消耗正常用户的限流配额。

### Metrics

安全拦截只递增指标不逐条刷屏写日志，防止攻击流量放大磁盘 I/O。开启主包 `security` feature 后自动输出至 `/metrics`：

| `kxed_security_reject_total{reason}` | HTTP 状态码 | 触发条件 |
|---|---|---|
| `host` | 400 `http_host_denied` | 请求 `Host` 未命中 `security.trusted_hosts` 或格式非法 |
| `origin_secret` | 403 `http_origin_verification_failed` | 入站请求缺失或未匹配 `security.trusted_proxy.origin_secret_header` 回源秘钥 |
| `csrf` | 403 | 浏览器跨站写请求被无状态 CSRF 拦截 |
| `websocket_origin` | 403 | WebSocket 升级缺失 `Origin` 或跨源 |
| `body_limit` | 413 | 读取请求体实际字节数超过 `security.max_body_bytes` |
| `rate_limit` | 429 | 触发全局或路径分档限流（附 `Retry-After` 与 `x-ratelimit-after` 头） |
| `forwarded_header` | 503 | `forwarded_headers` 策略下转发头缺失、超长或无法提取客户端地址 |
| `rate_backend` | 503 | Redis 限流超时/报错，或进程内分档主表与网段溢出表同时耗尽（附 `Retry-After: 1`） |

同时导出集群本地限流告警指标 `kxed_security_rate_limit_process_local_clustered`（集群模式下使用内存限流时置 1）与转发头忽略计数 `kxed_security_forwarded_header_ignore_total`。
