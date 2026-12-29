# HTTP 安全与限流

[官方插件](README.md)

`SecurityPlugin` 检查 Host、来源和请求体大小，设置安全响应头并执行限流。多个实例共用计数时开启 `security-redis`。

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["security"] }
```

示例按直连部署，允许 `https://app.example.com` 跨域访问。登录路径每个来源每分钟最多 10 次。使用反向代理时先[配置可信代理](#来源-key-与限流)。

```toml
# config/security.toml
trusted_hosts = ["api.example.com"]

[trusted_proxy]
policy = "peer"

[cors]
allow_origins = ["https://app.example.com"]
allow_credentials = true

[[rate_limit.routes]]
path_prefix = "/api/auth/login"
requests_per_minute = 10
burst = 10
```

注册 `SecurityPlugin` 后，用 `rate_limit` 将每个用户的报表导出限制为每分钟 5 次。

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

## 控制请求来源与速率

### handler 内按主体限流

`#[query]`、`#[mutation]` 和 `#[subscription]` 可声明 `rate_limit = QUOTA`。登录后按 `(guard, subject, tenant)` 计数，`public` 匿名调用按客户端 IP 计数。超限返回 429 `rate_limited` 和 `Retry-After`。进程内嵌套的 `ctx.call` 不重复扣减。

### 在代码里判定和退还额度

原生路由或需要按结果退还额度时，用 `ctx.rate_limiter()?`。两种方式都使用 `security.rate_limit.backend`。下例先扣一次登录额度，验证成功后清空该用户名和来源的记录。`password_matches` 仅作占位，接入时换成真实校验。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_core::http::extract::Form;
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

| 方法 | 作用 |
| --- | --- |
| `check(&quota, key)` | 原子扣减 1 次，超限返回 `RateLimitError::Limited`，转换为 429 |
| `hit(&quota, key, cost)` | 原子扣减 `cost` 次，返回 `RateStatus`，用 `remaining()` 和 `retry_after()` 查看余量及等待时间 |
| `peek(&quota, key)` | 只查余量，等价于 `cost = 0` |
| `refund(&quota, key, count)` | 原子退回 `count` 次，适合多人共享来源额度，保留其他人的失败记录 |
| `clear(&quota, key)` | 清空该键的记录，恢复满额 |

按数量计费、失败要退回时，先用 `hit` 一次扣够，确认操作没有做成再 `refund`。额度不足时 `hit` 整笔拒绝并返回错误，不会扣一部分。

<!-- 不编译：EXPORT_ROWS、export 与 rows 由应用定义 -->
```rust,ignore
let limiter = ctx.rate_limiter()?;
limiter.hit(&EXPORT_ROWS, &member_id, rows).await?;
if let Err(error) = export(&ctx, rows).await {
    limiter.refund(&EXPORT_ROWS, &member_id, rows).await?;
    return Err(error);
}
```

客户端断开会取消处理函数，这时 `refund` 不会执行，额度按已使用计。结果不确定时不要退回，否则重试能绕过限额。

用表单用户名等未认证输入作为键时，同时设置 `security.rate_limit.routes` 限制来源。进程内业务计数表最多容纳 65,536 个键，满表后新键返回 503 `rate_limit_unavailable`。

### 按用户套餐动态限流

所有请求使用相同配额时，复用 `RateQuota`。用户或租户的套餐可以在线修改时，按次构造 `RateBudget`，给同一业务保留固定的 `scope`，主体编号放入 `key`。不要把每种套餐数值拼进静态配额名称。

<!-- 不编译：请求上下文、套餐和租户编号由应用提供。 -->
```rust,ignore
use kxed::plugins::security::{AppCtxRateLimiter, RateBudget};

let limiter = ctx.rate_limiter()?;
let budget = RateBudget::try_per_minute(requests_per_minute, burst)
    .map_err(|_| kxed::AppErr::bad_request("invalid rate budget"))?;
let status = limiter.hit_dynamic("reports", &tenant_id, budget, 3).await?;
let remaining = status.remaining();
```

`scope` 长度为 1 到 128 字节，不能含 ASCII 空格或控制字符。无效名称返回 `RateLimitError::Unavailable`。同一范围可以使用多种动态配额，运行时下调限额也要沿用同一主体键。

| 操作 | 入口 |
| --- | --- |
| 每次扣 1 | `check_dynamic(scope, key, budget)` |
| 整笔扣减 | `hit_dynamic(scope, key, budget, cost)`，不足时整笔拒绝。费用为 0 时只查询 |
| 只查、退还、清除 | `peek_dynamic`、`refund_dynamic`、`clear_dynamic` |
| 按来源地址限流 | 静态配额用 `check_ip`、`hit_ip`、`peek_ip`、`refund_ip` 或 `clear_ip`。动态配额用 `check_dynamic_ip` |

