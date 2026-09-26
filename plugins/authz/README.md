# kxed-plugin-authz

`kxed-plugin-authz` 是基于 Casbin cached domain RBAC 的官方 authorization plugin，提供 default deny、deny override 与 HTTP authorization stage。

```toml
[dependencies]
kxed-core = "0.1"
kxed-plugin-auth = "0.1"
kxed-plugin-authz = "0.1"
```

`AuthorizationPlugin` 依赖 `AuthPlugin` 提供的 authentication capability。应用可直接依赖两个 package，或通过 `kxed::plugins::authz` 便利 re-export 使用。

## Config

`authorization` 是 default deny typed section：

| key | default | contract |
|---|---:|---|
| `cache_capacity` | `4096` | `64..=65536` decisions |
| `policies` | `[]` | 最多 8192 条 identity、role 或 permission policy |
| `grouping` | `[]` | 最多 8192 条 domain role membership |
| `public_paths` | `[]` | literal 或 prefix path rule 的公开例外 |
| `protected_paths` | `[]` | literal 或 prefix path rule 的保护覆盖 |

public 与 protected path 合计最多 128 条。principal、domain、object、action 和 path 都有固定 byte 上限；同一 policy key 的 duplicate 或 allow/deny conflict、非法 method 和 wildcard object 在 startup 前拒绝。不同 key 的重叠 policy 可以共存，运行时由 deny effect 覆盖 allow。

## 多用户体系

policy 与 grouping 可写 `guard`，缺省为 `auth.default_guard`。每个 guard 编译成独立的 enforcer，一个 guard 的 subject、角色和 policy 不影响其他 guard。身份所属 guard 没有任何 policy 时拒绝。使用 `AuthPlugin` 时，policy 或 grouping 引用未声明的 guard 会使启动失败。

| principal | 匹配条件 |
| --- | --- |
| `{ kind = "identity", name }` | 身份 subject 等于 name |
| `{ kind = "role", name }` | grouping 在该 domain 给出该角色，或该 guard 的 `GuardAccess` 返回该角色 |
| `{ kind = "permission", name }` | 该 guard 的 `GuardAccess` 返回的权限覆盖 name，通配规则见 [认证合同](../../docs/AUTH.md#角色与权限) |

permission 的 name 不能含 `*`。domain 取身份的 tenant。policy 的 `domain = "*"` 匹配任意 tenant，也匹配没有 tenant 的身份；没有 tenant 的身份只受这类 policy 约束。grouping 必须写具体 domain。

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

Plugin 要求 `AuthCapability`，在 singleton `HttpStage::Authorization` 注册一次 transform，同时覆盖 HTTP 和 WebSocket upgrade graph。public path 直接继续；缺少 primary guard 的 identity 返回 401，policy 拒绝返回 403，engine 或 `GuardAccess` 故障返回 503。

start 发布 `AuthorizationService`。handler 和第三方 plugin 可从 `RequestContext` 或 `AppState` 取得 service，并调用 `authorize(identity, object, action).await`；action 必须是大写 HTTP method，policy 中的 `*` 不能作为请求 action。身份所属 guard 注册了 `GuardAccess` 时，每次裁决都调用它取角色与权限。Casbin `CachedEnforcer` 自身提供同步并发 cache，热路径不再叠加外层 framework lock，也不重建 policy engine。

policy 在 startup 编译后保持不可变。动态 policy storage、watcher、OIDC、租户数据隔离和业务对象加载不属于这个 package。

API 文档：https://docs.rs/kxed-plugin-authz
