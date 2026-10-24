# Security

## 报告漏洞

不要在公开 issue 中披露漏洞、凭据、真实 payload 或可利用细节。使用仓库托管页的 GitHub Private Vulnerability Reporting 创建私密报告，包含所用的 kxed commit（应用 `Cargo.lock` 里 kxed 的 `source` 行 `#` 之后的值）、最小复现、影响、攻击前提和建议修复。维护者在同一私密线程确认接收、协调修复并发布 security advisory。

GitHub 私密报告流程见 [Privately reporting a security vulnerability](https://docs.github.com/en/code-security/security-advisories/working-with-repository-security-advisories/privately-reporting-a-security-vulnerability)。

## Framework 安全边界

官方 HTTP Plugin 提供以下当前能力：

- `SecurityPlugin`：body limit、默认开启的 WebSocket Origin 校验与无状态 CSRF、CORS、security headers、trusted proxy policy，以及全局加按路径分档的有界 rate limit。
- `SessionPlugin`：cookie 默认 `plaintext`，只携带随机 opaque session id，session data 保存在服务端 store；`session.cookie.protection.mode` 可选 `signed`（防篡改）或 `private`（加密），见 [Session README](plugins/session/README.md#config)。
  - store 可选进程内、Redis 或 SQL（`session.backend` 选择进程内、Redis 或数据库，`database` 在 `SeaOrmPlugin` 连接的库上建 `kxed_session_records` 表；`SessionPlugin::sql` 用应用自建的 `SqlSessionStore`）。生产 cookie 必须按 TLS 入口配置 `secure`、`http_only` 和合适的 `same_site`。
  - store 与 Auth 认证记录里只有 session id 的 SHA-256 摘要（`SessionKey`：SQL 表 `kxed_session_records.id`、Redis key `kxed:session:<SessionKey>`、认证记录的 `cookie_id`），record 字节里也不带 id，与 token 只存摘要同一口径；长连接复查按摘要回读 SessionStore。数据库或 Redis 的读权限（备份外流、只读账号、其他位置的 SQL 注入）拼不出可用的 cookie，`plaintext` 模式也一样；`signed` 与 `private` 另外让 cookie 防篡改或不可读。
  - 另提供同步器令牌（synchronizer token）CSRF：`CsrfToken` extractor 与 `csrf_token` 取本 session 的 32 字节随机 token，`RequireCsrfHeader` extractor 与 `verify_csrf` 按常量时间比较 `X-CSRF-Token` 头或表单字段，不符返回 403、code `csrf_token_mismatch`；跨源前端发这个头时，它在 `security.cors.allow_headers` 的默认列表里；登录轮换 session 时 token 随匿名数据一起作废。用法见 [Session README](plugins/session/README.md#csrf-token)。
- `AuthPlugin`：服务端可撤销 token 与 session、可选 JWT 验证、bounded Argon2 password service 和 `RequestContext` identity 注入。
- `AuthorizationPlugin`：按 guard 索引的 domain RBAC、deny override 和 default deny；按路径规则同时覆盖 HTTP 与 WebSocket upgrade。
- 路由级 `require_role(role)` 与 `require_permission(permission)` layer（`kxed::access`，prelude 同样导出）：写在顶层、路由组或单条路由的 `.layer(..)` 上，判定与 `ctx.require_role` 相同，在解析请求体之前返回 401、403 或 503。它只作用于所在范围里已匹配的应用 HTTP 路由，不覆盖未匹配的请求、`fallback`、静态目录、plugin 注册的路由与 WebSocket；这些入口用 `AuthorizationPlugin` 的路径规则保护，或在 handler 里调用 `ctx.require_role(..)`。
- `FlyAccountPlugin`：账户表单的 CSRF、登录、TOTP 和租户流程，复用 AuthPlugin 管理登录态；账户凭据、限流和成员关系由 `AccountService` 提供。`FlyAccountPlugin::seaorm` 与 `FlyAccountPlugin::database` 两个入口都内含 Session 与 Auth，在 `SeaOrmPlugin` 连接的库上建认证记录表（`kxed_auth_subjects`、`kxed_auth_records`）与 session 表（`kxed_session_records`），并缺省把 `FlyAccounts` 作为账户 guard 的 `GuardAccess`，`ctx.require_role(..)` 判的是当前租户的成员角色，`with_access` 只在自定义角色或权限时覆盖。`seaorm` 在 start 时用同一个连接构造 `SeaOrmAccountService`，TOTP 加密密钥读 `fly.accounts.totp_key`，未写时从 `app.key` 派生（两者都没有或格式不对时预检与启动都失败）；`database` 接收应用自己构造的 `AccountService`，密钥由应用传入。

这些 Plugin 不提供 OIDC redirect/callback/PKCE/state/JWKS discovery、邮件（密码重置、邮箱验证、邮件 MFA）、secret manager、数据库层的行级安全或集群级 edge abuse control；认证范围是用户名加密码加可选 TOTP。租户隔离是查询层的作用域，见下文「对象级授权与租户作用域」。TLS 终止由 facade feature `tls`（或 `tls-ring`）在进程内可选提供，见下文「进程内 TLS」；不做 ACME、UDP 的 DTLS 与客户端证书，业务 UDP 的加密与对端身份由业务协议或部署入口负责。应用仍必须完成输入校验、对象级授权规则（`Policy` 的内容与 `ctx.authorize` 的调用）、secret rotation、持久数据权限和业务审计。

### HTTP 与 WebSocket 默认防线

| 防线 | 默认 | 判定 | 部署要求 |
|---|---|---|---|
| Host 白名单（`security.trusted_hosts`） | 关（空表） | 非空时在 Security stage 最先比对 `Host`（没有时取 URI authority）去掉端口后的主机名，精确匹配或 `*.后缀` 匹配子域名；不在表里、缺主机名或带多个 `Host` 时 400 `http_host_denied`，计入 `kxed_security_reject_total{reason="host"}`；`/healthz`、`/readyz`、`/metrics` 与 management 端口不检查 | 对外服务的部署列出自己的域名；入口代理转发原始 `Host`，同源判定与 CSRF 依赖它 |
| HTTPS 跳转（`security.https_redirect.enabled`） | 关 | 打开后明文请求的 GET 与 HEAD 308 到 `https://` 同路径，其余方法 400 `http_https_required`；请求是否已是 HTTPS 只在 `forwarded_headers` 策略下、连接对端是可信代理时读 `X-Forwarded-Proto`，否则看连接本身；运维端点不跳转 | 代理终止 TLS 时设 `forwarded_headers` 并让代理覆盖写 `X-Forwarded-Proto`，否则每个请求都被跳转 |
| WebSocket Origin（`security.cors.enforce_websocket_origin`） | 开 | upgrade 的 `Origin` 的 host 与端口等于 `Host`（不比较 scheme），或按字节等于 `security.cors.allow_origins` 的某个非 `*` 条目；缺 `Origin` 返回 403 | 入口代理必须转发原始 `Host`；非浏览器客户端要发送同源 `Origin` |
| CSRF（`security.csrf.enabled`） | 开 | 只判 GET、HEAD、OPTIONS、TRACE 以外的方法，按顺序取第一条成立的规则：(1) 有 `Sec-Fetch-Site`：`same-origin` 或 `none` 放行，否则 `Origin` 在 allowlist 放行，其余 403；(2) 没有 `Sec-Fetch-Site`、有 `Origin`：同源或在 allowlist 放行，其余 403；(3) 两者都没有且不带 `Cookie` 头：放行；(4) 两者都没有且带 `Cookie` 头：403。拒绝计入 `kxed_security_reject_total{reason="csrf"}`。无状态，不发 token | 同上；GET 等安全方法不能有副作用，`kxed::http::any` 与 `Router::any` 注册的路由同样接收 GET，读 cookie 且有副作用的 handler 用 `post` 或 `on` 限定方法；带 cookie 的非浏览器客户端要发与 `Host` 同源的 `Origin`。不发 `Origin` 的旧浏览器提交同源表单会被拒绝；必须支持这类浏览器时关闭 `security.csrf.enabled`，并让每个带 cookie 的写路由都校验 SessionPlugin 的 CSRF token |
| 限流 | 开 | 来源 key 默认取连接对端 IP，`SecurityPlugin::with_rate_limit_key` 可换成本层能确认的业务 key（返回 `None` 的请求仍按来源地址计数），见 [来源 key 与限流](plugins/security/README.md#来源-key-与限流)；`security.rate_limit.routes` 按最长路径前缀叠加一档，与 auth、authz 一样按解码后的路径（`kxed_core::canonical_path`）匹配，无法唯一解码的路径按原始路径匹配（限流层不拒绝，400 由 auth、authz 返回）。计数后端由 `security.rate_limit.backend`（`memory`、`redis`，默认 `memory`）选择：`memory` 按进程计数，N 个副本时整个部署的上限是 N 倍；`redis` 把计数放进 `RedisPlugin` 的 Redis，全集群共用一个上限，Redis 不可用时返回 503，缺连接池时预检与启动失败。进程内计数在启动时已在集群中（配置了 `fabric.seeds`）且 `fabric.allow_process_local` 没有列出 `rate_limit` 时 start 失败；运行期才被加入集群的进程只写 warn，gauge `kxed_security_rate_limit_process_local_clustered` 在进程内计数处于集群中时为 1，承认不清零它 | 集群部署设 `security.rate_limit.backend = "redis"` 与 `redis.url`，或在 `fabric.allow_process_local` 列出 `rate_limit` 并在入口层限流 |
| 转发头 | 不信任 | `security.trusted_proxy.policy` 默认 `unset`，与 `peer` 一样只认连接对端；带 `X-Forwarded-For`、`X-Real-IP` 或 `Forwarded` 的请求计入 `kxed_security_forwarded_header_ignore_total`，每进程每 60 秒至多一条 warn | 业务端口绑在回环之外时必须显式写 `peer` 或 `forwarded_headers`，否则启动失败 |
| 全站 CSP | `default-src 'none'; frame-ancestors 'none'; base-uri 'none'` | `security.headers.content_security_policy` 只在响应没有 `Content-Security-Policy` 时补上，路由自带的值优先 | Livecell 页面带自己的 `livecell.content_security_policy`，不必为它放宽全站值 |
| handler 期限（核心 `server.http.handler_timeout`） | 30s | 超时返回 504 并关闭连接，handler 可能已执行 | 无 |

转发来源头由 `kxed_core::forwarded_client_through` 一份解析：从 `X-Forwarded-For` 最右一项向左跳过可信代理的地址，第一个不可信地址就是客户端，它左侧各项可能由客户端伪造，不再读取；整条链都可信时取最左项。没有 `X-Forwarded-For` 时按同样规则走 `Forwarded` 各元素的 `for=`，两者都没有才取 `X-Real-IP`。`X-Real-IP` 只有一项，没法跳过可信代理，所以排在最后，客户端带来的 `X-Real-IP` 不会盖过代理写的另外两种头。它的值落在 `trusted_proxy.cidrs` 内时是某一层代理自己的地址（例如内层 nginx 把上一层负载均衡的 `$remote_addr` 写了进去），按取不到来源处理，不让全部客户端共用这个代理地址的限流桶与登录来源。三个 header 合计超过 2048 bytes（`kxed_core::MAX_FORWARDED_HEADER_BYTES`）或途经的一项解析不出 IP 时同样取不到来源。取不到来源时 `forwarded_headers` 返回 503，不回落到连接对端。

Security 在 `security.trusted_proxy.policy = "forwarded_headers"` 时用它算限流 key，并把结果交给 handler 的 `ClientIp` 与 `ctx.client_ip()`，两者对同一请求得出同一个地址；其余取值下两者都是连接对端。`security.trusted_proxy.cidrs` 列出可信代理的 IP 或网段（默认空，最多 64 项）：

- 为空时连接对端就是唯一一层可信代理，取 `X-Forwarded-For` 最右一项（`kxed_core::forwarded_client`）。经过多层代理时，最外层之后的各层必须原样透传而不追加，否则最右一项是内层代理的地址。
- 非空时连接对端不在其中的请求忽略全部转发头、按连接对端计，带转发头的计入 `kxed_security_forwarded_header_ignore_total` 并每进程每 60 秒至多一条 warn，漏写某一层代理的网段由此可见；对端在其中时从右向左跳过网段内的地址，ALB 加 nginx、CDN 加负载均衡这类多跳部署把各层代理的网段都写进来。
- 只能与 `forwarded_headers` 同时写，其他取值下写了 `cidrs` 预检与启动都失败；条目既不是 IP 也不是 CIDR 时报出下标，不回显原值。

取不到来源时 Security 的限流返回 503，handler 的 `ClientIp` 回落到连接对端。`security.trusted_proxy` 是唯一的可信代理配置，`ClientIp` 是唯一的客户端地址：Security 的限流 key 读外层写入的同一个扩展，同一请求只解析一次转发头；Livecell 的转发准入与本机首屏闸、Fly 的登录限流来源、WebSocket 的按来源连接配额与 `ws.client_ip()` 都读它。SSE 与流式 gRPC 的按来源配额由 host 准入层在 Security 之前判定，准入层按 Security 生效的 `security.trusted_proxy` 用同一规则还原来源，结论与 `ClientIp` 相同。没有 Security 写入的地址时，Livecell 依次回落到 viewer 身份与连接对端，Fly、WebSocket、SSE 与流式 gRPC 回落到连接对端，转发头一概不读。业务 TCP 没有 HTTP 头，按来源配额按连接对端计。

`policy` 取 `unset`（默认）、`peer` 或 `forwarded_headers`，写 `disabled` 启动失败。只在 `SecurityPlugin` 注册时生效，配置里残留的 `security` 段不参与判定。选 `forwarded_headers` 的前提是入口代理覆盖写入或删除它不生成的转发头：只写 `Forwarded` 的代理要删掉客户端带来的 `X-Forwarded-For` 与 `X-Real-IP`，只写 `X-Real-IP` 的代理要删掉另外两种头，否则客户端写的那一种会被当作来源。`cidrs` 只解决多跳链路里跳过哪几层代理，不能替代入口代理清理转发头。

按来源地址计数的地方一律按同一口径聚合：IPv4 按单个地址，IPv6 按 /64 前缀，IPv4-mapped IPv6（`::ffff:a.b.c.d`）按其 IPv4 地址。覆盖 Security 的全局与分档限流（进程内与 Redis 后端）、Livecell 的转发准入、Fly 的登录失败计数，以及下文的连接限额。一台主机通常独占一个 /64，按完整 IPv6 地址计数时每换一个后缀就得到一份新额度；代价是同一 /64 后面的多台设备共用一份额度。`ClientIp` 是未聚合的地址，应用自己按来源组限流 key 时用 `ClientIp::bucket()`，它返回框架内部用的同一个函数 `kxed::http::source_prefix` 的结果；只有 `IpAddr` 时直接调用这个函数。

限流有两点已知限制。进程内全局档把来源（或 `with_rate_limit_key` 返回的 key）hash 到 `security.trusted_proxy.rate_key_buckets`（默认 4096）个 bucket，不同来源可能落进同一个桶并共用额度，碰撞的来源互相挤占；调大该值只降低概率，Redis 后端按来源地址（IPv6 为 /64 前缀）原文计数，不受此限。

按路径分档的限流按来源 64 位 hash 各自计数，每档最多跟踪 65536 个来源。一个 IPv6 /48 正好有 65536 个 /64，持有者能在额度回满前填满这张表；满表后新来源改按所在网段（IPv6 /48、IPv4 /24）进同额度的溢出表计数，攻击者的新 /64 只共用一份 /48 额度，其他网段不受影响。溢出表也满（IPv6 需要 65536 个 /48，相当于一整个 /32；IPv4 需要 65536 个 /24，相当于一整个 /8）时新来源返回 503（`rate_backend`），不会绕过分档额度。`with_rate_limit_key` 返回的 key 没有网段，不进溢出表：主表满时新 key 直接返回 503（`rate_backend`），持有 65536 个有效主体的一方就能让该档的新主体全部收到 503。细节与告警见 [Security README 的「来源 key 与限流」](plugins/security/README.md#来源-key-与限流)。

`with_rate_limit_key` 在认证之前执行，闭包读到的 header 都由客户端发来：用客户端可改写的 header 当 key，攻击者每换一个值就得到一份新额度，限流形同虚设。应用侧只在入口网关写入、并且网关会剥掉客户端同名 header 时才用 header 当 key，更稳妥的是只取本层能验证的值（验过签名的 token 的主体），取不到时返回 `None` 回落到来源 IP。

默认 assembly 不带 `SecurityPlugin`。公开连接进程（`server.public.enabled = true`）的 `server.http.bind` 或 `server.websocket.bind` 不是回环地址（`0.0.0.0`、`[::]` 同样算非回环）时，绑定前做四项检查，任一不满足启动失败：

| 检查 | 失败时的错误 | 承认键 |
|---|---|---|
| 已注册 `SecurityPlugin` | `<key> <addr> is reachable beyond loopback without SecurityPlugin; register SecurityPlugin (facade feature security) or set server.http.allow_without_security = true` | `server.http.allow_without_security = true`，设了仍写一条 warn（target `kxed::runtime`，category `security`，字段 `key` 与 `bind`） |
| 配置了 `server.management.bind` | `server.management.bind is required when <key> is not loopback; /metrics, /healthz and /readyz are only served on the management listener` | 无 |
| 注册了 `SecurityPlugin` 时 `security.trusted_proxy.policy` 不是 `unset` | 以 `<key> <addr> is reachable beyond loopback while security.trusted_proxy.policy is unset` 开头，含 `peer`、`forwarded_headers` 两种选法 | 无；客户端直连写 `peer`，入口代理覆盖写入 `X-Forwarded-For` 时写 `forwarded_headers` |
| 没设 `KXED_ENV` 时没有读到缺省环境的 overlay（`environments/<环境>` 目录或 `.env.<环境>`） | 以 `<key> <addr> is reachable beyond loopback while KXED_ENV is unset` 开头，含缺省环境名与 `production` 示例 | 无；部署设 `KXED_ENV`。缺省环境是 `local`，local overlay 常关掉 cookie 的 `Secure` 并写 `peer`，漏设时会让上一项静默放行 |

`<key>` 是第一个离开回环的监听所在的配置键，`server.http.bind` 先于 `server.websocket.bind`；`<addr>` 是它的配置地址。不满足多项时合成一条错误，各项按上表顺序用 `; also` 连接，一次列全。

最后一项在 release 构建（`cargo build --release`）里不看绑定地址：公开连接进程绑在回环、由同机反向代理对外时，没设 `KXED_ENV` 却读到缺省环境的 overlay 同样启动失败，错误以 `this release build serves public connections while KXED_ENV is unset` 开头。`cargo run` 的 debug 构建只在业务端口离开回环时检查这一项，本机开发照常读 local overlay。

`server.http.allow_without_security` 只适合不带 cookie 会话、已有其他 CSRF 措施的应用。带 cookie 会话的写路由需要 CSRF 判定，cookie 认证的 WebSocket 需要 Origin 校验，这两项由 `SecurityPlugin` 或应用自己承担（每个写路由校验 `SessionPlugin` 的同步器令牌，见 [认证合同](docs/AUTH.md#应用责任)）；仓库自带的参考网关（`deploy/` 下的 NGINX、Caddy 与 Kubernetes Gateway）不做 CSRF 与 Origin 校验。Dockerfile 模板不在镜像里写这个键，由部署清单显式写，见 [打包自有应用](deploy/README.md#打包自有应用)。

公开连接进程没有注册 `SecurityPlugin`、全部 HTTP 与 WebSocket 监听都在回环地址时正常启动，并写一条 info（target `kxed::runtime`，category `security`）：本进程内没有 CSRF 校验、WebSocket Origin 校验、CORS、security headers 与限流，同机反向代理对外提供服务时要注册 `SecurityPlugin`（facade feature `security`）。全部监听都在回环地址、注册了 `SecurityPlugin` 而 `security.trusted_proxy.policy` 仍为 `unset` 时，启动写一条 warn（target `kxed::runtime`，category `security`）：同机反向代理下全部客户端共用代理 IP 的一个限流桶，要设为 `forwarded_headers`（代理覆盖写入转发头）或 `peer`（客户端直连）。

`config check` 预检与 `App::check_config()` 用同一判定执行上表全部检查；预检按 `App::plugin`、`App::plugins` 注册、`App::plugins_with` 闭包返回的类型与 `App::declare_plugin` 声明的 plugin 判断 `SecurityPlugin` 是否在场，与认领 section 用同一组 plugin。

第三项不留默认值的原因是两种错配都静默：代理后选 `peer` 会让全部请求共用代理 IP 一个限流 key，直连选 `forwarded_headers` 会让客户端伪造来源绕过限流。

配置 management 后 `/metrics`、`/healthz`、`/readyz` 只在 management 端口应答，业务端口对它们返回 404；management 端口另有 `GET /stat`，业务端口没有这个路径。`/stat` 同样不带认证，返回 pid、应用与 kxed 版本、环境名、`fabric.cluster.id`、本进程 NodeId 的十六进制、各项进程内计数和 plugin 登记的统计段落。框架自带的字段不含配置值与凭据；plugin 经 `StatSections` 登记的段落由 plugin 负责，只放计数与状态，不放配置值、凭据、连接串与用户数据；`/stat?cluster=1` 经 Fabric 向全部成员各取一份快照，同一进程同时只执行一次收集，其余请求返回 429。`server.management.bind` 绑到明确的公网地址时启动写一条 warn（target `kxed::runtime`，category `security`，`key` 为 `server.management.bind`）；通配地址（`0.0.0.0`、`[::]`）是容器里的常规写法，由编排只在集群内暴露，不写 warn，这时不要用 `docker run -p` 把 `9090` 发布到公网。参考部署的运维端口见 [部署指南](deploy/README.md#运维端口)。

plugin 经 `ManagementRoutes` 挂在 management 端口的端点同样不带认证。`kxed-plugin-inspect` 的 `GET /inspect/requests` 返回最近业务请求的路由模板、状态码、耗时、`x-request-id`、SQL 语句形状（字面量换成 `?`，没有绑定参数）与请求处理期间的 WARN 以上日志原文，不含 query string、请求头、cookie 与请求体；release 构建只在 `inspect.enabled = true` 时提供。日志原文由业务代码写出，可能含业务数据。

`server.public.enabled = false` 的后台进程（split 拓扑的 background 执行面，以及执行启动档运维命令的命令进程）不做上表的检查：`server.http.bind` 仍然绑定，在上面无认证提供 `/healthz`、`/readyz`、`/metrics`，绑到哪里启动都不失败，绑到通配地址（`0.0.0.0`、`[::]`）或公网地址时写一条 warn（target `kxed::runtime`，category `security`，字段 `key` 与 `bind`），绑到回环、私网或链路本地地址时不写。这类进程不绑定 `server.websocket.bind`。这个端口与 management 端口一样只能绑回环或私网，否则 `/metrics` 里的路由、队列与 guard 标签可被匿名读取；参考部署的 background 都把它绑在 `127.0.0.1:8080`，运维面只经私网的 `9090` 进入。

### 应用密钥

`app.key` 是应用级主密钥，用于 `Crypto`、签名 URL、签名 token、signed 与 private cookie，按用途派生加密与签名两把子密钥；没有显式配置时，session cookie 的保护 key、Fly TOTP 的加密密钥、Livecell 上传 token 的 MAC 密钥与 `kxed` 格式 webhook 的 HMAC 密钥也从它按用途派生，随 `app.previous_keys` 一起轮换，见 [密钥派生](crates/core/src/crypto/README.md#密钥派生)。`config show` 显示 `<redacted>`，配置错误不回显原值。签名 token 的载荷对持有者可见，需要保密的内容用 `encrypt_json`。`Cookies::add` 系列缺省带 `Secure`（`app.url` 写明 `http://` 时不带）；`add_signed` 与 `add_private` 把 `Max-Age` 或 `Expires` 算出的到期时刻写进签名或密文，过期值读不出。

泄露时换新 key，旧 key 不放进 `app.previous_keys`，滚动重启；此后旧 key 签发的全部内容失效。计划内的轮换步骤见 [crypto README](crates/core/src/crypto/README.md#轮换)。

签名 URL 的签名不覆盖 scheme 与 Host，同一组 `app.key` 的任一部署都认同一条链接；query 按参数名稳定排序后签名，不同名参数可以换序，同名参数（`?file=a&file=b`）调换相对顺序后签名失效，读第一个值的 handler 拿不到被换进来的值；不同环境（测试、生产）要用不同的 `app.key`。签名 URL 带 `expires` 时只在期限内有效，不带时永久有效，退订、邀请这类链接都应给出 TTL。

加密配置文件的密钥 `KXED_CREDENTIALS_KEY` 与 `app.key` 互不派生：`app.key` 本身可以放进加密文件，加密文件的密钥只经进程环境变量或部署平台的 secret 注入，不进仓库；密文被改、密钥不对或文件属于别的环境时启动失败，报错不带明文与密钥，见 [加密配置文件](docs/CONFIGURATION.md#加密配置文件)。

`app.key` 只属于一个应用，不在两个应用之间共用：共用后一个应用被攻破，另一个的 cookie、签名 URL、加密数据与派生密钥一起失效。两个应用之间的 webhook 配同一个显式 `webhooks.<name>.secret`。

### 入站 webhook

`VerifiedWebhook<S>` 按来源类型声明的 `WebhookSource::SCHEME` 校验 Stripe、GitHub、Standard Webhooks 或 kxed 自有格式的 HMAC-SHA256 签名，常量时间比较，验过之前不解码 body；格式只由代码声明，配置只给密钥。第三方格式的密钥必须显式配置，缺失或解不开时请求返回 500；用 `App::webhook::<S>()` 登记来源后，预检与启动就会失败。带时间戳的格式拒绝与本机相差超过 5 分钟的请求，窗口内的重放不拦截。对方轮换密钥时旧值放进 `previous_secrets`，过渡期结束后删掉。格式见 [SPEC 的加密与签名](docs/SPEC.md#加密与签名)。

去重键只能取签名覆盖的内容：`VerifiedWebhook::replay_key()` 由签名前缀与 body 的 SHA-256 算出（Standard Webhooks 取已签的 `webhook-id`），`Cache::once(&hook, future)` 处理前写 `WEBHOOK_PROCESSING_TTL`（60 秒）的处理中标记，处理成功后改为按 `replay_window()` 保留，原样重放返回 `None`。处理返回 `Err`、panic 或请求被取消时撤销标记，进程在处理途中崩溃时标记最长保留 `WEBHOOK_PROCESSING_TTL` 后过期，否则对方的重投会一直被当成重放吞掉：Standard Webhooks 与 GitHub 的重投与首次投递是同一个键，kxed 与 Stripe 格式重投时带新时间戳重新签名，换出新键。N>1 要用 Redis 后端的 cache 才是全集群去重；Redis 主从复制是异步的，主节点故障切换期间写入的键可能丢失，业务仍要按 body 里的事件 id 幂等。

`X-GitHub-Delivery` 不在签名范围内，重放时可以随意改写，不能作去重键，只能识别 GitHub 自己的重投。GitHub 格式没有时间戳，同一份投递永远验得过，去重键只保留 72 小时（`UNTIMED_REPLAY_RETENTION`），更早截获的投递仍能重放，要挡住它时按 GitHub meta API 公布的 hooks 网段做来源白名单。

### 对象级授权与租户作用域

`App::policy` 与 `ctx.authorize` 只判定 handler 已经取出的对象：没有调用 `authorize` 的 handler 不受 Policy 约束，列表、总数与批量写入的行级条件仍写在查询里。`Decision::NotFound` 让别人的对象与不存在的对象同为 404，id 可以枚举的资源用它，不用 `Deny`。没有登记 Policy 的资源类型返回 500 `policy_not_registered`，不会默认放行。合同见 [AUTH 的对象级授权](docs/AUTH.md#对象级授权)。

`#[tenant]` 是查询构造时加的条件，不是数据库的行级安全：实体上的默认写法 `Entity::find(&ctx)?`、`model.insert(&ctx, db)` 这类都带当前租户的条件，不带租户的 `Entity::find()` 编译失败，插入与批量更新返回的语句不能再追加 `on_conflict`、`col_expr` 与 `set`，upsert 用带租户条件的 `on_conflict_update`（MySQL 与 TiDB 上按冲突行的租户逐列取新值或原值）；显式的 trait 路径与泛型代码（包括其上的 `on_conflict` upsert）、经 `QueryTrait::query()` 改写的底层语句、关联加载、`audit` 模块的泛型函数与原生 SQL 不带，要自己加 `tenant_condition`，清单见 [SeaORM plugin 的多租户作用域](plugins/seaorm/README.md#多租户作用域)。租户只取自可信身份，路径、查询串与请求体里的值不能当作租户；`tenant_route` 把路径参数与身份的租户比对，不一致时 403。要在数据库层强制隔离时，由应用启用数据库的行级安全或按租户分库。

### 频道订阅

`App::channel` 的规则在每次订阅（含重连后的重新订阅）时判定，订阅建立之后不再按规则复查；连接的身份每秒复查一次，登出、撤销或闲置到期后在下一次复查时退出全部 topic 并关闭，滞后约 1 秒加 50 毫秒，连接忙于处理积压时顺延到积压结束；认证存储连续不可用时复查放行至多 3 次（约 3 秒）再关闭连接，这期间按会话撤销最多晚约 3 秒生效，见 [channels 的身份复查](crates/kxed/src/protocol/ws/channels/README.md#身份复查)。撤销用户全部凭据或调用 `disconnect_user` 时连接立即关闭。规则依据的业务数据变化（例如用户被移出某个订单的协作者）不会让已有订阅失效，要立即生效时对该用户调用 `disconnect_user`，客户端重连后按新数据重新授权。浏览器建立 WebSocket 时自动带 cookie，按 cookie 认证的频道依赖 `SecurityPlugin` 的 WebSocket Origin 检查，见 [WebSocket 教程的频道与浏览器客户端](docs/guide/03-websocket.md#频道与浏览器客户端)。

### 维护模式

维护 stage 套在 Security、Session、Authentication 与 Authorization 这些固定 pipeline stage 的外侧：维护响应不经过认证，放行入口 `/_kxed/maintenance/<secret>` 也不受 SecurityPlugin 限流约束，只有维护 stage 自己的入口限流：按来源（与 `ClientIp` 同一结论，IPv4 地址或 IPv6 /64）计，一个来源一分钟内在一个进程上错 10 次后这个来源到这一分钟结束回 429，别的来源的正确口令照常放行，扫描器锁不住运维；一个进程一分钟内最多记下 1000 个出过错的来源，计数表有界；记满后没记下的来源到这一分钟结束回 429，已记下、没错满的来源照常比对口令，代价是 1000 个以上的分散来源仍能让新来源的放行停用到这一分钟结束。N 个进程合计每分钟至多 10000×N 次猜测。

放行口令至少 32 个字符，`down --secret` 生成 64 个十六进制字符的随机口令，自选口令经 `--secret-stdin` 从终端或 stdin 读入，口令不进 argv。口令出现在 URL 路径里，会进入入口代理与 CDN 的访问日志和浏览器历史，所以入口代理不记录这个前缀下的路径，每次维护换一个口令。共享控制行只存 cookie 值的 hash，能读 Task 存储的人得不到放行路径。见 [维护模式](crates/kxed/src/protocol/http/maintenance/README.md)。

### 运维命令

运维命令由应用 binary 带子命令启动后自己执行，清单见 [运维命令教程](docs/guide/09-commands.md#内建命令)。这一层没有自己的认证与授权：能以服务的运行用户执行 binary、并读到部署配置与环境文件的人可以执行全部命令，其中启动档命令用服务的凭据连接数据库与 Redis。访问控制因此落在操作系统与编排层，即主机登录与 `sudo`、`docker exec`、`kubectl exec` 的权限，以及配置目录、环境文件与 Secret 的读权限，各环境的进入方式见 [执行运维命令](deploy/README.md#执行运维命令)。这组权限的效力与数据库管理权限相当，按同一级别授予和审计。

| 项 | 边界 |
|---|---|
| 账户与认证记录 | `fly user create`、`fly user password`、`fly user disable`、`fly user delete`、`fly member add`、`fly member update`、`fly totp import` 与 `fly totp reset` 不校验任何现有凭据，就能开户、重置密码、停用或删除账户、把账户加进租户并指定或改掉角色、替换 TOTP 密钥；`fly user delete` 删掉账户、成员关系与两步验证并撤销它的认证记录，与 `fly totp import`、`fly totp reset` 一样是破坏性命令，`fly totp reset` 等于无凭据移除一个账户的两步验证，之后只凭密码就能登录；`AuthPlugin::with_accounts()` 的 `auth user create`、`auth user password`、`auth user disable`、`auth user delete` 与 `auth totp reset` 对 `kxed_users` 账户同样无凭据生效，`auth user delete` 删掉账户与恢复码，是破坏性命令；`auth totp rekey` 用 `app.previous_keys` 里仍在的旧 key 解开密钥后按当前 key 重写，不改变任何账户能否登录；`auth session revoke` 撤销一个主体的全部 token 与 session。密码与 TOTP 密钥在终端上不回显地提示输入，没有终端时从 stdin 读，都不进 argv，见 [账户运维命令](docs/FLY.md#账户运维命令) |
| 数据 | `migrate down` 回滚迁移，`task dead purge` 删除死信，`task cancel`、`task dead retry` 与 `cron run` 改变 Task 的执行；应用自己写的命令能做命令体里的任何事 |
| 能读到的内容 | `config show` 输出生效的配置：登记为 secret 的键显示 `<redacted>`，没登记的键只按键名与取值形状兜底，加密配置文件写出的键一律隐藏，未认领的 namespace 只列键名。`credentials show` 输出加密配置文件的全部明文，能读到 `KXED_CREDENTIALS_KEY` 的人与能执行它的人等价，见 [加密配置文件](docs/CONFIGURATION.md#加密配置文件)。输出会留在终端与 CI 日志里，应用自定义 section 的 secret 必须登记，规则见 [配置预检](docs/CONFIGURATION.md#配置预检)。`auth session list` 列出认证记录的 id，不是 token 或 cookie 的值。`stat --remote` 读上文不带认证的 `/stat`，只能从够得着 management 端口的网络执行 |
| 破坏性命令的确认 | 终端上确认一次，提示带环境名、完整命令行与命令解析到的目标（账户命令写账户 id 与库里存的用户名，按表格单元格清理控制字符）；没有终端时必须带 `--force`。确认只防误操作，不是第二道授权，脚本带上 `--force` 就直接执行。哪些命令属于这一类见 [SPEC 第 2 节](docs/SPEC.md#2-应用依赖和入口) |
| 命令进程 | 不领取 Task、不接公开连接、不加入集群，别的进程连不进它的 Fabric，部署配置里的集群 PSK 与 advertise 在命令进程里被拿掉，监听与 key 见上文后台进程一段和 [`fabric.psk` 的安全属性](#fabricpsk-的安全属性)。EC2 的包装脚本让它带着 `kxed.service` 的沙箱属性运行，容器与 Pod 里的命令继承所在容器的限制 |
| 终端输出 | 全部文本结果（含文本模式下 `Output::Value` 的键与字符串值）里的控制字符与 Unicode 双向控制符换成 U+FFFD，存储与远端节点返回的内容不能向终端注入转义序列或翻转显示方向。`credentials show` 例外：它把运维自己加密的明文逐字节输出，保证 `show` 交给 `update` 得回同一份文件。表格与键值结果的单元格连换行与制表符也换掉，账户自己能改的显示名伪造不出另一行记录；`--json` 的文档不清理，靠 JSON 转义；`SeaOrmAccountService` 与 `with_accounts()` 的账户表在写入时都拒绝含这些字符与零宽等不显示字符的用户名，前者同样拒绝这样的显示名、租户名与角色 |

### 出站请求

`kxed-plugin-http-client` 只在同一 origin 内跟随重定向（另放行同 host 从 http 升到 https 默认端口），跨 origin 的 3xx 原样返回给调用方，上游不能经 302 把请求转到内网。出站 SSRF 的责任划分：目标地址缺省不检查，本地开发与服务间调用常连回环和私网地址；URL 来自用户输入时（webhook 回调、头像或链接预览抓取），应用用 `ctx.http()?.only_public_targets()` 发出；整进程只调公网 API 时另设 `http_client.only_public_targets = true`。

开启后框架在建连用的 DNS resolver 里拒绝 IANA special-purpose 地址表中不可全局路由的段（回环、私网、链路本地含云元数据地址、ULA、CGNAT、文档、基准测试与保留段等），IPv4 映射、NAT64 与 6to4 地址按内嵌的 IPv4 判定，解析与连接用同一个结果，DNS rebinding 无效，IP 字面量在发出前判定，显式调用被拒时返回 422 `http_client_private_target_denied`；只由全局开关拒绝的请求（多半是配置的上游解析到内网）返回 500 `http_client_private_upstream_denied`；这类请求不经过环境变量代理。应用仍负责决定哪些调用的 URL 来自用户输入，能用 host 白名单的场景先比较 host。本进程在途出站请求受 `http_client.max_in_flight` 约束，正在读入的回包字节合计受 `http_client.max_in_flight_response_bytes` 约束。请求带上当前请求的 `x-request-id` 与 `traceparent`，第三方能看到这两个值。失败日志与 `HttpClientError` 的 `Display` 只记 host 与路径模板，query 不进日志，路径段按词形判定，像令牌的只记长度，碰巧像英文词的全小写令牌段仍会原样记下，全字母、全数字或字母数字只切换一次的 8 字节以内十六进制令牌（如 `deadbeef`、`20251021`）同样原样记下。做法见 [http-client README](plugins/http-client/README.md#重定向与-ssrf)。

### 进程内 TLS、压缩与静态文件

进程内 TLS（facade feature `tls` 或 `tls-ring`，配置见 [配置参考](docs/CONFIGURATION.md)）在 Transport start 绑定监听的同一阶段加载证书。证书读不到、不是 PEM 或私钥与证书不匹配时启动失败，错误只含键名与路径，不回显 PEM 内容。运行期按 `server.tls.reload_interval` 轮询两个文件：内容变化且有效时只有新连接使用新证书，无效时继续用旧证书并写 warn；Kubernetes Secret 卷的原子替换因此不需要重启。握手在连接 task 内完成并占用已准入的连接槽，超时按 `server.tls.handshake_timeout`。management 端口始终明文，应只绑私网。Caddy 或 NGINX 在入口终止 TLS 仍是可选部署方式。

响应压缩默认关闭：对反射用户输入、同时含 CSRF 或会话相关文本的页面，压缩会带来 BREACH 风险，打开前确认这类响应不在 `content_types` 之内或已有其他缓解。框架不解压请求体，解压炸弹绕不过 `max_body_bytes`。

静态文件挂载解析到挂载根目录之外的路径（含符号链接与 `%2e%2e` 编码的路径穿越）一律返回 404，非 GET/HEAD 返回 405。静态大文件被慢速读取时占用一个 `server.http.max_in_flight` 名额直到发送完成，由 `write_idle_timeout` 约束。

### 连接与 UDP

业务 WebSocket 与 TCP 连接按来源限额：同一 IPv4 地址或同一 IPv6 /64 最多 `server.connections.max_per_source` 条（默认 `min(256, server.connections.max)`），超额时 WebSocket upgrade 返回 429、TCP 直接关闭；TCP 另有首帧与读空闲期限，WebSocket 有读空闲期限与固定节奏 Ping，慢速连接占不住连接槽。

WebSocket、SSE 与流式 gRPC 的来源与请求的 `ClientIp` 相同，Security 按 `forwarded_headers` 还原出客户端时代理后的每个客户端各占一份配额。业务 TCP 的来源是连接对端，没有注册 SecurityPlugin 或策略不是 `forwarded_headers` 时 WebSocket、SSE 与流式 gRPC 也是：经反向代理或 L4 负载均衡接入时，这些连接的来源都是代理地址，必须把代理网段写进 `server.connections.exempt_sources`，否则代理后的全部客户端共享一份配额。`exempt_sources` 默认是 `["127.0.0.0/8", "::1/128"]`：同机反向代理默认不受来源配额约束，框架层对代理后的单个客户端没有连接数上限，单客户端可以占满 `server.connections.max`，单客户端上限必须在代理上配置（NGINX `limit_conn`）；同机 Caddy 没有按客户端的连接数上限，要另加入口限流。参考部署的 Compose、EC2 与 Kubernetes 代理拓扑都已豁免代理网段，并在 NGINX 与 ingress-nginx 上按客户端限制 256 条并发连接；Caddy 与 Envoy Gateway 没有按客户端的连接数上限，取值与缺口见 [deploy 的来源地址与限流](deploy/README.md#来源地址与限流)。

SSE 与流式 gRPC 不受 `handler_timeout` 约束，request permit 一直持有到流结束，因此与 WebSocket 共用同一份来源配额和 `server.connections.max`：同一来源超额的 SSE 返回 429（code `source_busy`），流式 gRPC 返回 RESOURCE_EXHAUSTED。单个来源至多持有 `max_per_source` 条长响应，靠不断开流占不满 `server.http.max_in_flight`，其余客户端的请求照常准入。豁免网段不计来源配额：来源仍是代理地址时，代理后的长响应只受全局名额约束，单客户端的限制要在代理上做；Security 还原出客户端时，按还原后的地址判定豁免与配额。普通 HTTP 请求不按来源计数，由 `max_in_flight`、SecurityPlugin 限流与 handler、请求体、写出期限约束。

已读入的请求体合计受 `server.http.max_in_flight_body_bytes` 约束（默认 `max(64MiB, max_body_bytes, grpc.max_message_bytes)`），满额时带请求体的新请求返回 503（code `http_request_body_budget_exhausted`）。并发上传大请求体的客户端因此不能让请求体占用的内存超出这项预算，代价是预算耗尽期间其他带请求体的请求也被拒绝，需要按来源区分时在 SecurityPlugin 或代理上限流。

对象存储的分片上传（`FilePart::store`、`ObjectWriter`）从第一次写入起占一个写缓冲名额（`object_store.write_buffer_bytes`，缺省 256 MiB），直到上传结束；大小未知时每个占 40 MiB，设了 `FileRule::max_bytes` 时占 `min(max_bytes, 40 MiB)`。慢速上传发出略多于 8 MiB 后，每隔不到 `body_idle_timeout` 补一个字节，最长占住名额到 `body_timeout`，缺省下 7 个这样的连接就能占满额度，其他用户的大文件上传收到 503 `object_store_busy`。开放大文件上传的入口要求认证，在 SecurityPlugin 上按用户或来源限流，并按业务收紧 `server.http.body_timeout` 与 `server.http.body_idle_timeout`、把 `FileRule::max_bytes` 设成业务上限，见 [对象存储 README](plugins/object-store/README.md#保存上传的文件)。

`ObjectStoreClient::variant` 解码的原图是用户上传的不可信字节。解码前先核对对象大小（32 MiB）与头部声明的宽高（单边 16384、合计 4000 万像素），超过任一项按 422 `object_store_invalid_image` 拒绝，不展开像素，压缩比极高的小文件因此撑不爆内存；解码器自身的缓冲（PNG 元数据块与 iCCP 解压、GIF 首帧）以原图大小加 4 MiB 为上限，解码时再加像素缓冲，iCCP 压缩炸弹展开到上限即被丢弃；原图、解码器缓冲、像素缓冲与缩略图占读缓冲额度，解码在 blocking 线程上进行，见 [图片变体](plugins/object-store/README.md#图片变体)。

UDP 来源地址可以伪造，攻击者伪造受害者地址发小包、诱使服务端回大包，就是反射放大攻击。框架的限制是：`Udp::reply`、`reply_bytes` 与 `bind` 只作用于当前数据报的来源，不能把回复发往任意地址；来源尚未 `bind` 时，同一数据报触发的回复累计不超过入站字节的 3 倍，超出返回 `Reject::TooLarge` 并计入 `kxed_udp_reply_reject_total{reason="amplification"}`。`bind(uid)` 表示业务已经认证这个来源，之后不再受 3 倍预算约束，所以业务必须在认证之后才 `bind`。数据报里的 token 只证明发包人持有它，不证明来源地址属于他：攻击者用自己的合法 token 伪造受害者地址发包，就能让受害者地址被 bind 并解除预算，明文 UDP 里的 token 还可能被嗅探后重放。公网上要证明地址归属，先向来源回一个随机 nonce，收到带同一 nonce 的回包后再 `bind`。

### Livecell

Livecell 页面与 Fly 账户路由的响应带 `livecell.content_security_policy`，默认值是 `kxed_livecell::REQUIRED_CSP`：

```text
default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'
```

这个 header 以「响应没有时才补」的方式下发，Security 的全站 CSP 不覆盖它，API 路由仍带全站 CSP。build 期两类页面策略都启动失败：封死 Livecell runtime 的策略；过宽的策略，即 script 的生效值（`script-src-elem` 或 `script-src-attr`，回落 `script-src`，再回落 `default-src`）含 `'unsafe-eval'`、`'unsafe-inline'`、`*`、`data:`、`blob:`、`http:`、`https:` 或 host 为 `*` 的来源（如 `https://*`、`*:443`），或缺 `base-uri`、`frame-ancestors`。`img-src` 的 `data:` 与 `https://*.example.com` 这类子域通配不算过宽。

`form-action` 不回落 `default-src`，默认值因此单独写 `'self'`：注入页面的 `<form action="https://...">` 不能把用户填写的数据提交到站外。运维自定义的策略缺 `form-action` 时不判过宽，表单提交不受 CSP 限制。

`script-src` 只需 `'self'`：vendor 的 Alpine 是 CSP 构建（3.17.4），不经 `Function` 或 `AsyncFunction` 求值字符串，页面脚本全部同源加载，首屏主题也由同源 `plugins/livecell/engine/assets/theme.js` 写入。在 `script-src 'self'` 下，runtime、Alpine CSP 构建与 Morph 实测没有 CSP 违规。模板表达式只能用 Alpine CSP 子集，防线仍是服务端类型化 HTML 统一转义，组件不拼接未转义的用户输入。

`style-src` 保留 `'unsafe-inline'`，依据有三条：

- 服务端渲染的 `style` 属性里带动态 CSS 变量。
- `Alpine.morph` 用 `setAttribute` 同步 `style` 属性，在 `style-src 'self'` 下实测产生 3 条 `style-src-attr` 违规；`x-bind:style` 走 CSSOM，不违规。
- Trix 只能经 `csp-nonce` meta 注入 `<style>`。

富文本是浏览器来的 HTML，属于不可信输入。`RichText` 的提交值经 `kxed_livecell_sdui::sanitize_html`（基于 ammonia 的白名单）清洗后才交给 handler；展示出口 `TextEntry::html()` 与 `Select::option_html()` 输出前按同一白名单再清洗一次。白名单见 [SDUI 合同](docs/SDUI.md) 的编辑器字段安全边界。

`FileUpload` 字段值里的上传 token 由浏览器写回，同样不可信。官方 `ObjectStoreUploads` 签发 `<对象 key>/<MAC>` 形式的 token，MAC 是以 `app.key` 按用途 `livecell upload token` 派生（或显式 `livecell.uploads.token_key`）的 BLAKE3 keyed hash，覆盖对象 key 与上传者的租户；`get`、`signed_url`、上传失败时的删除与 `accepts` 都按调用方传入的可信 viewer 验证，未签名、被改动或其他租户的 token 按 404 处理。只拿到对象 key（例如预签名 URL 的路径）不足以把别人的文件挂进自己的记录。自建 `UploadHandler` 可以用 `kxed_livecell::UploadTokenKey` 获得同样的绑定。密钥泄露后要轮换：旧 key 留在 `app.previous_keys`（显式值留在 `livecell.uploads.previous_token_keys`）期间旧 token 仍可校验，删掉后它签发的 token 全部失效，见 [Livecell 合同](docs/LIVECELL.md#8-多进程与部署)。

上传内容同样不可信。Livecell 交给 `UploadHandler` 的 `content_type` 与 `Multipart::next_part` 的 `mime()` 都按内容前 8 KiB 判定（`kxed_core::detect_mime`），不取浏览器声明的值，但判定结果可以是 `text/html`，不带 XML 声明的 SVG 判为 `text/plain`，以 `<?xml` 声明开头的 SVG 与其他 XML 判为 `text/xml`；表单提交回来的 `UploadedFile` 描述符经过浏览器，其中的 `content_type` 仍可被改写。

框架不提供下载路由；对象存储里的文件用 `ObjectStoreClient::download` 下发，它带齐下面三项，另带 `Content-Security-Policy: sandbox`；`ObjectStoreClient::inline` 只对图片、PDF、音视频白名单类型按 `inline` 下发并保留 `nosniff` 与 CSP `sandbox`（没注册 SecurityPlugin 时它是这个响应唯一的 CSP，内联打开的 PDF 落在不透明的源里），`text/html`、SVG、`text/xml` 与 `text/plain` 都退回 `application/octet-stream` 加 `attachment`。应用自己在同源下发上传文件时必须带 `Content-Disposition: attachment`，Content-Type 取服务端按实际字节判定的白名单类型或 `application/octet-stream`，并带 `X-Content-Type-Options: nosniff`；原样回放存下的 `content_type` 会让用户上传的 `text/html`、`text/xml` 或 SVG 在应用源下渲染，没有注册 SecurityPlugin（缺全站 CSP 与 nosniff）时就是存储型 XSS。需要浏览器内联预览时用 `signed_url`，从独立的存储域名读取。

`connect-src` 收窄到 `'self'`，CSP Level 3 下它覆盖同源的 `ws:` 与 `wss:`，页面只能连回本站。运维写更宽的 `connect-src` 不会被拒绝。与 SecurityPlugin 同装时只保留一项交叉校验：`security.max_body_bytes` 不小于 Livecell 的 `max_upload_bytes`，见 [Livecell 合同](docs/LIVECELL.md#9-安全合同)。

N>1 时接入节点把请求转发给 page 所在的 owner。入站 Relay（owner 推给接入节点的帧）只接受存活成员表中的非本机来源；effect 只限 morph、event、custom、redirect、navigate、append、stream_insert、stream_delete；大小与 URL 按接收节点的 `LivecellLimits` 复核，`javascript:` 与 `data:` 链接被拒；资产描述符的 key 必须等于本机源的写法，`remote:` URL 必须在本机渲染过或经 `style!`、`script!` 声明过。

morph、append 与 stream_insert 的 HTML 再过一遍结构检查：出现 `script`、`base`、`meta`、`link`、`iframe`、`object`、`embed` 元素，`on` 开头的事件属性，`srcdoc`，`href`、`src`、`action`、`formaction`、`xlink:href`、`data` 里的 `javascript:` 或 `vbscript:` scheme（scheme 段含字符引用也算），SVG `animate`/`set` 改写 `href` 或事件属性，Alpine 绑定（`:*`、`x-bind:*`）以事件属性、`srcdoc` 或上述 URL 属性为目标，不带目标的 `x-bind`，`x-html`，注释与 `<!`、`<?` 声明，`</` 后不跟字母的结束标签，NUL，未闭合的标签，以及 `style`、`textarea`、`title` 等 raw text 元素里的 `<` 时拒绝。不符的整帧拒绝，计入 `kxed_livecell_relay_total{outcome="rejected"}`。

组 PSK 没有单节点身份，接收方无法确认帧由哪个成员渲染：结构检查之外的惰性 HTML，包括 Alpine 指令（`x-data`、`x-on:*`、`@*` 与其余 `:*` 绑定）与 `data-livecell-*` 动作属性，仍按原样投递，失陷的成员能改写集群内任意页面的内容与动作目标，但不能借 relay 注入可执行脚本；这与持 PSK 的成员能伪造其他 Fabric 帧是同一类风险。Relay 的 page 作废帧（Retire）只在本机 page 登记于帧里的 session 时生效，伪造者必须同时持有该 session cookie。

跨节点富通知（会话在别的进程时的 `ctx.livecell()?.notify(..)`）的图标与动作是原样 HTML：发送节点剥掉本进程封印验不过的片段，owner 对其余片段做同一结构检查后用本进程封印重新封装，没通过的片段丢弃并告警；plugin 未开 `sdui` feature 时不做这一步，富通知到 owner 只剩标题与正文。owner 对转发来的已认证 viewer 重新按本机认证配置复核，规则见 [Livecell 安全合同](docs/LIVECELL.md#9-安全合同)。Livecell 的 connection token 与 csrf token、Fly 账户表单的 csrf token 都用 `subtle` 做常量时间比较。

navigate、remount、已打开页面上的 event、query 与上传都按页面路径重新裁决 `auth.guard_paths`、`auth.required_paths` 与 AuthorizationPlugin 策略；只装 AuthPlugin 时匿名 viewer 也进不了 required 路径。规则见 [Livecell 合同](docs/LIVECELL.md#9-安全合同)。

### 账户表（with_accounts）

不用 Fly 的 JSON 应用经 `AuthPlugin::new().with_accounts()` 使用的 `kxed_users` 账户表，键的构成、额度与错误码见 [auth README 的 SeaORM 账户表](plugins/auth/README.md#seaorm-账户表)。

| 项 | 边界 |
|---|---|
| 登录失败计数 | 查库之前先原子地占一次来源额度，同一来源用满后不再查库，并发请求也越不过上限；之后按（用户名, 来源）与账户两维计数，账户维度满额后只放行窗口内第一次尝试这个账户的来源，分散来源连错锁不住真实用户；满额计入 `kxed_auth_login_limit_saturation_total{limit="account"}` |
| 两步验证失败计数 | 计数在账户上，第二步与 TOTP 确认共用；满额写 warn 并计入 `kxed_auth_login_limit_saturation_total{limit="two_factor"}`，同一账户反复满额时视为密码已泄露，强制改密码 |
| 用户名枚举 | 不存在的用户名走一次同成本的哈希运算，但只计入来源共用的额度：没在入口按来源给 `/login` 配分档时，同一来源对不存在的用户名先拿到 429，能据此区分用户名是否存在；注册的 409 `username_taken` 同样透露这一点 |
| 进程内计数表 | 每个额度至多 65,536 个键，满表时需要新键的登录 503 而不是放行。来源按 IPv6 /64 计，一个 /48 含 65,536 个 /64，控制一个 /48 的攻击者能让表持续是满的；在入口的反向代理按 /48 限流，或设 `security.rate_limit.backend = "redis"` |

### Fly 账户

| 项 | 合同 | 参考实现 `SeaOrmAccountService` |
|---|---|---|
| 登录失败计数 | 按（用户名, 来源）、来源、账户三个维度计数。不存在的用户名走同一串计数与一次同成本的哈希运算，第 6 次同样返回限流，响应序列与耗时不透露用户名是否存在。硬锁只落在出过错的来源上：账户维度满额后不整体锁账户，只放行窗口内第一次尝试这个账户的来源，否则任何人用分散来源连错几次就能把已知用户名锁住。剩余风险：控制 K 个来源的攻击者每个窗口能对一个账户猜约 `账户上限 + K` 次，密码哈希成本是另一层约束；运维在入口按 IPv4 地址段与 IPv6 /48 限流，并监控账户维度满额的 warn | 同一来源对同一用户名 5 次、同一来源 20 次、同一账户 50 次，窗口 300 s；来源按 IPv4 地址或 IPv6 /64 计。账户满额时写 `account-wide login failures reached the limit` warn（带 `bucket`、`limit` 与 `suppressed`），每进程每 60 秒至多一条，其余计入下一条的 `suppressed`，日志量不随攻击来源数增长；每次满额计入 `kxed_fly_login_limit_saturation_total{limit="account"}`，由告警 `KxedFlyLoginLimitSaturated` 报出；要逐个账户排查时查 `fly_login_limits` 表里 `failures` 达到上限的 `account:` 行；真实用户在满额期间从同一来源输错一次后，要等这个窗口过去 |
| 停用账户 | 已停用的账户在密码正确时与错误密码得到同一结论 `InvalidCredentials`（账户页 401），猜中停用账户的密码得不到确认，与 auth `with_accounts()` 的 401 `invalid_credentials` 一致；运维停用疑似被盗的账户后，泄露口令不能借它验证 | 停用账户的尝试与错误密码计入同一串失败额度，登录不成功都不退还 |
| 登录来源 | 与 handler 的 `ClientIp` 同一个地址：Security 按 `security.trusted_proxy` 还原的客户端，没有注册 Security、策略不是 `forwarded_headers` 或取不到来源时是连接对端 | 同左 |
| 两步验证失败计数 | 计数在账户上，不按来源：触发两步验证要先通过密码，按来源计会被换来源绕过。固定窗口，没有递增锁定；两步验证成功后清零，重新用密码登录不清零。剩余风险：已知密码的攻击者每个窗口能猜 5 次，6 位码前后各容忍一步，每次命中概率约百万分之三，持续一天约 1,440 次，30 天累计命中约 12%；运维监控满额 warn，同一账户反复满额时视为密码已泄露，强制改密码 | 每账户 5 次，窗口 300 s，从上一个窗口过去后的第一次尝试起算；满额时写 `two-factor failures reached the limit` warn（带 `user`、`limit` 与 `suppressed`），每进程每 60 秒至多一条，其余计入下一条的 `suppressed`，每次满额计入 `kxed_fly_login_limit_saturation_total{limit="two_factor"}`；同一账户是否反复满额查 `fly_users` 的 `challenge_failures` |
| 待启用的 TOTP | 有期限，过期后确认被拒，待启用状态与对应恢复码一并清除；确认码、停用 TOTP 时复核的验证码与两步验证共用每账户失败计数 | 600 s |
| TOTP 密钥落库 | 加密保存，数据库泄露时 TOTP 密钥不随之泄露 | AES-256-GCM，AAD 绑定用户 id；32 字节密钥由应用经 `TotpKey` 传入，全部进程用同一把；`FlyAccountPlugin::seaorm` 取自 `fly.accounts.totp_key`（环境变量 `KXED__FLY__ACCOUNTS__TOTP_KEY`），未写时从 `app.key` 按用途 `fly totp` 派生 |
| 恢复码 | 足够的熵，只存逐条加盐摘要，每条只能用一次 | 80 bit，格式 `xxxxx-xxxxx-xxxxx-xxxxx`，每条用独立 16 字节盐做 HMAC-SHA256 |
| 用户名枚举（成员页与开通租户） | 内置成员页按用户名把已有账户加进本租户，用户管理页的开通租户按用户名指定第一个管理员，账户不存在时都落在用户名字段上：租户管理员能据此确认一个用户名在全站是否存在，被加入的账户不需要同意，加入后它的显示名与停用状态出现在成员列表里。用户名不当作秘密。多租户 SaaS 里客户方的租户管理员不在运维信任范围内时，照内置成员页的写法自己实现 `ResourceContract` 代替它：加入改成带邀请与接受步骤，或在 `create` 里按调用者计数限流，账户不存在与不能加入合并成同一条提示 | 加入动作不计入登录与复核的失败额度 |
| 用户管理页与 `fly` 运维命令 | 运维是全信任角色：用户管理页对 `Operators::roles` 开放，能重置密码、清除两步验证、停用或删除任何账户，包括其他运维，效果等同于能以对方身份登录；`Operators::roles` 里的角色彼此平级，没有成员页那样的授予上限；运维角色只有运维能授予或撤销，运维租户里的租户管理员在成员页与 `admin_for` 里都动不了它；handler 经 `admin_of(&viewer)` 或 `admin_for(actor)` 开户、建租户、停用、重置密码、删除账户或清除两步验证时，调用者也要是运维，否则 403 `fly_account_denied`。需要分级时只放一个运维角色，客服类的有限权限用自己的 `ResourceContract` 实现。能运行应用 binary 并连上账户库的人经 `fly` 命令有同样的能力，命令不做身份核对，执行前在带外确认申请人。两页、命令与 handler 里的 `FlyAdmin` 每次授予或改变访问的写入成功后写一条 target 为 `kxed::livecell::admin` 的 info 日志，日志平台按这个 target 收集并告警；日志不是数据库里的审计表，进程日志丢失时这条记录也没有 | 字段：`source`（`users_page`、`members_page`、`command` 或 `handler`）、`actor`（页面上调用者的账户 id，模拟期间是被模拟的账户；handler 经 `FlyAccounts::admin_of(&viewer)` 或 `admin_for(actor)` 取得管理面时也有，命令与 `admin()` 没有）、`impersonator`（两页在模拟期间写入时的真实操作者账户 id，不在模拟时没有）、`action`（`user.create`、`user.password`、`totp.reset`、`totp.import`、`user.disable`、`user.enable`、`user.delete`、`tenant.create`、`tenant.provision`、`member.add`、`member.update`、`member.remove`）、`user`（对象账户 id，`tenant.create` 没有）、`tenant` 与 `role`（动作涉及时；`tenant.provision`、`member.add` 与 `member.update` 的 `role` 是授予的角色）；不记密码、令牌与两步验证密钥。被拒、失败与没有写入的（已是成员、租户已存在）不记 |

参考实现是 `kxed-livecell-fly` 的 `seaorm::SeaOrmAccountService`（facade feature `livecell-fly-seaorm`），接线见 [Fly 合同](docs/FLY.md#参考实现-seaormaccountservice)。

Fly Resource 的 `validator` 与 `dehydrator` 默认从 `form()` 派生，字段规则在服务端执行；disabled 字段、不可见字段与浏览器写入的表单外键都不进入 `create` 与 `update`。`ResourceAction` 没有设置时同样从弹窗的 schema 派生。隐藏控件仍不能替代服务端授权，service 在每次写入时检查当前 viewer 的权限。

Auth 的 token 只保存 SHA-256 摘要，session cookie 关联独立的服务端认证记录。登出先撤销认证记录，迟到的 cookie session 写回不能恢复身份。JWT 保持无状态，登出不会撤销 JWT。

共享 AuthStore 或 SessionStore 撤销、删除或过期后，Panel、Livecell WebSocket、普通 WebSocket 与带身份的 SSE 在下一次检查时拒绝继续操作。普通 WebSocket 连接上的身份与权限方法会复查认证记录，`Ws::revalidate_every(interval)` 设置的间隔会推迟撤销生效，取值约束见 [AUTH 撤销与活动](docs/AUTH.md#撤销与活动)。`kxed::net::channels()` 连接与带身份的 SSE 流不等客户端操作，每秒复查一次：登出、按会话撤销与闲置到期后，在下一次复查时退出全部 topic 并结束，滞后上限见 [LIMITS](docs/LIMITS.md)；认证存储连续不可用时放行至多 3 次复查（约 3 秒），故障期间撤销最多晚约 3 秒生效，见 [channels 的身份复查](crates/kxed/src/protocol/ws/channels/README.md#身份复查)。

只用 `recv` 收发而不做检查的连接要在操作前自己调用 `is_identity_valid`；`Sse::new`、`Sse::from_topic` 与 `kxed::net::channels()` 在推送前与空闲期间复查，同一条流至多每秒查一次存储，失效时发一帧 `event: kxed.unauthorized` 后结束流。流式 gRPC 只在建立时认证，撤销不终止已建立的流，长流在 service 里用 `AppCtx::from_extensions(request.extensions())?.on_connection()` 取上下文，按间隔调用 `require_identity().await`。已经进入 service 的写入仍须检查当前权限。机制见 [认证合同](docs/AUTH.md#角色与权限)。

Fly 登录和租户切换轮换 session ID，密码与 TOTP 变更要求账户 service 原子更新安全戳，并撤销账户全部 token 与 session。多实例的认证、session、账户与限流数据源由应用选择为共享存储，完整责任见 [Fly 账户合同](docs/FLY.md#账户与会话)。

配置 secret 使用 `SecretString` 等 secrecy wrapper，框架错误、Debug 和运行时日志不得输出 secret、JWT、cookie、业务 payload、body 或 uid 原值。应用日志和自定义 Plugin 必须遵守相同边界。

## Fabric 与部署边界

Fabric TCP 用 `fabric.psk` 做 Noise 握手并加密全部帧，chitchat UDP 的每个 datagram 经 PSK 派生的密钥做 AES-256-GCM 封装并去重，协议见 [Fabric 传输](docs/FABRIC-TRANSPORT.md#安全与可观测性)。组 PSK 的任一持有者都能加入 mesh，每次 accept 都要做一次 X25519，因此 `7900/tcp` 与 `7901/udp` 仍建议只放在同一应用的私网里。部署示例的隔离方式：

- EC2 使用 Security Group 自引用，只允许 kxed 实例之间访问。
- Kubernetes 使用 NetworkPolicy，Fabric 端口只允许同 namespace 和 app label 的 Pod 访问；引入 `forwarded-headers` component 的 overlay 另把 HTTP `8080` 收窄到带 `kxed.io/http-ingress=true` 标签的 namespace，见 [Kubernetes 部署](deploy/k8s/README.md)。
- Docker Compose 不把 Fabric 端口发布到 host。
- NGINX、Caddy、Gateway API、Ingress 和公网 LoadBalancer 不发布 Fabric 端口或 `/metrics`。

NGINX、Gateway、Ingress 和 stock Caddy 的 TLS 能力不同。stock Caddy 的 HTTP/WS 示例可自动管理 HTTPS；NGINX 与业务 TCP/UDP 示例默认不增加传输加密。生产必须在 load balancer、reverse proxy 或业务协议中建立所需的机密性与对端认证。

### `fabric.psk` 的安全属性

`fabric.psk`（`KXED__FABRIC__PSK`，至少 32 字节，按 UTF-8 字节计，常量 `kxed_fabric::MIN_PSK_BYTES`；过短时启动失败，错误不回显密钥）是全集群共享的对称预共享密钥。任一 Fabric bind 或 advertise 不是回环地址时必须配置，否则启动报 `fabric.psk is required when Fabric binds or advertises a non-loopback address`。只有四个端点都在回环的单机部署可以不配，与任何配置的 PSK 都不互通。

没配 `fabric.seeds`、也没显式写 `fabric.cluster.bind` 或 `fabric.gossip.bind` 的单进程（缺省的 N=1 进程与启动档运维命令的命令进程）不会被别的进程当作 seed，启动时用进程内随机生成的 32 字节材料作 key：它仍在回环的内核分配端口上监听 Fabric TCP 与 gossip，但同机进程拿不到这把 key，握手与 gossip 都被拒绝并计入 `kxed_fabric_auth_reject_total`、`kxed_fabric_gossip_auth_reject_total`。命令进程在配了 `fabric.psk` 的部署里同样如此：部署配置里的 `fabric.psk`、`fabric.psk_accept`、advertise 与 `fabric.pod_ip` 在命令进程里被拿掉，它不持有集群 PSK。

配置了 seeds 或显式写了 bind 的进程表示要组网（同机多进程开发与测试 harness 都显式写回环 bind），未配 PSK 时用回环默认 key。回环默认 key 由源码里的公开常量派生，不是秘密：它只防止回环进程误连持 PSK 的集群，不认证同机进程。这类进程信任本机上所有能访问回环的进程：同机任一进程都能用这把 key 加入 mesh，之后与真实成员一样收发 Task、Resident、dispatch 与 Livecell relay 帧。多用户主机、与 sidecar 共享网络命名空间的多容器 Pod，以及同机运行不受信任代码的环境都必须配置 `fabric.psk`。用回环默认 key 的进程第一次观察到远端成员时写一条 warn（target `kxed_fabric::handle::lifecycle::warnings`）。

PSK 经 `blake3::derive_key` 派生出 Noise PSK、gossip 组密钥与 key_id，派生表见 [Fabric 传输](docs/FABRIC-TRANSPORT.md#fabricpsk-提供什么)。它提供：

- Fabric TCP 的 `Noise_NNpsk0_25519_AESGCM_SHA256` 握手与 AES-256-GCM record 层：机密性、完整性，以及每条 session 用 ephemeral X25519 得到的前向保密。重放、重排、丢失、截断与篡改都让 session 以 `protocol` 原因关闭。持不同密钥的对端在 responder 解不开第一条握手消息时被断开，累加 `kxed_fabric_auth_reject_total`。
- gossip datagram 的 AES-256-GCM 封装与 1024 位重放窗口。不持 PSK 的一方既读不到成员 kv，也不能发删除或 reset delta 把真实成员逐出投影，未认证成员不计入活节点数，无法凭空把集群顶到 32 节点上限。集群名相同而 key_id 不同的 datagram 累加 `kxed_fabric_gossip_auth_reject_total`。
- 密钥不绑定 TCP 地址，节点间路径可以经过 DNAT/SNAT。

边界必须一并记住：

- 组 PSK 的任一持有者都能冒充其他成员（RFC 9257 第 4 节），泄露等于取得整个执行面的成员资格，必须按下面的流程轮换。
- 集群只有组 PSK，没有单节点身份：框架不签发节点证书，也不按节点吊销。原因是 Fabric 成员本来就要互相执行任意 Task、Resident 与 dispatch 帧，单节点身份不能缩小已入网成员的权限，只能缩短泄露后的处置时间，而 `fabric.psk_accept` 的滚动轮换已经覆盖这一点。单个节点失陷按 PSK 泄露处理。
- 前向保密只保护已结束会话的历史流量。
- 每次 accept 都做一次 X25519，未认证连接也能消耗 CPU，DoS 面仍要靠 Security Group、NetworkPolicy 或等价的网络隔离收窄。

### PSK 轮换

`fabric.psk_accept`（`KXED__FABRIC__PSK_ACCEPT`）是只用于接收的第二把钥，轮换按三阶段滚动重启完成，任一时刻任意两个进程都能互通，不需要整批重启：A 阶段 `psk=旧`、`psk_accept=新`；B 阶段 `psk=新`、`psk_accept=旧`；C 阶段只留 `psk=新`。阶段表、进入 C 阶段的指标判据与测试证据见 [Fabric 传输](docs/FABRIC-TRANSPORT.md#密钥轮换)。`psk_accept` 的错误同样不回显密钥：缺 `fabric.psk` 时报 `fabric.psk_accept requires fabric.psk`，短于 32 字节报 `fabric.psk_accept must be at least 32 bytes`（为空时报 `cannot be empty`），与 `fabric.psk` 相同时报 `fabric.psk_accept must differ from fabric.psk`。

新密钥用密码学随机源生成（例如 `openssl rand -hex 32`），放进 secret manager、Kubernetes Secret 或只有部署账号可读的配置文件；仓库、env 文件与镜像里不出现明文。疑似泄露时立即轮换，并复核该密钥有效期内 Fabric 私网的访问记录。

wire 合同变更（frame 结构、wire kind 语义、握手与 record 层、gossip 封装与 kv 格式、`HELLO_VERSION`）不能滚动：集群内不能同时运行两种 wire 合同的 binary，必须整批替换。持不同 wire 合同或不同密钥的两组进程互相不可见，`expected_nodes / 2 + 1` 的 quorum 让两个半区都达不到多数派，Resident 与显式内存 Cron 返回 `Unavailable`，不会产生双 owner。

`deploy/` 的示例只演示密钥的引用方式，不携带密钥。

| 部署 | 密钥来源 | 缺密钥时 |
| --- | --- | --- |
| Compose `split` 拓扑 | `prepare-secrets.sh` 生成随机 PSK 并渲染成被 gitignore 的 `secrets/fabric.toml`，通过 compose secret 挂到 image 配置目录的 production overlay `/etc/kxed/environments/production/fabric.toml`，叠加在 image 基础层之上；服务不设置 `KXED_CONFIG_DIR`。轮换时 `secrets/fabric_psk_accept` 存在则写进 `psk_accept` | - |
| Kubernetes `app` 与 `split` overlay | `secretKeyRef(kxed-fabric/psk)`，不加 `optional: true`；`psk_accept` 键以 `optional: true` 注入 `KXED__FABRIC__PSK_ACCEPT`，轮换时改 Secret 后逐阶段 `kubectl rollout restart` | Secret 名字写错时 Pod 停在 `CreateContainerConfigError` |
| EC2 distributed preset | 只声明 `KXED_CONFIG_DIR=/etc/kxed/config`，密钥文件由运维投放到 `/etc/kxed/config/environments/production/fabric.toml`，轮换时在同一文件写 `psk_accept` | Fabric 端点不是回环，进程启动即失败 |

多节点部署的端点不是回环，缺 PSK 的进程在任何部署方式下都启动即失败；只有单机回环部署可以不配。

Resident 放置在这条私网信任边界内引入的攻击面与其他 Fabric kind 一致，没有额外弱化。`resident_hosting` 成员事实经 chitchat gossip 传播，与其他成员字段一样受 gossip 封装保护。`KIND_RESIDENT_RELEASE`（TCP ask）的请求方取 Fabric session 认证的对端 NodeId，不取帧内字段；建立 session 需要持有 PSK。接收侧对本机仍有活跃 slot 的实体，只在自己的放置视图判定 owner 是另一个节点、且该节点正是请求方时停用它（`Relocated`）并回 `Released` 或 `Busy`；视图仍判定自己是 owner、判定的接任者不是请求方、视图 degraded 或租约失效时一律回 `Retained`，实体不受影响。本机没有 slot 时按视图回 `Retained` 或 `Absent`，不停用任何东西。持有 PSK 的成员因此不能停掉别的节点上不该交给它的实体，进程级租约在任何情况下都不受影响。停机 drain 之后视图冻结，已关闭的进程对任何请求方都完成停用，因为这些 slot 本来就在退出。接任者视图领先时收到 `Retained` 后退避重试，接收侧下一次发布视图后放行。

参考部署的运维端点（`/metrics`、`/healthz`、`/readyz`）在全部 Kubernetes overlay 上只在 `9090` 提供，公网 Gateway、Ingress 与 HTTPRoute 不发布它们。`examples/full-backend` 的 production 配置（`config/environments/production/session.toml`）把 session cookie 设为 `Secure=true`；Kubernetes 的 Secret 卷整卷挂在 production 配置目录上会遮住这个文件，所以 Deployment 另设 `KXED__SESSION__COOKIE__SECURE=true`。Docker Compose 的演示拓扑走明文 HTTP，保留 `false`，不能直接用于生产。

容器以固定非 root UID/GID 运行，root filesystem 只读，使用 RuntimeDefault seccomp，删除全部 Linux capabilities，禁用 privilege escalation，并且不自动挂载 ServiceAccount token。这些默认值是部署纵深防御，不替代应用级认证和授权。

## 依赖与 advisory 门禁

Auth Plugin 使用 `jsonwebtoken 11`（锁内实际版本以 `cargo tree -i jsonwebtoken` 为准），关闭 default features，只启用 `use_pem`，签名与验签由 plugin 内的 ring `CryptoProvider` 完成。`rust_crypto` backend 会带进 `rsa`，受 `RUSTSEC-2023-0071` 影响，因此不启用；active dependency graph 不包含 `rsa` package。运行时密码学实现按用途分属以下 crate，供应链审计与合规评估要逐项跟踪：

| 用途 | 实现 |
|---|---|
| Auth JWT 签名与验签；Fabric Noise 握手与 record 层、gossip datagram 封装的 AES-256-GCM、SHA-256 与随机数 | ring 0.17 |
| Fabric Noise 的 X25519 | curve25519-dalek 4.1（经 snow） |
| `fabric.psk` 派生、Task Cron 的标识与指纹、Security 共享限流的 key 摘要 | blake3 |
| Auth 与 Fly 账户的密码哈希 | RustCrypto `argon2` 0.6 |
| Auth 可撤销认证记录的 token 摘要 | RustCrypto `sha2` 0.10 |
| Fly 账户 TOTP 密钥落库（AES-256-GCM）、TOTP 码（HMAC-SHA1）、恢复码摘要（HMAC-SHA256） | RustCrypto `aes-gcm` 0.10、`hmac` 0.13、`sha1` 0.11、`sha2` 0.11 |
| `app.key` 的加解密（AES-256-GCM）、签名 URL、签名 token 与 Cookies（子密钥派生与 MAC 用 blake3 keyed hash） | RustCrypto `aes-gcm` 0.10、blake3 |
| Session cookie 的 `signed`（HMAC-SHA256）与 `private`（AES-256-GCM）保护 | `cookie` 0.18（经 `tower-cookies` 与 `tower-sessions`）带入的 RustCrypto `hmac` 0.12、`aes-gcm` 0.10、`sha2` 0.10 与 `hkdf` 0.12 |
| WebSocket 握手的 `Sec-WebSocket-Accept`（SHA-1） | `sha1` 0.10（经 axum 与 tungstenite 0.29）、`sha1` 0.11（经 tungstenite 0.30） |
| sqlx PostgreSQL 的 SCRAM-SHA-256 认证，以及 `PgAdvisoryLock` 的 key 派生（HKDF-SHA256） | `hmac` 0.13、`hkdf` 0.13、`sha2` 0.11（经 sqlx-postgres） |
| sqlx MySQL 的 `mysql_native_password` 与 `caching_sha2_password` 认证 | `sha1` 0.11、`sha2` 0.11（经 sqlx-mysql） |
| sqlx 迁移脚本的校验和（SHA-384） | `sha2` 0.10（经 sqlx-core） |
| 进程内 TLS 与 Redis TLS | facade feature `tls`、`redis-tls` 用 rustls 的 aws-lc-rs provider；`tls-ring`、`redis-tls-ring`、`task-redis-tls` 用 ring |

`hkdf`、`hmac`、`sha1` 与 `sha2` 各有两个主版本同时在根锁里，下文的 `cargo audit` 审计整张锁，两个版本都在审计范围内。表里的依赖路径会随升级变化，某个版本由谁引用以 `cargo tree --locked --workspace --all-features -e normal -i <crate>@<version>` 为准，例如 `sha2` 0.10 还被 snow 引用；其中 `tools/xtask` 与 `benchmark` 的引用只用于本机工具链，不进入应用 binary。

依赖门禁运行三次 `cargo audit`，都不带 `--ignore`，都带 `--deny warnings`：vulnerability、unmaintained、unsound 与 yanked 一律判 FAIL。

```bash
cargo audit --deny warnings --file Cargo.lock
cargo audit --deny warnings --file fuzz/Cargo.lock
cargo audit --deny warnings --file target/advisory/third-party.lock
```

第三份锁文件由 `advisory` 步合成：`third_party/` 的补丁副本以 path 包进入依赖图，锁文件里没有 registry source，`cargo audit` 审计根锁时会跳过它们。这一步用 `cargo metadata --all-features` 找出 manifest 位于 `third_party/` 下的 path 包（根与 fuzz 两个 workspace），按上游名与版本写成 crates.io 来源的 `target/advisory/third-party.lock` 交给 `cargo audit`；一个补丁包都没解析到时 FAIL，避免审计空集合。RustSec 若针对补丁所基于的上游版本发布 advisory，这一步 FAIL，处置是升级到上游修复版并删除补丁，不开 ignore。

`rust_decimal` 1.43 不再声明 `rkyv` 0.7 的 optional 依赖，`rkyv 0.7.46` 已离开根锁与 fuzz 锁，所以当前没有被 ignore 的 advisory。

这道门禁是 `cargo xtask gate` 的 `advisory` 步，在本机运行。依赖与镜像升级由维护者在本机按 advisory 结果处理。

供应链的其余两项：license 由 `cargo xtask release` 的 `license` 步用 `cargo deny check licenses` 按根 `deny.toml` 判定；`third_party/` 里 chitchat、fred 与 sqlx-core 的补丁所基于的上游 `.crate` SHA-256、核对方法与删除条件记录在 [`third_party/README.md`](third_party/README.md)。chitchat 与 fred 副本改名为 `kxed-chitchat`、`kxed-fred` 作 path 依赖，下游不会解析到上游原版；sqlx-core 副本导出编译期标记 `REQUIRES_KXED_PATCH_CRATES_IO_IN_ROOT_CARGO_TOML`，依赖它的 crate 在编译期引用，下游漏抄 `[patch.crates-io]` 时编译失败而不是静默用上游原版；chitchat、fred 与 sqlx-core 三个副本的 crate 根都带 `#![forbid(unsafe_code)]`。chitchat 0.13.0（发布包 SHA-256 `473eddded9fefd4df26abdf2aebd8b0c352fc5cb77fe12b4d3cf2f84fcc686bb`）的补丁修复了多字节字符开头的 gossip key 让 chitchat panic 的问题，持有 PSK 的对端可以触发它。

Fabric 加密依赖 `snow 0.10.0`（2025-07 发布，此后没有新版本）。密码学原语来自 ring 0.17（AES-256-GCM、SHA-256、随机数）与 curve25519-dalek 4.1.3（X25519）。snow 0.10 只开 `use-aes-gcm` 时编译失败（缺 `KeyInit` 导入），因此额外编入 chacha20poly1305、sha2 与 blake2，运行时不选用它们。

不可信输入的解码入口有 fuzz target，入口与运行方式见 [贡献指南](CONTRIBUTING.md#fuzz)。fuzz 分两档执行：

| 档 | 运行 | 覆盖 | 证据 |
|---|---|---|---|
| 每轮 | `cargo xtask verify-all` 的 `fuzz` 阶段，本机每个 target 运行 `--fuzz-seconds` 秒（默认 60） | 断言失败、panic、超时与内存超限 | verify-all 记录的 `fuzz` 行 |
| 发布前 | 本机 `cargo xtask fuzz run --seconds 1200`；Linux 上 `cargo xtask fuzz run --seconds 60`，此时 xtask 以 `-s address` 构建，macOS 主机在 OrbStack Linux 容器里运行 | 长时间运行的深层路径；ASan 另查依赖 unsafe 代码的越界与释放后使用 | 按 revision 写进 `docs/verification/` 并登记索引 |

macOS 上 `cargo xtask fuzz` 不带 sanitizer（`-s none`）：inventory 的构造器经 ASan 插桩后 macOS 的 ld 链接失败，输出 `initializer pointer has no target`（dtolnay/inventory#90），所以 verify-all 在 macOS 上的 fuzz 阶段不含 ASan。工作区 `unsafe_code = deny`。库与 facade 的生产代码没有 unsafe；例外是 `kxed::testing`（`testing` feature）、xtask 与 benchmark 的 libc FFI 调用（`kill`、`getrlimit`/`setrlimit`、`getrusage` 等），以及测试里实现 `GlobalAlloc` 的计数分配器。测试与 benchmark 里有一部分文件用 `#![allow(unsafe_code)]` 整文件放开，其余位置只放开单个 item。ASan 主要覆盖依赖里的 unsafe 代码。某个 revision 没有发布前这两份记录时，它的长时间 fuzz 与 ASan 结论是 `UNKNOWN`，verify-all 的每轮运行不能代替。

## 发布与响应

kxed 不打版本 tag，workspace 的 `version` 固定为 `0.1.0`，应用经 git 依赖固定到某个 commit（见 [README](README.md)）。版本号区分不了是否受影响，安全公告因此按 commit 表达范围，修复先以普通 commit 推送到 `main`，再发 GitHub security advisory。

公告写清以下各项：

| 项 | 内容 |
|---|---|
| 引入提交 | 引入缺陷的 `main` 上的完整 commit 哈希；定位不到时写「最早可追溯的 commit」与依据 |
| 修复提交 | 修复所在的 `main` 上的完整 commit 哈希；修复跨多个提交时列出全部，以最后一个为准 |
| 受影响区间 | 包含引入提交、不包含修复提交的 commit，即 `git log <引入提交>^..<修复提交>^` 的范围 |
| 攻击前提与影响 | 需要的访问条件、能读写或破坏什么 |
| 缓解 | 升级前可用的配置或部署缓解措施 |
| 后续处理 | 是否需要轮换 secret、复核持久数据或作废会话，以及对应的 `CHANGELOG.md` 条目与 `docs/UPGRADING.md` 小节 |

使用者按以下步骤自查与升级：

1. 在应用的 `Cargo.lock` 找到 kxed 各 crate 的 `source = "git+...#<rev>"`，`<rev>` 是正在使用的 commit。
2. 在 kxed 仓库的本地检出里 `git fetch origin main`，再运行 `git merge-base --is-ancestor <修复提交> <rev>`：退出码 0 表示 `<rev>` 已包含修复；退出码 1 时再运行 `git merge-base --is-ancestor <引入提交> <rev>`，退出码 0 表示受影响，1 表示该 rev 早于缺陷引入。
3. 受影响时把应用 `Cargo.toml` 里所有指向本仓库的 git 依赖与 `[patch.crates-io]` 条目的 `rev` 改成修复提交或之后的 commit（没写 `rev` 时直接更新），然后运行 `cargo update -p kxed`，确认 `Cargo.lock` 里的 `<rev>` 已变化，再按公告的后续处理一栏轮换 secret 或复核数据。
4. 传递依赖不跟着 kxed 的锁走：kxed 升级 rustls 这类第三方 crate 修复 advisory 时，只改本仓库的 `Cargo.lock`，应用自己的 `Cargo.lock` 仍解析到旧版本，`cargo update -p kxed` 也不会升级它。在应用目录运行 `cargo audit` 审计自己的锁，按 `CHANGELOG.md` 写明的 crate 运行 `cargo update -p <crate>`，再运行一次 `cargo audit` 确认没有公告。

维护者推送修复前在本机执行 `cargo xtask gate`、`cargo xtask release`、部署 schema、协议 smoke、依赖门禁和适用的 release benchmark，结果按 revision 记入 `docs/verification/`。
