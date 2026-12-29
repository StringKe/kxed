# 登录凭据与会话

[官方插件](README.md)

`AuthPlugin` 解析身份、校验密码、管理凭据。[SessionPlugin](SESSION.md) 保存 Cookie 会话。账户状态由应用或 [Fly](../../livecell/docs/FLY.md#账户与会话) 维护。

[选方案与接入](AUTH-SETUP.md) · [签发](#签发与使用) · [撤销](#撤销与活动) · [权限](#角色与权限) · [配置](#配置) · [存储故障](#存储与生命周期) · [指标与命令](#指标与运维命令)

## 身份方式

| 方式 | 客户端凭据 | 服务端校验依据 | 登出与撤销语义 |
| --- | --- | --- | --- |
| token | `Authorization: Bearer kxt2_<guard>_...` | 每次查询该 guard 的 AuthStore，核对 SHA-256 摘要并调用 validator | 软删除认证记录，后续请求立即拒绝 |
| session | HttpOnly Cookie | 服务端会话或[加密 Cookie](SESSION.md#cookie-会话后端sessionbackend--cookie) 中的认证记录 ID、AuthStore 记录与 validator | 先撤销认证记录，再清理 Cookie 会话 |
| JWT | `Authorization: Bearer ...` | 启动期编译的签名密钥、`iss`、`aud`、`exp` 与声明规则 | 无服务端黑名单，依赖自然到期或发行方轮换 |

有状态登录必须提供 `AuthSessionValidator`。核对账户是否启用、租户成员关系和安全戳。校验期间记录可能被撤销，框架会在校验后重读记录。

| 存储方式 | 注册方法 | 前置条件 |
| --- | --- | --- |
| 应用指定 | `with_store(store, validator)` | 实现 `AuthStore` |
| 按配置选择 | `with_backend(validator)` | 设置 `auth.backend`，注册对应插件 |
| Redis 或 Valkey | `with_redis(validator)` | `auth-redis` 和 `RedisPlugin` |
| 数据库 | `with_database(validator)` | 启用驱动并注册 `SeaOrmPlugin` |

`subject` 必须符合 [audit.actor_id_type](../../../docs/reference/AUDIT.md#actor-id-类型)。不符合时签发返回 `Invalid`，JWT 验签拒绝认证。

## 签发与使用

- 密码和两步验证通过后，调用 `issue_token(principal, options)`。服务端只存密钥的 SHA-256 摘要，原文仅通过 `IssuedToken::token` 返回一次。
- Cookie 登录先启用 `with_sessions()`，调用 `login(session, principal, options)`。框架轮换 Cookie ID，清除匿名数据，保留本 guard 的 `return_to`。仅换 ID 时用 `AuthSessions::cycle_session` 保留其他 guard 的登录。

### 同时登录的设备和令牌

同一 guard、同一主体下，Cookie 和 token 一起计数，跨租户共享限额。按业务要求指定 `LoginOptions.policy`。

SQL 存储按账户串行处理并发登录。MySQL 在取得账户锁后按会话主键清理和替换记录，新账户直接写入第一条会话。存量记录超出 1024 条时仍按账户处理全部记录。

| `LoginPolicy` | 已有凭据的处理 |
| --- | --- |
| `Concurrent`（默认） | 保留现有活跃记录。达到 `max_sessions_per_subject` 后拒绝新签发 |
| `ReplaceDevice` | 撤销 `device` 标签相同的旧记录。需要区分设备时，登录前提供稳定的设备名 |
| `ReplaceAll` | 撤销该主体全部旧凭据，再签发新记录 |
| `evict_oldest()` | 达到 guard 上限时，在写入新记录的同时淘汰最旧的活跃记录 |
| `evict_oldest_at(n)` | 本次使用指定上限 `1..=1024`。例如已有 4 条活跃记录，传 3 会淘汰 2 条后再加入新记录 |

淘汰顺序按 `created_at_ms` 从早到晚，同毫秒再按记录 ID 升序，缺少毫秒值时回退到秒级时间。查看会话列表时按最新创建时间排序。见[策略定义](../src/auth/stateful/login_options.rs)与[存储规则](../src/auth/stateful/store/mod.rs)。

`LoginOptions.amr` 记录本次实际完成的认证方式，例如 `["pwd", "otp"]`。每项去掉首尾空白后为 1 到 32 字节，不能含 ASCII 空白或控制字符，去重后最多 16 项。签发前检查 `device` 不超过 128 字节，`idle_secs` 不超过 `lifetime_secs`。规则见[签发前校验](../src/auth/stateful/prepare.rs)。

### 个人访问令牌

用 `AuthPlugin::with_pat_guard` 注册独立的 Bearer guard。不要同时启用 Cookie。独立服务账号可以使用 `AlwaysValidSession`，它不会核对业务账户的停用或安全戳。与员工账号关联时提供真实校验器。

1. `ctx.pat(guard)?` 返回 `PersonalAccessTokens`。用 `issue(subject, name, abilities, ttl)` 签发，绑定租户则用 `issue_for_tenant`。名称不能为空，指定的 TTL 不能为零。签发时只返回一次原文。
2. `list(subject)` 仅列出活跃 token。权限列表最多 64 项，不能重复。空列表不授予权限，`"*"` 继承账户权限。单项为 1 到 128 字节，不能含 ASCII 空白或控制字符。
3. 按记录 ID 用 `revoke`，按同名设备用 `revoke_by_name`，全部下线用 `revoke_all`。撤销复用当前 guard 的会话范围，因此请将个人访问令牌与浏览器登录分开。

远程校验与权限映射见[向总台核验令牌](AUTH-SYNC.md#向总台核验个人访问令牌)。

### Cookie 轮换失败

| 故障条件 | 行为 | 指标与日志 |
|---|---|---|
| 新 Cookie ID 创建失败 | 返回 503 且不下发新 Cookie，旧 ID 与其他 guard 登录态完整保留 | 无 |
| 受管任务满额或进程开始停机，无法登记改绑任务 | 不改绑、不删旧 ID，返回可重试 503；其他 guard 需重新登录 | 无 |
| 其他 guard 全部改绑成功，仅删除旧 ID 失败 | 不再重试，新记录只认新 Cookie ID，旧记录按原 TTL 自然过期 | 计入 session 后端错误 |
| 部分 guard 改绑失败 | 后台受管任务退避重试（100ms 起倍增，最多 8 次/60s，并发 <= 64）：先删旧 ID，仍失败则撤销绑在旧 ID 上的残留记录 | 耗尽后计 `kxed_auth_unavailable_total{reason="cookie_store"}` 并限频 warn |
| 认证记录写库失败 | 移除本 guard 会话键；无其他 guard 登录时清空整个 Cookie 会话，绝不降级为匿名签发 | 无 |
| 轮换成功后后续逻辑返 5xx 或 504 超时 | 仍向响应头写入新 Cookie ID（504 经 `register_deadline_set_cookie`），保证其他 guard 不断线 | 无 |
| 签发写库超时，或绑完 Cookie 后客户端断连 | 后台独立任务按记录 ID 撤销并清理会话键；孤儿会话键在下次访问时自动清除 | 无 |

### 令牌权限

`LoginOptions::abilities` 限定 token 可用的动作 ID，Cedar 拒绝范围外的操作。默认 `["*"]` 沿用账户权限。`AuthGuards::token_scope` 返回以下状态。

| 状态 | 含义 |
| --- | --- |
| `Account` | Cookie、JWT 或 `abilities` 包含 `"*"` 的 token，按账户权限裁决 |
| `Abilities(..)` | Cedar 只允许范围内的动作，仍需策略许可 |
| `Revoked` | 记录不存在、已撤销、账户校验失败或身份信息不匹配 |

## 请求怎么认证

`AuthPlugin` 挂载在 `HttpStage::Authentication`，HTTP 请求和 WebSocket 升级请求都先经过它。

标注 `public` 的 Procedure 可以匿名调用，REST 路由和 `POST /_rpc/{name}` 都放行。`/_rpc/_client.js` 与 `/_rpc/ws` 也可以匿名访问。放行只对对应的 HTTP 方法有效。要收紧其中的路径，写进 `auth.required_paths`。

| 情形 | 返回 |
| --- | --- |
| 需要身份但没有凭据，或 Bearer 无效。其他 scheme 的 `Authorization` 头按没有凭据处理 | 401 |
| 路径含非法转义、带了多个 Bearer，或同一 guard 同时带 Cookie 与 Bearer | 400 |
| 认证存储或会话存储故障 | 503，带 `Retry-After: 1` |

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

- `RevokeScope::All` 成功后主动断开该用户绑定的长连接，WebSocket 关闭码为 4001。单条记录和单设备撤销依赖周期复查。
- WebSocket 客户端操作按认证记录复查并刷新活动时间，只用 WebSocket 的客户端也能续期。服务端推送使用 `is_identity_valid`，不续期。
- 一次有状态复查包含两次认证存储读取和一次账户校验。Cookie 身份还要读一次 `SessionStore`。JWT 只检查本地过期时间。
- 用 `socket.revalidate_every(Duration::from_secs(1))` 合并高频复查。间隔内只查本地到期，撤销在下一次复查时生效。
- SQL 续期异步执行。写回失败不阻断当前请求，观察 `kxed_auth_renew_failure_total`。

## 角色与权限

在 Cedar 中声明主体和角色的成员关系，再用策略给角色授权。受限 token 还要符合[令牌权限](#令牌权限)。

### 对象级授权

资源实现 `AccessResource`。更新前先调用 `ctx.auth().authorize(action, &resource).await?`。详情见 [Cedar 授权](AUTHZ.md)。

### 授权入口对照

| 目标 | 入口 |
| --- | --- |
| 确认已登录 | `ctx.require_identity().await?` |
| 执行不依赖具体对象的动作 | `ctx.auth().authorize_action(action)` |
| 按权限显示按钮 | `ctx.auth().inspect(action, &resource)` |
| 按权限过滤列表 | `ctx.auth().plan_filter::<Record, _>(action)` |
| 后台代用户操作 | `ctx.auth().authorize_as(principal, context, action, &resource)` |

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

每个 guard 使用独立的存储命名空间、校验器和会话配置。`auth_sessions_of(name)` 遇到未声明或缺少存储的 guard 返回 500 `auth_store_not_registered`。

同一个 Cookie 可保存多个 guard 的登录。一个 guard 同时携带 Cookie 和 Bearer 时返回 400 `auth_credentials_conflict`。存储故障时，受保护接口返回 503。匿名接口只有在读取故障身份时才返回 503。

### 身份合同

- 不同 JWT 发行方必须用不同 guard。默认 guard 已绑定有状态存储时，为 JWT 单独指定 guard。
- `Identity::uid()` 包含 guard 和 subject。缓存、配额与推送按此区分同名账户。多租户再加 tenant。
- `auth.guard_paths` 按最长前缀选择主 guard，未匹配时用 `auth.default_guard`。非法路径返回 400 `invalid_request_path`。

### 租户

多租户应用的租户标识只从已认证身份提取，禁止客户端在请求体或查询串自报：

- handler 参数 `CurrentTenant` 提取 primary guard 的 `Identity::tenant()`。未登录返回 401，身份没有租户返回 403 `tenant_required`。
- 路由组挂载 `.layer(tenant_route("tenant"))` 后，框架在读取请求体前核对 URL `{tenant}` 参数与身份租户。两者不一致返回 403 `tenant_mismatch`，路由模板缺少该参数返回 500 `tenant_invalid_route`。
- `TenantId` 不实现 `From<&str>`。Task 从 `TaskIdentity` 读取租户，Cron 与运维命令显式调用 `TenantId::trusted(value)` 构造。数据库隔离写法见 [SeaORM 多租户作用域](SEAORM.md#多租户作用域)与[租户从哪里来](SEAORM.md#租户从哪里来)。

## 模拟登录

`AuthSessions::impersonate` 检查 `Auth::Action::"Impersonate"` 后轮换 Cookie，以目标身份操作。禁止模拟自己或嵌套模拟，拒绝时返回 403 `auth_impersonation_denied`。

`Identity::impersonator()` 与审计记录保留真实操作者。任一身份失效都会终止模拟。用 `stop_impersonating` 恢复仍有效的原会话。参见 [Fly 模拟登录](../../livecell/docs/FLY.md#模拟登录)。

## 账户 JSON 路由

[应用实现账户接口](AUTH-SETUP.md#账户-json-路由)，认证插件管理会话和令牌。

## 认证事件

用 `with_observer` 注册 `AuthObserver`。用 `with_audit_log()` 写入 `kxed_audit_log` 前，先合入[审计迁移](../../../docs/reference/AUDIT.md#变更历史)。

| `AuthEvent` 变体 | 触发时机 | `actor` 归属 |
| --- | --- | --- |
| `LoggedIn` | `login` 落库并绑定 Cookie 后（含 `remember` 标记） | 当前操作者；匿名登录时为登录账户本人 |
| `TokenIssued` | `issue_token` 落库后（含 `device` 标签） | 同上 |
| `LoginFailed` | validator 拒绝、两步验证 `verify` 返 401，或自建入口调 `record_login_rejection` 传入 401 | 当前操作者 |
| `LoginRateLimited` | 两步验证返 429，或 `record_login_rejection` 传入 429 | 当前操作者 |
| `LoggedOut` | `logout` 或 `revoke_current` 撤销当前凭据 | 当前操作者 |
| `Revoked` | `revoke(subject, scope)`、删户或运维命令实际撤销至少一条记录（含撤销条数） | 当前操作者 |

事件里没有明文密码、token 原文、动态码和恢复码。框架经容量 1024 的有界队列异步投递事件，队列满时丢弃事件并递增 `kxed_auth_observer_drop_total`。观察者报错只记一条 `auth observer failed` 警告日志，不影响业务请求。

## 配置

`auth.toml` 管理所有 guard。密码和 JWT 的参数在本节后面，分别见[密码哈希](#密码哈希)和 [JWT 验签](#jwt-验签)。

| 键 | 默认值 | 用途 |
| --- | --- | --- |
| `auth.backend` | `memory` | `with_backend` 使用的认证记录存储后端：`memory`、`redis`（别名 `valkey`）或 `database`（别名 `sql`） |
| `auth.redis_key_prefix` | 无 | `RedisAuthStore` 应用级键前缀覆盖（1..=64 ASCII 字符，默认取 `app.slug` 或 `kxed`） |
| `auth.default_guard` | `user` | `with_store`、`with_redis`、`with_database`、`with_backend` 作用的默认 guard 名 |
| `auth.default_policy` | `required` | 未命中路径规则时的缺省策略（`required` 新路由默认要求身份） |
| `auth.anonymous_paths` | `[]` | 匿名可达的路径前缀列表 |
| `auth.required_paths` | `[]` | 强制要求身份的路径前缀列表（与 `anonymous_paths` 合计 <= 64 条，最长前缀优先） |
| `auth.guard_paths` | `[]` | `{ prefix, guard }` 映射列表（<= 64 条），按最长前缀决定请求 primary guard |
| `auth.guards.<guard>.stateful` | 无 | 单独覆盖指定 guard 的 `auth.stateful`（最多 16 个 guard） |
| `auth.max_bearer_bytes` | 8192 | Bearer 长度上限，范围 128..=16384 字节 |
| `auth.passthrough_paths` | `[]` | 跳过凭据提取，原样转交 Authorization 头，需由下游验证 |
| `auth.principal_type` | 无 | Cedar 主体类型，默认使用 guard 名 |
| `auth.policies_dir` | 无 | 加载 Cedar 策略文件的目录 |
| `auth.audit_decisions` | `true` | 记录授权决策 |
| `auth.sync` | 单机 | [跨应用同步设置](AUTH-SYNC.md#设置总台和子站) |

`auth.stateful` 子表控制有状态凭据寿命、容量与健康检查（环境变量形如 `KXED__AUTH__STATEFUL__TOKEN_LIFETIME=30d`，时长须为整秒）：

| 键 | 默认值 | 范围与用途 |
| --- | ---: | --- |
| `auth.stateful.token_lifetime` | `7d` | `1s..=365d`，Bearer token 默认及单次签发最大有效期 |
| `auth.stateful.session_lifetime` | `24h` | `1s..=365d`，普通 Cookie 登录默认及最大有效期 |
| `auth.stateful.session_idle_timeout` | `30m` | `0s..=session_lifetime`，Cookie 会话无活动过期时间（`0s` 关闭闲置过期） |
| `auth.stateful.remember_lifetime` | `30d` | `session_lifetime..=365d`，「记住我」Cookie 登录有效期（期间免除闲置过期） |
| `auth.stateful.max_sessions_per_subject` | 64 | `1..=1024`，单账户跨租户共享的 token + session 存活总数上限 |
| `auth.stateful.operation_timeout` | `5s` | `1s..=60s`，单次存储读写、validator 操作的超时上限 |
| `auth.stateful.cleanup_interval` | `5m` | `1s..=1h`，后台清理过期认证记录的周期 |
| `auth.stateful.cleanup_batch_size` | 1000 | `1..=10000`，单批清理行数上限（删满整批立即继续下一批） |
| `auth.stateful.health_check_failure_threshold` | 3 | `1..=100`，清理失败触发探测后连续失败多少次将 readiness 置为 NotReady |
| `auth.stateful.revoked_retention` | `7d` | `0s..=365d`，SQL 表中已撤销软删除行的保留时长（`0s` 直接物理删除） |

### 密码哈希

这些参数控制哈希和验证密码用多少内存与算力。

| 键 | 默认值 | 范围与用途 |
| --- | ---: | --- |
| `auth.password.max_concurrency` | `4` | 同时执行的 Argon2 任务上限，范围 `1..=32` |
| `auth.password.max_password_bytes` | `1024` | 输入密码最大字节数，范围 `1..=16384` |
| `auth.password.max_hash_bytes` | `2048` | PHC 哈希字符串最大字节数，范围 `64..=16384` |
| `auth.password.max_memory_kib` | `65536` | 验密接受的最大内存开销，范围 `8..=262144` KiB |
| `auth.password.max_iterations` | `10` | 验密接受的最大迭代轮数，范围 `1..=64` |
| `auth.password.max_parallelism` | `16` | 验密接受的最大并行度，范围 `1..=32` |
| `auth.password.hash_memory_kib` | `19456` | 生成新哈希的内存开销（OWASP 推荐 19 MiB），范围 `8 * hash_parallelism..=max_memory_kib` |
| `auth.password.hash_iterations` | `2` | 生成新哈希的迭代轮数，范围 `1..=max_iterations` |
| `auth.password.hash_parallelism` | `1` | 生成新哈希的并行度，范围 `1..=max_parallelism` |

并发数乘单次内存上限不能超过 524288 KiB，再乘迭代次数上限不能超过 4194304 KiB-passes。

- 密码超过 `max_password_bytes` 时返回 `InputTooLong`。PHC 字符串不符合 Argon2id v19，或内存、轮数、并行度超出 `max_*` 配置上限时，返回 `PasswordVerifyError::HashRejected`。
- 并发超过 `auth.password.max_concurrency`，或插件的 1024 个受管任务配额用满时，立即返回 `Busy`（503）。进程开始停机排空后返回 `Unavailable`。已经开始计算的哈希会算完，它的内存和轮数仍受配置上限约束。

### JWT 验签

| 键 | 默认值 | 范围与用途 |
| --- | ---: | --- |
| `auth.jwt.enabled` | `false` | 是否开启无状态 JWT 验签 |
| `auth.jwt.secret` | `null` | 单把 HS256 密钥简写（标准 Base64 `SecretString`），与 `auth.jwt.keys` 二选一 |
| `auth.jwt.guard` | `null` | JWT 身份归属的 guard。默认 guard 带有 AuthStore 时必须显式指定独立 guard，见[身份合同](#身份合同) |
| `auth.jwt.issuers` | `[]` | 允许的 `iss` 列表，最多 16 个唯一值 |
| `auth.jwt.audiences` | `[]` | 允许的 `aud` 列表，最多 16 个唯一值 |
| `auth.jwt.clock_skew` | `"60s"` | 时钟偏移容忍度，范围 `0s..=300s`（整秒） |
| `auth.jwt.reject_expiring_in_less_than` | `"0s"` | 拒绝剩余寿命短于该值的 token，范围 `0s..=300s` |
| `auth.jwt.require_expiration` | `true` | 是否强制要求 `exp` 声明 |
| `auth.jwt.validate_not_before` | `true` | 存在 `nbf` 时是否校验生效时间 |
| `auth.jwt.require_not_before` | `false` | 是否强制要求 `nbf` 声明 |
| `auth.jwt.require_type` | `false` | 是否强制要求 JWT Header `typ=JWT` |
| `auth.jwt.tenant_claim` | `null` | 提取租户 ID 的声明字段名。缺失时得到没有租户的身份，值不是非空字符串时拒绝认证 |
| `auth.jwt.metadata_claims` | `[]` | 拷入 `Identity` metadata 的声明映射，最多 16 项 |
| `auth.jwt.keys` | `[]` | 多密钥或非对称公钥列表（最多 32 把，支持 HS/RS/PS/ES/EdDSA，多把须唯一 `kid`） |
| `auth.jwt.keys[].guard` | `null` | 单把密钥覆盖归属的 guard。不同 `issuer` 的密钥禁止共用同一 guard |

## 存储与生命周期

- [多实例](../../../docs/how-to/SCALING.md#进程内数据的判定)使用共享 Redis、Valkey 或数据库。Cookie 登录同时配置共享的 `session.backend`。进程内存和内存 SQLite 无法跨实例共享。
- Redis 后端（`RedisAuthStore` 与授权引擎 `RedisEntityStore`）统一支持单机、主备、Sentinel 和 Cluster 四类拓扑。`RedisAuthStore` 对前缀、命名空间与记录 ID 做 hash tag 转义：同一主体的索引键与互斥锁共用 `{sub:<sha256>}` 槽位，会话记录键按 ID 自由分片。批量读写与删除按连接拓扑选择方式：单次批量，或在 Cluster 上按槽位分组并发。释放锁与条件更新通过 `LuaScript` 执行，避免覆盖已撤销记录。`RedisEntityStore` 将存储级元数据归入 `{store:<prefix>}`，实体边键按 `{ent:<uid>}` 分片。
- SQL 通过 `kxed_auth_subjects` 串行处理同账户操作，凭据写入 `kxed_auth_records`。启动时检查现有表。缺列会报 `store_corrupt`，先备份并核对表结构，避免丢失会话和 PAT。
- 清理失败后，每秒执行一次健康检查。连续失败达到 `health_check_failure_threshold` 后暂停就绪，探测成功即恢复。
- 连接池耗尽时通过独立连接复查。独立连接正常则保持就绪，排查 `kxed_auth_store_pool_exhaustion_total`。

按 `kxed_auth_unavailable_total{reason}` 定位故障。

| `reason` | 触发条件 |
| --- | --- |
| `store_query` | 认证存储 SQL 或后端查询报错 |
| `store_timeout` | 认证存储操作超出 `operation_timeout`（同时按请求/后台计入 `kxed_auth_store_timeout_total`） |
| `store_poisoned` | `MemoryAuthStore` 内部互斥锁中毒 |
| `store_corrupt` | 存储记录字段损坏、不一致，或既有 SQL 表缺少当前版本必需列 |
| `foreign_guard` | 存储返回了属于其他 guard namespace 的记录 |
| `validator_timeout` / `validator_failed` | 应用 `AuthSessionValidator` 超时或返回错误 |
| `cookie_store` | Cookie 会话后端读写或改绑重试最终失败 |
| `cookie_unbound` / `session_layer_missing` | 未开启 `with_sessions()` 或请求管线缺少 `SessionPlugin` |
| `request_context_missing` | 请求缺少框架 `RequestContext` |
| `clock` / `entropy` | 系统时钟早于 Unix 纪元或操作系统随机源故障 |

## 指标与运维命令

| 指标 | 含义 |
| --- | --- |
| `kxed_auth_decisions_total{guard,outcome}` | HTTP 认证裁决计数，`outcome` 取 `authenticated`、`anonymous`、`unauthorized`、`conflict`、`bad_request`、`unavailable` |
| `kxed_auth_unavailable_total{reason}` | 按上表的 `reason` 细分的 503 次数 |
| `kxed_auth_store_timeout_total{guard,source}` | 认证存储超时次数，`source` 区分 `request` 与 `background` |
| `kxed_auth_renew_failure_total` | 异步活动续期写库失败次数，不影响当次请求放行 |
| `kxed_auth_store_pool_exhaustion_total` | 业务连接池满载、改由独立探测连接完成健康检查的次数 |
| `kxed_auth_observer_drop_total` | 认证事件异步队列满（1024 条）导致的丢弃次数 |
| `kxed_auth_login_limit_saturation_total{limit}` | 触发每账户登录上限（`account`）或两步验证上限（`two_factor`）的次数 |

`auth session list <subject>` 查看有效会话与来源设备。`auth session revoke <subject>` 默认让这个账户的全部记录下线，用 `--session`、`--device` 或 `--except` 可以缩小范围。`auth session prune` 分批清理过期记录。

## 应用责任

- Cookie 启用 `Secure`、`HttpOnly`。配置 [CSRF 防护](SESSION.md#csrf-token)和 WebSocket Origin 校验。
- 用 `ctx.auth_rate_limiter()?` 限制登录尝试。账户不存在时也要[执行密码计算](AUTH-SETUP.md#登录时升级哈希)。
- 改密或修改 TOTP 前先[确认密码](AUTH-SETUP.md#确认密码)，在同一事务内更换安全戳。

## 账户恢复与外部登录

账户恢复流程由应用定义。邮件重置密码可组合[一次性令牌](OTP.md)与[邮件](MAIL.md)。更新密码哈希和安全戳后，用 `RevokeScope::All` 撤销存量凭据。后台账户操作见 [Fly 账户命令](../../livecell/docs/FLY.md#账户运维命令)。

登录外部身份提供方、绑定和解绑账号见[第三方登录](OAUTH.md)。向客户端签发授权码、设备码和 OIDC 令牌见[授权服务器](OAUTH-PROVIDER.md)。