地址方法统一调用 `RateLimiter::ip_key`。IPv4 保留原地址，IPv4 映射的 IPv6 转回 IPv4，其他 IPv6 按 `/64` 聚合。多级代理部署先核对可信代理配置，再把恢复后的客户端地址传给限流器。参见[动态配额和地址测试](../src/security/rate_limiter/tests_dynamic.rs)。

### Host 白名单

在 `security.trusted_hosts` 中写域名、IP 或 `*.example.com`，不带协议、端口和路径。通配符匹配各级子域名，放行根域名需另列 `example.com`。国际化域名写 punycode。

插件优先使用授信的 `X-Forwarded-Host`，否则取唯一的 `Host` 或 URI 的 `:authority`。后两者同时存在时，主机与端口都须相同。匹配白名单时去掉端口和末尾的点，转为小写，IPv6 按规范地址比较。

主机缺失、重复、冲突或未在名单内，返回 400 `http_host_denied`，不扣限流额度。运维端口及内置 `/healthz`、`/readyz`、`/metrics` 探针不受此检查。

### HTTPS 跳转

先配置非空的 `security.trusted_hosts`，再开启 `security.https_redirect.enabled`。缺少白名单会导致配置校验失败。

- 明文 `GET` 和 `HEAD` 返回 308，跳转到相同主机的 HTTPS 443 端口，保留路径和查询串。其他明文方法返回 400 `http_https_required`。
- 进程内 TLS 自动识别。由代理终止 TLS 时，选择 `forwarded_headers`，限定代理网段，让代理覆盖写入 `X-Forwarded-Proto: https`。出现循环跳转时先查此头和代理网段。

### 静态资源与 CORS

