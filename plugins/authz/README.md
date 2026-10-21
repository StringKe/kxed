# kxed-plugin-authz

`kxed-plugin-authz` 是官方 domain RBAC authorization plugin，提供 default deny、deny override 与 HTTP authorization stage。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-auth = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-authz = { git = "https://github.com/StringKe/kxed.git" }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../README.md#快速开始)。

`AuthorizationPlugin` 依赖 `AuthPlugin` 提供的 authentication capability。应用可直接依赖两个 package，或通过 `kxed::plugins::authz` 便利 re-export 使用。

## Config

`authorization` 是 default deny typed section：

| key | default | contract |
|---|---:|---|
| `policies` | `[]` | 最多 8192 条 identity、role 或 permission policy |
| `grouping` | `[]` | 最多 8192 条 domain role membership |
| `public_paths` | `[]` | 公开例外的 path rule |
| `protected_paths` | `[]` | 保护覆盖的 path rule |

public 与 protected path 合计最多 128 条。principal、domain、object、action 和 path 都有固定 byte 上限；同一 policy key 的 duplicate 或 allow/deny conflict、非法 method 和 wildcard object 在 startup 前拒绝。不同 key 的重叠 policy 可以共存，运行时由 deny effect 覆盖 allow。

path rule 一律按段边界前缀匹配，覆盖自身与全部下级路径：`public_paths = ["/api/health"]` 同时公开 `/api/health/debug`。path rule 没有精确匹配形式，只针对单个路径的授权用 `object_match = "exact"` 的 policy 表达。exact policy `/x` 同时覆盖尾斜杠形式 `/x/`，不覆盖 `/x/y`。

