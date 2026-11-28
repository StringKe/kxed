# 授权（kxed-plugin-authz）

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

按 guard 与租户（domain）隔离的 HTTP 路径级 RBAC 插件，默认拒绝未显式放行的请求（default deny），并支持 `deny` 规则优先覆盖 `allow`。实战步骤见 [认证与授权教程](../../docs/guide/13-auth.md)。

## 快速接入

在 `Cargo.toml` 开启主包 `kxed` 的 `authz` 特性（自动隐含 `auth`；独立组装时可直接依赖 `kxed-plugin-authz = "0.0.1-alpha"`）：

```toml
[dependencies]
kxed = { version = "0.0.1-alpha", features = ["authz", "seaorm-sqlite"] }
```

在应用配置文件中编写路径授权策略：

```toml
[authorization]
public_paths = ["/api/public"]

[[authorization.policies]]
principal = { kind = "permission", name = "report.publish" }
domain = "*"
object = "/admin/reports"
object_match = "prefix"
action = "POST"
effect = "allow"
```

在应用中同时注册 `AuthPlugin` 与 `AuthorizationPlugin`：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::auth::AuthPlugin;
use kxed::plugins::authz::AuthorizationPlugin;
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::prelude::*;

#[query(name = "health.ping", public, get = "/api/ping")]
pub async fn ping(_ctx: &AppCtx) -> Result<&'static str, AppErr> {
    Ok("ok")
}

#[mutation(name = "reports.publish", permission = "report.publish", post = "/admin/reports")]
pub async fn publish_report(_ctx: &AppCtx) -> Result<(), AppErr> {
    Ok(())
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SeaOrmPlugin::new())
        .plugin(AuthPlugin::new().with_accounts())
        .plugin(AuthorizationPlugin::new())
        .run()
        .await
}
```

外层路径授权与业务契约授权的协作关系：

- **路径级 `AuthorizationPlugin`**：挂载在 `HttpStage::Authorization`，按 URL 路径与大写 HTTP 方法统一守护原生路由、静态文件子树与 WebSocket 升级请求，并注册 `ProcedureAuthorizer` 让 WebSocket、MCP、gRPC、TCP 与 UDP 等非 HTTP 传输调用 Procedure 时同步执行 `POST /_rpc/{name}` 的路径策略与 `deny` 规则。
- **契约级 Procedure 属性**：`#[query]` / `#[mutation]` 上的 `role`、`permission` 与 `can` 在 8 步流水线内执行，跨 REST、`/_rpc`、WebSocket、Livecell、gRPC、MCP 与 `ctx.call` 一致生效；标注 `public` 的 Procedure 在两层同步自动放行，无需重复写入 `public_paths`。

## 核心用法

### 路径规则与手工裁决

