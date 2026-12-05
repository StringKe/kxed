# 安全边界与漏洞报告

## 报告漏洞

请勿在公开 Issue、Pull Request 或讨论区贴出安全漏洞、真实凭据或可利用载荷。发现安全问题请通过 GitHub 仓库的 **Private Vulnerability Reporting** 提交私密报告（操作指引见 [GitHub 私密漏洞报告说明](https://docs.github.com/en/code-security/security-advisories/working-with-repository-security-advisories/privately-reporting-a-security-vulnerability)），附上受影响的 `kxed` 版本号（如 `0.0.19-alpha`）或提交哈希、最小复现步骤、攻击前提与影响范围。维护者将在同一私密线程内确认、修复并发布安全公告。

## 支持版本

kxed 当前处于 `0.0.x-alpha` 快速迭代阶段，安全修复仅针对最新的 Alpha 预发布版本提供：

| 版本分支 | 安全更新支持状态 |
| --- | --- |
| 最新 `0.0.x-alpha`（当前为 `0.0.19-alpha`） | 支持（发布新 `0.0.<N>-alpha` 修复版与安全公告） |
| 较早的历史 `0.0.x-alpha` 版本 | 不支持向后移植，请升级至最新 `0.0.x-alpha` |

## Framework 安全边界

kxed 通过官方插件分层提供 Web、会话、认证授权与管理后台防护：

| 官方插件或机制 | 内置安全职责 | 详细合同 |
| --- | --- | --- |
| `SecurityPlugin` | 请求体大小限制、默认开启的 WebSocket Origin 校验与无状态 CSRF、CORS、安全响应头、可信代理 IP 还原及全局/路径分档限流 | [Security 说明](crates/plugins/docs/SECURITY.md) |
| `SessionPlugin` | Cookie 仅存随机不透明 ID（服务端数据库 `kxed_session_records.id`、Redis `kxed:session:<SessionKey>` 与认证记录 `cookie_id` 仅存 SHA-256 摘要，库外泄无法反推 Cookie）；可选 `signed`/`private` 保护与 `X-CSRF-Token` 同步器令牌（失配返 `403 csrf_token_mismatch`） | [Session 说明](crates/plugins/docs/SESSION.md#config)、[CSRF Token](crates/plugins/docs/SESSION.md#csrf-token) |
| `AuthPlugin` | 服务端可吊销 Token/Session、可选 JWT 验签、有界并发 Argon2id 密码哈希及 `RequestContext` 身份注入 | [认证合同](crates/plugins/docs/AUTH.md) |
| `AuthorizationPlugin` 与路由守卫 | 多 guard 域 RBAC（deny 优先、默认拒绝，同时保护 HTTP 与 WS 握手）；路由 `.layer(require_role(..))` / `require_permission(..)` 在读请求体前拦截非法请求 | [Authz 说明](crates/plugins/docs/AUTHZ.md) |
| `FlyAccountPlugin` | 管理后台登录、TOTP 两步验证、CSRF 与多租户切换（`seaorm` 与 `database` 入口自动建 `kxed_auth_subjects`、`kxed_auth_records`、`kxed_session_records` 表并注册 `FlyAccounts`） | [Fly 合同](crates/livecell/docs/FLY.md) |

> [!NOTE]
> 框架内置认证聚焦用户名、密码与可选 TOTP，不内置 OIDC 第三方跳转、JWKS 自动发现、邮件发送、KMS 托管或数据库 RLS；进程内可选 TLS（`tls` / `tls-ring` feature）不含 ACME 与客户端证书，业务 UDP 加密由协议层自理。应用自身须落实参数校验、`Policy` 对象级授权、生产 `secure`/`http_only`/`same_site` Cookie 配置、密钥轮换与数据库最小权限。

### 公开 Procedure 路径与多路传输门禁

`#[query]`、`#[mutation]` 与 `#[subscription]` 在认证、授权与跨站写防护上执行精确边界匹配：

- **精确 `(Method, Path)` 匿名放行**：标 `public`（且非 `internal`）的 Procedure 仅放行其声明的精确 HTTP 方法与规范路径，且放行侧要求原始未解码路径（还原非 ASCII UTF-8 字节后）与 `canonical_path` 同时匹配目标公开规则或路由（阻断百分号编码绕过门禁落入动态参数路由）；配置文件显式声明的 `auth.required_paths` / `anonymous_paths` 与 `authorization.protected_paths` / `public_paths` 优先级更高。
- **多路复用会话内逐次鉴权**：`McpPlugin`（`POST /mcp`）与 `GrpcProceduresPlugin`（`POST /kxed.rpc.Kxed/{method}`）经 `ProcedureTransportEndpoint` 放行外层传输端点，会话内每次调用独立执行 8 步鉴权校验流水线；`AuthorizationPlugin` 经 `ProcedureAuthorizer` 同步守护 WS、MCP、gRPC、TCP 与 UDP 入口。
- **Cookie 跨站拦截与媒体头强校验**：携带 Cookie 调用 `POST /_rpc/{name}`、非安全 REST 写路由、`POST /mcp` 或 `GrpcProceduresPlugin` 时，均核验 `Sec-Fetch-Site` / `Origin` 同源（跨站返 `403 rpc_cross_site_denied`，显式 Bearer Token 豁免）；`POST /_rpc/{name}` 与 `POST /mcp` 强制 `Content-Type: application/json`，gRPC 强制 `application/grpc`（否则返 `415 unsupported_media_type`），桌面内嵌回环服务转发远端契约要求已通过本机页面认证。

### HTTP 与 WebSocket 默认防线

| 防线 | 默认状态 | 核心判定逻辑 | 生产部署要求 |
| --- | --- | --- | --- |
| Host 白名单（`security.trusted_hosts`） | 关（空） | 非空时核对去端口后的主机名（支持精确匹配与 `*.后缀`），`Host` 与 URI authority 并存时须一致，缺失、重复或不符返 `400 http_host_denied`（运维端口豁免） | 对外服务配置自有域名，反代原样透传 `Host` |
| HTTPS 跳转（`security.https_redirect.enabled`） | 关 | 明文 `GET`/`HEAD` 返 `308` 跳 `https://`，写方法直接返 `400 http_https_required`（运维端口豁免） | 反代卸载 TLS 时配 `forwarded_headers` 并覆盖写 `X-Forwarded-Proto` |
| WebSocket Origin（`security.cors.enforce_websocket_origin`） | 开 | 握手核对 `Sec-Fetch-Site` 与 `Origin`（host:port 等于 `Host` 且 HTTPS 下拒绝 `http://` 降级，或命中 `security.cors.allow_origins` 非 `*` 项），缺失、重复或不符返 `403` | 非浏览器客户端带同源 `Origin` |
| 无状态 CSRF（`security.csrf.enabled`） | 开 | 非安全方法拒绝重复来源头，依次核对 `Sec-Fetch-Site`（`same-origin`/`none`）与 `Origin` 同源（HTTPS 下拒 `http://`）/白名单；皆无时仅放行无 `Cookie` 请求，否则返 `403`（计 `reason="csrf"`） | `GET`/`HEAD` 严禁带写副作用；仅兼容不发 `Origin` 的老浏览器时才改用同步器令牌 |
| 请求限流（`security.rate_limit`） | 开 | 按 `kxed_core::canonical_path` 最长前缀叠加分档，支持 `memory` 与 `redis` 后端 | 多实例集群配 `backend = "redis"`（Redis 故障返 503），未配且未列 `fabric.allow_process_local` 启动报错 |
| 转发头采信（`security.trusted_proxy.policy`） | `unset`（不信） | 默认只取连接对端 `PeerAddr`，忽略转发头并累加 `kxed_security_forwarded_header_ignore_total` | 公网监听必须显式设为 `peer` 或 `forwarded_headers` |
| 全站默认 CSP（`security.headers.content_security_policy`） | 严格沙箱 | 默认 `default-src 'none'; frame-ancestors 'none'; base-uri 'none'`，仅在响应未带 CSP 头时补齐 | Livecell 页面自带专属 CSP，无需放宽全站默认策略 |
| Handler 超时（`server.http.handler_timeout`） | `30s` | 超时返 `504` 并断连（已提交副作用不自动回滚） | 耗时处理拆入后台 `Task` |

### 可信代理与客户端 IP 还原

`security.trusted_proxy` 是全框架唯一的代理信任配置（仅在注册 `SecurityPlugin` 时生效，`policy` 写 `disabled` 启动报错，`cidrs` 最多 64 项且只能与 `forwarded_headers` 同写）：

```mermaid
flowchart TD
    req["入站请求"] --> pol{"trusted_proxy.policy"}
    pol -->|"unset 或 peer"| peer["直接取连接对端 PeerAddr"]
    pol -->|"forwarded_headers"| check{"cidrs 为空 或 PeerAddr 在 cidrs 内?"}
    check -->|"否（忽略转发头并限频 warn）"| peer
    check -->|"是"| parse["总长 <= 2048B：X-Forwarded-For 右起跳过 cidrs -> Forwarded for= -> X-Real-IP（排除 cidrs）"]
    parse --> ok{"解析出合法客户端 IP?"}
    ok -->|"是"| ok_ip["写入 ClientIp 供限流、登录与 ctx.client_ip() 共用"]
    ok -->|"否"| fallback["ClientIp 回落 PeerAddr；无自定义键的来源限流返 503"]
```

- **防伪造与多跳代理规则**：`X-Forwarded-For` 从最右端向左跳过 `cidrs` 内的代理网段，取第一个非代理 IP 后立即停止向左读取；`X-Real-IP` 排在最后，重复或落在 `cidrs` 内均视为失败，防客户端伪造或所有用户挤占同一个代理限流桶。入口网关必须剥离或覆盖它不生成的转发头与 `X-Forwarded-Proto`。
- **IPv6 `/64` 聚合与限流表上界**：来源限流统一经 `ClientIp::bucket()` 将 IPv6 按 `/64` 前缀归一（防轮换后缀绕过配额）。进程内全局限流哈希到 `security.trusted_proxy.rate_key_buckets`（默认 4096）桶；路径分档主表每档 65536 项，满表后按 IPv6 `/48` 或 IPv4 `/24` 溢流，再满返 `503 rate_backend`（`with_rate_limit_key` 自定义键在认证前运行且无网段溢流，切勿取客户端未验签头，详见 [Security 限流说明](crates/plugins/docs/SECURITY.md#来源-key-与限流)）。

### 公网暴露检查与运维端口隔离

当公开服务（`server.public.enabled = true`）的 `server.http.bind` 或 `server.websocket.bind` 绑定非回环地址（如 `0.0.0.0`）时，启动与 `config check` 强制执行四项准入核查，任一不满足即拒绝启动：

| 强制核查项 | 启动拦截错误摘要 | 处置方式 |
| --- | --- | --- |
| 已注册 `SecurityPlugin` | `<key> <addr> is reachable beyond loopback without SecurityPlugin...` | 注册插件；纯无 Cookie 且网关已做全套防护的接口可设 `server.http.allow_without_security = true`（`deploy/` 参考网关不含 CSRF/Origin 校验，带 Cookie 应用严禁开启） |
| 独立运维端口 `server.management.bind` | `server.management.bind is required when <key> is not loopback...` | 将无认证的 `/metrics`、`/healthz`、`/readyz`、`/stat` 与 `GET /inspect/requests` 隔离到内网管理端口（业务端口返 404，严禁将管理端口映射到公网，见 [运维端口](deploy/README.md#运维端口)） |
| 显式代理策略 | `<key> <addr> is reachable beyond loopback while security.trusted_proxy.policy is unset...` | 直连公网写 `"peer"`，可信网关后写 `"forwarded_headers"` |
| 显式运行环境 `KXED_ENV` | `<key> <addr> is reachable beyond loopback while KXED_ENV is unset...` | 生产环境显式注入 `KXED_ENV=production`（release 构建下回环监听同样强制检查此项） |

后台工作节点（`server.public.enabled = false`）在 `server.http.bind` 提供无认证探针，生产仅限绑定回环或私网地址。

### 应用密钥

`app.key` 为主密钥，按用途派生 `Crypto`、签名 URL、令牌、Cookie 保护、Fly TOTP、Livecell 上传 MAC 与默认 Webhook 子密钥，配合 `app.previous_keys` 无损轮换（见 [密钥派生与轮换](crates/core/src/crypto/README.md#密钥派生)）：

- **保密与轮换边界**：签名令牌载荷明文可见，敏感数据须调 `encrypt_json`；签名 URL 不绑定域名且邀请/退订链接应设 `expires`；测试与生产、不同系统间严禁混用 `app.key`，密钥泄露时换新 `app.key` 并清空 `app.previous_keys` 重启即可全量作废旧签发物。
- **加密配置独立密钥**：加密配置文件由环境变量 `KXED_CREDENTIALS_KEY` 独立解密，篡改或环境不匹配直接拒绝启动且不回显明文（见 [加密配置文件](docs/CONFIGURATION.md#加密配置文件)）。

### 入站 webhook

`VerifiedWebhook<S>` 在反序列化请求体前以常量时间核验 Stripe、GitHub、Standard Webhooks 或 `kxed` 格式的 HMAC-SHA256 签名（带时间戳协议拒绝偏差超 5 分钟的报文，`App::webhook::<S>()` 登记后缺密钥启动报错，见 [SPEC 加密与签名](docs/SPEC.md#加密与签名)）。

- **重放窗口与业务幂等**：`Cache::once(&hook, fut)` 先占 60 秒处理锁，成功后按窗口保留（无时间戳的 GitHub 签名不覆盖 `X-GitHub-Delivery`，保留 72 小时，建议叠加来源网段白名单）；多节点去重须用 Redis 后端，且数据库写入仍须按业务事件 ID 保持幂等以防主从切换丢键。

### 对象级授权与租户作用域

- **单对象 `Policy` 与列表条件**：`ctx.authorize` 仅校验已加载的单条记录（未注册 `Policy` 返 `500 policy_not_registered`，防枚举主键资源应返 `Decision::NotFound`）；列表、统计与批量更新必须在 SQL 查询中显式附带权限条件（见 [对象级授权](crates/plugins/docs/AUTH.md#对象级授权)）。
- **多租户 `#[tenant]` 边界**：`#[tenant]` 自动为 `Entity::find(&ctx)?`、`model.insert(&ctx, db)` 等常规调用注入租户过滤，配合 `tenant_route` 校验路径租户（不符返 403）；但底层 `QueryTrait::query()`、关联预加载、`audit` 泛型清理函数与原生 SQL **不会自动注入租户条件**，必须手动拼入 `Entity::tenant_condition(&ctx)?`（完整清单见 [SeaORM 多租户作用域](crates/plugins/docs/SEAORM.md#多租户作用域)）。

### 频道订阅与维护模式

- **频道实时复查与总线隔离**：`Socket` 连接建立后持续复查连接身份（认证存储短暂故障最多宽限 3 秒），登出或过期自动退订断开，业务权限变更需立即踢出订阅者时调用 `ctx.disconnect_user`（见 [socket 说明](crates/kxed/src/protocol/ws/socket/README.md#帧与应答)）；`#[subscription]` 的 `ctx.publish` 事件走含控制字符前缀的内部保留命名空间，原始 `Socket` 拒绝控制字符主题名且无法跨命名空间窃听。
- **维护模式防爆破**：放行路径 `/_kxed/maintenance/<secret>` 要求口令 >= 32 字符（推荐 `down --secret` 随机生成或 `--secret-stdin` 传入，并在反代关闭该前缀访问日志）；每实例按 `ClientIp` 限制单来源每分钟最多错 10 次、全表最多记 1000 个出错来源（超限返 429，见 [维护模式说明](crates/kxed/src/protocol/http/maintenance/README.md)）。

### 运维命令与出站 SSRF 防护

- **CLI 命令等同管理员权限**：能执行应用二进制并读取配置文件/Secret 的主体可直接运行开户改密、回滚迁移、`credentials show` 明文导出等高权命令（主机与 `docker/kubectl exec` 须按 DBA 级别管控；密码走无回显终端/stdin，表格输出自动将控制字符与双向符替换为 `U+FFFD` 防终端转义注入，非交互破坏性命令须带 `--force`，见 [执行运维命令](deploy/README.md#执行运维命令)）。
- **出站 HTTP 防重定向穿透与防 SSRF**：`http-client` 插件（`kxed-plugins`）默认仅跟随同 origin 重定向（或同 host 升 HTTPS）；访问用户提供的外部 URL 时必须调 `ctx.http()?.only_public_targets()`（返 `422 http_client_private_target_denied`）或全局设 `http_client.only_public_targets = true`（返 `500 http_client_private_upstream_denied`），在建连解析层直接封堵回环、私网、云元数据网段与 DNS rebinding（见 [http-client 说明](crates/plugins/docs/HTTP-CLIENT.md#重定向与-ssrf)）。

### 进程内 TLS、静态文件与 Livecell

- **进程内 TLS、压缩与静态目录**：TLS 证书按 `server.tls.reload_interval` 热更新（损坏证书保留当前有效证书并记 warn）；响应压缩默认关闭以防敏感动态页遭受 BREACH 侧信道攻击，且入站请求体不自动解压；静态文件服务严格拦截 `..`、`%2e%2e` 与越界符号链接（一律返 404）。
- **Livecell 与 SDUI 安全围栏**：Livecell 页面强制附加无 `'unsafe-eval'`、禁外发 `form-action 'self'` 的 `REQUIRED_CSP`，可缓存公开首屏仅按 `Accept-Language` 协商语言防 Cookie 污染缓存；富文本经 `sanitize_html` 白名单过滤，`Hidden` 与不可见字段自动锁定防客户端篡改，上传令牌绑定 `guard`/租户/主体与实测 `(size, content_type)` 封条且直传完成强制同源与防重放，跨节点 Relay 拦截动态属性名及危险 URL 绑定（违规整帧拒绝并计 `kxed_livecell_relay_total{outcome="rejected"}`，详见 [Livecell 安全合同](crates/livecell/docs/LIVECELL.md#9-安全合同)）。

### 连接与 UDP

- **长连接槽与代理豁免**：WebSocket、TCP、SSE 与流式 gRPC 共用 `server.connections.max` 与单来源 `max_per_source`（超额返 `429 source_busy` 或 `RESOURCE_EXHAUSTED`）；四层反代未开 `forwarded_headers` 时需将代理网段加入 `exempt_sources` 并在网关限并发（见 [来源地址与限流](deploy/README.md#来源地址与限流)）。
- **请求体预算与图片解码上限**：在途请求体总内存受 `server.http.max_in_flight_body_bytes` 限制（满额返 `503 http_request_body_budget_exhausted`）；`ObjectStoreClient::variant` 限制原图 <= 32 MiB、单边 <= 16384 且总像素 <= 4000 万，超限返 `422 object_store_invalid_image`（见 [图片变体](crates/plugins/docs/OBJECT-STORE.md#图片变体)）。
- **UDP 防反射放大**：未 `bind` 的 UDP 来源单包累计回复不超过入站字节 3 倍（超限计 `reason="amplification"`）；公网 UDP 协议须先经随机 nonce 往返确认源地址归属后再调用 `bind(uid)`。

### Fly 账户

内置 JSON 账户表（`AuthPlugin::new().with_accounts()`，见 [auth 说明](crates/plugins/docs/AUTH-README.md#seaorm-账户表)）与管理后台 `FlyAccountPlugin`（`SeaOrmAccountService`）均内置多层防撞库与会话保护：

| 防护项 | 安全策略与默认配额 |
| --- | --- |
| 三维登录限流与防枚举 | 查库前先扣来源配额（300s 窗口内同源同户 5 次、同源 20 次、同账户 50 次；触顶计 `kxed_fly_login_limit_saturation_total{limit="account"}` 并允许新来源首试防恶意锁死真实用户）；未知用户名与已停用账户均跑完等成本 Argon2id 并统一返 `401 InvalidCredentials`（进程内每表上限 65536 键，满表返 503） |
| TOTP 限流、加密落库与恢复码 | TOTP 校验与启用确认共用每账户 300s 5 次配额（计 `limit="two_factor"`，待启用密钥 600s 过期）；种子经绑定账户 ID 的 AES-256-GCM 加密落库，80-bit 恢复码仅存独立盐 HMAC-SHA256 摘要且单次消费即作废 |
| 会话轮换、吊销与管理审计 | 登录与切租户自动轮换 Session ID，改密与重置 TOTP 原子刷新安全戳并吊销全部在线会话（长连接 1 秒内收到 `kxed.unauthorized` 断开，流式 gRPC 需定期调 `require_identity().await`）；所有运维变更记录 `kxed::livecell::admin` 审计日志 |

## Fabric 与部署边界

Fabric 集群端口（默认 `7900/tcp` 与 `7901/udp`）全程经 Noise 握手与 AES-256-GCM 加密防重放，但为防未授权连接耗尽握手 CPU，网络层必须将其隔离在应用私网内（EC2 用自引用安全组、Kubernetes 用同命名空间 `NetworkPolicy`、Compose 不映射宿主机端口）。参考容器镜像默认以非 root UID、只读根文件系统、零 Linux capability 与 `RuntimeDefault` seccomp 运行。

### `fabric.psk` 的安全属性

- **非回环强制密钥**：任一 Fabric 监听或广播地址离开回环时，必须配置 >= 32 字节的 `fabric.psk`（`KXED__FABRIC__PSK`），经 `blake3::derive_key` 派生会话与 gossip 子密钥（见 [Fabric 传输](crates/runtime/docs/FABRIC-TRANSPORT.md#fabricpsk-提供什么)）；独立单机进程与命令进程自动生成随机隔离密钥并剥离外部集群配置，显式回环组网未配 PSK 时仅用回环默认密钥（多用户宿主机请显式配 PSK）。
- **组密钥边界与不停机轮换**：同一集群共享组 PSK（任一节点失陷须按泄露轮换，Resident 释放指令另核验放置视图新 owner 身份防越权卸载）；支持通过 `fabric.psk_accept`（只收不发的第二密钥）按「旧发新收 -> 新发旧收 -> 仅留新密钥」三步无损滚动轮换（Compose 挂载 `secrets/fabric.toml`、K8s 注入 `kxed-fabric` Secret、EC2 写入 `/etc/kxed/config/environments/production/fabric.toml`）。

## 依赖与 advisory 门禁

工作区强制 `unsafe_code = "deny"`（库与 facade 生产代码零 `unsafe`），JWT 验签采用无 `rsa` 依赖的 `jsonwebtoken 11` + `ring` 彻底规避 `RUSTSEC-2023-0071`。核心密码学原语分布如下：

| 密码学用途 | 底层依赖 Crate |
| --- | --- |
| JWT 验签、Fabric Noise / AES-256-GCM、SHA-256、CSPRNG | `ring` 0.17、`curve25519-dalek` 4.1（经 `snow` 0.10） |
| 子密钥派生、MAC、密码哈希与认证摘要 | `blake3`、RustCrypto `argon2` 0.6、`sha2` 0.10 / 0.11 |
| 应用数据加解密、TOTP、Cookie 保护与驱动握手 | RustCrypto `aes-gcm` 0.10 / 0.11、`hmac` 0.12 / 0.13、`hkdf` 0.12 / 0.13、`sha1` 0.10 / 0.11（`cookie` 0.18） |
| 进程内 TLS 与 Redis TLS | 默认 `aws-lc-rs`（`tls` / `redis-tls`），可选纯 `ring`（`*-ring` / `task-redis-tls`） |
| 后量子与传统 RSA 工具（`kxed-utils`） | 纯 Rust `fips203` / `fips204`（`utils-crypto-pq`）、`chacha20poly1305`（`utils-crypto`）、`rsa` 0.10（`utils-crypto-rsa`，拒收 `< 2048` 位） |

### 密码学清单（CBOM）与后量子迁移指引

下表列出 `kxed` 全栈算法、量子抗性评估与长期机密数据迁移建议：

| 层级 / 能力 | 算法与参数 | 量子抗性 | 迁移与使用指引 |
| --- | --- | --- | --- |
| 应用对称加密与凭证 | AES-256-GCM、BLAKE3 KDF、HMAC-SHA256 | 抗量子（256 位密钥，Grover 后仍达 128 位） | 保持现状；按用途派生子密钥并配合 `app.previous_keys` 轮换 |
| 密码哈希 | Argon2id（`argon2` 0.6） | 抗量子（内存困难抗暴力破解） | 保持现状；维持有界并发与常量时间校验 |
| 进程内 TLS（`tls`） | `aws-lc-rs` + TLS 1.3 `X25519MLKEM768` 混合密钥交换 | 抗「先截获后解密」（HNDL） | 公网与长期机密流量优先开启 `tls`（`aws-lc-rs`）；`tls-ring` 仅作纯 `ring` 兜底 |
| Fabric / Mesh 集群传输 | Noise XX/IK + 256 位 `fabric.psk` / Mesh PSK + AES-256-GCM | 预共享 256 位 PSK 混入握手提供 HNDL 抗性 | 非回环必须配置 >= 32 字节真随机 PSK，并按三步法滚动轮换 |
| 后量子扩展（`utils-crypto-pq`） | NIST FIPS 203 ML-KEM-768、`pq_seal`/`pq_open`（+ BLAKE3 + AES-256-GCM）、FIPS 204 ML-DSA-65 | 抗量子（NIST 3 级标准） | 跨系统信封加密、长期归档密文与代码/配置签名优先采用纯 Rust `crypto-pq` |
| 跨生态对称与摘要（`utils-crypto`） | AES-128/256-GCM、(X)ChaCha20-Poly1305、SHA-384/512、HKDF-SHA512、`LaravelCrypt`、Python `Fernet` | 256 位 AEAD/SHA-384/512 抗量子；AES-128 降为 64 位 | 新协议优先 AES-256-GCM 或 XChaCha20-Poly1305；`LaravelCrypt`/`Fernet` 仅用于跨生态互通 |
| 传统 RSA（`utils-crypto-rsa`） | RSA `>= 2048` 位（OAEP-SHA256 / PSS / PKCS#1 v1.5） | 不抗量子（Shor 算法可破） | 仅作传统系统互操作；强制拒收 `< 2048` 位，优先 OAEP-SHA256，长期机密改用对称或 `pq_seal` |
| 遗留摘要（`legacy_*`） | `legacy_sha1_*`、`legacy_hmac_sha1*`、`legacy_md5_*` | 已不安全 / 仅限协议兼容 | 仅用于 S3 `Content-MD5`、旧支付回调与 OAuth1/TOTP，严禁用于密码或新安全协议 |

`cargo xtask gate` 对主工作区、`fuzz/Cargo.lock`、`third_party/` 合成锁文件及 `desktop/Cargo.lock` 执行零豁免漏洞审计，并为所有外部字节解码器配备 fuzz 目标（见 [贡献指南](CONTRIBUTING.md#fuzz)）：

```bash
cargo audit --deny warnings --file Cargo.lock
cargo audit --deny warnings --file fuzz/Cargo.lock
cargo audit --deny warnings --file target/advisory/third-party.lock
```

## 发布与响应

安全修复合入 `main` 后，维护者会按 [发布流程](docs/RELEASING.md) 向 crates.io 发布新的 `0.0.<N>-alpha` 版本，并同步发布注明受影响版本范围、修复版本号、触发前提与升级处置项（如是否需轮换密钥或清理会话）的 GitHub Security Advisory。应用侧按三步核查升级：

1. 检查应用 `Cargo.lock` 中 `kxed` 及 `kxed-*` 子包的当前 `0.0.x-alpha` 版本号是否落在受影响范围内。
2. 若受影响，在应用 `Cargo.toml` 中将 `kxed` 更新至修复后的 `0.0.<N>-alpha` 版本，执行 `cargo update -p kxed`，并按安全公告指引完成密钥轮换或会话清理。
3. 在应用目录运行 `cargo audit` 核查完整依赖树，确保传递依赖无已知安全告警。
