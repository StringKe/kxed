# OAuth 2.1 授权服务器与 OIDC 身份提供方设计

kxed 的 `auth-oauth` 仅覆盖客户端（Relying Party）侧的外部登录对接，`livecell::fly::sso*` 专用于同父域 Cookie SSO。跨父域应用（如外部管理后台、CLI 与 MCP 客户端）需要标准协议颁发与校验身份凭据。

本文定义 kxed 原生服务端能力 `auth::provider`（特性 `auth-oauth-provider`），一次性覆盖 **OAuth 2.1 授权服务器**、**OpenID Connect 1.0 身份提供方（OP）** 与 **RFC 8628 Device Code 授权**，并提供配套的资源服务器令牌校验层。

## 范围与非目标

| 类别 | 范围 |
| --- | --- |
| OAuth 2.1 授权服务器 | 授权码流（强制 PKCE S256、同意页）、令牌端点（`authorization_code`、`refresh_token` 轮换与重放链吊销、`client_credentials`）、撤销（RFC 7009）、内省（RFC 7662）、授权服务器元数据（RFC 8414）、受保护资源元数据（RFC 9728）、客户端动态注册（RFC 7591）、资源服务器中间件与提取器 |
| OIDC 身份提供方 | Discovery（`/.well-known/openid-configuration`）、JWKS 双 `kid` 平滑轮换、ID Token（标准声明、`nonce`、`auth_time`、`acr`、`amr`）、UserInfo 端点、`prompt`（`login` / `none` / `consent`）与 `max_age`、RP-Initiated Logout 与 Back-Channel Logout 1.0（持久化退避重试） |
| Device Code | RFC 8628 设备授权端点、用户码输入与确认页、轮询退避（`authorization_pending` / `slow_down`）、过期与单次消费 |
| 明确不做 | SAML 2.0、OAuth 1.0a、Implicit 隐式流（`response_type=token` / `id_token`）、Resource Owner Password Credentials 密码流（`grant_type=password`）、CAS、LDAP |

## Rust 生态调研与依赖决策

开工前核查了 Rust 生态中主流的 OAuth 2 服务端、OIDC 与 JOSE 库，结论基于 2026-12 实查状态：