配置 `security.cors.allow_origins` 后，CORS 层添加 `Vary: Origin`，CDN 与 PWA 离线缓存可能按来源分裂或失效。若[静态目录](NSH.md#静态托管与开发代理)无需跨源读取，可在 `security.toml` 的 `[cors]` 表中加入 `exempt_path_prefixes = ["/assets"]` 与精确单文件 `exempt_paths = ["/sw.js", "/manifest.webmanifest"]`。同进程注册 `WebSsrPlugin` 时，其挂载点下的静态目录（如 `/assets` 及 `web/` 一级静态子目录）与 `/sw.js`、`/manifest.webmanifest` 等根静态文件自动豁免，无需重复手写。

| 请求 | 处理 |
| --- | --- |
| `/assets`、`/assets/...` 或精确命中 `exempt_paths` 的路径 | 整个请求跳过 CORS 层，包括 `OPTIONS`。该层不添加 `Vary: Origin` 或 `Access-Control-Allow-*` |
| `/assetsx`、`/sw.js/extra` 或含 `..`、`//`、编码斜杠 `%2F` 的路径 | 不豁免。前缀按路径段匹配、单文件按精确路径匹配，路径无法规范化时仍执行 CORS |
| 非豁免路径的 `OPTIONS` | 同时有 `Origin` 和 `Access-Control-Request-Method` 才由 CORS 层直接应答，不扣限流额度。普通 `OPTIONS` 继续进入限流和路由 |

跳过 CORS 后，普通 `<img>` 和经典 `<script>` 仍可加载。浏览器跨源 `fetch` 读取资源或加载模块脚本时需要 CORS，请保留这些目录的响应头。该配置不改变 WebSocket 或 CSRF 检查。

### WebSocket Origin 与 CSRF

默认校验 WebSocket 握手和写请求。`Origin` 或 `Sec-Fetch-Site` 重复时返回 403。同源要求主机和端口一致，入口使用 HTTPS 时来源也须为 HTTPS。跨源例外必须精确列在 `security.cors.allow_origins`，`["*"]` 只放宽 CORS 响应头。

| 请求 | 放行条件 |
| --- | --- |
| WebSocket 握手 | 必须有同源或明确列出的 `Origin`。若 `Sec-Fetch-Site` 存在且不是 `same-origin` 或 `none`，只接受明确列出的来源 |
| 写请求有 `Sec-Fetch-Site` | 值为 `same-origin` 或 `none`，或 `Origin` 在明确列表中 |
| 写请求只有 `Origin` | 同源或在明确列表中 |
| 写请求没有这两个来源头 | 仅放行不带 `Cookie` 的请求 |

不发送 `Origin` 的服务间长连接可列入 `security.cors.websocket_origin_exempt_paths`，其余路径保留握手检查。规范路径和保留 ASCII 转义的请求路径都须精确匹配。尾斜杠、子路径、`..` 和百分号转义路径均不豁免。`MeshPlugin` 使用独立的 `mesh.bind` 私网端口，不经过业务端口与该守卫。

带 Cookie 的 `POST /_rpc/{name}` 和非安全 REST 方法还会由 Procedure 检查 `AllowedOrigins`。即使为[签名 Webhook](../../../docs/guide/23-signing-webhooks.md)关闭 `security.csrf.enabled`，跨站请求仍可能返回 403 `rpc_cross_site_denied`。

同一主域的不同应用分别配置 `app.slug` 或 `app.name`，集群内保持一致。Session、i18n、维护绕过和 `ScopedCookies` 共用此前缀。非 ASCII 名称附 8 位 BLAKE3 哈希，`__Host-` 和 `__Secure-` 保持在最前面。

`session.backend = "cookie"` 用 AES-256-GCM 加密并将 Cookie 名绑定到附加认证数据，服务端无法立即吊销。需要即时吊销时，使用 `AuthPlugin` 的服务端会话表，或将会话存入 Redis 或数据库。

### 来源 key 与限流

监听非回环地址时，显式指定 `security.trusted_proxy.policy`。处理函数用 `ClientIp` 读取解析结果。

| 部署方式 | 取值与失败行为 |
| --- | --- |
| `peer` 直连，或仅回环监听的 `unset` | 取 TCP 对端地址。忽略转发头并记录指标。没有 `ConnectInfo` 时共用默认键 |
| `forwarded_headers`，`cidrs` 为空 | 信任直连对端为唯一代理，取转发链最右地址 |
| `forwarded_headers`，限定 `cidrs` | 从右向左跳过可信代理，取首个不可信地址。对端不在网段内则忽略转发头，使用对端 IP |

可信代理未提供有效客户端地址时返回 503。回环直连且完全没有转发头时使用回环地址。

```toml
# config/security.toml
[trusted_proxy]
policy = "forwarded_headers"
cidrs = ["10.0.0.0/16", "172.16.0.0/12"]
```

每个来源先检查全局速率，再检查最长前缀命中的路由档。IPv4 按单个地址计数，IPv6 按 `/64` 计数。进程内路由主表满 65,536 项后，新来源按 IPv4 `/24` 或 IPv6 `/48` 共用溢出额度。

网关已经验签并覆盖写入客户端标识时，可改按该标识计数。自定义键没有网段，主表满后新键直接返回 503。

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

### WAF + CDN 回源安全

让代理覆盖客户端提交的转发头。按[回源约定](../../../deploy/CDN-REVERSE-PROXY-CONTRACT.md)替换示例网段和头名。回源密钥用环境变量或密钥管理服务注入，不要提交明文。

```toml
# config/security.toml
[trusted_proxy]
policy = "forwarded_headers"
cidrs = ["173.245.48.0/20", "103.21.244.0/22"]
client_ip_header = "CF-Connecting-IP"
origin_secret_header = "X-Origin-Verify"
origin_secret = "replace-with-a-random-secret-at-least-16-bytes"
```

1. 限定 `cidrs`，或用安全组只放行代理网段。`cidrs` 决定信任哪些转发头，不能单独阻止直连。
2. 代理只传一个客户端地址时可指定 `client_ip_header`。可信代理传入的该头缺失、重复或格式非法时返回 503，不回退至 `X-Forwarded-For`。不配置时使用标准转发头。
3. 同时设置 `origin_secret_header` 和 `origin_secret` 或 `origin_secrets`。插件以常量时间比对密钥，进入处理函数前移除该头。缺失、多值或不匹配时返回 403 `http_origin_verification_failed`，不消耗限流额度。
4. 轮换时先让源站同时接受新旧密钥，再切换代理。确认所有代理均已更新后移除旧密钥。

### 集群共享限流

开启 `fabric.discovery.mode` 或配置 `fabric.seeds` 时，启用 `security-redis` 或 `cluster-backends`，注册 `RedisPlugin`，配置 `redis.url`，再设置 `security.rate_limit.backend = "redis"`。若接受各节点独立计数，在 `fabric.allow_process_local` 中列出 `rate_limit`，否则使用内存后端会导致启动失败。

Redis 限流统一支持单机、主备、Sentinel 和 Cluster 四类拓扑。服务端使用 `TIME` 和 GCRA 算法，一次 `EVALSHA` 同时检查全局档和路由档。键前缀与来源键均经 `escape_hash_tag` 转义，将同一来源的计数绑定到同一 Cluster 槽位。任一档超限均不扣减，返回等待秒数。

Redis 报错或超过 `backend_timeout` 时按 `security.rate_limit.on_backend_failure`（及单条路由 `routes[].on_backend_failure` 覆写）处理：

- `local`（默认）：退回本进程内同额度的 GCRA 限流器继续处理请求，累计 `kxed_security_rate_backend_fallback_total` 并在 60s 抑制窗口内记录带原因的 `warn`；
- `reject`：故障关闭，返回 503 `rate_limit_unavailable` 与 `Retry-After: 1`，累计 `kxed_security_reject_total{reason="rate_backend"}`。

连续 3 次 Redis 失败或超时后，插件在 5 秒内不再访问 Redis，请求直接走 `local` 或 `reject` 策略，不用逐个等待 `backend_timeout`。5 秒到期后由一个请求试探 Redis。恢复后重新共享计数，并记录一条 `warn`（60 秒内最多一条）。

登录、验证码、二步验证等防爆破限流走业务 `RateLimiter`、`IdentityRateLimiter` 或 OTP 自己的路径。**这些限流在 Redis 故障时直接拒绝请求，不受 `on_backend_failure` 影响。** 业务 `RateLimiter` 因 Redis 超时或报错返回 503 时记录一条带原因的 `warn`（`kxed::security`，`event="rate_limiter_unavailable"`，字段 `reason`、`timeout_ms`、`suppressed`），60 秒内合并成一条。

用 `config check` 核对 `backend`、`requests_per_second`、`burst` 和 `routes` 的[集群一致性](../../../docs/reference/CONFIGURATION.md#集群一致键)。

## 配置

| 键 | 默认值 | 约束 |
|---|---:|---|
| `security.max_body_bytes` | `2097152` | 请求体上限 `1..=1073741824`（与 `server.http.max_body_bytes` 取较小值生效，调大超 2 MiB 需两边同调） |
| `security.rate_limit.requests_per_second` | `100` | 单来源全局每秒请求数，范围 `1..=1000000` |
| `security.rate_limit.burst` | `200` | 全局突发容量，范围 `1..=1000000` |
| `security.rate_limit.routes` | `[]` | 最多 32 档路径前缀限流，每档写唯一 `path_prefix`、`burst`、秒/分/时三选一速率及可选 `on_backend_failure` |
| `security.rate_limit.backend` | `memory` | `memory` 或 `redis`（选 `redis` 需注册 `RedisPlugin` 并配 `redis.url`） |
| `security.rate_limit.backend_timeout` | `"100ms"` | Redis 限流单次等待上限，范围 `1ms..=5s` |
| `security.rate_limit.on_backend_failure` | `"local"` | Redis 故障/超时策略：`local`（退回本进程同额度限流）或 `reject`（503）；可按路由覆写 |
| `security.cors.allow_origins` | `[]` | 最多 128 个不同的 HTTP(S) 来源。用小写，省略默认端口，不带路径或尾斜杠。`"*"` 只能单独使用 |
| `security.cors.allow_credentials` | `false` | 是否允许跨域携带凭据（禁止与 `"*"` Origin 同时开启） |
| `security.cors.enforce_websocket_origin` | `true` | 是否校验 WebSocket 升级请求的 `Origin` |
| `security.cors.exempt_path_prefixes` | `[]` | [跳过 CORS 的目录](#静态资源与-cors)，按路径段匹配。最多 64 个不重复的非根规范前缀 |
| `security.cors.exempt_paths` | `[]` | [跳过 CORS 的单个文件](#静态资源与-cors)，按精确路径匹配。最多 64 个不重复的非根规范路径 |
| `security.cors.websocket_origin_exempt_paths` | `[]` | 仅跳过 WebSocket 来源检查，精确匹配。最多 64 个不重复的非根规范路径 |
| `security.cors.allow_headers` | `["accept", "authorization", "content-type", "x-csrf-token"]` | CORS 预检放行的请求头（最多 64 项，显式配置时整体替换默认四项） |
| `security.csrf.enabled` | `true` | 是否拦截浏览器跨站非安全方法写请求 |
| `security.trusted_proxy.policy` | `unset` | `unset`、`peer` 或 `forwarded_headers`（非回环监听必须显式设为后两者之一） |
| `security.trusted_proxy.rate_key_buckets` | `4096` | 进程内全局限流哈希桶数，范围 `1..=65536` |
| `security.trusted_proxy.cidrs` | `[]` | 可信反向代理 IP/CIDR 列表（最多 1024 项，仅配合 `forwarded_headers` 使用） |
| `security.trusted_proxy.client_ip_header` | `null` | `forwarded_headers` 下指定客户端 IP 头，可信代理必须提供单个有效地址 |
| `security.trusted_proxy.trust_forwarded_host` | `false` | 仅限 `forwarded_headers`。采信可信代理的 `X-Forwarded-Host` |
| `security.trusted_proxy.origin_secret_header` | `null` | 回源请求头名，配合 `origin_secret` 或 `origin_secrets` 使用 |
| `security.trusted_proxy.origin_secret` | `null` | 回源密钥，16 至 1024 字节 |
| `security.trusted_proxy.origin_secrets` | `[]` | 轮换时可列出最多 16 项，每项 16 至 1024 字节，与 `origin_secret` 合并去重 |
| `security.trusted_hosts` | `[]` | 允许访问的主机名白名单（最多 64 项，空列表不检查），见 [Host 白名单](#host-白名单) |
| `security.https_redirect.enabled` | `false` | 仅将明文 `GET` 和 `HEAD` [跳转至 HTTPS](#https-跳转)，要求非空的主机白名单 |
| `security.headers.hsts_on_http` | `false` | 明文 HTTP 也下发 `Strict-Transport-Security` |
| `security.headers.csp_preset` | `null` | `strict`、`ssr` 或 `miniapp`，优先于代码指定的预设 |
| `security.headers.hsts` | `"max-age=31536000; includeSubDomains"` | `max-age` 必须大于零 |
| `security.headers.content_security_policy` | `null` | 显式设置 CSP，优先于预设 |
| `security.headers.x_content_type_options` | `"nosniff"` | 固定为 `nosniff` |
| `security.headers.referrer_policy` | `"same-origin"` | 控制浏览器发送 `Referer` 的范围 |

三个路径豁免列表都不接受 `/`、尾斜杠、点段或百分号转义。例如写 `/assets`，不要写 `/assets/`。

默认仅在进程内 TLS 或可信代理传入 `X-Forwarded-Proto: https` 时下发 HSTS。下游已设置 CSP 时保留原值，包括 Livecell 页面。其余页面依次使用显式策略、配置预设、`SecurityPlugin::new().with_csp_preset(CspPreset::Ssr)` 指定的预设，最后使用 `Strict`。

- `Strict` 适合纯 API，策略为 `default-src 'none'; frame-ancestors 'none'; base-uri 'none'`。
- `Ssr` 允许同源脚本、内联样式和 `data:` 图片。
- `Miniapp` 还允许 `https:` 资源、`wss:` 连接及宿主容器嵌入。

## 运行期管线与指标

### HTTP graph

插件在 `HttpStage::Security` 按以下顺序处理请求。

1. 标记敏感头，设置安全响应头，验证回源密钥，解析可信转发主机。
2. 校验 Host，处理 HTTPS 跳转、WebSocket Origin、CORS 和 CSRF。到此已返回的请求不扣限流额度。
3. 解析客户端 IP，检查全局和路由限流，流式读取时限制请求体大小。

### Metrics

启用 `security` 后，在 `/metrics` 按拒绝原因查找故障。插件只累加指标，不逐条记录被拒请求。

| `kxed_security_reject_total{reason}` | HTTP 状态码 | 触发条件 |
|---|---|---|
| `host` | 400 `http_host_denied` | 请求 `Host` 未命中 `security.trusted_hosts` 或格式非法 |
| `origin_secret` | 403 `http_origin_verification_failed` | 入站请求缺失或未匹配 `security.trusted_proxy.origin_secret_header` 回源密钥 |
| `csrf` | 403 | 浏览器跨站写请求被无状态 CSRF 拦截 |
| `websocket_origin` | 403 | WebSocket 升级缺失 `Origin` 或跨源 |
| `body_limit` | 413 | 读取请求体实际字节数超过 `security.max_body_bytes` |
| `rate_limit` | 429 | 触发全局或路径分档限流（附 `Retry-After` 与 `x-ratelimit-after` 头） |
| `forwarded_header` | 503 | `forwarded_headers` 策略下转发头缺失、超长或无法提取客户端地址 |
| `rate_backend` | 503 | Redis 限流超时/报错，或进程内分档主表与网段溢出表同时耗尽（附 `Retry-After: 1`） |

集群使用进程内计数时，`kxed_security_rate_limit_process_local_clustered` 为 1。`kxed_security_forwarded_header_ignore_total` 记录被忽略的转发头。
