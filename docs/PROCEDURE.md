# Procedure：类型化契约、REST 与 RPC

Procedure 是 kxed 编写业务接口的标准方式：在异步函数上标注 `#[query]`、`#[mutation]` 或 `#[subscription]`，同一份函数即可自动暴露为标准 REST 路由、`POST /_rpc/{name}`、WebSocket 多路复用 `/_rpc/ws`、JSON-RPC 2.0、Livecell、Tauri 桌面端 IPC、gRPC 与 AI MCP 工具。逐步实操教程见 [Procedure 入门](guide/02-procedures.md) 与 [流式 Procedure](guide/17-procedure-streams.md)。

## 1. 三个宏最小完整代码与调用方式

`Cargo.toml` 只需引入 `kxed`（`prelude` 已内置 `Validate` 校验派生与 `ToSchema` 文档派生，无需手写 `garde` 依赖）：

```toml
[dependencies]
kxed = "0.0.19-alpha"
```

下面一个单文件 `src/main.rs` 同时声明查询（`#[query]`）、写入（`#[mutation]`）与实时事件流订阅（`#[subscription]`）：

```rust,no_run
use kxed::prelude::*;

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct CreateOrder {
    #[garde(length(chars, min = 1, max = 64))]
    pub sku: String,
    pub note: Option<String>,
}

#[event]
#[derive(ToSchema)]
pub struct OrderEvent {
    pub id: i64,
    pub sku: String,
}

/// 1. 只读查询：同时挂载 GET /orders/{id} 与 POST /_rpc/orders.get
#[query(name = "orders.get", public, get = "/orders/{id}")]
pub async fn get_order(_ctx: &AppCtx, input: Id<i64>) -> Result<i64, AppErr> {
    Ok(input.into_inner())
}

/// 2. 写操作：同时挂载 POST /orders（返 201）与 POST /_rpc/orders.create（返 200）
#[mutation(name = "orders.create", public, post = "/orders", status = 201)]
pub async fn create_order(ctx: &AppCtx, input: CreateOrder) -> Result<OrderEvent, AppErr> {
    let created = OrderEvent { id: 1, sku: input.sku };
    let _ = ctx.broadcast("orders.1", OrderEvent { id: created.id, sku: created.sku.clone() }).await;
    Ok(created)
}

/// 3. 实时流订阅：同时挂载 GET /orders/{id}/events（SSE）与 /_rpc/ws 多路订阅
#[subscription(name = "orders.watch", public, get = "/orders/{id}/events")]
pub async fn watch_order(ctx: &AppCtx, input: Id<i64>) -> Result<Streamed<OrderEvent>, AppErr> {
    let stream = ctx.subscribe_topic(&format!("orders.{}", input.into_inner()))?.into_events::<OrderEvent>();
    Ok(Streamed::new(stream))
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().run().await
}
```

启动 `cargo run` 后，`App::new()` 内置的 `ProcedurePlugin` 自动开放三类客户端调用方式：

```bash
# 方式 A：标准 REST 路由（路径参数自动注入，status = 201 生效）
curl http://127.0.0.1:8080/orders/42
curl -i -X POST http://127.0.0.1:8080/orders -H 'content-type: application/json' -d '{"sku":"BOOK-1"}'

# 方式 B：统一 JSON RPC 入口（POST /_rpc/{name}）
curl -X POST http://127.0.0.1:8080/_rpc/orders.get -H 'content-type: application/json' -d '{"id":42}'
curl -X POST http://127.0.0.1:8080/_rpc/orders.create -H 'content-type: application/json' -d '{"sku":"BOOK-1"}'

# 方式 C：SSE 实时流订阅（也可通过 WebSocket 连 /_rpc/ws 多路复用订阅）
curl -N http://127.0.0.1:8080/orders/1/events
```

