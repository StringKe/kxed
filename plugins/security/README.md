# kxed-plugin-security

`kxed-plugin-security` 使用 Tower HTTP 组件提供 Host 白名单、HTTPS 跳转、body limit、有界 rate limit 与按路径分档的限流、handler 内按主体限流的 `RateLimiter`、CORS、WebSocket Origin 校验、CSRF 拒绝、sensitive header 与 security response header，并同时覆盖 HTTP 和独立 WebSocket graph。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-security = { git = "https://github.com/StringKe/kxed.git" }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../README.md#快速开始)。

应用注册 `SecurityPlugin::new()`（`const fn`；按应用 key 限流时链式调用 `with_rate_limit_key`，见 [来源 key 与限流](#来源-key-与限流)），也可以启用 `kxed` 的 `security` feature 后使用 `kxed::plugins::security` 便利 re-export。限流计数的后端由 `security.rate_limit.backend` 选择：

| package feature | facade feature | 可选后端 |
|---|---|---|
| 无 | `security` | 进程内计数 |
| `redis` | `security-redis` | 另有 Redis 后端，计数存在 `RedisPlugin` 的 Redis 里，见 [集群共享限流](#集群共享限流)；设 `security.rate_limit.backend = "redis"` 选它 |

在 `storage-redis` feature 下，plugin 对 `RedisPlugin` 只声明排序软边，不要求 `RedisCapability`。

## Config

| key | default | contract |
|---|---:|---|
| `security.max_body_bytes` | `2097152` | `1..=1073741824`；同时是 axum extractor 的上限 |
| `security.rate_limit.requests_per_second` | `100` | `1..=1000000`，每个来源 key 的全局速率 |
| `security.rate_limit.burst` | `200` | `1..=1000000` |
| `security.rate_limit.routes` | `[]` | 最多 32 档；每档 `path_prefix`（以 `/` 开头，最多 256 bytes，不含 `?`、`#`、`%XX` 百分号转义、空白与控制字符，不重复）、速率与 `burst`；速率在 `requests_per_second`、`requests_per_minute`、`requests_per_hour` 中恰好写一个，例如登录每分钟 5 次写 `{ path_prefix = "/login", requests_per_minute = 5, burst = 5 }`；速率与 `burst` 均为 `1..=1000000` |
| `security.rate_limit.backend` | `memory` | `memory` 或 `redis`；`memory` 在进程内计数，注册了 `RedisPlugin` 也不改变；`redis` 用 `RedisPlugin` 连接池上的集群共享计数，需要编入 `storage-redis` feature（facade 为 `security-redis` 或 `cluster-backends`），缺连接池时预检与启动报 `security.rate_limit.backend = "redis" requires redis.url` |
| `security.rate_limit.backend_timeout` | `"100ms"` | `1ms..=5s`；Redis 后端每次限流判定等待 Redis 的上限 |
| `security.cors.allow_origins` | `[]` | 最多 128 个 WHATWG URL 序列化形式的 HTTP origin（小写 `scheme://host[:port]`，省略默认端口，没有尾部 `/`、path、query 与 fragment；IPv4 写完整点分十进制，IPv6 写压缩形式，IDN 写 punycode，host 不含百分号编码），每个最多 2048 bytes；不符合时启动失败并在错误中给出应写的形式 |
| `security.cors.allow_credentials` | `false` | 不能与 wildcard origin 组合 |
| `security.cors.enforce_websocket_origin` | `true` | 校验 WebSocket upgrade 的 `Origin` |
| `security.cors.allow_headers` | `["accept", "authorization", "content-type", "x-csrf-token"]` | 预检响应 `Access-Control-Allow-Headers` 列出的请求头；最多 64 个，每个是合法 HTTP header 名（大小写不敏感，忽略大小写后重复时启动失败），不接受 `*`；写出时整体替换默认列表，可以为空。`x-csrf-token` 是 SessionPlugin 同步器令牌的请求头，跨源前端要发 `traceparent` 等其他头时连同默认四项一起写出 |
| `security.csrf.enabled` | `true` | 拒绝浏览器发起的跨站写请求 |
| `security.trusted_proxy.policy` | `unset` | `unset`、`peer` 或 `forwarded_headers`；业务端口绑定在回环之外时必须显式写 `peer` 或 `forwarded_headers`，写 `disabled` 启动失败 |
| `security.trusted_proxy.rate_key_buckets` | `4096` | `1..=65536`，进程内全局限流的来源 bucket 数；分档限流与 Redis 后端不用它 |
| `security.trusted_proxy.cidrs` | `[]` | 可信代理的 IP 或 CIDR，最多 64 项，只能与 `forwarded_headers` 同时写；见下文「来源 key 与限流」 |
| `security.trusted_hosts` | `[]` | 业务端口接受的主机名，最多 64 项，空表不检查；每项是精确主机名、IP 字面量（IPv6 写 `::1` 或 `[::1]`）或 `*.example.com`，不收 scheme、端口、路径、正则与其他位置的 `*`，非法条目在预检与启动时报 `trusted_hosts[<下标>]`，不回显条目；见 [Host 白名单](#host-白名单) |
| `security.https_redirect.enabled` | `false` | 明文请求的 GET 与 HEAD 308 到 `https://`，其余方法 400；见 [HTTPS 跳转](#https-跳转) |

配置项写错时启动失败，错误写出完整键名，例如 `rate_limit.routes[1].path_prefix`。

HSTS、CSP、`X-Content-Type-Options` 和 `Referrer-Policy` 位于 `security.headers`。每个配置值最多 8192 bytes，必须是合法 HTTP header；HSTS 必须包含正数 `max-age`，`X-Content-Type-Options` 固定为 `nosniff`。HSTS 与 `X-Content-Type-Options` 覆盖 handler 写入的同名 header；CSP 与 `Referrer-Policy` 只在响应没有该 header 时写入，路由可以为单个响应设置自己的策略，例如 Livecell 页面的 `livecell.content_security_policy` 与 Fly 账户页的 `no-referrer`。全站 CSP 默认是 `default-src 'none'; frame-ancestors 'none'; base-uri 'none'`，只适合 API 响应。

## 来源 key 与限流

限流按来源 key 计数。来源 IP 按 IPv4 单个地址、IPv6 /64 前缀聚合，IPv4-mapped IPv6 按其 IPv4 地址：同一 /64 内换后缀仍扣同一份额度。进程内后端的两层计数方式不同：

| 层 | 计数 | 碰撞与容量 |
|---|---|---|
| 全局（`requests_per_second`） | 来源 hash 到 `security.trusted_proxy.rate_key_buckets` 个 bucket，key 基数有上限 | 落进同一 bucket 的来源共用全局额度；全局档按秒补回，共用的代价是秒级等待，调大 bucket 数降低碰撞概率 |
| 分档（`rate_limit.routes`） | 每档按来源的 64 位 hash 计数，不同来源不共用额度 | 每档最多跟踪 65536 个来源；满表时已在表中的来源照常计数，新来源触发一次回收已回满的来源，两次回收至少间隔 1 秒。回收后仍满时，新来源改按所在网段（IPv6 /48、IPv4 /24）进同额度的溢出表计数：一个 /48 正好有 65536 个 /64，持有者能在每分钟、每小时的档位里填满主表，之后它的新 /64 只共用一份 /48 额度，其他网段的新来源各自计数。溢出表同样最多 65536 个网段，也满时（或 `with_rate_limit_key` 给的 key 没有网段）返回带 `Retry-After: 1` 的 503 并计 `rate_backend`：放行会让填满计数表的一方绕过分档额度，`KxedSecurityRateBackendFailing` 告警据此提示 |

| `trusted_proxy.policy` | 来源 | 取不到时 |
|---|---|---|
| `unset`（默认）或 `peer` | 连接对端 IP（kxed host 为 HTTP 与独立 WebSocket listener 注入的 `ConnectInfo<SocketAddr>`），不读任何代理 header；带 `X-Forwarded-For`、`X-Real-IP` 或 `Forwarded` 的请求计入 `kxed_security_forwarded_header_ignore_total`，每进程每 60 秒至多一条 warn | host 没有注入 `ConnectInfo` 时全部请求共用一个 key |
| `forwarded_headers` | `trusted_proxy.cidrs` 为空时只信任一层代理：`X-Forwarded-For` 的最右一项，没有该 header 时取 `Forwarded` 最后一个元素的 `for=`，两者都没有才取 `X-Real-IP`；`cidrs` 非空时连接对端不在其中则取连接对端（带转发头的计入 `kxed_security_forwarded_header_ignore_total`），在其中则从右向左跳过网段内的地址，第一个不可信地址是来源；只有 `X-Real-IP` 且它落在网段内时取不到 | 返回 503，不回落到连接对端，避免入口配置失效后全部请求共用代理 IP 一个 key |

`unset` 与 `peer` 的行为相同，区别是部署有没有表态：kxed host 在业务端口绑定在回环之外、注册了本 plugin 且取值仍是 `unset` 时启动失败，错误写明键名与两种选法。客户端直连应用 listener 时写 `peer`。`forwarded_headers` 只适用于部署入口已经删除客户端伪造 header 并写入可信来源地址，或 `cidrs` 列全了各层代理网段的环境；三个来源 header 合计最多解析 2048 bytes，超出按取不到处理。ALB 加 nginx 这类两跳部署写：

```toml
[trusted_proxy]
policy = "forwarded_headers"
cidrs = ["10.0.0.0/16", "172.16.0.0/12"]
```

handler 写 `ClientIp` 参数（或调用返回 `Option<IpAddr>` 的 `ctx.client_ip()`）取客户端 IP，与限流用的来源相同，不自己解析转发头；完整规则见 [SECURITY.md](../../SECURITY.md)。Livecell 准入、Fly 登录来源与 WebSocket、SSE、流式 gRPC 的来源配额都按同一个 `ClientIp` 计，这里是唯一要写的代理配置。

应用可以用 `SecurityPlugin::new().with_rate_limit_key(|headers| ...)` 换掉来源 IP：闭包读请求 header，返回 `Some(key)` 时全局与分档限流都按这个 key 计数，返回 `None` 时仍按上表取来源；返回 `Some` 的请求不再读来源 header，`forwarded_headers` 下 header 失效也不返回 503。进程内后端对 key 的计数方式与来源 IP 相同（全局 hash 到 bucket，分档按 64 位 hash）；Redis 后端把 key 换成定长摘要，所有进程按同一个 key 共用计数。Security 在 pipeline 最外层、认证之前运行，key 应取自本层就能确认的值，例如入口网关校验凭据后写入、并删除客户端同名 header 的主体标识，或在闭包里验过签名的 token 主体；客户端能任意填写的 header 每换一个值就得到一份新额度，不能当作 key。下例读入口网关写入的 `x-authenticated-client`：

```rust
use kxed_plugin_security::SecurityPlugin;

let security = SecurityPlugin::new().with_rate_limit_key(|headers| {
    headers
        .get("x-authenticated-client")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
});
```

全局限流对每个请求先扣一次。`security.rate_limit.routes` 再按路径前缀叠加一档：`/login` 覆盖 `/login` 与 `/login/totp`，不覆盖 `/loginx`；以 `/` 结尾的前缀覆盖其下全部路径；多档都匹配时只取最长前缀的一档。匹配用的是与 auth、authz 相同的解码后路径（`kxed_core::canonical_path`），参数路由 `/api/{section}` 收到的 `/api/%61dmin` 与 `/api/admin` 扣同一档；编码了 `/`、含点段等无法唯一解码的路径按原始路径匹配。分档与全局共用同一个来源 key。进程内后端在进程内计数，N 个副本时整个部署的实际上限是配置值的 N 倍。集群中设 `security.rate_limit.backend = "redis"` 并注册带 `redis.url` 的 `RedisPlugin`，或在 `fabric.allow_process_local` 列出 `rate_limit` 显式承认按进程计数：

| 情况 | 行为 |
|---|---|
| 启动时进程已在集群中（配置了 Fabric seeds），进程内后端，未承认 | start 失败，错误写出 `security.rate_limit.backend = "redis"` 与 `fabric.allow_process_local` 两条出路 |
| 启动时进程已在集群中，进程内后端，已承认 | 正常启动，写一条 warn，`kxed_security_rate_limit_process_local_clustered` 为 1 |
| 启动时单进程，运行期才被其他节点加入 | 进程已在服务，不再失败；写一条 warn，gauge 置 1，告警规则据此提示 |

Redis 后端不作这项判定，gauge 保持 0。

## handler 内按主体限流

Security 层在认证之前运行，只能按来源或 `with_rate_limit_key` 计数。认证之后按账户、租户或操作限流（导出、发短信这类昂贵接口）用 plugin 发布到 `AppState` 的 `RateLimiter`：handler 用 `AppCtxRateLimiter` 的 `ctx.rate_limiter()?` 取得（facade prelude 在 `security` feature 下引入），按限额的周期构造配额：`RateQuota::new(name, requests_per_second, burst)`、`RateQuota::per_minute(name, count, burst)`、`RateQuota::per_hour(name, count, burst)`，或 `RateQuota::per(name, count, period, burst)`，例如每个登录账户每分钟导出 1 次写 `static EXPORT: RateQuota = RateQuota::per_minute("export", 1, 1);`，再调用 `limiter.check(&EXPORT, identity.subject()).await?`。登录前按手机号发验证码这类 key 由未认证请求决定的接口，要同时在 `security.rate_limit.routes` 给该路径加按来源的分档，原因见下表「进程内容量」一行。可运行、带测试的写法见 plugin-stack 示例的 [`examples/plugin-stack/src/notes/export.rs`](../../examples/plugin-stack/src/notes/export.rs)：配额是 `static`，key 取登录身份的 subject。

`check` 是「扣一次，超限就拒绝」。按失败次数锁定的场景（登录失败、验证码输错）同样先 `check` 占一次，再按结果用下面的方法退回或清零：

| 方法 | 作用 |
|---|---|
| `peek(&quota, key)` | 只查不扣，返回 `RateStatus`：`remaining()` 是现在还能扣的次数，`retry_after()` 是下一次能扣到前要等的时间；`ensure_remaining()` 在额度用完时转成 `Limited`，`?` 之后即 429 |
| `hit(&quota, key, cost)` | 扣 `cost` 次并返回扣后的 `RateStatus`；放不下时整笔不扣，返回 `Limited`。`cost` 为 0 等同 `peek`，大于 `burst` 时直接返回 `Limited` |
| `refund(&quota, key, count)` | 原子地退回 `count` 次并返回退回后的 `RateStatus`，最多回到满额，例如查库前先 `check` 占一次、成功后退回这一次。读、回拨与写回不分步：进程内后端在同一把锁里完成，Redis 后端是同一段 Lua 脚本，与同一 key 的并发扣减不互相覆盖；`count` 为 0 等同 `peek` |
| `clear(&quota, key)` | 删掉这个 key 的计数，之后立即回到满额：Redis 后端执行 `DEL`，进程内后端移除表项 |

登录按「先 `check` 占一次，失败保留，成功 `clear`」写：每次尝试在校验密码之前原子地扣一次，同一时刻发出的一批错误密码也只有 5 个走到校验，失败满 5 次后每 12 秒补回一次机会，成功一次即清零：

```rust
use axum::extract::Form;
use kxed_core::{AppCtx, AppErr, ClientIp, StatusCode};
use kxed_plugin_security::{AppCtxRateLimiter, RateQuota};

static LOGIN_FAILURES: RateQuota = RateQuota::per_minute("login-failures", 5, 5);

#[derive(serde::Deserialize)]
struct LoginForm {
    username: String,
    password: String,
}

# async fn password_matches(_: &LoginForm) -> bool { true }
async fn login(
    ctx: AppCtx,
    client: ClientIp,
    Form(form): Form<LoginForm>,
) -> Result<&'static str, AppErr> {
    let username = form.username.trim().to_lowercase();
    let key = format!("{username}|{}", client.bucket());
    let limiter = ctx.rate_limiter()?;
    limiter.check(&LOGIN_FAILURES, &key).await?;
    if !password_matches(&form).await {
        return Err(AppErr::new(StatusCode::UNAUTHORIZED, "wrong user name or password"));
    }
    limiter.clear(&LOGIN_FAILURES, &key).await?;
    Ok("welcome")
}
```

key 由用户名与来源组成，攻击者换用户名时仍受来源维度约束。用户名按应用查找账户的规则规整后再拼进 key（示例按不区分大小写查找），否则 `Admin` 与 `admin` 各得一份额度；来源取 `ClientIp::bucket()`，它是 `source_prefix` 的结果，IPv4 取地址，IPv6 取 /64，与本 plugin 的分档同一口径，攻击者在自己的 /64 里换地址后缀拿不到新额度；只有 `IpAddr` 时调用 `source_prefix`（facade 写 `kxed::http::source_prefix`）。`ClientIp` 与本 plugin 的限流取同一个来源：`forwarded_headers` 下是按可信代理还原的客户端地址，其余取值下是连接对端；同时要在 `security.rate_limit.routes` 给登录路径加按来源的分档，原因见下表「进程内容量」一行。跨用户名计数同一来源时不能在成功时 `clear`，那会抹掉同一出口地址后面别人的失败次数：成功时改调 `refund(&quota, &key, 1)` 只退回自己占的这一次，auth 账户表的 `SOURCE_QUOTA` 就是这样写的。先 `peek`、失败才 `hit` 的写法只扣失败的请求，但并发请求可能同时通过 `peek`，同一窗口内的尝试次数至多多出同时在途的请求数，只用在允许这点超额的场景。

| 项目 | 行为 |
|---|---|
| 计数器 | `name`、速率（次数与周期）与 `burst` 共同确定一个计数器，同名不同数值各自计数；`key` 在计数器内区分主体，应取自已认证的身份或服务端确定的值 |
| 校验 | `name` 1..=128 bytes、不含空白与控制字符，次数与 `burst` 为 `1..=1000000`，周期为 1 秒到 24 小时且每次至少 1 微秒。`new`、`per_minute`、`per_hour`、`per` 是 `const fn`，名字收 `&'static str`，写成 `static` 时不合规直接编译失败、运行期调用时 panic；名字或数值来自运行期时用 `RateQuota::try_per(name, count, period, burst)`，不合规返回 `RateQuotaError` |
| 后端 | 与 HTTP 层相同：HTTP 层选中 Redis 时所有进程扣同一个计数，key 为 `kxed:security:rate:{key:<key 摘要>}:op:<name>:<次数>/<周期纳秒>ns:<burst>`（例如每分钟 1 次写成 `...:op:sms:1/60000000000ns:1`），`op:` 段与 HTTP 层的档位分开，计数器的划分与进程内后端一致；否则在进程内计数，N 个进程的整体上限是配置值的 N 倍，承认方式同上 |
| 算法 | GCRA，计数器只存理论到达时刻，按微秒计时。Redis 后端用一个 Lua 脚本完成读、判定与写回，存储格式与 HTTP 层相同；进程内后端用同一套换算自己存理论到达时刻，因为 governor 不提供只读查询与按 key 删除 |
| 进程内容量 | 容量规则与 HTTP 分档限流相同：key 按 64 位 hash 计数，不并入 `rate_key_buckets` 个 bucket，不同账户不共用额度；每个计数器最多跟踪 65536 个 key；满表时已在表中的 key 照常计数，新 key 触发一次回收已回满的 key，回收后仍满则新 key 返回 `Unavailable`，两次回收至少间隔 1 秒，间隔内满表直接拒绝新 key 而不扫表。`key` 若由未认证请求决定（例如登录表单里的用户名），攻击者在额度回满前用大量不同取值填满计数表后，所有新主体都会收到 `Unavailable`，这类入口应按来源限流或改用认证后的身份作 key；不同计数器最多 64 个，超出同样返回 `Unavailable`，计数器定义应是代码里的常量 |
| 超限 | `RateLimitError::Limited { retry_after }`，转成 `AppErr` 时为 429、code `rate_limited`，`Retry-After` 按整秒向上取整 |
| 后端不可用 | Redis 出错或超过 `backend_timeout`、进程内容量用尽：`check`、`peek`、`hit`、`refund`、`clear` 都返回 `RateLimitError::Unavailable`，转成 `AppErr` 时为 503、code `rate_limit_unavailable`、`Retry-After: 1`；拒绝而不是放行，与 HTTP 层同一原则。超时的 `hit` 可能在 Redis 恢复后才执行，计数只会偏多，不会少扣；Redis 恢复后不需要重启进程 |

`RateLimiter` 的方法只计数，不记 `kxed_security_reject_total`：这组 metric 统计的是 Security 层拒绝的请求，handler 的结局由 handler 自己的响应与业务 metric 表达。没有注册 `SecurityPlugin` 的自建 host 可以用 `RateLimiter::process_local()` 得到一个进程内计数器。

## 集群共享限流

Redis 后端把全局与分档的计数放进 `RedisPlugin` 的 Redis，集群内所有进程扣同一个计数，配置值就是整个部署的上限。

| 项目 | 行为 |
|---|---|
| 算法 | GCRA，与进程内 governor 相同：按配置的速率换算成同一个发放间隔（每秒、每分钟或每小时的次数），最多 `burst` 个同时到达 |
| 原子性 | 一个 Lua 脚本同时检查全局与命中的分档，任一档超限时都不扣，返回需要等待的时间 |
| 时钟 | 取 Redis 服务器的 `TIME`，各进程时钟偏差不影响计数。服务器墙钟前跳时已存的理论到达时刻落在过去，计数按回满处理；后跳时理论到达时刻可能领先当前时刻远超 `burst` 个发放间隔，脚本把领先超过 `burst` 个间隔的值当场改写为刚用满，key 最多再锁一个发放间隔，不会锁到后跳的幅度。handler `RateLimiter` 的脚本同样处理 |
| 各进程的配置 | key 只含来源与档位，不含速率与 burst，各进程按自己的配置判定同一个计数，后跳改写也按自己的 burst；`security.rate_limit.backend`、`requests_per_second`、`burst` 与 `routes` 因此登记为[集群一致键](../../docs/CONFIGURATION.md#集群一致键)，`config check` 输出它们的指纹，部署前比对 |
| 计数值损坏 | key 上的值读不出有限数字（误写的文本、`inf`、`nan`、其他类型）时按空 key 计数，放行时覆盖写回，不返回脚本错误，也就不会因此持续 503；handler `RateLimiter` 的脚本同样处理 |
| key | `kxed:security:rate:{<来源 IP>}:<档>`，全局档写 `*`，分档写 `path_prefix`；来源 IP 是 hash tag，Redis Cluster 下同一请求的各档在同一个 slot；IPv6 写 /64 前缀的地址文本（如 `2001:db8:1:2::`）。key 按来源原文区分，全局档也不像进程内那样先 hash 到 `rate_key_buckets` 个 bucket，计数回满（理论到达时刻）后约 1 毫秒过期。Lua 脚本在 key 所在节点执行；节点没有缓存脚本（Cluster 的其他主节点、故障切换后的新主节点）返回 `NOSCRIPT` 时以 `EVAL` 重发，脚本没有执行过，不会重复扣减 |
| Redis 出错或超过 `backend_timeout` | 返回带 `Retry-After: 1` 的 503，计 `rate_backend`。放行会让每个进程各自不受限，因此拒绝；Redis 故障期间公开路由全部 503，Redis 要按业务依赖对待；`deploy/observability/prometheus-overload.yaml` 的 `KxedSecurityRateBackendFailing` 在它持续 5 分钟时告警 |

每个请求多一次 Redis 往返（`EVALSHA`），延迟随 Redis 距离增加。

Redis Cluster 与 Sentinel 上的用例在 `tests/topology/`，由 `cargo xtask services rounds --sql pg --only redis-cluster` 与 `--only redis-sentinel` 运行，覆盖每个主节点上的全局档与分档、handler `RateLimiter`，kill 主节点后带 `Retry-After: 1` 的有界 503 和恢复，以及两个进程与整个拓扑网络分区期间同样有界的 503、分区解除后不重启恢复。

## HTTP graph

Plugin 在 singleton `HttpStage::Security` 注册一次 transform，同时覆盖公开 HTTP 和独立 WebSocket upgrade graph。全部 layer 都在 startup 构建，请求热路径不扫描 plugin registry。由内到外依次是 body limit、分档限流、全局限流、`body_limit` 计数、CSRF、CORS、WebSocket Origin、HTTPS 跳转、Host 白名单、响应头与 sensitive header marking：被 Host 白名单、HTTPS 跳转、CSRF 或 Origin 拦下的请求不消耗限流 token，308、400、403、413 与 429 都带安全响应头。

body limit 不按 `Content-Length` 预先拒绝，在 handler 读请求体时按实际字节截断，带 `Content-Length` 与分块传输的请求体一样受限；声明超限但 handler 不读 body 的请求照常到达 handler。读到上限后 handler 自己返回 413 时保留它的响应，路由因此能为超限渲染自己的页面（例如 Fly 导入的结果页）；返回其他状态时改成 413 并带 `Connection: close`。`security.max_body_bytes` 同时装成 `axum::extract::DefaultBodyLimit`，`Bytes`、`Json` 等 extractor 的上限跟随它；路由自己设置的 `DefaultBodyLimit` 在内层，仍然优先。kxed host 的 `server.http.max_body_bytes`（默认 2 MiB）在外层对全部请求按字节计数，生效上限取两者较小值，调大本值超过 2 MiB 时要同时调大 host 的值。整条 handler 的执行期限由 kxed host 的 `server.http.handler_timeout` 约束，不属于本 package。

`allow_origins` 为空时不安装 `CorsLayer`。非空时，只有同时带 `Origin` 与 `Access-Control-Request-Method` 的 OPTIONS 预检由 Security stage 直接应答，不进入路由，也不消耗 rate limit token；其他 OPTIONS 请求照常经过 rate limit 并进入应用路由。预检响应允许 GET、HEAD、POST、PUT、PATCH、DELETE、OPTIONS 七种方法，`Access-Control-Allow-Headers` 原样列出 `security.cors.allow_headers`，不按请求镜像；请求了列表外的头时浏览器拦下实际请求。`CorsLayer` 只决定响应头，不拒绝请求。

## Host 白名单

`security.trusted_hosts` 非空时，Security stage 最先判定请求的主机名，不在表里的请求不进入限流、CSRF、CORS 与路由。主机名取 `Host` 头，没有时取 URI authority（HTTP/2 的 `:authority`）。

| 项目 | 行为 |
|---|---|
| 规整 | 去掉端口与末尾的点，转成小写；IPv6 按地址比较，`[::1]`、`[0::1]` 与条目 `::1` 相同；IDN 按 ASCII 比较，条目写 punycode |
| 匹配 | 精确条目逐字相等；`*.example.com` 匹配 `api.example.com` 与 `a.b.example.com`，不匹配 `example.com` 本身，要两者都放行时两项都写 |
| 拒绝 | 不在表里、缺主机名（HTTP/1.1 与 HTTP/1.0 不带 `Host`）、多个 `Host` 头、端口不是 0..=65535 的数字、主机名含字母数字与 `.`、`-`、`_` 之外的字符：400，code `http_host_denied`，计 `kxed_security_reject_total{reason="host"}` |
| 范围 | 公开 HTTP 与独立 WebSocket graph；`/healthz`、`/readyz`、`/metrics` 与 management 端口不经过 Security，负载均衡按 IP 探活不受影响 |

同源判定与 CSRF 拿 `Origin` 和 `Host` 比较，白名单让带伪造 `Host` 的请求在到达这两道门禁之前就被拒绝；入口代理仍要转发原始 `Host`。

## HTTPS 跳转

`security.https_redirect.enabled = true` 时，Security 在 Host 白名单之后、其余判定之前看请求是否已经是 HTTPS：

| 情况 | 判定依据 |
|---|---|
| `trusted_proxy.policy = "forwarded_headers"`，连接对端是可信代理（`cidrs` 为空时对端就是那一层代理，非空时对端在其中） | `X-Forwarded-Proto` 的第一个非空值，不区分大小写等于 `https` 即是 HTTPS；没有这个头时看连接本身 |
| 其余策略，或连接对端不在 `cidrs` 里 | 连接本身：kxed host 在进程内终止 TLS 的 listener 给请求写入扩展 `axum::http::uri::Scheme::HTTPS`，有它即是 HTTPS；客户端在 URI 里写的 scheme 不算 |

不是 HTTPS 的 GET 与 HEAD 返回 308，`Location` 是 `https://<主机名><路径与查询串>`：主机名与 Host 白名单同一套规整（小写、去掉端口），HTTPS 走默认的 443。其余方法、取不到主机名或主机名含主机名之外字符的请求返回 400，code `http_https_required`：308 会让浏览器原样重发方法与请求体，明文里已经发出的写请求不再自动重发。这两种结局不计入 `kxed_security_reject_total`。

跳转覆盖公开 HTTP 与独立 WebSocket graph，明文的 `ws://` upgrade 同样得到 308；`/healthz`、`/readyz`、`/metrics` 与 management 端口不跳转。白名单打开时它在跳转外层，`Location` 只会指向白名单里的主机名。代理终止 TLS 的部署要同时写 `forwarded_headers` 与代理网段，并让代理覆盖写 `X-Forwarded-Proto`，否则每个请求都会被跳转。自建 host 直接用本 package 时，在 TLS listener 上给请求写同一个 `Scheme::HTTPS` 扩展。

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
| `body_limit` | 413 | 读请求体时超过 `security.max_body_bytes`，无论响应是 handler 为超限给出的 413 还是改写成的 413；读 body 未超限时 handler 自己返回的 413 不计入 |
| `rate_limit` | 429 | 全局或分档限流；带 `Retry-After` 与 `x-ratelimit-after`，值是按整秒向上取整的等待时长，至少 1 |
| `forwarded_header` | 503 | `forwarded_headers` 策略下来源 header 超预算或无法解析 |
| `websocket_origin` | 403 | WebSocket upgrade 缺 `Origin` 或跨源 |
| `csrf` | 403 | 跨站写请求 |
| `rate_backend` | 503 | Redis 限流后端出错或超过 `security.rate_limit.backend_timeout`，或进程内分档计数表与溢出表都满（见「来源 key 与限流」）；带 `Retry-After: 1` |
| `host` | 400 | 请求的主机名不在 `security.trusted_hosts`，或取不到主机名（见「Host 白名单」）；code `http_host_denied` |

另有 gauge `kxed_security_rate_limit_process_local_clustered`：进程内后端所在进程处于集群中时为 1，否则为 0（见「来源 key 与限流」）；counter `kxed_security_forwarded_header_ignore_total`：按连接对端计 key 却带转发头的请求数，即 `trusted_proxy.policy` 为 `unset` 或 `peer`，或连接对端不在非空的 `trusted_proxy.cidrs` 内。

Plugin start 把 `SecurityMetrics` 发布到 `AppState`，`reject_total(reason)` 读单个计数，`is_process_local_clustered()` 读 gauge，`forwarded_header_ignore_total()` 读转发头计数，`render_metrics()` 输出带 `# HELP` 的全部 reason 与 gauge，零值也输出。`SecurityRejectReason` 标为 `#[non_exhaustive]`，以后增加 reason 不破坏下游 match。启用 kxed facade 的 `security` feature 时固定 renderer 把它写进 `/metrics`；直接依赖本 package 的 host 自行把 `render_metrics()` 接到自己的 exporter。

operations graph 不经过该 transform。TLS termination 与 OIDC 不属于这个 package；按身份限流在 handler 内用 `RateLimiter`，见「handler 内按主体限流」。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-security --open` 生成。