- **前缀与精确匹配**：`public_paths` 与 `protected_paths` 按路径段边界前缀匹配（`/api/health` 覆盖 `/api/health/debug`，`protected_paths` 可在公开前缀下重新收紧子路径）；单路径精细控制使用 `object_match = "exact"` 的策略规则（`/x` 同时匹配 `/x/`，不匹配 `/x/y`）。
- **`HEAD` 自动跟随 `GET`**：`action` 必须写大写 HTTP 方法；`HEAD` 请求同时匹配 `GET` 与 `HEAD` 策略（允许或拒绝 `GET` 同步作用于 `HEAD`）。
- **在代码中手工裁决路径**：插件启动后发布 `AuthorizationService`，handler 可调用 `service.authorize_path(identity, path, "GET").await?`（拒绝转 403 `forbidden`）或 `allows_path(identity, path, "GET").await?`（返回 `Result<bool, AuthorizationError>`）。针对单行业务数据的权限校验请使用 `Policy` 与 `ctx.authorize`，见 [对象级授权](../auth/docs/AUTH.md#对象级授权)。

### 多用户体系

策略与角色归组（`grouping`）均支持指定 `guard`（省略时取 `auth.default_guard`），各 guard 独立编译为不可变内存索引，互不干扰：

| `principal` 写法 | 匹配条件 |
| --- | --- |
| `{ kind = "identity", name }` | 当前身份的 `subject` 等于 `name` |
| `{ kind = "role", name }` | `grouping` 在当前租户 `domain` 直接或传递赋予该角色，或该 guard 的 `GuardAccess` 返回该角色（`name` 与 `subject` 同名时不走 `grouping` 自环） |
| `{ kind = "permission", name }` | 该 guard 的 `GuardAccess` 返回的权限覆盖 `name`（策略 `name` 本身不含 `*`，通配规则见 [认证合同的角色与权限](../auth/docs/AUTH.md#角色与权限)） |

```toml
[[authorization.policies]]
guard = "admin"
principal = { kind = "permission", name = "report.view" }
domain = "*"
object = "/admin/reports"
object_match = "prefix"
action = "GET"
effect = "allow"
```

多租户 `domain` 与受限 token 约束：

- **租户域匹配**：策略的 `domain` 对应 `Identity::tenant()`；`domain = "*"` 同时匹配任意租户与无租户身份，无租户身份仅受 `domain = "*"` 策略裁决；`grouping` 规则必须填写具体租户名。
- **受限 Token 自动收窄**：配合 `AuthPlugin` 时先按 `AuthGuards::token_scope` 检查令牌范围：不含 `"*"` 的受限 token 只有交集内的 `permission` allow 策略生效，`identity` 与 `role` allow 不生效，`deny` 规则照常优先拦截（详见 [认证合同](../auth/docs/AUTH.md#签发与使用)）。

## Config

`authorization` 配置段在启动与 `config check` 预检期做完整静态校验（重复规则、同键 allow/deny 冲突、通配 `object`、非法方法或引用未声明 guard 均拒绝启动）：

| key | default | contract |
|---|---:|---|
| `policies` | `[]` | 授权策略列表，最多 8192 条 `identity`、`role` 或 `permission` 规则 |
| `grouping` | `[]` | 租户内角色继承关系列表，最多 8192 条 |
| `public_paths` | `[]` | 匿名或公开放行的路径前缀（与 `protected_paths` 合计最多 128 条） |
| `protected_paths` | `[]` | 在公开前缀下恢复授权检查的子路径前缀 |

所有路径规则均按 URL 解码后的规范路径匹配，语法约束见 [认证合同的身份合同](../auth/docs/AUTH.md#身份合同)。

## HTTP graph 与 service

插件要求 `AuthCapability`，在 `HttpStage::Authorization` 同时守护 HTTP 与 WebSocket 升级图，运行时只读无锁索引（单次裁决仅查找当前主体与路径各级前缀，耗时与策略总数无关）：

| 请求情形 | 响应与状态码 | `kxed_authz_decisions_total{guard,outcome}` |
| --- | --- | --- |
| 命中公开路径或未被收紧的 `public` Procedure | 直接放行 | 不计入非公开裁决指标 |
| 命中 `allow` 策略且未被任何 `deny` 规则覆盖 | 放行 | `allow` |
| 未命中任何 `allow`、命中 `deny` 或 guard 未配任何策略 | 403 `forbidden` | `deny` |
| `GuardAccess` 返回的角色/权限违反命名约束 | 500 `authorization_invalid_grants` | `deny` |
| 请求缺少 primary guard 身份 | 401 `unauthorized` | `unauthorized`（记入默认 guard） |
| 请求路径含编码 `/`、`.` / `..` 段或非法转义 | 400 `invalid_request_path` | `bad_request` |
| 认证存储不可用，或 `GuardAccess` 报错/超出 `operation_timeout` | 503（带 `Retry-After: 1`，每 guard 10s 限频 warn） | `unavailable` |

开启主包 `authz` feature 后，`AuthorizationMetrics::render_metrics()` 自动汇总进 `/metrics`，已知 guard 的全部 `outcome` 均从 0 初始化输出。