> [!TIP]
> 应用二进制同时自动内建 `./app rpc list`（列出契约与权限）、`./app rpc describe`（导出 JSON 契约描述）与 `./app routes`（查看全部 REST 投影路径）三条 CLI 命令。只有在处理第三方 Webhook 原始字节验签、multipart 文件上传、HTML 模板或自定义二进制协议帧时，才需要下探到原生协议层（`App::routes` / `App::ws`）。

## 2. 三个契约宏与全部宏参数速查

三个宏均从 `kxed::prelude::*` 导出，函数第 1 个参数固定为 `&AppCtx`，其后可跟可选记录绑定 `Found<E>` 与输入结构体 `I`，返回 `Result<O, AppErr>`：

| 契约宏 | 业务语义 | 允许的 REST 投影属性 | 幂等性 | 支持的传输入口 |
| --- | --- | --- | --- | --- |
| `#[query]` | 只读查询，返回单值或 `Streamed<T>` | `get = "/path"`；非流式可设 `status = 2xx`（默认 200） | 恒为幂等 | REST `GET`、`POST /_rpc/{name}`、`/_rpc/ws`、JSON-RPC 2.0、Livecell、Tauri、gRPC、MCP |
| `#[mutation]` | 写操作，返回单值、`()` 或 `Streamed<T>` | `post` / `put` / `patch` / `delete = "/path"`；可设 `status = 201` / `202` / `204` | 默认非幂等；标 `idempotent` 后允许客户端自动重试 | REST 写路由、`POST /_rpc/{name}`、`/_rpc/ws`、JSON-RPC 2.0、Livecell、Tauri、gRPC、MCP |
| `#[subscription]` | 持续推送 `Streamed<T>` 事件流 | `get = "/path"`（固定 200 `text/event-stream`，支持 `Last-Event-ID`） | 恒为幂等，断线自动重订 | REST `GET` SSE、`POST /_rpc/{name}` SSE、`/_rpc/ws`、Livecell、Tauri、gRPC 流 |

宏属性全部可选，按需组合：

| 宏参数 | 适用宏 | 用法与行为说明 |
| --- | --- | --- |
| `name = "orders.create"` | 全部 | 指定点分小写契约名；缺省取函数名，`task.`、`session.`、`upload.`、`auth.`、`ops.` 为框架保留前缀 |
| `public` | 全部 | 免登录匿名放行；与 `role`、`permission`、`can`、`recent_auth` 及跨进程执行位置互斥 |
| `internal` | 全部 | 仅限服务端内部 `ctx.call` / `ctx.system().call` 调用，外部访问返回与未知路径逐字节相同的 404 |
| `get` / `post` / `put` / `patch` / `delete` | 对应宏 | 暴露标准 REST 路由（以 `/` 开头，不可占用 `/_rpc` 或运维探针路径；冲突时 `config check` 与启动直接报错） |
| `status = 201` | `query`、`mutation` | 定制 REST 路由成功状态码（`/_rpc` 恒返 200）；`status = 204` 搭配 `Result<(), AppErr>` 输出空响应体 |
| `role = ".."`、`permission = ".."` | 全部 | 传列表 `["admin", "ops"]` 表示满足其一即可；同一属性重复写多次表示必须同时满足 |
| `can = "ship"` | 全部 | 对 `Found<E>` 查出的实体记录执行 `Policy` 对象级授权；签名含 `Found<E>` 时漏写 `can` 编译直接报错 |
| `rate_limit = QUOTA` | 全部 | 按已登录主体（匿名按客户端 IP 前缀）扣减 `RateQuota` 配额；进程内嵌套 `ctx.call` 不重复扣减 |
| `recent_auth = "15m"` | `query`、`mutation` | 敏感操作要求近期验证过密码，HTTP 端经 `X-Password-Confirmation` 头传确认令牌，缺失或过期返 403 `auth_password_confirmation_required` |
| `idempotent` | `mutation` | 声明写操作具备业务幂等性，允许生成的客户端在网络闪断时自动重试 |
| `group = "orders"` | `query`、`mutation` | 指定非空治理分组名，写入 `ProcedureDescriptor.governance` 供 MCP 治理检索按域筛选 |
| `risk = "low" \| "medium" \| "high"` | `query`、`mutation` | 标注风险等级（默认 `low`，对应 `ProcedureRisk`），MCP 治理模式对 `high` 风险自动提示先走演练 |
| `dry_run` | `query`、`mutation` | 声明支持演练预演（兼容别名 `supports_dry_run`，禁用于 `#[subscription]`）；函数体内调 `ctx.is_dry_run()` 判断是否跳过真实副作用 |
| `errors = [CODE, ..]` | 全部 | 声明业务错误码常量，自动写入 `_describe` 契约与 OpenAPI 响应 Schema |
| `dispatch` / `task(..)` / `resident(R, key = "..")` | `query`、`mutation` | 指定函数体跨进程执行位置（三者互斥，`task` 仅限非流式 `mutation`） |
| `topic`、`emits`、`snapshot`、`delivery` | `subscription` | 声明订阅主题模板（如 `"order.{id}"`）、事件名覆盖、首帧快照函数与投递语义（省略为有序，可选 `"lossy"` 或 `"reliable"`） |

