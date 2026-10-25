# 认证合同

`kxed-plugin-auth` 统一拥有请求身份、服务端认证记录和密码验证。`kxed-plugin-session` 拥有 cookie 与通用 session 数据。Fly 组合登录、两步验证、账户和租户流程，通过 Auth 完成登录态管理。用户、密码哈希与安全戳有三种归属：Fly 应用由 `SeaOrmAccountService` 拥有，不用 Fly 的应用用 `AuthPlugin::with_accounts()` 时由 Auth 的 `kxed_users` 账户表拥有，其余由业务 service 拥有；成员关系与权限总在业务 service 或 Fly。

接入步骤见 [Auth README](../plugins/auth/README.md)，Fly 账户流程见 [Fly](FLY.md#账户与会话)。

## 身份方式

| 方式 | 客户端凭据 | 服务端依据 | 登出与撤销 |
| --- | --- | --- | --- |
| token | `Authorization: Bearer kxt2_<guard>_...` | 每次查询该 guard 的 AuthStore，比较 SHA-256 摘要并调用 validator | 撤销认证记录；后续请求立即拒绝 |
| session | HttpOnly cookie | SessionStore 中的认证 ID、AuthStore 中的认证记录与 validator | 先撤销认证记录，再清空 cookie session |
| JWT | `Authorization: Bearer ...` | 启动期编译的签名、issuer、audience、有效期与 claim 规则 | 无服务端撤销；依赖 JWT 到期或外部发行方策略 |

JWT 默认关闭。框架不维护 JWT 黑名单，不把清除客户端 JWT 描述成服务端撤销。业务登录态使用 token 或 session。JWT 身份没有认证记录，`Identity::expires_at()` 是 `exp` 加 `jwt.clock_skew` 再减 `jwt.reject_expiring_in_less_than`，即 HTTP 校验不再接受这张 JWT 的时刻；浮点 `exp` 与整数同样按四舍五入后的秒数计算，无法表示为系统时间的 `exp` 使该 JWT 被拒绝；没有 `exp` 的 JWT 身份不带到期时间。

验签 key 有两种写法，二选一：只用一把 HS256 密钥时写 `auth.jwt.secret`（base64，环境变量 `KXED__AUTH__JWT__SECRET`）；RS256 等非对称算法、密钥轮换或多个 issuer 时写 `auth.jwt.keys`。`secret` 只服务一个 issuer，也不能单独指定 `guard`，它验出的身份归 `auth.jwt.guard`，未设置时归默认 guard。键的取值与报错见 [配置参考](CONFIGURATION.md)。

`AuthPlugin::with_store(store, validator)` 同时接受实现 `AuthStore` 的存储与实现 `AuthSessionValidator` 的账户有效性检查，两者的方法都直接写成 `async fn`；两者都可以传 `Arc`，应用要保留同一个存储的句柄时用它，要按运行时选择传递不同实现时把存储包成 `SharedAuthStore::new(store)`。`with_database(validator)` 把认证记录存进 `SeaOrmPlugin` 连接的库：start 时按 `audit.actor_id_type` 建表，guard 名作为 namespace，要求注册 `SeaOrmPlugin`：经 facade 需要任一 `seaorm-*` feature，`auth-sqlite`、`auth-postgres` 与 `auth-mysql` 只编入交给 `with_store` 的 `SqlAuthStore`，不导出 `kxed::plugins::seaorm`；缺 `SeaOrmPlugin` 时预检与启动都报出要开的 feature。`with_sessions()` 启用 cookie 登录，并要求 `SessionCapability`。这些方法声明默认 guard。默认 guard 的 `AuthSessions` 由 plugin 发布到 `AppState`。

独立 service 可以通过 `AuthSessions::new(guard, store, validator, config, actor_id)` 创建只使用 token 的实例，`config` 写 `StatefulAuthConfig::default().with_token_lifetime(..)` 这样的逐字段 `with_*`。

<!-- 不编译：Accounts 是应用自己的账户表 -->
```rust,ignore
impl AuthSessionValidator for Accounts {
    async fn is_valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
        self.is_active(&session.principal.subject).await.map_err(|_| AuthError::Unavailable)
    }
}
```

认证记录存储总是与 validator 一起声明。没有 validator 时，停用或删除账户不会让已签发的 token 与 session 失效，所以这个组合在编译期就不能写出。没有账户表的应用也要写一个 validator，在其中写明哪些账户有效。

`AuthPlugin::with_accounts()` 是缺省 guard 上的 `with_database` 加一张现成的账户表：start 时另建 `kxed_users` 与 `kxed_user_recovery_codes` 并用账户表作账户 validator，handler 经 `ctx.accounts()?` 取 `SeaOrmAccounts`（注册、登录、改密、停用，以及两步登录与 TOTP 管理的持久化），TOTP 密钥用 `app.key` 加密，没配时预检与启动失败；改密与停用换安全戳，已签出的 token 与 session 随之失效。见 [auth README 的 SeaORM 账户表](../plugins/auth/README.md#seaorm-账户表)。

subject 必须能转换成 `audit.actor_id_type` 的值，见 [审计字段](AUDIT.md#actor-id-类型)。默认 `bigint` 下 subject 是用户表的十进制主键。无法转换的 principal 在签发时返回 `Invalid`；JWT 的 `sub` 无法转换时拒绝认证。

`auth.jwt.tenant_claim` 指定租户来自哪个 claim。JWT 不带该 claim 时得到没有租户的身份；该 claim 存在但不是非空字符串（空串、数字、`null`、数组等）时拒绝认证。authz 对没有租户的身份只应用 `domain = "*"` 的 policy。

## 多用户体系

一个应用可以有多套互不相通的用户体系，例如前台用户 `user` 与后台管理员 `admin`。每套称为一个 guard。guard 名为 1..=32 bytes 的 `[a-z][a-z0-9_]*`，不能使用内部操作者名 `system`、`cron`、`scheduler`、`janitor`、`event`、`resident`。

<!-- 不编译：应用组装代码的片段，admin_store、admins、user_store 与 users 是应用自己的 AuthStore 与 validator -->
```rust,ignore
let admin = AuthGuard::new("admin")?
    .with_store(admin_store, admins)
    .with_sessions();
let plugin = AuthPlugin::new()
    .with_store(user_store, users)
    .with_sessions()
    .guard(admin);
```

默认 guard 由 `auth.default_guard` 命名，默认 `user`。每个 guard 有自己的 AuthStore、validator 与认证配置。`auth.guards.<guard>.stateful` 整体覆盖 `auth.stateful`，未写的 guard 沿用 `auth.stateful`。多个 guard 共用一个 SQL 数据库时各用不同 namespace；一个 guard 读到另一个 guard 签发的记录时返回 `Unavailable`。

`AuthGuards` 发布到 `AppState`，`get(guard)` 返回该 guard 的 `AuthSessions`；handler 写 `ctx.auth_sessions_of(guard)?`，guard 未声明或没有认证记录存储时 500 `auth_store_not_registered`，`ctx.auth_sessions()?` 是缺省 guard 的同一句柄。两步登录与 TOTP 管理同样成对：`ctx.two_factor_login_of(guard)?` 与 `ctx.totp_setup_of(guard, accounts)?` 按这个 guard 区分 challenge、setup token 用途与失败计数，错误与 `auth_sessions_of` 相同；`with_accounts()` 的账户表只挂在缺省 guard 上。

收 guard 名的公开入口都收 `impl AsRef<str>`，`"admin"`、`&GuardName`（如 `&ctx.default_guard()?`、`identity.guard()`）与 `String` 都直接传：这几个 `_of` 入口，`AuthGuards` 的 `get`、`is_declared`、`login_page`，`AuthGuard::new`、`AuthConfig::stateful_of`，`TwoFactorLogin::new`、`TotpSetup::new`，`kxed-core` 的 `identity_of`、`require_identity_of`、`is_identity_unavailable_of`、`grants_of`，Fly 的 `FlyAccounts::with_guard`，以及构造寻址值的 `Uid::of(guard, id)` 与 `Recipient::user_of(guard, id)`。Fly 账户 service 不另收 guard 名：`FlyAccounts` 在 start 时把已校验的账户 guard 经 `AccountService::set_guard(&str)` 交给它，这个 trait 方法要能装箱成 trait object，所以收 `&str`。读计数的 `AuthMetrics::decisions_total` 与 `store_timeout_total` 按 [NAMING 第 7 节](NAMING.md#7-指标告警日志与-span) 的计数 getter 写法收 `guard: &str`，`&GuardName` 写 `guard.as_str()`；`source` 收 `AuthStoreOrigin::Request` 或 `AuthStoreOrigin::Background`。

三类入口对不合规则的名字各自报错，都不会按离线或不存在静默返回：

- 构造绑定 guard 的对象（`AuthGuard::new`、`TwoFactorLogin::new`、`TotpSetup::new`、`FlyAccounts::with_guard`）按 `GuardName` 规则校验，返回 `Result<_, GuardNameError>`，`?` 直接转成 `PluginError`（配置错误）或 `AppErr`（500）。
- 按名字查找的 `_of` 入口对没有声明的 guard 返回 500 `auth_store_not_registered`。
- `Uid::of` 与 `Recipient::user_of` 不返回 `Result`，在使用处报错：`ctx.push` 与 `ctx.disconnect_user` 返回 `PushError::InvalidGuard`（500 `push_invalid_guard`），不发帧也不关闭连接；`is_online` 与 `is_online_local` 返回 `false` 并写一条 warn；notify 与 Livecell 会话通知返回 400 `notify_invalid_request`。

`GuardName` 只作返回值与内部存储；object-safe trait 的方法（`ConnectionSink::identity_of`）不能带泛型参数，收 `&str`。`auth.guards`、`auth.guard_paths`、`auth.jwt.guard` 或 `auth.jwt.keys[].guard` 引用了代码中没有声明的 guard 时启动失败。

一个请求可以同时携带多个 guard 的身份：

| 凭据 | guard 归属 |
| --- | --- |
| cookie session | 同一个 cookie session 可以同时保存多个 guard 的登录，每个 guard 使用独立 key `kxed.auth.<guard>` |
| token | 前缀 `kxt2_<guard>_` 选择 guard 的存储；改写前缀不能把 token 换到另一个 guard |
| JWT | 属于验签 key 的 `guard`，其次 `auth.jwt.guard`，都未设置时属于默认 guard；不同 issuer 的 key 必须属于不同 guard；默认 guard 有 AuthStore 时不能靠缺省落入，见下文 |

同一 guard 同时由 cookie 与 bearer 认证时返回 400 `auth_credentials_conflict`。

认证层并发认证 cookie session 上登录的每个 guard，耗时取最慢的一个而不随 guard 数累加。某个 guard 的存储或 validator 返回 `Unavailable` 或 `Capacity` 时：请求路径要求身份（`auth.required_paths` 或 `default_policy = "required"`）则整条请求返回 503，因为 handler 会看到全部 guard 的身份，缺一个就不能按完整身份裁决；匿名路径不依赖 cookie 身份，该 guard 的身份缺席，其余 guard 照常认证，请求继续执行。

缺席的 guard 记入 `IdentitySet` 的不可用标记（`RequestContext::is_identity_unavailable_of(guard)`，升级后的 WebSocket 连接沿用同一份标记），公开路径与不读身份的 handler 不受影响；读身份的一方把「身份缺席且被标记」当作暂时故障而不是未登录：authz 的非 public 路径、`Authenticated<G>`、`AppCtx` 的 `require_identity`、`require_identity_of`、`grants`、`grants_of` 与 `require_*` 返回带 `Retry-After: 1` 的 503，Livecell 的命令、首屏与上传同样回 503，WebSocket 首帧按断线处理，浏览器退避重试，不会把已登录用户当成匿名整页重载。显式携带的 bearer 凭据认证失败时仍返回 503。故障 guard 的 `store_timeout` 仍计入它自己的 `kxed_auth_store_timeout_total{guard,source="request"}`。

### 身份合同

身份按 issuer -> guard -> `Identity` 归属：

1. issuer 是签发凭据的一方。token 与 session 的 issuer 是本应用某个 guard 的 AuthStore；JWT 的 issuer 是验签 key 所属的外部发行方。
2. 每个 issuer 只属于一个 guard。token 由前缀、session 由 cookie key 定位 guard；不同 issuer 的 JWT key 共用一个 guard 时启动失败，同一 issuer 的轮换 key 可以共用。AuthStore 本身也是 issuer：`auth.jwt.enabled = true` 且有 key（包括 `auth.jwt.secret`）既没写 `guard` 也没有 `auth.jwt.guard` 时，这些 key 落入默认 guard；默认 guard 同时有 AuthStore 时启动失败，否则外部发行方的 `sub` 与本地认证记录的同名 subject 会成为同一身份。确实要共用时显式写 `auth.jwt.guard` 或 `auth.jwt.keys[].guard` 为该 guard，一般应为 JWT 另设不带 AuthStore 的 guard。
3. `Identity` 的唯一性由 `(guard, subject)` 决定。subject 只在所属 guard 内有意义，不同 guard 的同名 subject 是不同的人。

凡是按身份区分的 key 都必须包含 guard，不能只用 subject：

| 用途 | key |
| --- | --- |
| 认证记录存储 | 每个 guard 各自的 AuthStore，SQL 下各用不同 namespace |
| cookie session 绑定 | `kxed.auth.<guard>` |
| Livecell 转发准入令牌桶 | `identity:<guard>:<subject>`，见 [LIVECELL.md](LIVECELL.md#82-跨节点透明代理与集群扇出) |
| 连接 uid（`push`、`disconnect_user`、频道与 presence 成员、notify 的 `Recipient::user`） | `Identity::uid()` 即 `Uid::of(guard, subject)`，文本 `<guard>:<subject>`；框架自动登记的 channels 与 `Sse::from_topic` 连接、撤销断连和 notify 推送都用它；没有身份的代码只有账户 id 时写 `Uid::of(&ctx.default_guard()?, id)` |
| 应用自建的限流、配额、缓存与审计关联 | 至少 `(guard, subject)`，有租户时再加 tenant |

只按 subject 分桶时，一个 guard 的用户可以耗尽另一个 guard 同名用户的配额，或读到对方的缓存结果。

`RequestContext::identity()` 与 `AppCtx::identity()` 返回 primary guard 的身份。`auth.guard_paths` 按最长路径前缀选择 primary guard，前缀只在路径段边界匹配，未匹配时使用 `auth.default_guard`。`AuthGuards::guard_for_path(path)` 接收原始请求路径，先做同样的 `canonical_path` 解码再给出同一结果，无法唯一解码时返回 `None`，供不经过 HTTP router 的路径（如 Livecell 站内导航，此时拒绝导航）使用。

`identity_of(guard)` 读取指定 guard 的身份，`identities()` 返回全部身份。必须已登录的 handler 用 `ctx.require_identity().await?` 取 primary guard 的身份，`require_identity_of(guard).await?` 取指定 guard 的身份，判定与下面的提取器相同；WebSocket 连接上同一方法每次调用按认证记录复查升级请求的身份，见下文角色与权限一节。handler 用 `Authenticated<G>` 提取器要求 guard `G::NAME` 已登录，缺少时返回 401 `unauthorized`（带 `WWW-Authenticate: Bearer realm="kxed"`），该 guard 被标为认证存储不可用时返回带 `Retry-After: 1` 的 503 `authentication_unavailable`；响应与 `AppCtx` 的检查是同一个 `AppErr`，code 表见 [SPEC 第 5 节](SPEC.md#51-http)。`auth.required_paths` 与 `default_policy = "required"` 检查 primary guard 的身份。

三类路径规则都按 `kxed_core::canonical_path` percent-decode 后的路径匹配，与 axum 路由参数看到的值一致，因此配置写解码后的形式。auth 与 authz 的全部路径规则（`auth.anonymous_paths`、`auth.required_paths`、`auth.guard_paths`、`authorization.public_paths`、`authorization.protected_paths` 与 policy `object`）都由 `kxed_core::is_path_rule` 校验，不成立时启动失败：以 `/` 开头，除 `/` 本身外不以 `/` 结尾，最多 `kxed_core::MAX_PATH_RULE_BYTES`（512）bytes，不含 `?`、`#`、控制字符与 `%XX` 转义，没有空段、`.` 或 `..` 段。

请求路径最多带一个尾斜杠，`/x/` 与 `/x` 由同一组规则裁决：prefix 规则 `/x` 覆盖 `/x/`，authz 中 `object_match = "exact"` 的 policy `/x` 同样覆盖 `/x/`，因此只写 exact deny 也不能靠尾斜杠绕过。规则文本不能含 `%XX`、`?` 或 `#`，所以解码后仍含这些字符的路径（例如原始 `/files/100%2541.txt` 解码为 `/files/100%41.txt`）不能单独写规则，只能由父前缀覆盖；含编码的 `/`、点段、中间空段、残缺转义或非 UTF-8 的路径无法唯一解释，认证层与授权层都返回 400 `invalid_request_path`。

### 租户

`Identity::tenant()` 是认证方写进身份的租户。handler 参数写 `CurrentTenant` 取 primary guard 身份的租户：没有身份 401 `unauthorized`，认证存储不可用 503，身份没有租户 403 `tenant_required`。`TenantSource` 是同一判定的 trait，实现它的来源与各自的场合见 [SeaORM 的租户从哪里来](../plugins/seaorm/README.md#租户从哪里来)，身份没有租户时同样 403 `tenant_required`。

路径里带租户的路由组加 `tenant_route("tenant")`：`group("/tenants/{tenant}", |tenant| { tenant.layer(tenant_route("tenant")) .. })`。路径参数解码后与身份的租户按字节比较，不一致时 403 `tenant_mismatch`，在 handler 与请求体解析之前拒绝；模板里没有这个参数时回 500 `tenant_invalid_route`，不放行。它与 `require_role` 一样是 route layer，未匹配的请求不经过它。

`TenantId` 没有 `From<&str>`，路径、查询串与请求体里的值不能直接当作租户。Task 没有请求身份：payload 带 `TaskIdentity` 字段时直接传 `&self.who`；Cron 与运维命令没有任何身份，用 `TenantId::trusted(value)` 显式构造：`value` 来自命令参数时直接 `?`（400 `invalid_identity`），来自数据库或 Cron 读出的数据时写 `.map_err(AppErr::invariant)?`（500，响应体固定为 `internal error`，`Settled`，`at_least_once` 的 Task 不会重试它）。按租户读写数据库的写法见 [SeaORM plugin](../plugins/seaorm/README.md#多租户作用域)。

## 角色与权限

应用为 guard 实现 `kxed::access::GuardAccess`，写 `async fn grants`，按身份返回 `Grants`，即该身份的角色与权限列表，对应 sa-token 的 `StpInterface`。`AuthPlugin::with_access(source)` 为默认 guard 注册来源，`AuthGuard::with_access(source)` 为其他 guard 注册；参数是实现了 `GuardAccess` 的值，同一个来源要注册到多个 guard 时传它的 `Arc`。AuthPlugin 把各 guard 的来源装箱成 `SharedGuardAccess`，发布为 `GuardAccessRegistry`，每个来源登记该 guard 的 `operation_timeout` 作为单次调用期限；自行发布注册表的认证实现在 `register` 时给出期限。没有注册来源的 guard 没有任何角色与权限，每个这样的 guard 第一次被检查时写一条 `guard has no GuardAccess source` 的 warn。`GuardAccessRegistry::grants` 失败时只返回 `AccessError`；`diagnose_grants` 失败时返回 `AccessDiagnosticError`，另带是否超过期限的 `timed_out` 与耗时 `elapsed`，供日志区分慢依赖与故障依赖。

<!-- 不编译：AdminService 是应用自己的角色与权限来源 -->
```rust,ignore
struct AdminAccess(AdminService);

impl GuardAccess for AdminAccess {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        let (roles, permissions) = self.0.load(identity.subject()).await.map_err(|_| AccessError::Unavailable)?;
        Ok(Grants::new(roles, permissions)?)
    }
}
```

只有角色或只有权限时写 `Grants::roles_only(roles)` 或 `Grants::permissions_only(permissions)`，校验与 `Grants::new` 相同。

handler 在任何上下文上检查 primary guard 的身份：`AppCtx`、WebSocket 的 `Ws`、`TaskCtx` 与 `ResidentCtx` 都经 prelude 引入的 `AppCtxAccess` 提供同一组 async 方法 `require_identity`、`require_identity_of`、`grants`、`grants_of`、`require_role` 与 `require_permission`，没有请求的上下文按没有身份处理。HTTP 请求上它们直接用准入时认证的身份。

`Ws` 的上下文由 host 以 `AppCtx::on_connection` 构造，缺省每次检查先复查升级请求的身份，`Ws::revalidate_every` 设了间隔后间隔内不复查：本地到期时刻已过返回 401，带认证记录的身份经 `AuthPlugin` 发布的 `IdentityRevalidation` 以 `Initiator::Client` 调用 `record_activity`，记录已撤销、已登出或与身份不符返回 401，认证存储不可用返回 503 `authentication_unavailable`；经 `ws.app()` 交给辅助函数的 `&AppCtx` 是同一个连接上下文，判定相同。

`require_role(role)` 与 `require_permission(permission)` 的结局如下，路由上的 `kxed::access::require_role` 与 `require_permission` layer 以同一判定回响应：

- 缺少时返回 403 `forbidden`。
- 没有身份时返回 401 `unauthorized`。
- 身份因认证存储故障缺席时返回 503 `authentication_unavailable`。
- 来源返回错误或超过登记期限未返回时返回 503 `authorization_unavailable`。
- 来源返回的角色或权限不符合下文约束（`Grants::new` 的 `GrantsError` 经 `?` 成为 `AccessError::InvalidGrants`）时返回 500 `authorization_invalid_grants`，重试不会成功。

来源的这两种失败都按 guard 每 10 秒至多写一条 `authorization unavailable` 的 warn，字段为 `guard`、`error`、`timed_out`（超过登记期限为 true，来源自己返回错误为 false）、本次调用耗时 `elapsed_ms`（整数毫秒）与窗口内省略的次数 `suppressed`，不带身份原值。

`grants_of(guard)` 取指定 guard 的 `Grants`，再调用它的 `require_role`、`require_permission`、`has_role`、`has_permission`。

角色精确匹配。权限 `*` 覆盖全部权限；以 `.*` 结尾的权限覆盖该前缀下的所有权限，`report.*` 覆盖 `report.view` 与 `report.view.all`，不覆盖 `report`。其他位置不能写 `*`。每个名字 1..=128 bytes，不含空白与控制字符，角色与权限各最多 1024 个。

每次检查都调用 `GuardAccess`，授权 middleware 与 handler 在同一请求内会分别调用；授权 middleware 只在该 guard 有 role 或 permission policy 时调用。来源查询数据库时由实现自己缓存，并在角色或权限变更时失效。`AuthorizationPlugin` 的 role 与 permission policy 也使用这些 grants，见 [authz README](../plugins/authz/README.md#多用户体系)。

### 对象级授权

角色与权限只看身份，对象级授权再看具体对象，例如这篇文章是不是当前用户写的。应用为资源类型实现 `kxed::access::Policy<R>`，写 `async fn check(&self, who, grants, action, resource) -> Decision`，在 `App::policy::<R>(policy)` 登记；`grants` 是同一身份经 `GuardAccess` 取得、并按 token abilities 收窄后的角色与权限，受限 token 因此在 Policy 里同样受限。

<!-- 不编译：Post 与 PostPolicy 是业务代码 -->
```rust,ignore
impl Policy<Post> for PostPolicy {
    async fn check(&self, who: &Identity, grants: &Grants, action: &str, post: &Post) -> Decision {
        match action {
            "view" if post.hidden => Decision::NotFound,
            "view" => Decision::Allow,
            "update" => (grants.has_permission("posts.update") && post.author_id == who.subject()).into(),
            _ => Decision::Deny,
        }
    }
}

App::new()
    .policy::<Post>(PostPolicy)
    .gate_before(|_, grants| grants.has_role("super-admin").then_some(Decision::Allow));
```

`ctx.authorize(action, &resource).await?` 的结局：`Allow` 放行；`Deny` 403 `forbidden`；`NotFound` 404 `not_found`，用于不让调用方知道对象存在；`Unavailable` 503 `authorization_unavailable`，用于判定要读的依赖故障；没有身份 401，认证存储不可用 503 `authentication_unavailable`，取 grants 失败同角色与权限一节。布尔值经 `into()` 转成 `Allow` 或 `Deny`。`ctx.can` 把 `Allow` 映射为 `Ok(true)`，`Deny`、`NotFound` 与没有身份映射为 `Ok(false)`，`Unavailable` 与未登记仍返回错误；`ctx.inspect` 返回 `Decision` 本身。隐藏对象的 404 与记录不存在逐字节相同只在 handler 的找不到分支也返回 `AppErr::not_found()`（或 `?` 上来的 `DbErr::RecordNotFound`）时成立；找不到时写别的文案或 code，调用方就能凭响应区分对象是否存在。

`App::gate_before(rule)` 的规则在任何 Policy 之前按登记顺序执行，第一个返回 `Some(decision)` 的结论直接生效，全部返回 `None` 才交给 Policy。没有登记 Policy 的资源类型调用这三个方法一律返回 500 `policy_not_registered`，before 规则也不能放行它，漏写在开发期就会暴露；同一资源类型登记两次时 `start` 失败。

判定在 `AppCtxAccess` 上，`AppCtx`、`Ws`、`TaskCtx` 与 `ResidentCtx` 写法相同：WebSocket 连接上每次判定都按认证记录复查身份，撤销之后返回 401。Task 与 Resident 不带发起方的请求，`authorize` 返回 401、`can` 返回 false；要在后台判定时，发起方把 `identity.for_task()` 得到的 `TaskIdentity` 作为字段放进 Task payload，Task 里写 `ctx.authorize_as(&self.who, action, &resource)`、`can_as`、`inspect_as`（`TaskIdentity` 按 `&Identity` 解引用，对应 Laravel 的 `Gate::forUser`），角色与权限向该身份所属 guard 的 `GuardAccess` 读取，不复查登出与撤销。

`Identity` 只实现 `Serialize`，读回只经 `TaskIdentity`：两者都序列化 guard、subject、tenant、scheme 与 metadata，认证会话是凭据，凭据标识（JWT 的 `jti`）只用于确认密码的绑定，到期时刻只用于长连接复查，三者都不写进 payload；`TaskIdentity` 反序列化按构造时的长度与数量上限校验，超限或带未知字段时失败。请求体里的身份是客户端自报的，`Json<..>` 里写 `Identity` 编译不过；`TaskIdentity` 只在框架解 Task 与 Resident 的 payload（Task 输入、Resident 消息与调用）时能反序列化，请求体、Event payload 与应用自己的解码里遇到它都解码失败，兼作请求体的 Task 结构体因此在第一个请求上就被拒绝，不会把自报身份交给 `authorize_as`。完整片段见 [对象级授权教程](guide/13-auth.md#对象级授权)。Livecell 页面与 Fly 用 `LivecellAppCtx::authorize(viewer, action, &resource)`、`can` 与 `record_access(viewer, &record)`，viewer 换回身份后走同一个 Policy。Policy 只判定已经取出的对象，列表与总数的租户和行级条件仍写在查询里。

### 授权入口对照

同一请求要判多项时先 `let grants = ctx.grants().await?;` 再逐项判定，来源只调用一次。

| 入口 | 判定对象 | 何时用 | 由谁提供 |
|---|---|---|---|
| `ctx.require_identity().await`、`require_identity_of(guard).await` | 是否已登录 | handler 只要求登录 | 认证 plugin 写入的身份 |
| `ctx.require_role(role)`、`ctx.require_permission(permission)` | primary guard 身份的角色或权限 | handler 只判一项，缺少时 403 | guard 注册的 `GuardAccess` |
| `ctx.grants()`、`ctx.grants_of(guard)` | 同上，一次取回 `Grants` | 同一请求判多项或按结果分支 | 同上 |
| `ctx.authorize(action, &resource)` | 当前身份能否对这个对象做这个动作 | 行级与对象级授权，Deny 403、NotFound 404 | `App::policy` 登记的 `Policy` 与 `App::gate_before` |
| `ctx.can(action, &resource)`、`ctx.inspect(action, &resource)` | 同上 | 按结果分支或决定是否显示操作，拒绝为 `Ok(false)` 或返回 `Decision` | 同上 |
| `ctx.authorize_as(&identity, action, &resource)`、`can_as`、`inspect_as` | 指定身份能否对这个对象做这个动作 | Task、Resident 代发起方判定 | 同上 |
| `LivecellAppCtx::authorize(viewer, ..)`、`can`、`record_access` | viewer 能否对这条记录做这个动作 | Livecell 页面与 Fly `ResourceContract::access` | 同上 |
| `kxed::access::require_role(role)`、`require_permission(permission)` layer | 同 `ctx.require_role`，结局相同 | 顶层、路由组或单条路由上 `.layer(..)`，解析请求体之前拒绝，未匹配的路径不经过它 | 同上 |
| `AuthorizationService::authorize_path(identity, path, method)` | URL path 加大写 HTTP method 的路由策略 | handler 按路径加 method 单独裁决，拒绝时 `?` 得到 403 | `AuthorizationPlugin` |
| `AuthorizationService::allows_path(identity, path, method)` | 同上 | 按结果分支，拒绝为 `Ok(false)` | 同上 |
| `AuthorizationPlugin` 中间件 | 同上，作用于每个非 public 请求 | 按路径统一保护，不写代码 | 同上 |
| `PanelAccess` | Fly Panel 路径 | Fly 后台的进入与导航 | 应用实现，`FlyAccounts` 提供默认实现 |
| `NavigationAccess`、`NavigationAuthorizer` | SDUI 导航条目与 Livecell 站内导航 | 两者接到同一个判定，避免看得见点不开 | 应用或宿主 |
| `ResourceContract::access` | Fly Resource 的每次 mount、event 与列表取数 | 行级与操作级权限 | 应用实现 |

## 签发与使用

`AuthPrincipal` 包含 subject、可选 tenant 和安全戳。签发前由业务验证密码、TOTP、账户状态与租户资格。签发、每次认证与长连接复查都调用 validator，validator 结束后再读一次认证记录，校验期间被撤销的记录不会因活动续期复活。`AuthSessionValidator::is_valid` 每次查询当前账户状态，不能使用长期缓存绕过撤销。

`issue_token(principal, options)` 返回 `IssuedToken`，含认证记录摘要和原文 `SecretString`。token 使用随机 128-bit 记录 ID 与 256-bit secret，数据库只保存完整 token 的 SHA-256 摘要。原文不能从存储恢复，不进入 Debug、日志或 URL。

`login(session, principal, options)` 验证 principal，撤销本 guard 在该 cookie 上的旧认证记录并轮换 cookie ID。登录后的 cookie session 只保留各 guard 的认证 key，匿名阶段写入的应用数据（CSRF token、购物车、跳转地址等）一律丢弃，与其他 guard 是否已登录无关；需要跨越登录的数据由调用方在 `login` 前读出、成功后写回。同一 cookie 上已登录的其他 guard 随新 ID 迁移，迁移失败的 guard 被登出。

轮换顺序是先用新 ID 创建 cookie record，创建成功后把其他 guard 改绑到新 ID（各 guard 并发执行，耗时取最慢的一个），最后删除旧 ID。改绑与删除旧 ID 登记为 plugin 的受管 work：请求在这期间被取消时剩余部分在受管 task 里照常做完，不会留下一部分 guard 改绑到新 ID、其余仍绑定旧 ID 且旧 ID 未删除的状态；停机时 plugin drain 等待它做完，到收尾期限仍未做完才中止。cookie 数据先持久化，认证记录确认写入后才开放身份。

| 条件 | 行为 | 指标 |
|---|---|---|
| 新 ID 创建失败 | 返回 503 且不下发 cookie，旧 ID 与其上的数据原样保留，同一 cookie 上其他 guard 保持登录 | 无 |
| 受管 task 名额已满或 plugin 已开始停机，改绑无法登记 | 不改绑、不删除旧 ID，返回可重发的 503；同一 cookie 上的其他 guard 没有迁移到新 ID，需要重新登录 | 无 |
| 全部 guard 改绑成功，删除旧 ID 失败 | 不再重试，改绑后的认证记录只认新 ID，旧 record 按自身到期时间清除 | session 存储的 backend 错误 |
| 部分 guard 改绑失败 | 这些 guard 的记录仍绑定旧 ID，旧 cookie 对它们仍然有效；auth plugin 在受管 task 里退避重试：每次先删除旧 ID，失败再并发撤销这些仍绑定旧 ID 的记录，旧 ID 删除成功或这些记录全部撤销（或已不存在、已改绑到其他 cookie ID）即停止 | 无 |
| 重试节奏 | 从 100ms 开始逐次翻倍，单次间隔至多 10s，最多 8 次且总时限 60s，到时限时进行中的删除或撤销一并放弃；同一 plugin 同时在飞的重试至多 64 个，与 `PasswordVerifier::verify` 共用 1024 个受管 task 名额，存储故障期间密码验证仍有余量 | 无 |
| 重试用尽、名额已满或登记失败、drain 中止 | 这些 guard 的旧 cookie 在认证记录到期或被撤销前仍可认证；重试结束即归还名额 | `kxed_auth_unavailable_total{reason="cookie_store"}`，加一条按类别限频的 warn |
| 认证记录写入失败 | 移除本 guard 的 key，同一 cookie 上没有其他 guard 登录时清空整个 cookie session；存储故障不能降级成匿名签发或 JWT | 无 |
| 轮换后返回 5xx（包括响应阶段 session 层保存失败的 503、核心 `server.http.handler_timeout` 在新 ID 创建之后到期的 504） | 仍下发新 cookie ID（504 经 `kxed_core::DeadlineSetCookie` 登记），其他 guard 保持登录，见 `kxed-plugin-session` README | 无 |
| 客户端在响应到达前断开 | 新 ID 无法送达，同一 cookie 上的其他 guard 需要重新登录 | 无 |

绑定认证 key 时同时调用 Session 的 `mark_authenticated`，登录后的 cookie record 属于已登录类别：SessionStore 的匿名容量淘汰与 `session.anonymous.ttl` 不作用于它，未认证请求批量新建 session 不能把已登录用户挤出；改绑失败使 cookie 上不再有任何 guard 登录时移除该标记，record 回到匿名类别。不签发记录也要轮换 cookie ID 时（例如进入两步验证前）调用 `cycle_session(session)`，各 guard 已有的登录按同一顺序迁移，`change_session_tenant` 的轮换也一样；直接调用 `Session::cycle_id` 会先删除旧 ID 且不改绑，其他 guard 的登录随之失效。

`LoginOptions` 提供 device、abilities、有效期、闲置超时与登录策略。device 最多 128 bytes，abilities 最多 64 条，每条最多 128 bytes，拒绝重复或空值。默认 abilities 是 `["*"]`，token 带账户的全部角色与权限，收窄时显式列出权限，显式写空表的 token 什么都不放行。`allows(identity, ability)` 只有显式能力或 `*` 才返回 true。

有状态 token 的 abilities 是账户权限的上限，所有授权检查都受它约束。`AuthGuards::token_scope(identity)` 先完整校验认证记录与账户（validator 判为失效时返回 `Revoked`），再给出身份的范围，调用方不必先复查身份。`GuardAccessRegistry` 里的包装只读一次记录取范围、不调用 validator，经 `AppCtx` 与 `AuthorizationPlugin` 调用时身份已在同一次操作里校验过；直接调用 `GuardAccessRegistry::grants` 的代码先复查身份：

| `TokenScope` | 适用身份 | `GuardAccessRegistry` 返回的 grants（`AppCtx::require_role`、`require_permission` 读它） | `AuthorizationPlugin` 裁决 |
|---|---|---|---|
| `Account` | session、JWT、abilities 含 `*` 的 token | 账户的完整 grants | 与账户相同 |
| `Abilities(..)` | abilities 不含 `*` 的 token | `GuardAccess` 权限与 abilities 的交集（两侧各取被对方覆盖的更窄模式），不含任何角色 | 只有被 abilities 覆盖的 permission allow 生效，identity 与 role 的 allow 不生效，deny 照常；abilities 为空的 token 只能访问 public path |
| `Revoked` | 认证记录不存在，或与身份的 guard、subject、tenant 不符 | 空 grants | 拒绝 |

Fly 的成员角色同样受这个上限约束：`Viewer` 不带 abilities，`FlyAccounts::actor_of` 与 `member_role_of` 按 viewer 的认证记录另读一次范围。`Abilities(..)` 范围的 token 不带角色，`actor_of` 是 403 `fly_account_denied`，`admin_for` 因此拿不到管理面，`member_role_of` 返回 `None`；session、JWT 与 abilities 含 `*` 的 token 照常取得调用者，记录已失效时是 401。

读取认证记录失败时返回 503，不按 `Account` 放行。上限只收窄、不放宽，abilities 不能替代业务行级、租户和操作权限。`AuthGuards::requires_identity(path)` 按 `auth.required_paths`、`auth.anonymous_paths`、经 `AnonymousPaths` 登记的前缀与精确路径以及 `auth.default_policy` 判定一个原始路径是否要求身份，不经过 HTTP router 的入口（Livecell 站内导航、重挂与页面命令）据此与首屏使用同一策略。`AuthConfig::requires_identity(path, registered)` 是同一判定，`registered` 是 `AnonymousRule::Prefix` 与 `AnonymousRule::Exact` 组成的切片，供其他 plugin 在预检里使用，不必等 `AuthPlugin` 启动。

`AnonymousPaths` 是 `AuthPlugin` 在 build 期放进 `AppState` 的登记表：依赖 `AuthCapability` 的 plugin 在自己的 `Plugin::build` 里登记，路径要符合路径规则写法。`register(prefix)` 登记前缀，覆盖自身与段边界下的子路径，与 `auth.anonymous_paths` 同权，只用于整棵子树都公开的挂载点；`register_exact(path)` 只覆盖这一个路径，不含子路径与尾斜杠形式，挂在它之下的应用路由仍按路径规则与 `auth.default_policy` 判定。精确路径是它能有的最长命中，先于全部前缀规则生效。`AuthPlugin::start` 把登记的规则与 `auth.anonymous_paths` 合并后封存，之后再登记返回错误；登记的前缀或精确路径与 `auth.required_paths` 的某一条同名时启动失败，合计仍受 64 条上限约束。`FlyAccountPlugin` 用 `register_exact` 登记它的十一个账户路由。

未登录跳转按 guard 登记登录页，应用写 `AuthPlugin::with_login_page(login)`（`auth.default_guard`）或 `AuthGuard::with_login_page(login)`，自己挂载登录页的 plugin 在 `declare` 里发布 `LoginPageRegistration::new(guard, login)`（`guard` 为 `None` 时是 `auth.default_guard`），三者同一语义：某个路径的 primary guard 登记了登录页、路径要求身份、请求是未登录的页面导航（`Accept` 含 `text/html` 的 GET 或 HEAD，不带 bearer token）时，认证层 302 到 `login?return_to=<原路径与查询串>`（`login` 按解码形式登记，写进地址时按 path 编码，应用用 `with_login_page` 登记、按编码形式挂载路由的 `/登录` 这类非 ASCII 路径同样可用；Fly 的账户 base 与 home 只收 ASCII，`FlyAccounts::new` 对非 ASCII 路径返回错误，因为它的账户路由与跳转按原样写路径）；接口请求、表单提交与带 bearer 的请求（含另一个 guard 的有效 token）仍是 401 `unauthorized`，认证存储不可用仍是 503，primary guard 没有登录页的路径也是 401，不会被送到别的 guard 的登录页。

登录页自动按精确路径登记为匿名。AuthPlugin 在 `check_config` 里经 `ProcessLocalProbe::published` 读出 plugin 发布的登记，与应用登记的登录页一起按 guard 解析，启动封存用同一个判定，下面四种情况在 `config check` 与启动报同一个配置错误：登录页不是路径规则；与 `auth.required_paths` 的某一条同名；登记给未声明的 guard；同一 guard 有两个不同的登录页（含经 `None` 与显式名各登记一页）。plugin 不必为登录页写自己的预检。`FlyAccountPlugin` 发布账户所属 guard 的 `{base}/login`；`FlyAccountPlugin::database` 自己声明账户 guard，不会落到未声明的那一条。

登录后回原页对应 Laravel 的 `redirect()->intended()`，由认证层记录：请求路径恰好是某个 guard 的登录页、方法是 GET、不带 bearer token、这个 guard 尚未登录且请求带 session 时，认证层把查询参数 `return_to` 校验后按 guard 写进 session，不带或不合格时删掉这个 guard 上一次留下的值；只在存下的值要变时写 session，没有 cookie 又没有要记的地址时不新建记录，同一个地址再打开不重写，写 session 失败时回 503 `authentication_unavailable`；登录 POST 在 `login` 之后用同一个 guard 的 `take_intended(&session)` 取出并删除，取出时按同一规则再校验一次。校验是 `return_path(raw, account_routes)`：先过 `local_return_path`，再排除登录页本身与 `with_account_routes` 登记的账户路由和段边界下的子路径。原地址按 guard 存，另一个 guard 的登录取不到也删不掉它；`login` 清空 session 里的匿名数据，本 guard 的原地址是唯一随登录保留的一项，退出清空 session 时它随之删除。Fly 登录页走同一条路，账户路由是 `{base}`，挑战前的退出会清空 session，它在退出前取出并随待完成挑战保存。

Livecell 首屏结果页在未登录访客被拒时按本页 primary guard 的登录页给出「Sign in to continue」，地址由 `login_url(login, target)` 拼出，与认证层的 302 同一形状；这个 guard 没有登录页时不给登录出口。

登录 handler 跳回 `return_to` 之前用 `kxed_core::local_return_path`（facade `kxed::http::local_return_path`）校验：只接受以单个 `/` 开头、不含 `\`、`#`、空格与 ASCII 控制字符、不超过 `MAX_RETURN_PATH_BYTES`（2048）字节的本站路径，可带查询串，其余返回 `None`，调用方回落到缺省页。浏览器解析 `Location` 时先删掉 TAB、LF、CR 并把 `\` 当作 `/`，`/%09/evil.example` 与 `/%5Cevil.example` 解码后都会变成站外的 `//evil.example`，只拦 `//` 前缀的写法挡不住。Fly 登录页与确认页的 `return_to` 经 `return_path` 在这之上再排除账户路由本身。

| 登录策略 | 同一 subject 下的行为 |
| --- | --- |
| `Concurrent` | 保留已有记录，超过容量时拒绝 |
| `ReplaceDevice` | 原子撤销同 device 的 token 和 session，再创建新记录 |
| `ReplaceAll` | 原子撤销该账户所有 token 和 session，再创建新记录 |

`LoginOptions::ip` 与 `user_agent` 记下登录来源，缺省不记，由登录入口传值：`ip` 写 `ctx.client_ip()`，与 `ClientIp` 提取器同一结论（按 `security.trusted_proxy` 还原，不自己解析转发头），`user_agent` 写请求的 `User-Agent`，去掉控制字符后至多保留 256 字节，截断落在字符边界。两个值写进认证记录，`sessions(subject)`、`session(id)` 与 `auth session list` 返回，换租户和模拟登录沿用原值。它们是个人信息：`sessions` 是可信服务端的管理 API，把会话列表交给终端用户看时只返回该账户本人的记录，其他账户的会话只给运维。旧记录没有这两个字段，读回为 `None`，存储格式与升级见 [UPGRADING](UPGRADING.md#auth-session-source)。

device 是应用提供的管理标签，不是可信设备指纹。设备标签逐字节匹配，大小写与尾部空格都参与区分。一个账户跨租户的记录共享 subject 容量与全端撤销范围。多个账户域需要不同 namespace，或使用域内唯一 subject。

签发返回错误不代表认证记录未写入。`issue_token`、`login` 与 `change_session_tenant` 的存储调用超过 `operation_timeout` 或返回错误时，写入可能已经提交：返回错误之前按记录 id 撤销这条记录，cookie 登录先轮换 session id 并保存，记录写入成功后才把本 guard 的 key 写进 session，所以写入结果不确定时 cookie 上没有指向这条记录的 key，撤销与清理都失败也不能凭这个 cookie 认证；失败时同时移除本 guard 的 key，最后一个 guard 移除时 session 回到匿名池。调用在 cookie 已绑定之后、结果返回之前被丢弃（客户端断开、外层超时）时，同样的撤销与清理在后台 task 中执行；该 task 不受停机 drain 等待，停机期间被取消的签发不保证完成撤销。返回错误之前的撤销与清理也在独立 task 中执行，调用在等待它时被丢弃，撤销照常完成。撤销本身失败或没有执行时记录不能用于认证，在到期前仍计入 `max_sessions_per_subject`；`ReplaceDevice` 与 `ReplaceAll` 返回 503 时，同一 subject 的旧记录可能已被撤销。cookie 上的 key 指向已不存在的记录（撤销、过期或进程在写入中途退出）时，下一次 cookie 认证移除这个 key，没有其他 guard 登录时清除已登录标记；cookie session 与应用写入的其他数据保留。

## 撤销与活动

| API | 行为 |
| --- | --- |
| `sessions(subject)` | 列出尚未过期的记录摘要，含登录来源 `ip` 与 `user_agent`，不含 token 摘要、cookie ID 或安全戳 |
| `session(id)` | 重新验证认证记录、账户和 cookie，返回可用记录摘要 |
| `revoke_current(identity)` | 撤销当前认证记录 |
| `revoke(subject, RevokeScope::Session(id))` | 撤销该账户指定记录，不能删除其他 subject 的记录 |
| `RevokeScope::Device(device)` | 撤销账户指定设备的记录 |
| `RevokeScope::Except(id)` | 保留指定记录，撤销其他记录 |
| `RevokeScope::All` | 全端下线，包括所有 token 和 session |
| `logout(session)` | 撤销当前 cookie 上本 guard 的认证记录。其他 guard 仍登录时只移除本 guard 的 key；否则 flush session |
| `change_session_tenant(session, tenant)` | 用新租户重新验证 principal，轮换 cookie，由 `AuthStore::replace` 把旧记录原子换成新记录，保留原绝对到期时间；旧记录已被并发撤销时不签发新记录，移除本 guard 的认证 key，没有其他 guard 登录时 flush session，并返回 `Unauthorized` |
| `is_identity_valid(identity)` | 为长连接重新验证身份，不延长闲置期限 |
| `record_activity(identity)` | 重新验证并记录客户端活动 |

这些管理 API 供可信服务端代码使用，不自动暴露 HTTP 路由。管理其他 subject 或设备前由业务检查权限。请求身份不能从表单中的 subject、tenant 或 session ID 构造。

认证记录与 cookie 数据分开保存。并发请求即使在登出之后把旧 cookie 数据写回，也不能重建已经撤销的认证记录。活动续期只更新现存且未过期的记录，不执行 upsert。退出结果成功返回之前必须完成存储撤销；存储故障返回错误。

`SqlAuthStore` 的续期写入发生在读取已确认记录有效之后。续期预算取 500 ms 与本次存储调用 `operation_timeout` 剩余期限减 100 ms 中的较小者，剩余期限不足 100 ms 时跳过本次续期。这次 UPDATE 失败、超出预算或被跳过时，认证照常成功，只是本次活动时间没有写入：闲置期限仍按上一次成功续期计算，数据库写入持续失败时 session 会在闲置期限到达后失效。每次这样的失败让 `kxed_auth_renew_failure_total` 加 1（`AuthMetrics::renew_failure_total()` 读取），并按进程每 10 秒至多写一条 `authentication activity renewal failed` 的 warn，字段 `suppressed` 是其间省略的次数。续期在外层期限前至少 100 ms 放弃，写入变慢时，无论读取本身用掉多少期限，读取在期限内确认有效的请求都不会因为续期拖满操作期限而得到 503。续期 UPDATE 在独立 task 中执行到结束，每个 store 同时至多 4 条；名额用尽时跳过本次续期并按同样方式计数。超出预算的请求不再等待，但写入仍占着自己的连接，因此慢写时续期至多占住 4 个连接，其余连接留给认证读取。读取本身失败或超时仍返回 `Unavailable`。

HTTP 每次认证刷新活动时间；活动时间精确到秒，同一秒内的重复认证只读不写存储。Livecell WebSocket 在接入、命令、推送和保活时复查；接入、客户端命令与保活逐次查认证存储，服务端推送（含 lag 回执）对同一连接至多每秒查一次存储，间隔内只检查凭据本地过期时刻，撤销最迟在下一个间隔或保活时生效。只有客户端命令记录活动，服务端推送和内部保活不延长闲置期限。

普通 WebSocket 上的 async `require_identity`、`grants` 与 `require_*` 每次调用都经 `record_activity` 复查并记录活动，只用 WebSocket 的客户端因此不会被闲置期限登出；服务端主动发起的检查同样延长闲置期限，不想延长时直接调用 `is_identity_valid`；只靠 `recv` 收发、不做这些检查的连接与业务协议在操作前自己调用 `is_identity_valid` 或 `record_activity`。这两个方法对带认证记录的身份复查记录，对没有认证记录的身份只在带到期时间且尚未到期时返回 `true`；Livecell 同样在每次复查时拒绝已到期的 JWT 身份；复查失败时先写一条 `unauthorized` 回执再关闭连接，浏览器据此走 `livecell:unauthorized` 而不是断线重连（见 [Livecell](LIVECELL.md)）。

任一 guard 上 `revoke(subject, RevokeScope::All)` 成功后，经 `SharedConnectionControl` 断开全集群 uid 等于 `Uid::of(该 guard, subject)` 的连接，close code 4001，只靠 `recv` 收发、不做检查的连接因此也随之关闭，另一个 guard 的同名 subject 不受影响；应用自己 `bind` 的连接要写 `bind(identity.uid())`，撤销才找得到它。断开失败只写 warn，不回滚撤销。按会话、设备或 `Except` 撤销分不出是哪条连接，仍靠上述复查生效：`kxed::net::channels()` 的连接由框架每秒以 `Initiator::Server` 调用一次 `is_identity_valid`，失效时先退出全部 topic，再发 `{"type":"unauthorized"}` 后关闭，认证存储连续 3 次复查不可用才关闭且不发这一帧；运维命令进程里的 `revoke` 只撤销记录，不断开连接。

cookie 本身的 SessionStore expiry 仍是独立上限。HTTP cookie 认证用本请求已加载的 cookie session 与认证记录的 cookie ID 核对绑定，不额外回读 SessionStore；`is_identity_valid` 与 `record_activity` 没有请求中的 cookie session，对 cookie 登录的身份回读 SessionStore，确认该 cookie 仍绑定这条认证记录。认证记录的 cookie ID 字段（`cookie_id`）存的是 session id 的 SHA-256 摘要 `SessionKey`，与 SessionStore 的存储键相同：HTTP 认证把请求 cookie 的 id 算成摘要后比较，长连接复查按摘要回读，读到认证存储也拼不出可用的 cookie。

普通 WebSocket 上每次检查的成本按身份类型计。token 身份的 `require_identity` 经 `record_activity` 做两次认证存储读取（validator 前后各一次，同一秒内的重复检查只读不写）并调用一次 validator，与一次 HTTP token 认证相同；cookie 登录的身份再加一次 SessionStore 回读；没有认证记录的 JWT 身份不访问存储。`grants` 与 `require_*` 在此之上调用一次 `GuardAccess`，token 身份为取 abilities 再读一次记录，不再调用 validator 与重读；cookie 与 JWT 身份不再读。合计一次 token 身份的 `require_role` 是三次认证存储读取、一次 validator 与一次 `GuardAccess`。

认证存储是 SQL 库时，检查频率就是认证存储的读取频率；validator 查账户表时，账户查询也按同一频率发生。消息很密的连接（聊天、实时协作）在进入循环前调用 `socket.revalidate_every(Duration::from_secs(1))`，循环里照常对每条消息写 `require_identity` 或 `require_*`：间隔内的检查只查本地到期，不调用 `record_activity`、validator 与 `GuardAccess`，角色与权限复用间隔内上次读到的结果；间隔内的登出、撤销与授权变更在下一个间隔的第一次检查时生效，闲置期限的活动记录也按这个间隔的粒度更新。缺省不设间隔，每次检查都复查。间隔没有上限，取值要远小于[配置](#配置)里的 `session_idle_timeout`（缺省 30 分钟），否则活跃的连接会在两次复查之间被闲置期限登出，撤销窗口也随之拉长。`ws.app()` 取出的 `&AppCtx` 与连接共用同一个间隔。1 秒与 Livecell 服务端推送每秒至多查一次的取舍相同。

带身份的 SSE（`Sse::new` 与 `Sse::from_topic`）按同一取舍复查 primary guard 的身份：每发出一个事件前检查，没有事件时每秒也检查一次，同一条流至多每秒经 `IdentityRevalidation` 以 `Initiator::Server` 调用一次 `is_identity_valid`，间隔内只检查凭据本地过期时刻。推送由服务端发起，与 Livecell 服务端推送一样不延长闲置期限，后台标签页照样在闲置期限到达后结束。身份失效时发一帧 `event: kxed.unauthorized`、`data: unauthorized` 后结束流；认证存储不可用时先放行，连续 3 次复查不可用才结束流，`EventSource` 重连时由 HTTP 准入重新认证，秒级抖动因此不会同时断开全部长连接。`kxed::net::channels()` 连接按同一规则处理，见 [channels README](../crates/kxed/src/protocol/ws/channels/README.md#身份复查)。同一认证会话的多条 SSE 与 channels 连接在同一时刻复查并合并成一次存储读取，不同会话按散列错开，读取量与滞后上限见 [LIMITS](LIMITS.md)。匿名流不复查。流式 gRPC 只在建立时认证，撤销不终止已建立的流；长流在 service 里用 `AppCtx::from_extensions(request.extensions())?.on_connection()` 取上下文，按间隔调用 `require_identity().await`，返回 401 时以 `UNAUTHENTICATED` 结束。

撤销保证下一次认证检查拒绝，不能撤回已经进入业务 service 的操作。密码或 TOTP 变更应在业务事务中同时更新安全戳，再撤销该 subject 的认证记录；即使撤销清理暂时失败，旧安全戳也必须使验证失败。应用需要同步各实例时钟，有效期比较使用 UTC Unix seconds。

## 模拟登录

运维以另一个账户的身份进入（对应 Laravel 社区的 impersonate）：`AuthSessions::impersonate(&ctx, &session, target)` 在当前 cookie 上签发目标账户的记录并轮换 cookie ID，操作者自己的记录不撤销而是搁置：它不再绑定任何 cookie，模拟记录里记着它的 id 与操作者的 principal（`AuthPrincipal::impersonator()` 读出，`AuthSessionInfo::impersonator` 是操作者的账户 id）。`stop_impersonating(&session)` 撤销模拟记录，把搁置的记录原样绑回这个 cookie。两者都发 `AuthEvent::LoggedIn`，退出另发目标的 `LoggedOut`。

| 条件 | 结局 |
| --- | --- |
| 应用登记的 `Policy<AuthPrincipal>` 对动作 `"impersonate"` 给出 `Allow` | 换成目标账户；新记录不带「记住我」，期限取 `session_lifetime` 与操作者记录剩余期限的较小者 |
| `Deny`、当前身份已是模拟会话、目标就是自己 | 403 `auth_impersonation_denied`，cookie 不变 |
| `NotFound`、`Unavailable`、没有登记 `Policy<AuthPrincipal>` | 404 `not_found`、503 `authorization_unavailable`、500 `policy_not_registered` |
| `ctx` 的身份不是这个 cookie 上本 guard 的登录 | 400 `auth_invalid_request` |
| 目标改密、停用、换安全戳或被 `revoke` | 模拟记录在下一次认证时失效 |
| 操作者改密、停用、换安全戳，或被 `revoke`（含 `RevokeScope::All` 与按搁置记录的 id、设备撤销） | 每次认证模拟记录时同时读搁置的记录并交给 validator，它失效或不存在时模拟会话随之失效 |
| `stop_impersonating` | 不签发新记录：到期时刻、「记住我」、abilities 与租户都是进入模拟前的值；搁置的记录已不成立时本 guard 退出并返回 `Unauthorized` |

Policy 收到的 target 就是传给 `impersonate` 的 `target`，带不带安全戳由调用方决定；调用方在自己先判定一次时，应把同一个 `AuthPrincipal` 交给两次判定，Fly 的模拟登录两次都带目标当前的安全戳。

搁置的记录在模拟期间随模拟会话的活动续期，不会因闲置期限先于模拟会话失效；它仍计入操作者的 `max_sessions_per_subject`。`login` 与 `issue_token` 拒绝带模拟者的 principal（`AuthError::Invalid`），模拟者只能经 `impersonate` 写入，伪造不出审计操作者。

模拟期间 `Identity::impersonator()` 返回操作者，授权按目标账户判定；`Actor::from_identity` 取操作者，所以审计列、认证事件的 `actor` 与 `current_actor()` 记的都是真实操作者。`for_task()` 不带模拟者，Task 的提交者已记成操作者。Fly 用户管理页的「以此用户身份」见 [Fly 的模拟登录](FLY.md#模拟登录)。

## 认证事件

`AuthPlugin::with_observer(observer)` 登记实现 `AuthObserver` 的观察者，写 `async fn observe(&self, event: &AuthEvent) -> Result<(), AppErr>`，全部 guard 的事件都交给它，可登记多个，按登记顺序逐个调用：

| `AuthEvent` | 发出时机 | `actor` |
| --- | --- | --- |
| `LoggedIn` | `login` 写入认证记录并绑定 cookie 之后，带 `remember` | 当前操作者；没有登录用户时是登录的账户 |
| `TokenIssued` | `issue_token` 写入认证记录之后，带 `device` | 同上 |
| `LoginFailed` | `login`、`issue_token` 被账户 validator 拒绝；`with_accounts()` 账户表的 `login` 返回 401；`PendingLogin::verify` 返回 401；`record_login_rejection` 收到 401 | 当前操作者 |
| `LoginRateLimited` | 账户表的 `login` 或 `PendingLogin::verify` 返回 429；`record_login_rejection` 收到 429 | 当前操作者 |
| `LoggedOut` | `logout` 或 `revoke_current` 撤销了当前记录 | 当前操作者 |
| `Revoked` | `revoke(subject, scope)` 撤销了至少一条记录，带条数；运维命令 `auth session revoke` 与账户删除也经它 | 当前操作者 |

账户与失败计数不在 auth 里的登录入口用 `AuthSessions::record_login_rejection(&error, subject)` 按同一口径发这两类事件：`error` 是这次登录失败的 `AppErr`，401 与 429 各发一个，其余状态不发。Fly 的登录页、两步验证页与 `FlyTwoFactor` 的 `login`、`verify` 经它发，密码一步不透露账户是否存在，subject 为 `None`，第二步是 challenge 里签过的账户 id。

事件带 guard、subject（账户 id，用户名不存在的失败与限流里为 `None`）与发生时的 `current_actor()`，`action()` 给出写日志用的动作名，不含密码、token 原文、TOTP 码、恢复码与认证记录 id。存储故障、校验输入不合法这类不是认证结论的错误不发事件。

事件进一个容量 1024 的有界队列后立即返回，签发与撤销不等观察者；plugin 受管的一个 task 逐个取出交给观察者，观察者在事件的 `actor` 作用域里运行，它写的审计列与 `current_actor()` 是事件发生时的操作者。队列满时丢弃新事件并计入 `kxed_auth_observer_drop_total`（`AuthMetrics::observer_drop_total()` 读取）。观察者返回错误只写一条 `auth observer failed` 的 warn，不重试；停机时队列里剩下的事件丢弃，所以事件流不是逐条不丢的审计来源，认证记录本身的审计列见下文。

`AuthPlugin::with_audit_log()` 是现成的观察者：把事件写进 `SeaOrmPlugin` 连接的库里 `#[audit(history)]` 同一张 `kxed_audit_log`，`kind` 为 `auth`，`subject` 是 guard 名，`subject_id` 是账户 id，`action` 是 `action()`，`changes` 记 `remember`、`device` 或撤销条数，见 [AUDIT 的变更历史](AUDIT.md#变更历史)。表由应用 Migrator 里的 `audit::history_migrations()` 建，没有注册 `SeaOrmPlugin` 时预检与启动报错，表读不到时启动失败。

## 存储与生命周期

`MemoryAuthStore::new(capacity)` 提供有界进程内存储，重启丢失记录。N>1 下进程内记录让别的进程认不出本进程签发的 token，撤销也只在本进程生效：`MemoryAuthStore` 与连到内存 SQLite 的 `SqlAuthStore` 在启动时已在集群里（配置了 `fabric.seeds`）而 `fabric.allow_process_local` 没有列出 `auth` 时，`AuthPlugin` start 失败；运行期才被加入集群的进程只写 warn。自定义 `AuthStore` 通过 `is_process_local()` 声明作用域，默认 `false` 不把关。判定规则见 [SCALING](SCALING.md#进程内数据的判定)。

`SqlAuthStore` 通过 SeaORM 支持 SQLite、PostgreSQL、MySQL 与 TiDB（自建；TiDB Cloud 已实现，真实环境验证 UNKNOWN，见 [已知问题](KNOWN-ISSUES.md#tidb-cloud)），分别启用 `storage-sqlite`、`storage-postgres`、`storage-mysql`，TiDB 与 MySQL 共用 `storage-mysql` 和 `mysql://` 连接串。facade 对应 `auth-sqlite`、`auth-postgres`、`auth-mysql`；开了 `auth` 时 `seaorm-sqlite`、`seaorm-postgres`、`seaorm-mysql` 也打开同一驱动的存储，下文池占满复查用的探测连接随驱动编入；`auth-session` 开启 cookie 接入。TiDB Cloud 要求 TLS，连接串需带 `ssl-mode=VERIFY_IDENTITY`。TiDB 须保持默认的悲观事务模式（`tidb_txn_mode = 'pessimistic'`），账户行锁依赖它串行化同一账户的写入。

数据源由调用方选择，Auth 不读取进程数量或 Fabric。多实例需连接同一共享数据库和 namespace；cookie session 还需要共享 SessionStore：设 `session.backend = "redis"` 并给 `RedisPlugin` 配 `redis.url`，或设 `session.backend = "database"` 把 session 存进 `SeaOrmPlugin` 连接的共享数据库（`session` 加任一 `seaorm-*` feature），见 [Session README](../plugins/session/README.md)。SQLite 文件只适用于能可靠访问同一个数据库文件的部署，不能用各实例独立文件声称共享撤销；多个进程共用一个文件时设置 `database.sqlite_journal_mode = "wal"`，默认的 rollback journal 下一个停在读事务里的进程会让其他进程的写入持续 BUSY。

`with_database` 在 start 里依次执行 `SqlAuthStore::migrate` 与 `SqlAuthStore::new`；自己管理连接或 namespace 时直接调用这两个函数，再交给 `with_store`。`SqlAuthStore::migrate(&database, actor_id)` 幂等创建 `kxed_auth_subjects` 与 `kxed_auth_records`：结构完整时只读目录、不执行 DDL，缺结构时 PostgreSQL 在带 5s `lock_timeout` 的事务里建，写事务持锁超过上限时启动失败而不是排队。`actor_id` 取 `AuditConfig::actor_id_kind()`，决定审计列的 id 类型。`SqlAuthStore::new(database, namespace).await` 使用已迁移的连接，namespace 为 1..=64 bytes 的字母、数字、`.`、`_`、`-`。SeaORM 对 TiDB 也报告 MySQL 后端，`migrate` 与 `new` 在 MySQL 协议连接上查询一次 `VERSION()` 区分二者：TiDB 的审计时刻列默认值用 `CURRENT_TIMESTAMP(6)`，写入按 SQLx 设定的 UTC 会话时区取值；查询失败时 `new` 返回 `AuthError::Unavailable`。SQL 条件总是包含 namespace。数据库连接由调用方管理，AuthPlugin 不关闭共享连接。

表已存在但缺本版本的列时（例如 `idle_secs` 还是改名前的旧名），`migrate` 不在旧表上补列，按 `store_corrupt` 返回 `AuthError::Unavailable`，日志点名表、缺的列和仍在的旧列。`with_database` 因此启动失败，失败信息带同一说明；处理方法是停掉全部进程、删除该表再启动，见 [duration-suffixes](UPGRADING.md#duration-suffixes)。

`kxed_auth_accounts`、`kxed_auth_sessions` 两张表与 `kxt1_` token 不再读取。换用这两张新表后，原有 token 与 cookie 登录全部失效，旧表可以删除。

SQL 的账户行按 subject 摘要索引。签发、设备替换、容量判断、换租户替换和撤销在同一账户行锁下执行，防止跨实例超额签发或部分替换。后台清理先按摘要顺序锁住本批记录所属的账户行再删除，与登录保持相同的加锁顺序。`expires_at` 列保存绝对到期与闲置到期中较早者，写入和续期时维护，清理沿 `(namespace, expires_at)` 索引范围扫描，不遍历仍有效的记录；绝对到期以记录 body 为准。MySQL 与 TiDB 写事务使用 READ COMMITTED：MySQL 下不同 subject 的并发登录不会因间隙锁互相死锁，TiDB 下锁住账户行后的容量计数读到已提交的最新写入。SQL 路径只使用 `FOR UPDATE` 行锁，不使用共享锁、只读事务或 `SKIP LOCKED`；SQLite 写事务以 IMMEDIATE 开始。账户行保留作为串行化依据；账户永久删除且所有访问停止后，应用可以在自己的删除事务中清理相应锚点。存储自定义实现必须保持相同原子性。

两张 SQL 表都带 [审计列](AUDIT.md)。签发写 `created_*` 与 `updated_*`，撤销写 `deleted_*` 并更新 `updated_*`；活动续期与 cookie 迁移不改审计列。没有登录用户时，签发的操作者是被签发的 principal 本身，即 guard 名与 subject；其余写入记录 `current_actor()`。

撤销是软删除：记录写入 `deleted_*` 后立即不可用，`expires_at` 设为撤销时刻加 `revoked_retention`，与原有效期和闲置到期无关，到期由后台清理物理删除。保留期内可以查询谁在何时撤销了哪条记录。`revoked_retention = "0s"` 时撤销直接删除记录。`MemoryAuthStore` 总是直接删除。

AuthPlugin 启动检查存储可用性。`AuthStore::health` 只证明存储可连通、表与列可读：`SqlAuthStore` 查询两张表并核对列类型，不解析记录 body。单条损坏的记录不让启动失败或 readiness 转红，读到它的认证按 `store_corrupt` 返回 503。

plugin 所有的后台任务每个 `cleanup_interval` 分批删除过期认证记录；一批删满 `cleanup_batch_size` 时立即继续下一批，直到不足一批才等待下一个间隔。清理不影响到期即时拒绝。

| 条件 | 行为 | 日志与 readiness |
| --- | --- | --- |
| 清理失败 | 从 1 秒起按指数退避重试（上限为该 guard 的间隔），并开始每秒一次的存储健康探测（`AuthStore::health`），直到探测或清理成功 | 以 warn 记录错误；清理失败本身不计入 readiness |
| 探测失败 | 计入该 guard 的 `HealthGate` | 只写 debug |
| 连续探测失败达到 `health_check_failure_threshold`（默认 3） | 以 `not_ready_soft` 把该 guard 的 readiness 转为 NotReady | 写一条 warn |
| 降级后任意一次探测或清理成功 | 恢复 Ready，恢复时间不随清理退避增长 | 写 info |
| 存储健康而清理本身失败 | readiness 不转红 | 只留清理的 warn |

清理失败不计入 readiness，因为清理与业务共用连接池，池被负载占满时清理等不到连接，与存储故障无法区分。readiness 按 guard 只由探测结果经 `HealthGate` 去抖。

存储不可用时的降级时间分两种：

| 存储故障 | 降级时间 |
| --- | --- |
| 快速失败（拒绝连接、表不可读）：每次调用立即返回，探测每秒一次 | 清理首次失败后约 `health_check_failure_threshold` 秒内，默认约 3 秒 |
| 无应答：每次清理与探测都要等满 `operation_timeout` 才失败，且同一轮里先执行已到期的清理、再执行探测 | 退避初期每次探测前都有一次清理先占满一个期限，至多在清理首次失败后 `1s + health_check_failure_threshold × 2 × operation_timeout`，默认（`5s`、阈值 3）约 31 秒；阈值较大时退避拉长、清理变稀，后面的探测间隔缩短到约 `operation_timeout + 1s` |

与其他官方 plugin 一样，降级只摘 readiness，不关闭 admission。shutdown 和启动回滚取消该任务；drain 开始时正在进行的存储调用立即放弃，未删完的记录留给下一次清理，挂住的存储不会占用其后 Resident 停用的预算。数据库连接、validator 与存储错误对外统一为稳定类别，不回显原始连接字符串。

`SqlAuthStore` 的健康探测先在业务连接池上执行，按结果决定是否改用探测连接复查：

| 业务池上的结果 | 处理 | 这次探测 | 指标或日志 |
| --- | --- | --- | --- |
| 在本次 `operation_timeout` 的一半内取不到连接或没有应答（池被占满或连接被慢语句占住） | 改用探测连接复查 | 复查成功计为成功 | `kxed_auth_store_pool_exhaustion_total` 加 1（`AuthMetrics::store_pool_exhaustion_total()` 读取），写一条 `kind = "pool_exhausted"` 的 warn |
| 借出的连接在连接层快速失败（主备切换或代理重置后空闲死连接被 RST、读到 EOF，建连失败，TLS 或协议错乱） | 改用探测连接复查，这只说明那条连接已死 | 复查成功计为成功 | 不计 `kxed_auth_store_pool_exhaustion_total` |
| 复查时数据库拒绝连接、无应答或表不可读 | 复查同样失败 | 计为失败，连续失败照常让 readiness 转红 | - |
| 业务池已关闭，或语句错误（含服务端返回的数据库错误码） | 不经复查 | 直接计为失败 | - |

池被占满时只暴露计数：全部实例同时被负载占满时摘掉 readiness 会把过载放大成整体不可用（与 [SeaORM plugin](../plugins/seaorm/README.md) 的 `kxed_database_pool_exhaustion_total` 同一原则），由告警按它的持续增长判断池被卡住。

探测连接归 `SqlAuthStore` 所有，只沿用业务池的驱动级连接选项（URL、PG 的 `statement_timeout`、`map_sqlx_*_opts` 设定的驱动参数与 SQLite pragma），不带池级设置。`database.statement_timeout` 默认 `30s`：PostgreSQL 上它是连接参数 `statement_timeout`，探测连接同样受 30 秒约束；MySQL 与 TiDB 上它是池级 `after_connect` 执行的 `SET SESSION max_execution_time`，不在探测连接上执行。同样不在探测连接上执行的还有 SeaORM 的 `schema_search_path`（PG 上由池级 `after_connect` 执行 `SET search_path`）与 `map_sqlx_*_pool_opts` 装的连接钩子。业务连接依赖它们才能找到两张表时，池占满后的复查查不到表，这次探测会被误判为失败，复查因此不可靠。

探测连接只有一条、首次复查时才建连，不占业务池名额，随存储释放；归还时在 500 毫秒内确认连接仍应答，否则直接关闭，下次复查重新建连。MySQL 与 TiDB 上的确认是回读一次递增序号而不是 ping：复查被期限打断时 SQLx 不登记被取消的 ping 的回包，只 ping 会读到这份迟到的 OK 而放行，之后探测连接上的每条语句都读到上一条的回复；读回的不是本次序号同样直接关闭。自定义 `AuthStore` 的 `health` 应同样只在存储本身不可用时失败。

`AuthError::Unavailable` 对外只表现为 `503` 与 `Unavailable`。认证层、授权层与 session 层的存储不可用 `503` 都带 `Retry-After: 1`，客户端与负载均衡据此短暂退避，不在存储故障期间立即重试放大负载。

产生它的唯一入口是 `AuthError::unavailable(cause)` 与 `AuthError::unavailable_detailed(cause, detail)`。每次调用都把进程内计数 `kxed_auth_unavailable_total{reason}` 加 1（`UnavailableCause::unavailable_total()` 读取），并以 warn 写 `authentication unavailable` 日志，字段 `reason` 取闭集 `UnavailableCause`，字段 `error` 写 `detail` 参数，只放错误文本或 guard 名，不放记录内容与凭据。

`SqlAuthStore` 的数据库错误按 kxed-core `ErrorCause` 写类别与错误码，`error` 是 `<kind>` 或 `<kind> code=<code>`（例如 `database code=23505`），SQLite 再接错误说明，写成 `<kind> code=<code>: <说明>`（例如 `database code=1: no such column: idle_secs`）。类别取 `pool_timeout`、`pool_closed`、`database`、`io`、`tls`、`configuration`、`protocol`、`worker_crashed`、`internal`、`driver`、`other`；code 是数据库返回的 SQLSTATE 或 SQLite 结果码，`io` 类别下是 IO 错误的 `ErrorKind`。PostgreSQL 与 MySQL 不写驱动错误原文：原文可能带出约束冲突的键值与连接地址。SQLite 的说明只点名表、列与约束，不回显绑定值，而它的 `code=1` 覆盖缺表、缺列等全部语句错误，不带说明无从排查。续期失败日志的 `error` 字段用同一写法。旧词表见 [database-log-kinds](UPGRADING.md#database-log-kinds)。

存储故障期间每个请求都会失败，日志因此按线程与 cause 限流：同一线程同一 cause 每 10 秒至多一条，字段 `suppressed` 是该线程该 cause 上一条日志之后省略的次数，被省略调用的 `error` 不再写出。不同 cause 互不限流，新出现的故障类别立即可见。日志量上界是线程数乘 cause 数每 10 秒，逐次数量看计数。

自行实现 `AuthStore` 或 `AuthSessionValidator` 时也经这两个构造函数返回 `Unavailable`。

`store_timeout` 同时来自请求路径与后台任务，二者对运维的含义不同：请求路径的超时立即表现为 503；后台清理的超时不影响 readiness，健康探测的超时（复查也没有应答）才经 `health_check_failure_threshold` 影响 readiness，最长滞后一个 `cleanup_interval` 才被发现。`kxed_auth_store_timeout_total{guard,source}` 把每个带 AuthStore 的 guard 的超时按 `source="request"`（认证、签发、换租户、改绑、列出与撤销）和 `source="background"`（清理、`AuthStore::health` 与改绑失败后旧 cookie ID 重试里的读取与撤销）分开计数，`AuthMetrics::store_timeout_total("user", AuthStoreOrigin::Request)` 读取单项；存储变慢时按 `source="request"` 的增长定位故障 guard，不必等 readiness 转红。`deploy/observability/prometheus-overload.yaml` 的 `KxedAuthSessionStoreFailing` 在 `kxed_auth_unavailable_total`、`kxed_authz_decisions_total{outcome="unavailable"}` 或 `kxed_session_backend_error_total` 连续 5 分钟增长时告警，覆盖 readiness 仍为绿时的请求级 503。

| `reason` | 含义 |
| --- | --- |
| `store_query` | 存储查询失败 |
| `store_timeout` | 存储调用或 `with_accounts()` 账户表的读写超过 `operation_timeout`，`error` 写整数毫秒（`exceeded 5000 ms`）；AuthStore 的超时按来源另计 `kxed_auth_store_timeout_total{guard,source}` |
| `store_poisoned` | `MemoryAuthStore` 的锁已中毒 |
| `store_corrupt` | 存储交回的记录无法解析、与所在行不一致或组不成身份，或 `SqlAuthStore::migrate` 发现已存在的表缺本版本的列 |
| `foreign_guard` | 存储交回了另一个 guard 的记录 |
| `validator_timeout` | validator 超过 `operation_timeout` |
| `validator_failed` | validator 的后端返回错误 |
| `cookie_store` | cookie session 存储读写失败 |
| `cookie_unbound` | 未启用 cookie 登录的 guard 被要求做 cookie 操作 |
| `session_layer_missing` | 启用了 cookie 登录但请求上没有 session layer |
| `request_context_missing` | 请求上没有 `RequestContext` |
| `clock` | 系统时间早于 Unix 纪元或超出范围 |
| `entropy` | 系统随机源不可用 |

## 配置

配置 namespace 为 `auth`，来源优先级与其他 typed ConfigSection 一致。

| 字段 | 默认值 | 用途 |
| --- | --- | --- |
| `default_guard` | `user` | `with_store`、`with_sessions` 声明的 guard 名 |
| `default_policy` | `required` | 未匹配 `anonymous_paths` 与 `required_paths` 的路径是否要求身份 |
| `anonymous_paths` | `[]` | 不要求身份的路径前缀，登录等公开入口写在这里 |
| `required_paths` | `[]` | 要求身份的路径前缀；与 `anonymous_paths` 合计最多 64 条，最长前缀优先 |
| `guard_paths` | `[]` | `{ prefix, guard }` 列表，最多 64 条，最长前缀选择 primary guard |
| `guards.<guard>.stateful` | 无 | 该 guard 的认证配置，整体覆盖 `auth.stateful`；最多 16 个 guard |
| `jwt.guard` | 无 | JWT 身份所属 guard，未设置时为 `default_guard`；`jwt.keys[].guard` 按 key 覆盖；默认 guard 带 AuthStore 时必须显式设置，见[身份合同](#身份合同) |

以下字段位于 `auth.stateful`，环境变量使用 `KXED__AUTH__STATEFUL__字段名大写`，例如 `KXED__AUTH__STATEFUL__TOKEN_LIFETIME=30d`。时长字段使用 humantime 文本；有效期、闲置期限与保留期按整秒写入认证记录，带小数秒的值（如 `1500ms`）在加载时被拒绝。

| 字段 | 默认值 | 范围与用途 |
| --- | ---: | --- |
| `token_lifetime` | `7d` | `1s..=365d`，token 默认及单次签发最大有效期 |
| `session_lifetime` | `24h` | `1s..=365d`，session 默认及单次签发最大有效期 |
| `session_idle_timeout` | `30m` | `0s..=`session 有效期，`0s` 关闭闲置限制；token 默认无闲置限制 |
| `remember_lifetime` | `30d` | `session_lifetime..=365d`，「记住我」登录的 cookie 认证记录有效期，期间不按 `session_idle_timeout` 闲置过期 |
| `max_sessions_per_subject` | 64 | 1..=1024，token 与 session 合计 |
| `operation_timeout` | `5s` | `1s..=60s`，单次 AuthStore、账户 validator、cookie 有效性复查或 `GuardAccess` 调用的期限，`AppCtx` 与 `AuthorizationPlugin` 共用；缺省 guard 的值也是 `with_accounts()` 账户表每次读写的期限 |
| `cleanup_interval` | `5m` | `1s..=1h`，后台清理间隔 |
| `cleanup_batch_size` | 1000 | 1..=10000，每批最多删除记录数；删满一批时立即清理下一批 |
| `health_check_failure_threshold` | 3 | 1..=100，清理失败后的存储健康探测连续失败达到该次数才让 readiness 转为 NotReady |
| `revoked_retention` | `7d` | `0s..=365d`，SQL 中已撤销记录的保留期；`0s` 表示撤销时直接删除 |

签发 options 可以缩短有效期，闲置超时不得大于本次有效期。密码验证、JWT 和路径策略配置见 [Auth README](../plugins/auth/README.md)。

`LoginOptions::remember = true` 的 cookie 登录对应登录页的「记住我」：记录期限上限取 `remember_lifetime`、`idle_secs` 为 0，session 经 `persist_until` 带同一到期时刻的持久 `Max-Age`，之后修改或 `always_save` 的保存不把它缩回 `session.expiry`。它与普通 session 一样经 `logout`、`revoke`、安全戳与 validator 立即失效，`RevokeScope::All` 让全部设备的「记住我」失效（相当于 Laravel 轮换 `remember_token`）；每次登录都换 session ID。token 签发带 `remember` 返回 `AuthError::Invalid`。

认证记录带 `AuthSessionInfo::remember` 标记，cookie 的持久期限从记录推出，不从 session 里留下的标记推断：`login`、`cycle_session` 与 `change_session_tenant` 轮换 cookie ID 时读出这个 cookie 上各 guard 的认证记录，取带标记记录里最晚的到期时刻，在 handler 内重新写入持久期限。同一 cookie 上另一个 guard 已「记住我」登录时，本 guard 的普通登录不缩短 cookie；`server.http.handler_timeout` 到期时提前下发的新 ID cookie 带着同一个 `Max-Age`；`change_session_tenant` 按旧记录的标记沿用 `remember_lifetime` 上限，与剩余期限多长无关。

几个默认值的取舍：

| 默认 | 理由 |
| --- | --- |
| `auth.default_policy = "required"` | 新增路由默认要求身份，忘记声明的路由不会公开；登录、健康页等公开入口写进 `auth.anonymous_paths`。`/healthz`、`/readyz`、`/metrics` 不经过认证层，不需要列出。同时装了 `AuthorizationPlugin` 时，公开路径还要写进 `authorization.public_paths`，两份列表互不推导。plugin 可以在自己的 build 里经 `AnonymousPaths` 登记必须匿名可达的前缀或精确路径，`FlyAccountPlugin` 据此按精确路径逐条登记它挂载的账户路由，账户前缀下与账户路由之下应用自己的路由仍要求身份；`authorization.public_paths` 仍要手写，它是前缀规则，覆盖全部账户路由时也覆盖它们的子路径 |
| token 有效期 7 天（`token_lifetime`） | token 是可撤销的服务端记录，每次认证都经 validator 复查账户；7 天限制泄露 token 的可用时长，需要更长有效期的 CI 或集成 token 显式调大该值。签发时可用 `LoginOptions::lifetime_secs` 缩短 |
| HMAC JWT key 在配置加载时解码 | HS256、HS384、HS512 的 decoded key 分别至少 32、48、64 bytes（RFC 7518 第 3.2 节），不足时拒绝启动，错误只写算法与下限 |
| `with_store` 必须同时给出 `AuthSessionValidator` | 没有 validator 时停用或删除账户不会让已签发的 token 与 session 失效；放到参数里，遗漏在编译期暴露，而不是上线后靠日志发现 |

前缀规则 `/` 覆盖全部路径，等同于改写 `default_policy`。只公开首页时把首页之外的公开入口放进各自前缀，首页本身保持要求身份，或改由 `AuthorizationPlugin` 的 `object_match = "exact"` policy 控制。

JWT 的签名与验签使用 ring，与 TLS 共用同一份密码学库，feature 与后端的对应见 [Auth README](../plugins/auth/README.md#feature-与密码学后端)。cookie 属性、存储和 expiry 见 [Session README](../plugins/session/README.md)。

## 不提供的能力

认证不提供密码重置、邮箱验证与邮件 MFA（以邮件验证码做两步验证）。框架不发送邮件，不保存重置令牌或验证码，不定义对应的路由、表单与存储。Fly 账户流程只覆盖登录、可选的自助注册（用户名与密码，不收邮箱，见 [Fly 的自助注册](FLY.md#自助注册)）、已登录用户用当前密码修改密码、TOTP 与租户切换，见 [Fly](FLY.md#账户与会话)。账户恢复不经邮件，由运维按账户来源用命令完成：

| 账户来源 | 忘记密码 | 丢了验证器又用完恢复码 | 收回账户 | 查账户 id（`auth session list` 与 `auth session revoke` 的 subject） |
| --- | --- | --- | --- | --- |
| Fly（`SeaOrmAccountService`） | `fly user password` | `fly totp reset` | `fly user disable` | `fly user show <username>`，见 [Fly 账户运维命令](FLY.md#账户运维命令) |
| `AuthPlugin::with_accounts()` | `auth user password` | `auth totp reset` | `auth user disable` | `auth user show <username>`，见 [运维命令](guide/09-commands.md#内建命令) |
| 应用自建的账户表 | 应用自己写 `#[derive(Command)]` 命令，写入新哈希并换安全戳 | 同左，清除密钥与恢复码并换安全戳 | 同左 | 同左 |

应用自行实现时，业务 service 拥有这些数据与流程，认证只提供下面的接口：

| 步骤 | 应用负责 | 使用的认证接口 |
| --- | --- | --- |
| 发起重置或验证 | 生成一次性令牌，只存摘要并设到期与使用次数，限流；用自己的 Task 或 Event 发送邮件 | 无 |
| 确认身份 | 校验令牌后写入新密码哈希，同时更换账户的安全戳 | `AuthSessionValidator::is_valid` 每次比较安全戳，旧 token 与 session 在下一次验证时失效，见[签发与使用](#签发与使用) |
| 立即下线 | 改密后调用 `AuthSessions::revoke(subject, RevokeScope::All)`，不等下一次验证 | `revoke` 与 `RevokeScope`，见[撤销与活动](#撤销与活动) |
| 生成与校验密码 | 保存 Argon2id PHC 哈希 | `PasswordVerifier::hash(password)` 按 `auth.password.hash_*`（缺省 19 MiB、2 轮、1 路）生成 Argon2id PHC 哈希，`verify` 与 `verify_and_upgrade` 校验，三者共用 `auth.password.max_concurrency` 名额与受管阻塞 task，名额满返回 `Busy`，drain 后返回 `Unavailable`；登录时用 `PasswordVerifier::verify_and_upgrade`，账户不存在传 `None` 得到 `Invalid`，占位运算取最近一次真实校验的哈希参数，容量拒绝不随账户是否存在而变；进程内第一次真实校验之前按 Argon2 缺省参数运算，应用调高了参数时这段时间里两类账户的耗时不同 |
| 重置后登录 | 令牌通过后由业务验证账户与租户资格 | `login` 或 `issue_token`，见[签发与使用](#签发与使用) |
| 邮箱验证状态、邮件 MFA | 在业务 service 里保存状态，并在 `login` 或 `issue_token` 之前判定 | 无：`AuthPrincipal` 只含 subject、租户与安全戳，不表达验证状态 |

## 应用责任

cookie 登录要求 `HttpOnly` 和 path `/`，生产环境启用 `Secure`。使用 cookie 的修改操作必须有 CSRF 验证：注册 `SecurityPlugin` 时它默认对非安全方法做无状态 CSRF 判定（Fetch Metadata 加 Origin，见 [`SPEC.md` 第 3.2 节](SPEC.md#32-官方插件和请求-pipeline)）；不注册它或要支持不发 `Origin` 的旧浏览器时，用 `SessionPlugin` 的同步器令牌（`CsrfToken`、`RequireCsrfHeader`、`verify_csrf`，见 [Session README](../plugins/session/README.md#csrf-token)），`login` 轮换 session 后 token 作废。同步器令牌不覆盖 WebSocket 升级：不注册 `SecurityPlugin` 时 cookie 认证的 WebSocket 路由没有 Origin 校验，有这类路由的应用要注册它；部署时设 `server.http.allow_without_security` 也不会补上这两项，见 [SECURITY.md](../SECURITY.md#http-与-websocket-默认防线)。AuthSessions 只提供身份 API，不从任意自定义路由推断 CSRF 策略。Fly 原生账户表单与 Livecell 协议另有自己的 CSRF token。

凭据验证、来源及账户限流、持久化 TOTP 与恢复码原子消费由业务和入口安全层负责；开放自助注册的入口要与登录共用同一份来源额度，否则同一来源能用注册的 409 无限次探测用户名，Fly 的注册页与 `FlyAccounts::register` 按这个口径计数；凡是校验 TOTP 码或恢复码的入口（登录的两步验证、启用确认、停用）都要计入同一份每账户失败计数，密码复核成功不能清零它。密码登录的账户维度计数不能做成整账户硬锁：外人从分散来源连错就能触发它，硬锁只落在出过错的来源或已通过密码的两步验证上。Fly 参考实现的口径与剩余风险见 [Fly 账户合同](FLY.md#账户与会话)。

`with_accounts()` 账户表的 `login` 按 Fly 的（用户名, 来源）、来源、账户三维做法自带计数，与两步登录用同一个限流器；每次登录在查库之前原子地占一次来源额度 `SOURCE_QUOTA`，同一来源 60 秒内没成功的尝试满 20 次后查库之前就 429，并发请求也越不过这个数，成功的登录退回占的这一次。硬性额度是 `LOGIN_QUOTA`，按 guard、规整后的用户名与 `ClientIp` 来源（IPv6 按 /64）计，每分钟补 5 次、最多连续 5 次，满额 429 `rate_limited`；账户维度的 `ACCOUNT_LOGIN_QUOTA`（300 秒 50 次）满额后每个来源每 300 秒仍放行一次，并计入 `kxed_auth_login_limit_saturation_total{limit="account"}`；成功清零这两份计数。不存在的用户名只计入来源共用的一份 5 次额度。来源与路径的分档仍由应用在 `security.rate_limit.routes` 给登录与注册入口配，键的构成与剩余风险见 [auth README 的 SeaORM 账户表](../plugins/auth/README.md#seaorm-账户表)。

非 Fly 应用用 `TotpSecret`（RFC 6238，HMAC-SHA1、30 秒、6 位，`verify(code, now, last_step)` 前后各容忍一步，只接受晚于上次成功 step 的码）与 `recovery_codes`、`hash_recovery_code`、`matches_recovery_code` 做两步验证。JSON 两步登录用 `ctx.two_factor_login()?`（非缺省 guard 用 `ctx.two_factor_login_of(guard)?`）：密码通过后 `challenge` 给出 `app.key` 签名的 5 分钟 challenge（不进认证存储，bearer 认证不认它），第二步 `open` 还原待验证的登录，`verify(&accounts, code)` 验过才交出要签发的 `AuthPrincipal`，写法见 [auth README](../plugins/auth/README.md#json-两步登录)。

challenge 带签发时的安全戳，`verify` 先与账户当前的戳比对，改过密码、停用或删除的账户返回 401 `invalid_login_challenge`，验过返回的 principal 带回这个戳；随后按 `TWO_FACTOR_QUOTA`（每账户 300 秒 5 次）计数，满额 429 `rate_limited`，验过清零，计数用 `SecurityPlugin` 发布的 `RateLimiter`，没注册它时按进程计数，集群里按进程内数据面 `rate_limit` 判定，见 [SCALING](SCALING.md#进程内数据的判定)。应用实现的 `TwoFactorAccounts` 负责读当前安全戳、按条件推进 step、原子删除恢复码与读出解密后的密钥；账户在 `with_accounts()` 或 Fly 的 `SeaOrmAccountService` 里时不必实现它：`ctx.accounts()?` 与 `ctx.fly_two_factor()?` 的 `login`、`verify(challenge, code)` 与 `auth_sessions()` 同名同形，challenge 与签发都按账户所属的 guard 取。Fly 的 `verify` 不经 `PendingLogin::verify`，按 `PendingLogin::security_stamp()` 重建 principal 后交给账户 service 的 `challenge`，失败计在 Fly 账户行上，与网页挑战码是同一份每账户计数，见 [Fly 的账户与会话](FLY.md#账户与会话)。

`invalid_login_challenge` 的结论是「挑战已失效，回到密码那一步」：Fly 网页挑战页的同一情形（挑战过期、session 里没有挑战、签发后账户被删除、停用或换了安全戳）是 401 `AccountError::ChallengeInvalid`（与 `invalid_login_challenge` 同一读法），结论页链接到登录页，转成 `AppErr` 时 code 也是 `invalid_login_challenge`；两边都不把它报成凭据错误。

非 Fly 应用的 TOTP 启用确认经 `TotpSetup::confirm`，与登录第二步按同一个 guard 加 subject 计 `TWO_FACTOR_QUOTA`，满足上面「同一份每账户失败计数」。改密、停用两步验证与重新生成恢复码要先确认密码：路由挂 `require_recent_auth(max_age)`，确认入口经 `ctx.recent_auth()?.confirm(&identity, password, stored)` 重新校验密码，按 guard 加 subject 计 `PASSWORD_CONFIRMATION_QUOTA`（每账户 300 秒 5 次，与两步验证的计数分开，确认成功只清零它自己）。

确认 token 由 `app.key` 签名、不进认证存储，绑定 guard、subject 与这次登录。token 与 cookie session 身份绑的是认证记录，撤销认证记录后身份先失效，token 随之没用；JWT 身份带非空字符串 `jti`（不超过 256 字节）时绑定 `jti`，否则绑定 JWT 的到期时刻（整秒），换一张 `jti` 或到期时刻不同的 JWT 就过不了校验；没有 `jti` 时同一账户同一秒签发、TTL 相同的两张 JWT 无法区分。JWT 本身不可撤销，所以确认要到 JWT 过期或超过 `max_age` 才失效；认证记录、`jti` 与到期时刻都没有的身份 `confirm` 返回 500 `auth_password_confirmation_unsupported`。layer 先读请求头 `x-password-confirmation`，没有时读 session 的 `RECENT_AUTH_SESSION_KEY`，写法见 [auth README](../plugins/auth/README.md#确认密码)。

登录用 `PasswordVerifier::verify_and_upgrade`，返回 `Rehashed` 时应用以旧哈希为条件写回新哈希，写法见 [auth README](../plugins/auth/README.md#登录时升级哈希)；Fly 的 `SeaOrmAccountService` 在登录成功时自己写回。

设计参考：[Sa-Token 会话模型](https://github.com/dromara/sa-token/blob/dev/sa-token-doc/fun/session-model.md)、[Laravel authentication](https://laravel.com/docs/13.x/authentication)、[Sanctum](https://laravel.com/docs/13.x/sanctum)。采用服务端会话管理、明确失效和摘要 token 的机制，不承诺其他框架 API 兼容。
