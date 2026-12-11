# 认证合同

`kxed-plugins` 的 `auth` 模块统一负责请求身份解析、服务端可撤销认证记录与 Argon2id 密码验证，`session` 模块负责底层 Cookie 与通用会话存储。业务账户、密码哈希与安全戳有三种归属方式：

- **Fly 后台应用**：由 `SeaOrmAccountService` 管理账户与成员，经 Auth 管理登录态（见 [Fly 账户与会话](../../livecell/docs/FLY.md#账户与会话)）。
- **开启 `AuthPlugin::with_accounts()` 的应用**：由插件内建的 `kxed_users` 表管理账户与 TOTP。
- **自建账户模型的应用**：由业务服务管理账户表并实现 `AuthSessionValidator`；角色与权限始终由业务服务或 Fly 提供。

快速接入示例见 [认证接入指南](AUTH-README.md)。

```mermaid
flowchart TD
    req["入站请求 / 长连接复查"] --> cred{"凭据类型"}
    cred -->|"Bearer kxt2_guard_..."| tok["查对应 guard 的 AuthStore（比对 SHA-256 摘要）"]
    cred -->|"Cookie Session"| sess["读 SessionStore 取认证 ID -> 查 AuthStore"]
    cred -->|"Bearer JWT"| jwt["本地校验签名、exp 与声明（无服务端撤销）"]
    tok --> val["调用 AuthSessionValidator::is_valid"]
    sess --> val
    val --> reread["重读 AuthStore 确认校验期间未被撤销"]
    reread --> id["产出 Identity（HTTP 与客户端检查异步刷新活动时间）"]
    jwt --> id
    rev["logout / revoke"] -.->|"软删除记录；RevokeScope::All 主动断开同 uid 连接"| tok
```

## 身份方式

| 方式 | 客户端凭据 | 服务端校验依据 | 登出与撤销语义 |
| --- | --- | --- | --- |
| token | `Authorization: Bearer kxt2_<guard>_...` | 每次查询该 guard 的 AuthStore，核对 SHA-256 摘要并调用 validator | 软删除认证记录，后续请求立即拒绝 |
| session | HttpOnly Cookie | SessionStore 中的认证记录 ID、AuthStore 记录与 validator | 先撤销认证记录，再清理 Cookie 会话 |
| JWT | `Authorization: Bearer ...` | 启动期编译的签名密钥、`iss`、`aud`、`exp` 与声明规则 | 无服务端黑名单，依赖自然到期或发行方轮换 |

三种凭据的装配入口与边界约束：

- **有状态存储与 validator 强制成对**：`AuthPlugin::with_store(store, validator)`、`with_redis(validator)`、`with_database(validator)` 与 `with_backend(validator)` 在编译期强制要求提供 `AuthSessionValidator`，确保停用账户、移除租户成员或更换安全戳后已签发凭据立即失效。
- **Redis / Valkey 共享存储**：开启 `auth-redis`（或 `cluster-backends`）并注册 `RedisPlugin` 后，可通过 `with_redis(validator)` 或 `with_backend(validator)` 配合 `auth.backend = "redis"`（支持别名 `"valkey"`）自动装配 `RedisAuthStore`。记录按 `<key_prefix>:auth:<namespace>:rec:<id>` 与 `<key_prefix>:auth:<namespace>:sub:<sha256(subject)>` 隔离应用（默认取 `auth.redis_key_prefix` 或 `app.slug` / `kxed`）与守卫，使用标准 Redis/Valkey 命令与原生 TTL 自动过期，绝不使用 `KEYS *`。
- **复用业务库与内建账户表**：`with_database` 在 `SeaOrmPlugin` 连接的库上幂等建表并校验当前认证表结构基线（经主包需启用任一 `seaorm-*` feature；不承诺历史旧列形状自动原地迁移，详见 [存储与生命周期](#存储与生命周期)）；`with_accounts()` 在此基础上额外管理 `kxed_users` 与恢复码表（需配置 `app.key`，见 [Auth README](AUTH-README.md#seaorm-账户表)）。
- **开启 Cookie 会话**：链式追加 `.with_sessions()`，依赖 `SessionCapability`。
- **Subject 类型一致性**：身份 `subject` 必须可转换为 `audit.actor_id_type`（默认 `bigint` 对应十进制整数主键，见 [审计字段](../../../docs/AUDIT.md#actor-id-类型)），不合规在签发时返回 `Invalid`、在 JWT 验签时拒绝认证。
- **JWT 适用边界**：默认关闭；单把 HS256 密钥写 `auth.jwt.secret`，非对称算法或多发行方轮换写 `auth.jwt.keys`。`Identity::expires_at()` 取 `exp + jwt.clock_skew - jwt.reject_expiring_in_less_than`；`auth.jwt.tenant_claim` 缺失得无租户身份，存在但非空字符串以外类型拒绝认证。

<!-- 不编译：Accounts 为应用自有账户服务示意 -->
```rust,ignore
impl AuthSessionValidator for Accounts {
    async fn is_valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
        self.is_active(&session.principal.subject).await.map_err(|_| AuthError::Unavailable)
    }
}
```

## 签发与使用

签发前由业务完成密码、两步验证与账户状态检查；签发、每次 HTTP 认证与长连接复查都会实时调用 `AuthSessionValidator::is_valid`，并在 validator 返回后重读一次认证记录，杜绝校验期间被撤销的会话复活：

- **Token 签发**：`issue_token(principal, options)` 生成 128-bit 记录 ID 加 256-bit 随机密钥，原文仅在 `IssuedToken::token`（`SecretString`）返回一次，存储只落 SHA-256 摘要。
- **Cookie 会话轮换**：`login(session, principal, options)` 撤销本 guard 在该 Cookie 上的旧记录、创建新 Cookie ID、并发将同 Cookie 上的其他 guard 改绑到新 ID 后删除旧 ID；匿名阶段写入的临时数据（如旧 CSRF token）一并清空，仅保留登录前暂存的本 guard `return_to` 地址。
- **防匿名池淘汰**：绑定登录态后自动调用 `mark_authenticated`，使该会话不受 `session.anonymous.ttl` 与匿名 LRU 池淘汰影响；不换认证记录仅轮换 Cookie ID 时须调 `AuthSessions::cycle_session(session)` 以免同浏览器其他 guard 掉线。

Cookie 轮换与多 guard 迁移期间的故障处理：

| 故障条件 | 行为 | 指标与日志 |
|---|---|---|
| 新 Cookie ID 创建失败 | 返回 503 且不下发新 Cookie，旧 ID 与其他 guard 登录态完整保留 | 无 |
| 受管任务满额或进程开始停机，无法登记改绑任务 | 不改绑、不删旧 ID，返回可重试 503；其他 guard 需重新登录 | 无 |
| 其他 guard 全部改绑成功，仅删除旧 ID 失败 | 不再重试，新记录只认新 Cookie ID，旧记录按原 TTL 自然过期 | 计入 session 后端错误 |
| 部分 guard 改绑失败 | 后台受管任务退避重试（100ms 起倍增，最多 8 次/60s，并发 <= 64）：先删旧 ID，仍失败则撤销绑在旧 ID 上的残留记录 | 耗尽后计 `kxed_auth_unavailable_total{reason="cookie_store"}` 并限频 warn |
| 认证记录写库失败 | 移除本 guard 会话键；无其他 guard 登录时清空整个 Cookie 会话，绝不降级为匿名签发 | 无 |
| 轮换成功后后续逻辑返 5xx 或 504 超时 | 仍向响应头写入新 Cookie ID（504 经 `register_deadline_set_cookie`），保证其他 guard 不断线 | 无 |
| 签发写库超时，或绑完 Cookie 后客户端断连 | 后台独立任务按记录 ID 撤销并清理会话键；孤儿会话键在下次访问时自动清除 | 无 |

令牌权限收窄（`LoginOptions::abilities`）与并发登录策略：

| `TokenScope` | 适用凭据 | `GuardAccessRegistry` 产出的权限（供 `require_role` / `require_permission` 与 Procedure 使用） | `AuthorizationPlugin` 路径裁决 |
|---|---|---|---|
| `Account` | Cookie 会话、JWT、`abilities` 含 `"*"` 的默认 token | 账户完整的角色与权限 | 与账户本人完全一致 |
| `Abilities(..)` | 显式指定子集且不含 `"*"` 的受限 token | 仅保留 `GuardAccess` 与 `abilities` 的交集权限，剥离全部角色（Fly 管理面同样拒绝） | 仅交集内的 permission allow 生效，identity/role allow 失效，deny 照常；空列表只能访问公开路径 |
| `Revoked` | 记录已撤销，或与身份的 guard / subject / tenant 不一致 | 空集合 | 拒绝 |

- **并发登录策略（`LoginPolicy`）**：`Concurrent` 保留存量会话直至触达 `max_sessions_per_subject`；`ReplaceDevice` 原子撤销同 `device` 旧记录；`ReplaceAll` 原子撤销该账户全部存量 token 与 session。
- **公开路径与未登录跳转**：`AuthGuards::requires_identity` 和 `AuthConfig::requires_identity` 按认证规则判定。`AuthorizationService::is_public_path` 和 `AuthorizationConfig::is_public_path` 按外层授权规则判定。四个纯路径入口均按 `GET` 与基础 RPC、资源前缀检查。非 `GET` 公开 REST mutation 与 `/jsonrpc`、`/mcp` 等仅接受 `POST` 的桥接端点，在请求期由 `requires_identity_for_request` 或 `is_public_request` 按方法判定。已登记登录页的 guard 收到浏览器 `Accept: text/html` 的未登录 GET/HEAD 时返回 302，跳转到 `login?return_to=..`，并由 `local_return_path` 限制回跳地址。

## 撤销与活动

| `AuthSessions` 方法 | 行为 |
| --- | --- |
| `sessions(subject)` / `session(id)` | 查询有效认证记录摘要（含设备名、来源 `ip` 与截断至 256 字节的 `user_agent`，不含密钥摘要或安全戳） |
| `revoke_current(identity)` | 撤销当前请求使用的这一条认证记录 |
| `revoke(subject, scope)` | 按 `RevokeScope`（`Session(id)`、`Device(device)`、`Except(id)` 或 `All`）撤销该账户名下记录 |
| `logout(session)` | 撤销当前 Cookie 上本 guard 的记录；同 Cookie 无其他 guard 登录时一并清空 Cookie 会话 |
| `change_session_tenant(session, tenant)` | 以新租户重验账户资格、轮换 Cookie 并原子替换认证记录（保留原绝对到期时刻） |
| `is_identity_valid(identity)` | 长连接服务端主动复查身份有效性，不延长闲置过期时间 |
| `record_activity(identity)` | 客户端动作触发复查并刷新最后活动时间 |

撤销传播、异步续期与长连接复查成本：

- **异步有界续期**：HTTP 请求每次认证精确到秒刷新活动时间（同秒内只读不写）；`SqlAuthStore` 在独立受管任务（每 store 并发 <= 4，预算 `min(500ms, operation_timeout 剩余 - 100ms)`）异步写回，失败不阻断当次请求，仅递增 `kxed_auth_renew_failure_total` 并每 10s 限频告警。
- **全端下线主动断连**：`revoke(subject, RevokeScope::All)` 落库成功后通过 `SharedConnectionControl` 主动关闭全集群绑定在 `Uid::of(guard, subject)` 上的长连接（WebSocket close code 4001）。单会话或单设备撤销则依靠长连接周期复查在 1 秒内生效。
- **WebSocket 复查与闲置续期**：普通 WebSocket 上的异步 `require_identity`、`grants`、`require_*` 与 `ctx.authorize` 每次调用都按认证记录复查（经 `record_activity` 刷新活动时间），只用 WebSocket 的客户端因此不会因闲置超时掉线；服务端下行推送检查应调用不续期的 `is_identity_valid`。
- **单次复查的存储读取成本**：有状态 token 身份的 `require_identity` 经 `record_activity` 执行两次认证存储读取（validator 前后各读一次，防止校验期间刚被撤销的记录被续期写活）加一次 validator；Cookie 身份额外按 `SessionKey`（Cookie ID 的 SHA-256 摘要）回读一次 `SessionStore`；无状态 JWT 只查本地过期。紧接着调用 `grants` / `require_*` 时经 `ScopedAccess` 复用刚核验的 `abilities`，不再第 4 次查认证表。
- **高频消息连接本地缓存间隔**：在循环前调用 `socket.revalidate_every(Duration::from_secs(1))` 后，复查间隔内的检查只查本地到期并复用上次授权结果，大幅降低高频帧处理的存储压力。`kxed::net::Socket`、Livecell 推送与带身份 `Sse::new` 空闲时均按至多每秒 1 次合并复查，连续 3 次存储不可用或身份失效即终止流。

## 角色与权限

应用为 guard 实现 `kxed::access::GuardAccess` 提供角色与权限集合 `Grants`，通过 `AuthPlugin::with_access(source)`（或 `AuthGuard::with_access`）注册到 `GuardAccessRegistry`：

<!-- 不编译：AdminService 为应用自有角色权限查询服务示意 -->
```rust,ignore
struct AdminAccess(AdminService);

impl GuardAccess for AdminAccess {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        let (roles, permissions) = self.0.load(identity.subject()).await.map_err(|_| AccessError::Unavailable)?;
        Ok(Grants::new(roles, permissions)?)
    }
}
```

- **通配与配额约束**：角色名精确匹配；权限支持 `"*"` 与段前缀 `"report.*"`（匹配 `report.view`，不匹配 `report` 本身）；名称 1..=128 bytes 无空白控制字符，单身份角色与权限各最多 1024 项。
- **错误状态码映射**：缺身份返 401 `unauthorized`；缺角色或权限返 403 `forbidden`；认证存储故障返 503 `authentication_unavailable`；`GuardAccess` 报错或超出该 guard 的 `operation_timeout` 返 503 `authorization_unavailable`（每 guard 每 10s 限频 warn，`diagnose_grants` 可区分超时与报错）；返回非法格式返 500 `authorization_invalid_grants`。未注册 `GuardAccess` 的 guard 默认无任何角色权限，首次检查输出 warn 提示。

### 对象级授权

针对具体数据行的读写权限，为实体类型实现 `kxed::access::Policy<R>` 并在 `App::policy::<R>(policy)` 登记（传入 `check` 的 `grants` 已按受限 token 自动收窄）：

<!-- 不编译：Post 与 PostPolicy 为业务对象授权示意 -->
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

- **防主键枚举与声明式绑定**：`Decision::Allow` 放行，`Deny` 返 403 `forbidden`，`NotFound` 返与记录不存在逐字节一致的 404 `not_found`，`Unavailable` 返 503。Procedure 参数使用 `Found<E>` 时编译期强制声明 `can = ".."`，无查看权限时拒绝动作自动隐藏为 404。
- **前置钩子与后台委托**：`App::gate_before` 可统一放行超级管理员，但漏调 `App::policy::<R>` 登记的类型一律返 500 `policy_not_registered`。Task 与 Resident 通过 `identity.for_task()` 传递不可由外部请求伪造的 `TaskIdentity`，在后台调用 `ctx.authorize_as(&self.who, action, &resource)`。

### 授权入口对照

同一请求内需连续判断多项角色或权限时，先调一次 `let grants = ctx.grants().await?;` 在内存中比对，避免重复查询 `GuardAccess`。

| 入口 | 判定对象 | 适用场景 | 执行层 |
|---|---|---|---|
| `#[query]` / `#[mutation]` 的 `role`、`permission`、`can`、`recent_auth` | 契约角色权限、`Found<E>` 对象策略与近期密码确认 | 日常业务接口首选，在 REST、`/_rpc`、WS、Livecell、MCP 与 `ctx.call` 一致生效 | `kxed-runtime` 流水线 |
| `ctx.require_identity().await` / `require_identity_of(guard).await` | 是否已登录 | 仅需登录身份的 handler | `AuthPlugin` 注入的身份 |
| `ctx.require_role(role)` / `ctx.require_permission(perm)` | primary guard 的单项角色或权限 | 原生 handler 快速拦截，不满足返 403 | `GuardAccessRegistry` |
| `ctx.grants()` / `ctx.grants_of(guard)` | 取回完整 `Grants` 集合 | 同一 handler 内分支判断多项权限 | `GuardAccessRegistry` |
| `ctx.authorize(action, &res)` / `can` / `inspect` | 当前身份对具体业务实例的操作权 | 行级对象授权（强制拦截、布尔探测或取原始 `Decision`） | `App::policy` 与 `gate_before` |
| `ctx.authorize_as(&who, action, &res)` / `can_as` / `inspect_as` | 委托身份对业务实例的操作权 | Task 与 Resident 代发起人执行校验 | `App::policy` 与 `gate_before` |
| `LivecellAppCtx::authorize(viewer, ..)` / `can` / `record_access` | 页面 viewer 的对象操作权 | Livecell 组件与 Fly `ResourceContract::access` | `App::policy` 与 `gate_before` |
| `kxed::access::require_role` / `require_permission` layer | 路由组角色或权限 | 原生 HTTP 路由组在解析请求体前统一拦截 | `GuardAccessRegistry` |
| `AuthorizationPlugin` 中间件与 `AuthorizationService` | URL 路径加 HTTP 方法的多租户策略 | 按路径前缀/精确路径集中配置 domain RBAC 与 deny 覆盖 | `kxed-plugins` |
| `PanelAccess`、`NavigationAccess`、`ResourceContract::access` | 后台面板入口、菜单显隐与资源 CRUD | Fly 管理后台与 SDUI 导航 | 应用实现或 `FlyAccounts` |

## 多用户体系

应用可同时运行多套互不相通的用户体系（如前台 `user` 与后台 `admin`），每套称为一个 guard。名称须为 `1..=32` 字节的 `[a-z][a-z0-9_]*`，禁止使用框架保留操作者名（`system`、`cron`、`scheduler`、`janitor`、`event`、`resident`）。

<!-- 不编译：多 guard 组装示意，存储与校验器由应用提供 -->
```rust,ignore
let admin = AuthGuard::new("admin")?
    .with_store(admin_store, admins)
    .with_sessions();
let plugin = AuthPlugin::new()
    .with_store(user_store, users)
    .with_sessions()
    .guard(admin);
```

- **独立隔离与参数约定**：每个 guard 拥有独立的存储 namespace、validator 与 `auth.guards.<guard>.stateful` 配置。公开查询与 `_of` 入口统一接收 `impl AsRef<str>`；传入非法或未声明的 guard 名绝不静默当成未登录，构造期返 `GuardNameError`、请求期 `_of` 返 500 `auth_store_not_registered`、推送寻址返 500 `push_invalid_guard` 或 400 `notify_invalid_request`。
- **同请求多凭据共存与降级**：单个 Cookie 会话可用独立键 `kxed.auth.<guard>` 同时保持多个 guard 登录，Bearer token 按 `kxt2_<guard>_` 前缀路由（同一 guard 同时带 Cookie 与 Bearer 返 400 `auth_credentials_conflict`）。认证层并发校验各 guard：受保护路径上任一 guard 存储故障整条请求返 503；匿名路径上仅给故障 guard 记不可用标记（`is_identity_unavailable_of`），不读该身份的公开逻辑照常执行，读取时才返 503。

### 身份合同

身份严格遵循 `issuer -> guard -> Identity(guard, subject)` 隔离：

1. **禁止跨发行方混用 Guard**：不同外部 `issuer` 的 JWT 密钥禁止指向同一 guard；开启 `auth.jwt.enabled = true` 且默认 guard 配有 `AuthStore` 时，JWT 必须显式指定独立 guard，防止外部 `sub` 与本地同名用户混淆。
2. **缓存、配额与推送键必须带 Guard**：不同 guard 下的相同 `subject`（如 ID 均为 `"1"`）代表完全不同的人。连接寻址统一使用 `Identity::uid()`（格式 `<guard>:<subject>`），应用自建缓存键与限流键必须包含 `(guard, subject)`（多租户再加 `tenant`）。
3. **主 Guard 选择与规范化路径**：`ctx.identity()` 返回由 `auth.guard_paths` 最长前缀匹配的 primary guard（未命中取 `auth.default_guard`）。所有路径规则均经 `kxed_core::canonical_path` 解码并由 `is_path_rule` 启动期校验；请求路径含编码 `/`、`.` / `..` 段、空段或非法 UTF-8 时直接返回 400 `invalid_request_path`。

### 租户

多租户应用的租户标识只从已认证身份提取，禁止客户端在请求体或查询串自报：

- **提取与路由参数核对**：handler 参数 `CurrentTenant` 提取 primary guard 的 `Identity::tenant()`（未登录 401、无租户身份 403 `tenant_required`）；路由组挂载 `.layer(tenant_route("tenant"))` 可在读取请求体前核对 URL `{tenant}` 参数与身份租户一致（不符返 403 `tenant_mismatch`，模板缺参数返 500 `tenant_invalid_route`）。
- **后台可信构造**：`TenantId` 不实现 `From<&str>`；Task 从 `TaskIdentity` 读取，Cron 与运维命令显式调用 `TenantId::trusted(value)` 构造，数据库隔离写法见 [SeaORM 多租户作用域](SEAORM.md#多租户作用域) 与 [租户从哪里来](SEAORM.md#租户从哪里来)。

## 模拟登录

支持运维人员在浏览器 Cookie 会话上临时以目标用户身份排查问题：`AuthSessions::impersonate(&ctx, &session, target)` 经 `Policy<AuthPrincipal>` 校验 `"impersonate"` 动作后搁置操作者原记录、签发目标记录并轮换 Cookie ID；`stop_impersonating(&session)` 撤销模拟记录并原样恢复操作者原会话。

```mermaid
sequenceDiagram
    participant Op as "运维浏览器"
    participant Auth as "AuthSessions"
    participant Policy as "Policy(AuthPrincipal)"
    participant Store as "AuthStore 与 SessionStore"
    Op->>Auth: impersonate(ctx, session, target)
    Auth->>Policy: check(operator, "impersonate", target)
    Policy-->>Auth: Decision::Allow
    Auth->>Store: 搁置操作者原记录，签发目标记录并轮换 Cookie ID
    Store-->>Op: 下发新 Cookie（期限取 session_lifetime 与原剩余期限较小者）
    Op->>Auth: 模拟期间发起业务请求
    Auth->>Store: 同时校验模拟记录、搁置记录与双方 validator
    Store-->>Op: 业务授权按目标用户判定，审计 actor 记录真实操作者
    Op->>Auth: stop_impersonating(session)
    Auth->>Store: 撤销模拟记录，原样恢复搁置记录并轮换 Cookie ID
    Store-->>Op: 回到操作者本人会话
```

| 场景条件 | 行为结局 |
| --- | --- |
| `Policy<AuthPrincipal>` 返回 `Allow` | 进入模拟身份，不继承「记住我」，有效期不超过操作者原记录剩余寿命 |
| 策略 `Deny`、已在模拟中、或目标为自己 | 403 `auth_impersonation_denied`，原会话不变 |
| 策略返 `NotFound`、`Unavailable` 或未注册 `Policy<AuthPrincipal>` | 分别返回 404 `not_found`、503 `authorization_unavailable`、500 `policy_not_registered` |
| 模拟期间目标用户或操作者任一方改密、停用或被撤销 | 每次认证同时校验模拟记录与搁置记录，任一方失效则模拟会话立即失效 |
| 调用 `stop_impersonating` | 不重签新记录，原样恢复进入模拟前的到期时间、「记住我」与权限范围；原记录已失效则返 `Unauthorized` |

模拟期间业务权限按目标用户裁决，但 `Identity::impersonator()`、数据库审计列、认证事件 `actor` 与 `current_actor()` 始终记录真实运维操作者（Fly 界面集成见 [Fly 模拟登录](../../livecell/docs/FLY.md#模拟登录)）。

## 账户 JSON 路由

`AccountApiPlugin` 是构建在 `SeaOrmAccounts`、`TotpSetup`、`AuthSessions` 与 `require_recent_auth` 之上的轻量路由封装（路由清单见 [Auth README](AUTH-README.md#账户-json-路由)）。它内置在 `kxed-plugins` 中而不拆分为独立 crate，既无需暴露内部表操作结构，也不引入任何前端或 Livecell UI 依赖，纯 JSON 后端开箱即用。

## 认证事件

通过 `AuthPlugin::with_observer(observer)` 注册 `AuthObserver` 即可按序异步接收所有 guard 的认证生命周期事件；`AuthPlugin::with_audit_log()` 提供现成的 `kxed_audit_log` 落库实现（`kind = "auth"`，需在业务迁移中加入 `audit::history_migrations()`，见 [审计变更历史](../../../docs/AUDIT.md#变更历史)）：

| `AuthEvent` 变体 | 触发时机 | `actor` 归属 |
| --- | --- | --- |
| `LoggedIn` | `login` 落库并绑定 Cookie 后（含 `remember` 标记） | 当前操作者；匿名登录时为登录账户本人 |
| `TokenIssued` | `issue_token` 落库后（含 `device` 标签） | 同上 |
| `LoginFailed` | validator 拒绝、内建账户表 `login` 返 401、两步验证 `verify` 返 401，或自建入口调 `record_login_rejection` 传入 401 | 当前操作者 |
| `LoginRateLimited` | 内建登录或两步验证返 429，或 `record_login_rejection` 传入 429 | 当前操作者 |
| `LoggedOut` | `logout` 或 `revoke_current` 撤销当前凭据 | 当前操作者 |
| `Revoked` | `revoke(subject, scope)`、删户或运维命令实际撤销至少一条记录（含撤销条数） | 当前操作者 |

事件绝不包含明文密码、token 原文、动态码或恢复码；经容量 1024 的有界队列异步消费，队列满丢弃时递增 `kxed_auth_observer_drop_total`，观察者自身报错仅记 `auth observer failed` warn 而不影响主业务请求。

## 配置

顶层 `auth` 命名空间的核心路径与多体系字段（密码与 JWT 详表见 [Auth README](AUTH-README.md#config)）：

| 字段 | 默认值 | 用途 |
| --- | --- | --- |
| `backend` | `memory` | `with_backend` 使用的认证记录存储后端：`memory`、`redis`（别名 `valkey`）或 `database`（别名 `sql`） |
| `redis_key_prefix` | 无 | `RedisAuthStore` 应用级键前缀覆盖（1..=64 ASCII 字符，默认取 `app.slug` 或 `kxed`） |
| `default_guard` | `user` | `with_store`、`with_redis`、`with_database`、`with_backend`、`with_accounts` 作用的默认 guard 名 |
| `default_policy` | `required` | 未命中路径规则时的缺省策略（`required` 默认保护，防止新增接口漏配裸奔） |
| `anonymous_paths` | `[]` | 匿名可达的路径前缀列表 |
| `required_paths` | `[]` | 强制要求身份的路径前缀列表（与 `anonymous_paths` 合计 <= 64 条，最长前缀优先） |
| `guard_paths` | `[]` | `{ prefix, guard }` 映射列表（<= 64 条），按最长前缀决定请求 primary guard |
| `guards.<guard>.stateful` | 无 | 单独覆盖指定 guard 的 `auth.stateful`（最多 16 个 guard） |
| `jwt.guard` | 无 | JWT 凭据归属的 guard；默认 guard 含有状态存储时必须显式隔离 |

`auth.stateful` 子表控制有状态凭据寿命、容量与健康检查（环境变量形如 `KXED__AUTH__STATEFUL__TOKEN_LIFETIME=30d`，时长须为整秒）：

| 字段 | 默认值 | 范围与用途 |
| --- | ---: | --- |
| `token_lifetime` | `7d` | `1s..=365d`，Bearer token 默认及单次签发最大有效期 |
| `session_lifetime` | `24h` | `1s..=365d`，普通 Cookie 登录默认及最大有效期 |
| `session_idle_timeout` | `30m` | `0s..=session_lifetime`，Cookie 会话无活动过期时间（`0s` 关闭闲置过期） |
| `remember_lifetime` | `30d` | `session_lifetime..=365d`，「记住我」Cookie 登录有效期（期间免除闲置过期） |
| `max_sessions_per_subject` | 64 | `1..=1024`，单账户跨租户共享的 token + session 存活总数上限 |
| `operation_timeout` | `5s` | `1s..=60s`，单次存储读写、validator、`GuardAccess` 与内建账户表操作的超时上限 |
| `cleanup_interval` | `5m` | `1s..=1h`，后台清理过期认证记录的周期 |
| `cleanup_batch_size` | 1000 | `1..=10000`，单批清理行数上限（删满整批立即继续下一批） |
| `health_check_failure_threshold` | 3 | `1..=100`，清理失败触发探测后连续失败多少次将 readiness 置为 NotReady |
| `revoked_retention` | `7d` | `0s..=365d`，SQL 表中已撤销软删除行的保留时长（`0s` 直接物理删除） |

与 `AuthorizationPlugin` 组合时的路径规则说明：标注 `public` 的 Procedure 在认证与授权两层同步自动放行；手写原生公开路由则需同时配入 `auth.anonymous_paths` 与 `authorization.public_paths`。

## 存储与生命周期

存储选型、SQL 锁序与连接池健康探测机制：

- **多实例集群防误配**：`MemoryAuthStore` 与内存 SQLite 在开启了 `fabric.discovery.mode` 或配置了 `fabric.seeds` 时拒绝启动，除非在 `fabric.allow_process_local` 显式列出 `auth`（见 [扩容指南](../../../docs/SCALING.md#进程内数据的判定)）。生产多实例须使用共享 Redis / Valkey（`auth-redis` / `cluster-backends`）或共享 PostgreSQL、MySQL/TiDB（TiDB Cloud 需 `ssl-mode=VERIFY_IDENTITY` 与默认悲观事务）或开启 WAL 的同机 SQLite，且 Cookie 登录须将 `session.backend` 设为 `"redis"` 或 `"database"`。
- **Redis / Valkey 并发与索引治理**：`RedisAuthStore` 对同主体的签发、替换与撤销使用单键分布式锁串行化，单记录续期与 Cookie 改绑采用单键 CAS 防止覆盖或复活已撤销记录；主体辅助 Set 索引带松弛 TTL 并在签发、列举与撤销时自动清理过期成员，全程兼容 Redis/Valkey 单机、哨兵与 Cluster 拓扑。
- **表结构基线、全新建表与不承诺旧列原地迁移**：当前 `kxed` 处于未上线阶段，**不承诺历史旧列形状的自动原地迁移**。`SqlAuthStore::migrate` 仅在全新库上幂等创建当前受支持的表结构基线，并在每次启动时只读校验已有表列是否齐全：
  - `kxed_auth_subjects`：`namespace`、`account` 与 9 列标准审计字段（主键 `(namespace, account)`）；
  - `kxed_auth_records`：`namespace`、`id`、`account`、`device`、`expires_at`、`idle_secs`、`last_seen_at`、`cookie_id`、`body` 与 9 列标准审计字段（主键 `(namespace, id)`，索引 `(namespace, account)`、`(namespace, expires_at)`）。
  - 结构匹配时重启为只读空操作；若库中已存在缺少基线列的旧表，启动阶段按 `store_corrupt` fail-closed 拒绝启动，须停服删除旧表后重新启动以全新建表（删表会清空旧表中的存量 Cookie 会话与 PAT）。
- **串行行锁**：同一账户的签发、容量检查与撤销在 `kxed_auth_subjects` 摘要行 `FOR UPDATE` 锁下串行，杜绝并发超发与死锁。
- **清理与探测解耦**：后台任务按 `cleanup_interval` 分批清理过期行。单次清理失败不会直接摘除就绪状态（防止业务流量高峰压满连接池时引发全集群摘流雪崩），而是转为每秒执行 `AuthStore::health` 探测，连续失败达 `health_check_failure_threshold` 次才软摘 readiness（快速拒连约 3 秒转红，完全黑洞无响应初期约 31 秒转红），任一探测恢复即重新就绪。
- **双通道池耗尽鉴别**：`SqlAuthStore` 健康探测在 `operation_timeout` 一半时间内借不到业务池连接或遇到死连接时，自动启用单条独立探测连接复查：若独立连接正常应答，判定为业务池耗尽或旧连接断开，保持实例 Ready 并递增 `kxed_auth_store_pool_exhaustion_total`（连接层死连接不计池耗尽）；若独立连接同样失败，才判定数据库本身故障。

`kxed_auth_unavailable_total{reason}` 的故障细分原因（日志按线程与原因每 10 秒限频输出且脱敏数据库参数）：

| `reason` | 触发条件 |
| --- | --- |
| `store_query` | 认证存储 SQL 或后端查询报错 |
| `store_timeout` | 认证存储或内建账户表操作超出 `operation_timeout`（同时按请求/后台计入 `kxed_auth_store_timeout_total`） |
| `store_poisoned` | `MemoryAuthStore` 内部互斥锁中毒 |
| `store_corrupt` | 存储记录字段损坏、不一致，或既有 SQL 表缺少当前版本必需列 |
| `foreign_guard` | 存储返回了属于其他 guard namespace 的记录 |
| `validator_timeout` / `validator_failed` | 应用 `AuthSessionValidator` 超时或返回错误 |
| `cookie_store` | Cookie 会话后端读写或改绑重试最终失败 |
| `cookie_unbound` / `session_layer_missing` | 未开启 `with_sessions()` 或请求管线缺少 `SessionPlugin` |
| `request_context_missing` | 请求缺少框架 `RequestContext` |
| `clock` / `entropy` | 系统时钟早于 Unix 纪元或操作系统随机源故障 |

## 应用责任

```mermaid
sequenceDiagram
    participant C as "客户端"
    participant Login as "登录入口 / TwoFactorLogin"
    participant Acc as "账户表 (TwoFactorAccounts)"
    participant Sess as "AuthSessions"
    C->>Login: 1. POST /login（提交用户名与密码）
    Login->>Acc: 扣三维登录限流并校验 Argon2id 哈希
    Acc-->>Login: 密码通过且已启用 TOTP（附当前安全戳）
    Login-->>C: 返回 app.key 签名的 5 分钟 challenge（不写 AuthStore）
    C->>Login: 2. POST /login/two-factor（提交 challenge 与 6 位码或恢复码）
    Login->>Acc: open(challenge) 比对当前安全戳，扣 TWO_FACTOR_QUOTA
    Login->>Acc: 校验 TOTP 并 advance_totp 推进 step，或消费恢复码
    Acc-->>Login: 返回待签发 AuthPrincipal
    Login->>Sess: issue_token 或 login 写入认证记录
    Sess-->>C: 返回新签发的 Bearer token 或下发 Session Cookie
```

应用接入认证时必须落实以下安全基线：

- **传输与跨站防护**：生产环境开启 Cookie `Secure`、`HttpOnly` 与 `path = "/"`；注册 `SecurityPlugin` 启用无状态 CSRF、WebSocket `Origin` 校验及登录路由前缀限流 `security.rate_limit.routes`（或配合 [Session CSRF 令牌](SESSION.md#csrf-token)）。
- **防枚举与防撞库锁死**：自建注册与登录入口须共用来源限流配额，对不存在的账号调用 `verify_and_upgrade(password, None)` 做等成本占位计算；密码登录禁止做整账号永久硬锁定（防止攻击者恶意锁死正常用户，采用内建 `SOURCE_QUOTA`、`LOGIN_QUOTA` 与 `ACCOUNT_LOGIN_QUOTA` 三层配额机制）。
- **两步验证与高危确认**：所有校验 TOTP 或恢复码的入口共享每账户 `TWO_FACTOR_QUOTA`（多节点配 Redis 限流后端）；改密、解绑 TOTP、重生成恢复码与销户入口必须受 `#[mutation(recent_auth = "15m")]` 或 `require_recent_auth` 保护（见 [确认密码](AUTH-README.md#确认密码)），并在改密或改 TOTP 的同一事务内更新安全戳。
- **平滑升级密码哈希**：自建登录使用 `verify_and_upgrade`，收到 `Rehashed(new)` 时按旧哈希条件写回（见 [登录时升级哈希](AUTH-README.md#登录时升级哈希)）。

## 不提供的能力

框架认证层聚焦服务端会话、令牌、密码与 TOTP，不内置邮件找回密码、邮箱验证码或第三方 OIDC 登录。日常运维可通过各账户体系的 CLI 命令恢复访问：

| 账户归属 | 重置密码 | 重置两步验证 | 停用账户 | 查询账户主键 `subject` |
| --- | --- | --- | --- | --- |
| Fly（`SeaOrmAccountService`） | `fly user password` | `fly totp reset` | `fly user disable` | `fly user show <username>`（见 [Fly 账户运维命令](../../livecell/docs/FLY.md#账户运维命令)） |
| `AuthPlugin::with_accounts()` | `auth user password` | `auth totp reset` | `auth user disable` | `auth user show <username>`（见 [运维命令](../../../docs/guide/04-commands.md#内建命令)） |
| 应用自建账户表 | 自定义 `#[derive(Command)]` 写新哈希并换安全戳 | 同左，清空密钥与恢复码并换安全戳 | 同左 | 同左 |

若业务需要自助邮件重置密码或邮箱验证，可在业务层用一次性摘要令牌配合 Task 发信：校验令牌后调用 `PasswordVerifier::hash` 写入新密码哈希、更新账户安全戳，并调用 `AuthSessions::revoke(subject, RevokeScope::All)` 使全端旧会话立即下线。