REST 路由输入合成与操作审计遵循三条自动化规则：

- **URL 路径占位符优先注入**：`{id}` 等路径段先经严格 UTF-8 百分号解码（非法序列返 400 `invalid_request_path`），再按字段类型转换并注入同名顶层字段（或 `Found<E>` 的主键），覆盖同名 Query 或 Body 字段；可通过 `ctx.route_url("orders.get", &[("id", "7")])` 反查路径。
- **无请求体自动按 `{}` 解码**：`GET` / `DELETE`（及空体写请求）遇到字段全为 `Option<T>` 或 `#[serde(default)]` 的输入结构体时自动按 `{}` 解码；`GET` 非路径参数仅限标量或标量数组（复杂过滤对象或 `ListInput` 请走 `POST /_rpc/{name}`）。
- **审计自动继承调用者身份**：宏上无需写额外审计参数；函数体内读写标有 `#[kxed::audit]` 的 SeaORM 实体或调用 `audit::record` 时，框架自动将当前登录者 `Actor` 写入审计列与 `kxed_audit_log`（见 [审计字段](AUDIT.md)）。

## 3. 参数校验、`Found<E>` 记录绑定与 `Policy` 对象级授权

启用任一 `seaorm-*` 与 `auth` feature 后，Procedure 在进入函数体前自动串起结构校验、数据库单行加载与细粒度对象授权：

<!-- 不编译：依赖 seaorm-* 与 auth feature，展示 Validate + Found<Entity> + Policy 完整配合 -->
```rust,ignore
use kxed::identity::Identity;
use kxed::plugins::seaorm::{audit, Found};
use kxed::prelude::*;

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct ShipNote {
    #[garde(length(chars, min = 1, max = 120))]
    pub tracking_no: String,
}

pub struct OrderPolicy;

impl Policy<order::Model> for OrderPolicy {
    async fn check(&self, who: &Identity, grants: &Grants, action: &str, row: &order::Model) -> Decision {
        match action {
            "view" => (grants.has_role("admin") || row.buyer_id.to_string() == who.subject()).into(),
            "ship" => grants.has_role("admin").into(),
            _ => Decision::Deny,
        }
    }
}

/// 同时传入 Found<order::Entity> 记录绑定与 ShipNote 校验载荷（对应调用侧 WithId<i64, ShipNote>）
#[mutation(
    name = "orders.ship",
    post = "/orders/{id}/ship",
    status = 204,
    role = ["admin", "member"],
    can = "ship"
)]
pub async fn ship_order(ctx: &AppCtx, found: Found<order::Entity>, input: ShipNote) -> Result<(), AppErr> {
    save_tracking(ctx.db()?.as_ref(), found.id, &input.tracking_no, audit::now()).await?;
    Ok(())
}
```

在 `App::new().policy::<order::Model>(OrderPolicy)` 注册策略后，上述声明自动获得三层保障：