path rule 与 policy object 按 percent-decode 后的请求路径匹配，与 axum 路由参数和静态文件服务看到的路径一致；配置写解码后的形式，合法性由 `kxed_core::is_path_rule` 判定，完整规则见 [认证合同](../../docs/AUTH.md#身份合同)。请求路径中 `%3F`、`%23` 解码出的 `?`、`#` 只是段内字符，由父前缀规则裁决，例如 `/docs` prefix 覆盖 `/docs/a%3Fb`，但不覆盖同级的 `/docs%3Fx`。

## 多用户体系

policy 与 grouping 可写 `guard`，缺省为 `auth.default_guard`，与显式写默认 guard 等价，duplicate 与 conflict 按解析后的 guard 判定。每个有 policy 的 guard 编译成独立的策略索引，一个 guard 的 subject、角色和 policy 不影响其他 guard。身份所属 guard 没有任何 policy 时拒绝；grouping 引用没有 policy 的 guard 会使启动失败。使用 `AuthPlugin` 时，policy 或 grouping 引用未声明的 guard 会使启动失败。

| principal | 匹配条件 |
| --- | --- |
| `{ kind = "identity", name }` | 身份 subject 等于 name |
| `{ kind = "role", name }` | grouping 在该 domain 直接或经角色链给出该角色，或该 guard 的 `GuardAccess` 返回该角色；name 与身份 subject 相同时 grouping 给出的角色不匹配，`GuardAccess` 给出的角色仍匹配 |
| `{ kind = "permission", name }` | 该 guard 的 `GuardAccess` 返回的权限覆盖 name，通配规则见 [认证合同](../../docs/AUTH.md#角色与权限) |

permission 的 name 不能含 `*`。domain 取身份的 tenant。policy 的 `domain = "*"` 匹配任意 tenant，也匹配没有 tenant 的身份；没有 tenant 的身份只受这类 policy 约束。grouping 必须写具体 domain。

有状态 token 签发时的 abilities 是账户权限的上限。使用 `AuthPlugin` 时，裁决先按 `AuthGuards::token_scope` 取得身份的范围：

| 身份 | 裁决 |
| --- | --- |
| session、JWT、abilities 含 `*` 的 token | 与账户相同 |
| abilities 不含 `*` 的 token | 只有 permission policy 的 allow 生效，且该 permission 必须同时被 `GuardAccess` 的权限与 abilities 覆盖（覆盖规则同权限通配，ability 可写 `report.*`）；identity 与 role policy 的 allow 不生效；全部 deny 照常生效；abilities 为空的 token 只能访问 public path |
| 认证记录已撤销或与身份不符 | 拒绝 |

认证记录读取失败与 `GuardAccess` 故障一样返回带 `Retry-After: 1` 的 503。同一上限也作用于 `GuardAccessRegistry`：`AuthPlugin` 为有认证记录存储的 guard 注册的来源对受限 token 只返回交集权限、不返回角色，`AppCtx::require_role` 与 `require_permission` 因此按同一上限裁决。其他认证 plugin 提供身份时没有 `AuthGuards`，裁决不区分身份方式。

```toml
[[policies]]
guard = "admin"
principal = { kind = "permission", name = "report.view" }
domain = "*"
object = "/admin/reports"
object_match = "prefix"
action = "GET"
effect = "allow"
```

## HTTP graph 与 service

Plugin 要求 `AuthCapability`，在 singleton `HttpStage::Authorization` 注册一次 transform，同时覆盖 HTTP 和 WebSocket upgrade graph。请求路径含编码的 `/`、`.` 或 `..` 段、中间空段、残缺转义或解码后不是 UTF-8 时无法唯一解释，返回 400。其余请求的结局：

- public path 直接继续。
- 缺少 primary guard 的 identity 返回 401，但 AuthPlugin 因该 guard 的认证存储故障标记了不可用时返回带 `Retry-After: 1` 的 503 并计入 `unavailable`。
- policy 拒绝返回 403。
- `GuardAccess` 故障或在 `GuardAccessRegistry` 登记的期限内未返回时返回带 `Retry-After: 1` 的 503（AuthPlugin 登记该 guard 的 `auth.stateful.operation_timeout`，`auth.guards.<guard>.stateful` 覆盖时取覆盖值）。
- `GuardAccess` 返回的角色或权限不符合 `Grants::new` 约束时返回 500 `authorization_invalid_grants`，不带 `Retry-After`。

warn 日志记录 guard、故障类别、`timed_out`（超过登记期限为 true，来源返回错误为 false）、本次耗时 `elapsed_ms`（整数毫秒）与上一条日志之后省略的次数 `suppressed`，每个 guard 每 10 秒至多一条，逐请求次数看 `unavailable` 计数。handler 调用 `authorize_path` 或 `allows_path` 取 grants 使用同一期限，超时得到 `GrantsUnavailable`。

start 发布 `AuthorizationService`。handler 和第三方 plugin 可从 `RequestContext` 或 `AppState` 取得 service，并调用 `authorize_path(identity, path, method).await?`：拒绝时返回 `AuthorizationError::Forbidden`，转成 403 `forbidden`；要按结果分支时调用 `allows_path(identity, path, method).await?`，它返回 `Result<bool, AuthorizationError>`，拒绝时为 `Ok(false)`，`InvalidRequest` 与取 grants 的故障仍走 `Err`。两者的裁决相同；path 按 URL path 形式传入，与 HTTP layer 同样先解码再裁决，含字面 `?` 或 `#`（即带了 query 或 fragment）或无法唯一解码时返回 `InvalidRequest`。这两个方法按路由策略裁决；按业务对象裁决（作者本人才能改）用 Policy 与 `ctx.authorize(action, &resource)`，写法见 `docs/AUTH.md` 的「对象级授权」。

action 必须是大写 HTTP method，policy 中的 `*` 不能作为请求 action。axum 用 GET handler 响应没有单独注册的 HEAD，所以 `HEAD` 请求同时匹配 action 为 `GET` 和 `HEAD` 的 policy：deny GET 也拒绝 HEAD，allow GET 也放行 HEAD；action 为 `HEAD` 的 policy 不影响 GET。身份所属 guard 有 role 或 permission policy 并注册了 `GuardAccess` 时，每次裁决都调用它取角色与权限；只有 identity policy 的 guard 不调用。

每个 guard 的 policy 在 startup 按 principal 与 object 建索引。一次裁决只查身份的 subject、grouping 角色、`GuardAccess` 角色与权限对应的条目，在请求路径本身、`/` 和每个 `/` 前的前缀上查找，不遍历其他 principal 的 policy，也不按请求缓存结果；因此请求路径是否出现过不影响耗时。读路径只读不可变索引，没有锁。

start 同时发布 `AuthorizationMetrics`，按 guard 统计 HTTP authorization stage 的每次非公开请求裁决为 `kxed_authz_decisions_total{guard,outcome}`：`allow` 放行，`deny` 是 policy 拒绝的 403，以及 `GuardAccess` 返回的 grants 不合规而返回的 500，`unauthorized` 是没有身份的 401，`bad_request` 是路径无法唯一解码的 400，或 object、action 不合法而返回的 403，`unavailable` 是 `GuardAccess` 故障、primary guard 认证存储故障或请求上下文缺失导致的 503。没有身份的请求记在默认 guard 下，认证存储故障记在 primary guard 下；路径无法解码时在 public path 判定之前计数，可解码的 public path 与 handler 直接调用 `authorize_path`、`allows_path` 不计数。启动时已知的 guard（`AuthGuards` 声明的 guard、有 policy 的 guard 与默认 guard）每个 outcome 都从 0 输出，其他认证实现给出的新 guard 在首次裁决后出现。`decisions_total(guard, outcome)` 读单个计数；启用 kxed facade 的 `authz` feature 时固定 renderer 把 `render_metrics()` 写进 `/metrics`。

policy 在 startup 编译后保持不可变。动态 policy storage、watcher、OIDC、租户数据隔离和业务对象加载不属于这个 package。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-authz --open` 生成。