| 库 | 版本 | 许可证 | 维护状态与定位 | 结论与来源 |
| --- | --- | --- | --- | --- |
| `oxide-auth` / `oxide-auth-axum` | 0.6.1 / 0.6.0 | MIT OR Apache-2.0 | 核心自 2024-06 停更，仅同步 trait 模型；不含 OAuth 2.1 强制 PKCE、RFC 7591/8414/8628/9728、重放链吊销与 OIDC OP | 不采用（[oxide-auth](https://crates.io/crates/oxide-auth)、[oxide-auth-axum](https://crates.io/crates/oxide-auth-axum)） |
| `oauth-as` | 1.2.0 | MIT OR Apache-2.0 | 2026-08 新建，单人维护、仅 1 个下游依赖；无 OIDC OP；锁定旧版 `base64 0.22` / `sha2 0.10` / `getrandom 0.3` 并引入 `rsa 0.9`，与 kxed 全仓 `ring` 密码基线及锁文件版本冲突 | 不采用（[oauth-as](https://crates.io/crates/oauth-as)） |
| `openidconnect` | 4.1.0 | MIT | 活跃维护，但定位是 Relying Party（客户端）库，不提供 OP 服务端状态机与签发管线，引入过多重复依赖 | 不采用（[openidconnect](https://crates.io/crates/openidconnect)） |
| `josekit` | 0.11.1 | MIT OR Apache-2.0 | 覆盖 JWS/JWE/JWK，但默认依赖 OpenSSL，纯 Rust 后端引入 `aws-lc-rs` 与 RustCrypto 全家桶，违背 kxed 单密码库（`ring`）约束 | 不采用（[josekit](https://crates.io/crates/josekit)） |
| `jsonwebtoken` + `ring` | 12.0.0 / 0.17.14 | MIT / ISC-style | 极活跃；已存在于 `kxed-plugins` 的 `auth` 锁文件中，且已有 `RING_PROVIDER` 完成非对称签名/验签封装 | **采用（零新增第三方依赖）**（[jsonwebtoken](https://crates.io/crates/jsonwebtoken)） |

密钥与公钥 JWK 导出直接基于 `ring::signature::RsaKeyPair::public_key()`（解析 PKCS#1 DER 提取 `n`、`e`）与 `ring::signature::EcdsaKeyPair::public_key()`（提取 P-256 65 字节未压缩点拆 `x`、`y`），结合已有 `jsonwebtoken`、`sha2`、`argon2`、`subtle`、`base64`、`zeroize`、`axum`、`sea-orm`、`fred`、`reqwest` 与 `governor`，不引入任何新的外部 crate。

## 关键架构决策

### Access Token 格式（RFC 9068 JWT 与 Opaque 双格式）

模块同时支持 **RFC 9068 JWT（`AccessTokenFormat::Jwt`）** 与 **不透明高熵令牌（`AccessTokenFormat::Opaque`）**：

- 全局默认签发 RFC 9068 JWT（`typ: "at+jwt"`），允许按客户端配置覆盖为 Opaque（满足内部短效 UserInfo 令牌不暴露声明的诉求）。
- 签发任意格式 access token 时，均在存储层记录令牌摘要（JWT 记 `jti` 的 SHA-256 摘要，Opaque 记完整令牌的 SHA-256 摘要）、关联 `grant_id`、`client_id`、`subject`、`scope`、`audience` 与到期时刻。
- 资源服务器对 JWT 可无状态离线验签，也可按需开启内省或实时撤销检查；对 Opaque 走 RFC 7662 内省或同库直查。两种格式均完整支持 RFC 7009 撤销与 RFC 7662 内省。

### 多租户与 Issuer 策略

**默认采用单 Issuer（Single Issuer）**，将租户标识作为可选 `tid` 声明写入访问令牌与 ID Token。

- 单一权威 Issuer（如 `https://gworkspace.app`）禁止尾斜杠，生产环境启动校验强制 `https://`，消除路径归一化导致的 Issuer 混淆攻击面（RFC 9207），也避免多租户 JWKS 缓存爆炸。
- 这与 kxed 现有的 `(guard, subject, tenant)` 身份模型一致：认证目录全局统一，租户边界在资源与授权层通过 `tid` 强制校验。
- 若个别 B2B 白标场景需要每租户独立 Issuer 与独立密钥集，应用可按路由前缀挂载多个独立的 `OAuthProviderService` 实例（各持独立 `issuer`、`SigningKeySet` 与隔离表前缀），协议内核不假设全局单例。

### 零开销配置开关与错误信封隔离

- **按需启用**：独立 feature `auth-oauth-provider` 控制编译；运行期配置段 `[oauth_provider]` 默认 `enabled = false`。未启用时不解析密钥、不注册任何 HTTP 路由、不启动清理与登出投递后台任务，保持零开销、零路由。
- **错误契约**：OAuth / OIDC 协议端点严格按 RFC 6749 / 6750 / 7009 / 7591 / 8628 返回标准 JSON 错误体（`error`、`error_description`）或携带错误参数的重定向；资源服务器鉴权失败返回 `WWW-Authenticate: Bearer ...`。kxed 其余业务接口的统一错误信封不受影响。

## 模块划分与公开 API

实现落于 `crates/plugins/src/auth/provider/`，经 `kxed::plugins::auth::provider` 统一导出，按职责拆分为 ≤ 350 行的子模块：

- `config`：`OAuthProviderConfig`、`OAuthProviderBackendKind`、`StaticClientConfig`、`DynamicRegistrationConfig`、`ProtectedResourceConfig`、`AccessTokenFormat`、`SigningAlgorithm`、`SigningKeyConfig`。
- `error`：`OAuthProviderError`（`#[non_exhaustive]`）与 RFC 错误码映射（`invalid_request`、`invalid_client`、`invalid_grant`、`unauthorized_client`、`unsupported_grant_type`、`invalid_scope`、`access_denied`、`login_required`、`consent_required`、`authorization_pending`、`slow_down`、`expired_token`）。
- `keys`：`SigningKeySet`、`VerifyingKeySet`、`JwkDocument`、`JwkKey`；从原始 PEM（`private_key_pem` / `_FILE`）或标准 Base64 编码完整 PEM（`private_key_pem_b64`）加载 RSA（≥ 2048 bit，RS256）与 P-256（ES256）密钥，拒绝 `none` 与对称算法，支持 `current` + `previous` 多 `kid` 轮换，私钥用 `Zeroizing` 包装且错误与 `Debug` 全程脱敏。
- `model`：客户端、授权码、令牌、同意记录、设备码、登出投递任务、Discovery 文档、RFC 8414 / 9728 元数据与声明结构体。
- `subject`：`OAuthSubjectSource` trait、`AuthenticatedSubject`、`SubjectClaims`、`LogoutOutcome`，用于解耦宿主应用的账号表、登录页跳转与会话状态。
- `audit`：`OAuthAuditSink` trait、`OAuthAuditEvent`、`OAuthAuditKind`、`TracingOAuthAuditSink`。
- `store`：`OAuthProviderStore` trait 与四基准后端：`MemoryOAuthProviderStore`、`SqlOAuthProviderStore`（SeaORM + `oauth_provider_migrations`）、`RedisOAuthProviderStore`（复用 `RedisPlugin`，兼容 Redis 与 Valkey）。
- `service`：`OAuthProviderService`，承接全部协议状态机（授权校验、同意、令牌兑换、刷新轮换与重放链吊销、撤销、内省、动态注册、UserInfo、设备码、RP-Initiated Logout 与 Back-Channel Logout 派发）。
- `http`：Axum 路由装配、协议表单与 JSON 处理器、带 CSRF 与点击劫持防护的 HTML 同意页 / 登出确认页 / 设备码确认页。
- `logout`：Back-Channel Logout 1.0 令牌签发（`typ: "logout+jwt"`）与持久化退避重试 worker。
- `resource`：`OAuthResourceConfig`、`OAuthResourceVerifier`、`OAuthResourceLayer`、`OAuthBearer` Extractor 与 `require_scopes` 校验辅助。
- `plugin`：`OAuthProviderPlugin`、`OAuthProviderCapability` 与 `AppCtxOAuthProvider`。

### 可插拔身份来源接口

宿主应用只需实现 `OAuthSubjectSource` 并注入 `OAuthProviderPlugin::new(source)`：

1. `resolve_session`：从 HTTP 请求头与扩展中识别当前已登录用户，返回 `AuthenticatedSubject`（`subject`、`auth_time`、`sid`、`acr`、`amr`、`tenant`、`requires_reauth`）。
2. `login_redirect_url`：在未登录、`prompt=login` 或超过 `max_age` 时生成宿主登录页 URL（带安全编码后的 `return_to`）。
3. `load_subject_claims`：在签发 ID Token 与响应 `/userinfo` 时实时核验主体未停用，并按已授予 `scope` 与目标 `client_id` 返回标准与扩展声明。
4. `end_local_session`：在 RP-Initiated Logout 时终止宿主本地会话并返回需要附带的响应头（如清除 Cookie）。

## 存储表设计与并发安全

SQL 后端默认表前缀 `kxed_oauth_`，可通过 `OAuthProviderTables` 定制。每张表在 MySQL / TiDB 下写入简体中文表注释与全列注释，包含 kxed 标准 9 个审计列（`created_at`、`created_by_id`、`created_by_type`、`updated_at`、`updated_by_id`、`updated_by_type`、`deleted_at`、`deleted_by_id`、`deleted_by_type`），所有时间列均以 UTC 存储（MySQL / TiDB 为 `DATETIME(6)`，PostgreSQL 为 `TIMESTAMPTZ`，SQLite 为微秒精度 RFC 3339 文本）。

| 表名 | 用途 | 关键业务列与索引 |
| --- | --- | --- |
| `kxed_oauth_clients` | 静态同步与动态注册客户端 | `id`（PK）、`client_id`（UK）、`client_name`、`client_secret_hash`（可空）、`is_confidential`、`is_active`、`skip_consent`、`access_token_format`、`redirect_uris_json`、`post_logout_redirect_uris_json`、`grant_types_json`、`response_types_json`、`allowed_scopes_json`、`backchannel_logout_uri`、`is_dynamic` |
| `kxed_oauth_auth_codes` | 一次性授权码 | `id`（PK）、`code_hash`（UK）、`grant_id`、`client_id`、`subject`、`sid`、`redirect_uri`、`scope`、`code_challenge`、`code_challenge_method`、`nonce`、`auth_time`、`acr`、`amr_json`、`tenant`、`expires_at`（IDX）、`consumed_at` |
| `kxed_oauth_tokens` | Access（JWT `jti` / Opaque）与 Refresh 令牌 | `id`（PK）、`token_hash`（UK）、`token_kind`、`grant_id`（IDX）、`family_id`（IDX）、`parent_token_hash`、`client_id`（IDX）、`subject`（IDX）、`sid`（IDX）、`scope`、`audience`、`expires_at`（IDX）、`consumed_at`、`revoked_at` |
| `kxed_oauth_consents` | 用户授权同意记录 | `id`（PK）、`subject` + `client_id`（联合 UK）、`granted_scopes`、`revoked_at` |
| `kxed_oauth_device_codes` | RFC 8628 设备授权码 | `id`（PK）、`device_code_hash`（UK）、`user_code_hash`（UK）、`client_id`、`scope`、`status`、`subject`、`sid`、`auth_time`、`acr`、`amr_json`、`tenant`、`interval_secs`、`last_polled_at`、`expires_at`（IDX）、`consumed_at` |
| `kxed_oauth_logout_deliveries` | Back-Channel Logout 派发重试队列 | `id`（PK）、`jti`（UK）、`client_id`、`backchannel_logout_uri`、`subject`、`sid`、`extra_claims_json`、`status`（IDX）、`attempts`、`next_attempt_at`（IDX）、`last_error` |

### 并发安全与防重放状态机

- **授权码单次消费**：执行原子条件更新 `UPDATE kxed_oauth_auth_codes SET consumed_at = ? WHERE code_hash = ? AND consumed_at IS NULL AND expires_at > ?`。仅当影响行数为 1 时允许签发令牌；若影响行数为 0 且记录存在并已消费，按 RFC 6749 §10.5 立即按 `grant_id` 吊销由该授权码签发出的全部令牌并记录 `token.replay_detected` 高危审计。
- **Refresh 轮换与整链吊销**：执行原子条件更新 `UPDATE kxed_oauth_tokens SET consumed_at = ? WHERE token_hash = ? AND token_kind = 'refresh' AND consumed_at IS NULL AND revoked_at IS NULL AND expires_at > ?`。若影响行数为 0 且查得该 `token_hash` 已被消费，立即执行 `UPDATE kxed_oauth_tokens SET revoked_at = ? WHERE family_id = ? AND revoked_at IS NULL`，吊销整条刷新链与同族访问令牌，并写高危审计事件。
- **设备码单次流转**：用户审批使用 `WHERE user_code_hash = ? AND status = 'pending' AND expires_at > ?`；客户端兑换使用 `WHERE device_code_hash = ? AND status = 'approved' AND consumed_at IS NULL AND expires_at > ?`，消除并发双签。
- **四基准后端**：`MemoryOAuthProviderStore` 使用单一内部互斥状态锁保证原子性并登记 `ProcessLocalSurface::Auth` 集群预检；`RedisOAuthProviderStore`（兼支持 `valkey` 别名）在所有多键操作上通过 `{oauth_provider}` Cluster hash tag + Lua 脚本实现同等原子语义，禁止 `KEYS *`。

## 协议端点清单

默认路径前缀为 `/oauth2`（可配置 `path_prefix`），Discovery 与 JWKS 挂载在根 `.well-known` 路径：

| 端点 | 方法 | 规范 | 核心契约 |
| --- | --- | --- | --- |
| `/.well-known/openid-configuration` | `GET` | OIDC Discovery 1.0 | 输出 OP 元数据，`Cache-Control: public, max-age=300` |
| `/.well-known/oauth-authorization-server` | `GET` | RFC 8414 | 输出 AS 元数据，宣告 `code_challenge_methods_supported = ["S256"]` 与全套端点 |
| `/.well-known/oauth-protected-resource` | `GET` | RFC 9728 | 配置 `protected_resource` 时输出资源元数据（`resource`、`authorization_servers`、`scopes_supported`、`bearer_methods_supported`） |
| `/.well-known/jwks.json` | `GET` | RFC 7517 | 仅暴露非对称公开签名密钥（`current` + `previous`），含 `kid`、`kty`、`use: "sig"`、`alg` |
| `/oauth2/authorize` | `GET` | OAuth 2.1 / OIDC Core | 精确匹配 `redirect_uri`（不匹配严禁重定向，直接返回 400 页面）；拒绝 `token`/`id_token` 响应类型；强制 PKCE `S256`；处理 `prompt=login`/`none`/`consent` 与 `max_age`；受信任客户端或已同意范围免弹同意页 |
| `/oauth2/consent` | `POST` | OAuth 2.1 / OIDC | 校验绑定主体与时效的一次性 HMAC CSRF 令牌；批准签发授权码并 302 回跳；拒绝回跳 `error=access_denied` |
| `/oauth2/token` | `POST` | OAuth 2.1 / RFC 8628 | `Cache-Control: no-store`；支持 `authorization_code`、`refresh_token`、`client_credentials` 与 `device_code`；明确拒绝 `password` |
| `/oauth2/revoke` | `POST` | RFC 7009 | 校验客户端凭据与归属后吊销指定 access 或 refresh 令牌；未知或已失效令牌幂等返 200 |
| `/oauth2/introspect` | `POST` | RFC 7662 | 仅限已认证客户端调用；同时支持 JWT 与 Opaque 令牌，返回 `active` 及标准声明 |
| `/oauth2/register` | `POST` | RFC 7591 | 默认关闭；开启后校验初始访问令牌（可选）、`redirect_uris` 与授权类型白名单，返回注册结果 |
| `/oauth2/userinfo` | `GET` / `POST` | OIDC Core §5.3 | 验证含 `openid` scope 的有效 Bearer 令牌并实时查询 `OAuthSubjectSource`，按已授 scope 返回声明 |
| `/oauth2/logout` | `GET` / `POST` | OIDC RP-Initiated Logout | 校验 `id_token_hint`（验签通过允许过期，且须与当前会话主体一致）与精确匹配的 `post_logout_redirect_uri`；缺有效或匹配提示时展示带会话绑定 CSRF 确认页，绝不直接登出 |
| `/oauth2/device_authorization` | `POST` | RFC 8628 §3.1 | 颁发 `device_code`、去混淆字符集 `user_code`、`verification_uri`、`verification_uri_complete`、`expires_in`、`interval` |
| `/oauth2/device` | `GET` / `POST` | RFC 8628 §3.3 | 用户输入或预填 `user_code`，带 CSRF 防护完成批准或拒绝 |

### 令牌声明与 Back-Channel Logout 投递

- **ID Token**：头部 `typ: "JWT"`、`alg`（RS256/ES256）、`kid`；载荷含 `iss`、`sub`、`aud`、`exp`、`iat`、`auth_time`、可选 `nonce` / `sid` / `acr` / `amr` / `tid` / `at_hash`，以及按已授 scope 注入的用户声明与自定义声明。
- **Access Token（RFC 9068）**：头部 `typ: "at+jwt"`、`alg`、`kid`；载荷含 `iss`、`sub`、`aud`、`exp`、`iat`、`jti`、`client_id`、`scope`、可选 `tid` 与自定义声明。
- **Logout Token（Back-Channel Logout 1.0）**：头部 `typ: "logout+jwt"`、`alg`、`kid`；载荷含 `iss`、`sub`、可选 `sid`、`aud`、`iat`、`exp`、`jti`、`events: { "http://schemas.openid.net/event/backchannel-logout": {} }`，**严禁包含 `nonce`**。后台 worker 以 `立即 -> 5s -> 30s -> 2m -> 10m` 退避发送 `application/x-www-form-urlencoded` POST，并显式设置 `User-Agent: kxed-oauth-provider/1.0`。

### 资源服务器校验层

`OAuthResourceLayer` 与 `OAuthBearer` Extractor 可脱离授权服务器独立挂载在任意 kxed 应用（包括未来 MCP 服务）：

- 支持本地 `VerifyingKeySet` 或远程 `JwksCache` 离线验签 JWT，也支持配置 RFC 7662 内省端点或同库 `OAuthProviderStore` 校验 Opaque 令牌与实时撤销态。
- 严格校核 `iss`、`aud`、时间窗口与必需 `scope` 集合。
- 认证或权限不足时返回 401/403，并附带 RFC 6750 + RFC 9728 兼容头 `WWW-Authenticate: Bearer error="...", resource_metadata="..."`。

## 威胁模型与安全控制

| 威胁 | 防护措施 |
| --- | --- |
| 开放重定向与授权码泄露 | `redirect_uri` 与 `post_logout_redirect_uri` 全串逐字节精确匹配，禁通配与 fragment；校验失败直接在授权端渲染错误，绝不重定向 |
| 授权码拦截 | 强制 PKCE `S256`，拒绝缺失或 `plain`；严格校验 `code_verifier` 长度（43..=128）与 RFC 7636 字符集 |
| 授权码与刷新令牌重放 | 原子条件更新确保单次消费；授权码二次兑换吊销该 `grant_id` 下全部令牌；旧 refresh 令牌二次使用吊销整条 `family_id` 链 |
| 跨站授权 / 登出与点击劫持 | 同意页、登出确认页与设备确认页输出 `X-Frame-Options: DENY`、`Content-Security-Policy: frame-ancestors 'none'`、`Referrer-Policy: no-referrer`、`Cache-Control: no-store`，POST 强制校验绑定主体与会话的一次性签名 CSRF 令牌 |
| 算法混淆与密钥泄露 | 签名与验签白名单限定 RS256 / ES256，显式拒绝 `none` 与对称 `HS*`；私钥仅经环境变量（`private_key_pem` / `_FILE` / `private_key_pem_b64`）或内存配置注入，不入库、不打印日志、错误不回显密钥内容；所有令牌、授权码、设备码与 `client_secret` 持久化层只存 SHA-256 哈希并以常数时间比对 |
| 暴力枚举与轮询滥用 | 集成 `SecurityPlugin` `RateLimiter` 对令牌、设备码、动态注册、内省与撤销端点按 IP 与客户端限流；设备码轮询早于 `interval` 返回 `slow_down` 并递增退避间隔 5 秒 |
| 审计与事后追踪 | 全关键节点发射结构化审计事件（`authorize.*`、`token.*`、`client.registered`、`device.*`、`logout.*`），严格脱敏不记录明文凭据 |

## 一致性测试与验证方案

1. **单元与协议集成测试**：覆盖 14 个端点的正常链路与全部 RFC 错误分支，包含授权码重放吊销、refresh 轮换与旧令牌重放整链吊销、PKCE 缺失/`plain`/错验、redirect_uri 不匹配、过期、`prompt=none`/`login`、`max_age`、多并发兑换竞争（仅 1 次成功）、双 `kid` 密钥轮换、JWT 与 Opaque 内省及撤销、资源服务器 scope/audience 校验、设备码退避与审批、Back-Channel Logout 重试。
2. **多后端存储合同测试**：对 `MemoryOAuthProviderStore`、`SqlOAuthProviderStore`（SQLite 内存库与迁移幂等测试）和 `RedisOAuthProviderStore`（静态脚本与逻辑校验，实时库在环境具备时跑）验证同一套并发与重放合同。
3. **OpenID Foundation Conformance Suite**：提供最小可运行示例 `examples/oauth-provider`，在具备 Docker/Java 环境时本地针对该示例执行官方 Conformance Suite 的 `oidcc-basic-certification-test-plan`（Basic OP）与 `oidcc-config-certification-test-plan`（Config OP）；若本机缺少运行条件，在验证报告中标 `UNKNOWN` 并列明缺失前置条件。

## 分期实施计划

| 阶段 | 交付内容 | 验收标准 |
| --- | --- | --- |
| 第 1 期：架构设计 | 本文档与索引更新 | `docs-check --strict-prose`、`code-shape` 通过并推送 `main` |
| 第 2 期：OAuth 2.1 核心与资源端 | Feature 开关、配置、密钥与 JWKS、存储层（Memory / SQL / Redis）与迁移、授权/同意/令牌/撤销/内省/动态注册/RFC 8414 & 9728 端点、`OAuthResourceLayer` 与 `OAuthBearer` | 单元与 HTTP 集成测试全绿、并发兑换与重放吊销通过、默认与全特性 clippy 零告警 |
| 第 3 期：OIDC 身份提供方 | Discovery、`nonce`/`auth_time`/`acr`/`amr`、ID Token、`/userinfo`、`prompt`/`max_age`、RP-Initiated Logout、Back-Channel Logout 1.0 持久化派发重试 | 完整 OIDC 认证与登出端到端测试通过、密钥轮换验签通过 |
| 第 4 期：Device Code、示例与总验收 | RFC 8628 设备授权与确认页、`examples/oauth-provider` 最小可运行示例、文档（`AUTH.md`、`SPEC.md`、`GLOSSARY.md`、`CHANGELOG.md`）、Conformance 核验与全量 CI 门禁 | 本地 fmt / code-shape / docs-check / clippy / test 与 GitHub Actions `CI`、`CI Fast (Shadow)` 全绿 |