- **零样板 `Validate`**：标了 `#[garde(..)]` 的字段在查库前先行校验，违规直接返回 `422 validation_failed` 并附带 `fields` 明细；未标规则的字段默认放行，无需手写 `#[garde(skip)]`。
- **`Found<E>` 自动隔离租户与软删除**：按主键查单行时自动拼入 `#[tenant]` 当前租户条件与 `deleted_at IS NULL` 软删除条件，记录不存在直接返回 `404`。
- **防主键枚举的 `Policy` 裁决**：框架先核对调用者对该记录是否有 `"view"` 权限，连查看权限都没有时统一返回与记录不存在完全一致的 `404`；有查看权但缺目标动作权限（如 `"ship"`）才返回 `403`。

## 4. 固定 8 步执行流水线

<a id="4-固定-8-步流水线与宏属性速查"></a>

无论请求来自 REST、`/_rpc`、`/_rpc/ws`、gRPC、MCP 还是进程内 `ctx.call`，每次调用都严格穿过同一条 8 步流水线，任一步未通过即刻中止：

```mermaid
flowchart TB
    s1["第 1 步：解析调用身份（未登录/失效 401 · 认证存储故障 503）"] --> s2["第 2 步：检查暴露面（internal 对外隐藏返 404）"]
    s2 --> s3["第 3 步：校验 role 与 permission（不满足返 403）"]
    s3 --> s4["第 4 步：核对 recent_auth 密码确认（403）与 rate_limit 配额（429）"]
    s4 --> s5["第 5 步：执行 Validate 字段校验（422）与 UploadRef 上传令牌核对"]
    s5 --> s6["第 6 步：加载 Found<E> 数据库记录（带租户与软删除过滤，无记录 404）"]
    s6 --> s7["第 7 步：执行 Policy 对象级授权（无 view 返 404 · 无目标动作返 403）"]
    s7 --> s8["第 8 步：在本机或 dispatch / task / resident 目标节点执行函数体"]
```

宏在编译期将原函数重写为实现 `kxed::procedure::Procedure` 的同名单元结构体，禁止外部直接调裸函数绕过安全检查（注意同一作用域内的局部变量不要与该 procedure 函数重名，以免触发 `E0308`）。在服务端其他 handler、Task 或 Cron 中复用逻辑时，统一通过 `ctx.call` 调用：

<!-- 不编译：示意进程内沿用当前用户身份与后台系统身份调用 Procedure -->
```rust,ignore
// 1. 沿用当前登录用户身份，重跑完整 8 步鉴权、校验与 Policy：
ctx.call(get_order, Id::new(order_id)).await?;

// 2. 目标同时含 Found<E> 与输入结构体时，用 WithId 组合主键与载荷：
ctx.call(ship_order, WithId::new(order_id, ShipNote { tracking_no: "SF1001".into() })).await?;

// 3. 在后台 Task / Cron 中以系统身份调用 internal 契约（多租户实体链式加 .for_tenant(tenant)）：
ctx.system().call(close_expired_orders, ()).await?;
```

### 契约治理属性与演练上下文

给 `#[query]` 或 `#[mutation]` 标注 `group`、`risk` 与 `dry_run` 后，元数据写入 `ProcedureDescriptor.governance`（`ProcedureGovernance`）并透出到契约描述与 MCP 治理目录。函数体内可直接调用 `ctx.is_dry_run()` 判断是否处于演练模式以跳过真实落库或外部副作用，嵌套 `ctx.call` 会自动继承当前请求的演练标志与乐观锁预期版本（也可在 `CallRequest` / `Caller` 上显式覆盖）。

<!-- 不编译：示意标注治理属性并在函数体内经 ctx.is_dry_run() 返回预演结果 -->
```rust,ignore
#[mutation(
    name = "orders.refund",
    post = "/orders/{id}/refund",
    role = "admin",
    group = "orders",
    risk = "high",
    dry_run
)]
pub async fn refund_order(ctx: &AppCtx, input: Id<i64>) -> Result<String, AppErr> {
    if ctx.is_dry_run() {
        return Ok(format!("dry-run refund for order {}", input.into_inner()));
    }
    Ok(format!("refunded order {}", input.into_inner()))
}
```

