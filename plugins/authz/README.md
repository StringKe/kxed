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
| `policies` | `[]` | 最多 8192 条 identity 或 role policy |
| `grouping` | `[]` | 最多 8192 条 domain role membership |
| `public_paths` | `[]` | literal 或 prefix path rule 的公开例外 |
| `protected_paths` | `[]` | literal 或 prefix path rule 的保护覆盖 |

public 与 protected path 合计最多 128 条。principal、domain、object、action 和 path 都有固定 byte 上限；同一 policy key 的 duplicate 或 allow/deny conflict、非法 method 和 wildcard object 在 startup 前拒绝。不同 key 的重叠 policy 可以共存，运行时由 deny effect 覆盖 allow。

## HTTP graph 与 service

Plugin 要求 `AuthCapability`，在 singleton `HttpStage::Authorization` 注册一次 transform，同时覆盖 HTTP 和 WebSocket upgrade graph。public path 直接继续；缺少 identity 返回 401，policy 拒绝返回 403，engine failure 返回 503。

start 发布 `AuthorizationService`。handler 和第三方 plugin 可从 `RequestContext` 或 `AppState` 取得 service，并调用 `authorize(identity, object, action)`；action 必须是大写 HTTP method，policy 中的 `*` 不能作为请求 action。Casbin `CachedEnforcer` 自身提供同步并发 cache，热路径不再叠加外层 framework lock，也不重建 policy engine。

policy 在 startup 编译后保持不可变。动态 policy storage、watcher、OIDC、租户数据隔离和业务对象加载不属于这个 package。

API 文档：https://docs.rs/kxed-plugin-authz
