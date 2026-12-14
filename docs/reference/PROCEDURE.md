# Procedure 宏与调用规则

用 `#[query]` 读数据，`#[mutation]` 写数据，`#[subscription]` 持续接收事件。声明路径后，同一函数可通过 REST 和 RPC 调用。其他传输需要额外的插件。

[完整工程](../guide/02-procedures.md) · [流式请求](../guide/17-procedure-streams.md) · [RPC 协议](SPEC.md#42-对外传输-_rpc)

## 1. 调用方式

以 `#[query(name = "notes.count", public, get = "/")]` 为例。以下两种请求都调用 `notes.count`。

```bash
curl -fsS -w '\n' http://127.0.0.1:8080/
curl -fsS -w '\n' -H 'Content-Type: application/json' -d '{}' http://127.0.0.1:8080/_rpc/notes.count
```

用 `./app rpc list` 查名称，`./app routes` 查 HTTP 路径。运行方法见[快速开始](../../README.md#快速开始)。

## 2. 宏参数

第一个参数为 `&AppCtx`，其后按需接收 `Found<E>` 和输入结构体。返回类型为 `Result<O, AppErr>`。

| 契约宏 | 业务语义 | 允许的 REST 投影属性 | 幂等性 | 支持的传输入口 |
| --- | --- | --- | --- | --- |
| `#[query]` | 只读查询，返回单值或 `Streamed<T>` | `get = "/path"`；非流式可设 `status = 2xx`（默认 200） | 恒为幂等 | REST `GET`、`POST /_rpc/{name}`、`/_rpc/ws`、JSON-RPC 2.0、Livecell、gRPC、MCP |
| `#[mutation]` | 写操作，返回单值、`()` 或 `Streamed<T>` | `post` / `put` / `patch` / `delete = "/path"`；可设 `status = 201` / `202` / `204` | 默认非幂等；标 `idempotent` 后允许客户端自动重试 | REST 写路由、`POST /_rpc/{name}`、`/_rpc/ws`、JSON-RPC 2.0、Livecell、gRPC、MCP |
| `#[subscription]` | 持续推送 `Streamed<T>` 事件流 | `get = "/path"`（固定 200 `text/event-stream`，支持 `Last-Event-ID`） | 恒为幂等，断线自动重订 | REST `GET` SSE、`POST /_rpc/{name}` SSE、`/_rpc/ws`、Livecell、gRPC 流 |

宏属性全部可选，按需组合：

| 宏参数 | 适用宏 | 用法与行为说明 |
| --- | --- | --- |
| `name = "orders.create"` | 全部 | 指定点分小写契约名；缺省取函数名，`task.`、`session.`、`upload.`、`auth.`、`ops.` 为框架保留前缀 |
| `public` | 全部 | 免登录匿名放行；与 `role`、`permission`、`can`、`recent_auth` 及跨进程执行位置互斥 |
| `internal` | 全部 | 仅限服务端内部 `ctx.call` / `ctx.system().call` 调用，外部访问返回与未知路径逐字节相同的 404 |
| `get` / `post` / `put` / `patch` / `delete` | 对应宏 | 暴露标准 REST 路由（以 `/` 开头，不可占用 `/_rpc` 或运维探针路径；冲突时 `config check` 与启动直接报错） |
| `status = 201` | `query`、`mutation` | 定制 REST 路由成功状态码（`/_rpc` 恒返 200）；`status = 204` 搭配 `Result<(), AppErr>` 输出空响应体 |
| `role = ".."`、`permission = ".."` | 全部 | 传列表 `["admin", "ops"]` 表示满足其一即可；同一属性重复写多次表示必须同时满足 |
| `can = "ship"` | 全部 | 对 `Found<E>` 查出的实体记录执行资源授权；签名含 `Found<E>` 时漏写 `can` 编译直接报错 |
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

## 3. 输入校验与记录授权

1. 输入字段按 `#[garde(..)]` 校验。校验失败返回 422，函数体不会执行。
2. `Found<E>` 按主键读取记录。查询须落在当前租户和可见记录范围内，找不到时返回 404。
3. `can` 指定对记录执行的动作。动作被拒绝后，框架检查 `view`。有查看权时返回 403，没有查看权时返回 404。授权服务不可用时返回错误。

授权后端、列表过滤和预览见 [Cedar 授权](../../crates/plugins/docs/AUTHZ.md)。

## 4. 固定 8 步执行流水线

<a id="4-固定-8-步流水线与宏属性速查"></a>

| 顺序 | 检查 | 失败时 |
| --- | --- | --- |
| 1 | 调用身份 | 缺少必需身份时返回 401 |
| 2 | 调用入口是否允许访问 | 外部调用 `internal` 返回 404 |
| 3 | 角色和权限 | 不满足要求时返回 403 |
| 4 | 近期认证和配额 | 需要重验时返回 403，超额返回 429 |
| 5 | 参数和上传令牌 | 参数非法返回 422，令牌归属错误返回 403 |
| 6 | 记录绑定 | 未找到返回 404 |
| 7 | 资源授权 | 见[记录授权](#3-输入校验与记录授权) |
| 8 | 本机或指定位置执行 | 按[错误分类](SPEC.md#121-跨能力调用一览)判断能否重试 |

进程内 `ctx.call` 沿用调用者身份，嵌套调用不重复扣减入口配额。`ctx.system().call` 仅能调用内部接口，跳过用户权限检查，仍要校验参数和加载记录。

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

运行 `./app rpc describe > server.json` 导出接口描述。按调用方选择生成器或传输插件。使用 Tauri 时，桌面宿主要实现 `kxed_rpc` 与 `kxed_rpc_cancel` 两个 IPC 命令。

| 集成目标 | 开启 Feature 与插件 | 用法说明与文档入口 |
| --- | --- | --- |
| OpenAPI 3.1 文档 | `openapi` + `OpenApiPlugin::new()` | 自动将全部对外 REST 路由（含路径参数、Query、请求体与 `status`）及 `/_rpc` 收录进 `/openapi.json`，见 [OpenAPI 插件](../../crates/plugins/docs/OPENAPI.md) |
| TypeScript / Web 客户端 | `rpc-ts` | 运行 `./app rpc ts server.json src/rpc.ts` 生成零依赖强类型客户端（支持 Fetch、`/_rpc/ws` 实时流与 Tauri IPC），或浏览器直引 `/_rpc/_client.js`，见 [TypeScript 客户端生成](../../crates/plugins/docs/RPC-TS.md) |
| Java 21 客户端 | `rpc-java` | 运行 `./app rpc java` 生成基于标准库 `HttpClient` 与 `Record` 的单文件强类型客户端，见 [Java 客户端生成](../../crates/plugins/docs/RPC-JAVA.md) |
| PHP 8.2 客户端 | `rpc-php` | 运行 `./app rpc php` 生成基于 `readonly class` 与 `ext-curl` 的单文件客户端，见 [PHP 客户端生成](../../crates/plugins/docs/RPC-PHP.md) |
| gRPC 服务与 `.proto` | `rpc-grpc` + `GrpcProceduresPlugin::new()` | 自动挂载 `POST /kxed.rpc.Kxed/{Method}`（含服务端流订阅）并导出 `.proto` 定义，见 [Procedure 的 gRPC 导出](../../crates/plugins/docs/RPC-GRPC.md) |
| JSON-RPC 2.0 双向桥接 | `rpc-jsonrpc` + `JsonRpcPlugin::new()` | 默认挂载 `POST /jsonrpc`（支持单条/批量、Notification、方法别名与前缀映射），另开 `http-client` 可用 `JsonRpcClient` 发起带 SSRF 防护的出站调用，见 [JSON-RPC 2.0 桥接](../../crates/plugins/docs/RPC-JSONRPC.md) |
| AI MCP 工具服务与治理模式 | `rpc-mcp` + `McpPlugin::new()` | 在 `POST /mcp` 暴露平铺工具列表，或切至 `.with_governance_mode()` / `McpGovernanceConfig` 收敛为 `search_tools` 与 `execute_tools` 双元工具，按调用者权限过滤、高危 `risk = "high"` 引导 `dry_run` 并支持批量调用，见 [Procedure 的 MCP 工具导出](../../crates/plugins/docs/RPC-MCP.md) |

生成的 TypeScript 客户端直接按点分命名空间提供完整类型推导与异步迭代器订阅：

```ts
import { createRpc, wsTransport } from './rpc'

const rpc = createRpc({ transport: wsTransport('ws://127.0.0.1:8080/_rpc/ws', { token: () => bearerToken }) })
const created = await rpc.orders.create({ sku: 'BOOK-1', note: null })
for await (const event of rpc.orders.watch({ id: created.id })) {
  console.log(event.sku)
}
```