精确的传输层边界与错误码合同见 [SPEC 第 4 节](SPEC.md#4-入站执行模型)。

## 5. OpenAPI、多端客户端、gRPC、JSON-RPC、MCP 与桌面端 IPC

所有对外 Procedure 共用 `./app rpc describe > server.json` 导出的同一份结构化契约，零手工同步派生全部外围生态：

| 集成目标 | 开启 Feature 与插件 | 用法说明与文档入口 |
| --- | --- | --- |
| OpenAPI 3.1 文档 | `openapi` + `OpenApiPlugin::new()` | 自动将全部对外 REST 路由（含路径参数、Query、请求体与 `status`）及 `/_rpc` 收录进 `/openapi.json`，见 [OpenAPI 插件](../crates/plugins/docs/OPENAPI.md) |
| TypeScript / Web 客户端 | `rpc-ts` | 运行 `./app rpc ts server.json src/rpc.ts` 生成零依赖强类型客户端（支持 Fetch、`/_rpc/ws` 实时流与 Tauri IPC），或浏览器直引 `/_rpc/_client.js`，见 [TypeScript 客户端生成](../crates/plugins/docs/RPC-TS.md) |
| Java 21 客户端 | `rpc-java` | 运行 `./app rpc java` 生成基于标准库 `HttpClient` 与 `Record` 的单文件强类型客户端，见 [Java 客户端生成](../crates/plugins/docs/RPC-JAVA.md) |
| PHP 8.2 客户端 | `rpc-php` | 运行 `./app rpc php` 生成基于 `readonly class` 与 `ext-curl` 的单文件客户端，见 [PHP 客户端生成](../crates/plugins/docs/RPC-PHP.md) |
| gRPC 服务与 `.proto` | `rpc-grpc` + `GrpcProceduresPlugin::new()` | 自动挂载 `POST /kxed.rpc.Kxed/{Method}`（含服务端流订阅）并导出 `.proto` 定义，见 [Procedure 的 gRPC 导出](../crates/plugins/docs/RPC-GRPC.md) |
| JSON-RPC 2.0 双向桥接 | `rpc-jsonrpc` + `JsonRpcPlugin::new()` | 默认挂载 `POST /jsonrpc`（支持单条/批量、Notification、方法别名与前缀映射），复用固定 8 步流水线；另开 `http-client` 可用 `JsonRpcClient` 发起带 SSRF 防护的出站调用，见 [JSON-RPC 2.0 桥接](../crates/plugins/docs/RPC-JSONRPC.md) |
| AI MCP 工具服务与治理模式 | `rpc-mcp` + `McpPlugin::new()` | 在 `POST /mcp` 暴露平铺工具列表，或切至 `.with_governance_mode()` / `McpGovernanceConfig` 收敛为 `search_tools` 与 `execute_tools` 双元工具，按调用者权限过滤、高危 `risk = "high"` 引导 `dry_run` 并支持批量调用，见 [Procedure 的 MCP 工具导出](../crates/plugins/docs/RPC-MCP.md) |
| Tauri 2 桌面端 IPC | `kxed-tauri` + `procedure-client` | 桌面进程内嵌运行 kxed，前端同一套 TS 调用按 `rpc.local` 与 `rpc.remote` 透明分流本机能力与云端接口，见 [Tauri 桌面端集成](../desktop/README.md) |

生成的 TypeScript 客户端直接按点分命名空间提供完整类型推导与异步迭代器订阅：

```ts
import { createRpc, wsTransport } from './rpc'

const rpc = createRpc({ transport: wsTransport('ws://127.0.0.1:8080/_rpc/ws', { token: () => bearerToken }) })
const created = await rpc.orders.create({ sku: 'BOOK-1', note: null })
for await (const event of rpc.orders.watch({ id: created.id })) {
  console.log(event.sku)
}
```
