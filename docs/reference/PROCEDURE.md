# Procedure 宏与调用规则

[参考手册](README.md) · [跨节点任务示例](../../examples/procedure-cluster/README.md)

用 `#[query]` 读数据，`#[mutation]` 写数据，`#[subscription]` 持续接收事件。声明路径后，同一函数可通过 REST 和 RPC 调用。业务 TCP、UDP 用[具名监听](TCP-UDP.md#用-procedure-处理请求)接入。gRPC、JSON-RPC 和 MCP 通过插件启用。

[完整工程](../guide/02-procedures.md) · [流式请求](../guide/17-procedure-streams.md) · [RPC 协议](SPEC.md#42-对外传输-_rpc)

## 1. 调用方式

以 `#[query(name = "notes.count", public, get = "/")]` 为例。以下两种请求都调用 `notes.count`。

```bash
curl -fsS -w '\n' http://127.0.0.1:8080/
curl -fsS -w '\n' -H 'Content-Type: application/json' -d '{}' http://127.0.0.1:8080/_rpc/notes.count
```

用 `./app rpc list` 查名称，`./app routes` 查 HTTP 路径。运行方法见[快速开始](../../README.md#快速开始)。

## 2. 宏参数

通常先传 `&AppCtx`，其后按需接收 `Found<E>` 和输入结构体。返回类型为 `Result<O, AppErr>`。指定 `resident(R, key = "id")` 时改为 `ctx: &AppCtx, state: &mut R, input: Input`，键必须来自输入字段，不能同时绑定 `Found<E>`。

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
| `internal` | 全部 | 服务端用 `ctx.call` 或 `ctx.system().call` 调用。不能声明 REST 路径，也不能与 `public` 同用。外部 RPC 调用按未知过程返回 404 |
| `get` / `post` / `put` / `patch` / `delete` | 对应宏 | 暴露标准 REST 路由（以 `/` 开头，不可占用 `/_rpc` 或运维探针路径；冲突时 `config check` 与启动直接报错） |
| `status = 201` | `query`、`mutation` | 定制 REST 路由成功状态码（`/_rpc` 恒返 200）；`status = 204` 搭配 `Result<(), AppErr>` 输出空响应体 |
| `role = ".."`、`permission = ".."` | 全部 | 传列表 `["admin", "ops"]` 表示满足其一即可；同一属性重复写多次表示必须同时满足 |
| `can = "ship"` | 全部 | 对 `Found<E>` 查出的实体记录执行资源授权；签名含 `Found<E>` 时漏写 `can` 编译直接报错 |
| `rate_limit = QUOTA` | 全部 | 按已登录主体（匿名按客户端 IP 前缀）扣减 `RateQuota` 配额；进程内嵌套 `ctx.call` 不重复扣减 |
| `recent_auth = "15m"` | 需登录的外部过程 | 要求近期确认过密码。HTTP 用 `X-Password-Confirmation` 传确认令牌，缺失或过期返回 403 `auth_password_confirmation_required`。与 `public`、`internal` 互斥 |
| `idempotent` | `mutation` | 声明写操作具备业务幂等性，允许生成的客户端在网络闪断时自动重试 |
| `group = "orders"` | 全部 | 指定非空治理分组名，写入 `ProcedureDescriptor.governance` 供 MCP 治理检索按域筛选 |
| `risk = "low" \| "medium" \| "high"` | 全部 | 标注风险等级（默认 `low`，对应 `ProcedureRisk`），MCP 治理模式对 `high` 风险自动提示先走演练 |
| `dry_run` | `query`、`mutation` | 声明支持演练预演（兼容别名 `supports_dry_run`，禁用于 `#[subscription]`）；函数体内调 `ctx.is_dry_run()` 判断是否跳过真实副作用 |
| `errors = [CODE, ..]` | 全部 | 声明业务错误码常量，自动写入 `_describe` 契约与 OpenAPI 响应 Schema |
| `dispatch` / `task(..)` / `resident(R, key = "..")` | `query`、`mutation` | 指定函数体跨进程执行位置（三者互斥，`task` 仅限非流式 `mutation`） |
| `topic`、`emits`、`snapshot` | `subscription` | 主题模板只能有一个占位符，如 `"order.{id}"`。`emits` 依赖 `topic`。安装订阅后调用 `snapshot` 读取初始状态 |
| `delivery` | `subscription` 或返回 `Streamed<T>` | 省略时按序投递，也可选择 `"lossy"` 或 `"reliable"`。各模式断线行为见[流式请求](../guide/17-procedure-streams.md) |

过程名最长 128 字节，每段以小写英文字母开头，只用小写字母、数字和下划线。下划线后必须紧跟小写字母，便于生成的 TypeScript 方法名还原为原名称。

流式过程留在接入进程，不能叠加 `dispatch`、`task` 或 `resident`。需要断线后继续执行时，可用 `#[mutation(task(queue = "imports"))]` 提交后台任务。`task(..)` 接受 `queue`、`retry`、`unique`、`unique_until`、`unique_period`、`unique_on_conflict`、`exclusive`、`exclusive_policy`、`rate`、`global_concurrency` 和 `encrypted`。取值见 [Task 声明](../../crates/runtime/docs/TASK.md#task-声明的写法)。

REST 路由输入合成与操作审计遵循三条自动化规则：

- **URL 路径占位符优先注入**：`{id}` 等路径段先经**一次**严格 UTF-8 百分号解码（合法 `%XX` 仅解码一次，如 `%2541` 解为 `%41`；非十六进制 `%` 如 `%zz` 字面保留；解码后非合法 UTF-8 字节序列如 `%ff` 返 400 `invalid_path`），再按字段类型转换并注入同名顶层字段（或 `Found<E>` 的主键），覆盖同名 Query 或 Body 字段；可通过 `ctx.route_url("orders.get", &[("id", "7")])` 反查路径。
- **无请求体自动按 `{}` 解码**：`GET` / `DELETE`（及空体写请求）遇到字段全为 `Option<T>` 或 `#[serde(default)]` 的输入结构体时自动按 `{}` 解码；`GET` 非路径参数仅限标量或标量数组（复杂过滤对象或 `ListInput` 请走 `POST /_rpc/{name}`）。
- **审计自动继承调用者身份**：宏上无需写额外审计参数；函数体内读写标有 `#[kxed::audit]` 的 SeaORM 实体或调用 `audit::record` 时，框架自动将当前登录者 `Actor` 写入审计列与 `kxed_audit_log`（见 [审计字段](AUDIT.md)）。

## 3. 输入校验与记录授权

1. 输入字段按 `#[garde(..)]` 校验。校验失败返回 422，函数体不会执行。
2. `Found<E>` 按主键读取记录。查询须落在当前租户和可见记录范围内，找不到时返回 404。
3. `can` 指定对记录执行的动作。动作被拒绝后，框架检查 `view`。有查看权时返回 403，没有查看权时返回 404。授权服务不可用时返回错误。

### 列表查询与远程选项

复杂筛选用 `POST /_rpc/{name}` 提交 `ListInput`。下例按订单编号和时间稳定排序，查已支付或已发货、金额至少 100 且未归档的订单。列名和可用操作符由服务端的列表规格决定。

```json
{
  "sort": [
    {"column": "created_at", "direction": "desc"},
    {"column": "id", "direction": "desc"}
  ],
  "filter_match": "all",
  "filter_rules": [
    {"field": "status", "op": "in", "value": ["paid", "shipped"]},
    {"field": "amount", "op": "between", "value": 100},
    {"field": "archived_at", "op": "is_null"}
  ],
  "page": 1,
  "per_page": 20
}
```

| 字段 | 传值和边界 |
| --- | --- |
| `search`、`col_search` | 全文搜索词和各列搜索词，每个最多 256 个字符 |
| `sort` | 最多 16 项，列名去首尾空白后不能为空或重复。方向为 `asc`（默认）或 `desc` |
| `filters`、`filter_rules` | 前者按名称传筛选值，后者最多 16 条结构化规则。`filter_match` 默认 `all`，改为 `any` 表示任一规则满足 |
| `group`、`parent`、`trashed` | 按列表规格选择分组、父项或已删除记录 |
| `page`、`after`、`per_page` | 选页码或游标。`page_number()` 最小为 1。每页最多 100 条，`per_page_within(max)` 在未指定时取业务上限，传 0 时取 1 |

`FilterRule` 的 `field` 不能为空或超过 256 个字符。`op` 支持 `eq`、`ne`、`gt`、`gte`、`lt`、`lte`、`prefix`、`contains`、`in`、`not_in`、`between`、`is_null`、`is_not_null`。字符串操作数和数组中每项最多 256 个字符。

- `in` 和 `not_in` 用字符串数组，最多 100 个候选。
- `between` 用 `value` 和 `value_to` 表示上下界，至少给一个。
- `is_null` 和 `is_not_null` 省略两个操作数。

远程下拉选项用 `OptionsInput`，例如 `{"search":"华东","page":1,"values":["17","23"]}`。`values` 带上已选 ID，便于查询同时返回它们的标签，最多 100 项。输入结构拒绝未知字段。校验通过只说明输入符合通用格式，服务端仍要限制可查询列、操作符和数据范围。

按页码和游标返回结果见 [`Collection<T>`](PAGINATION.md)。完整输入定义见 [list.rs](../../crates/runtime/src/procedure/list.rs)。

### 返回当前主体可见的资源

查询数据库时，在计数、排序和分页前应用授权条件。`ctx.auth().plan_filter` 可以得到 `FilterPlan::AllowAll`、`DenyAll` 或 `Filter(expr)`。用户传入的 `filter_rules` 只能进一步缩小结果集，不能替代授权条件。

资源已经在内存中时，调用 `ctx.auth().filter_resources(action, items)` 保留有权限的项，或用 `filter_resource_refs` 保留引用。两者都保持原顺序。需要逐项标记时，`authorize_batch` 按请求顺序返回判断结果。已经拿到计划时，可先 `compile()`，再对同一主体和动作下的多条记录复用。缺失属性或授权服务故障时不能退回未过滤的目录。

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

运行 `./app rpc describe > server.json` 导出接口描述。按调用方选择生成器或传输插件。使用 Tauri 时，桌面宿主要提供 `kxed_rpc`、`kxed_rpc_cancel` 和 `kxed_rpc_ack` 三个 IPC 命令。流式结果靠 `kxed_rpc_ack` 控制背压。

| 集成目标 | 开启 Feature 与插件 | 用法说明与文档入口 |
| --- | --- | --- |
| OpenAPI 3.1 文档 | `openapi` + `OpenApiPlugin::new()` | 自动将全部对外 REST 路由（含路径参数、Query、请求体与 `status`）及 `/_rpc` 收录进 `/openapi.json`，见 [OpenAPI 插件](../../crates/plugins/docs/OPENAPI.md) |
| TypeScript / Web 客户端 | `rpc-ts` | 运行 `./app rpc ts server.json src/rpc.ts` 生成零依赖强类型客户端（支持 Fetch、`/_rpc/ws` 实时流与 Tauri IPC），或浏览器直引 `/_rpc/_client.js`，见 [TypeScript 客户端生成](../../crates/plugins/docs/RPC-TS.md) |
| Java 21 客户端 | `rpc-java` | 运行 `./app rpc java` 生成基于标准库 `HttpClient` 与 `Record` 的单文件强类型客户端，见 [Java 客户端生成](../../crates/plugins/docs/RPC-JAVA.md) |
| PHP 8.2 客户端 | `rpc-php` | 运行 `./app rpc php` 生成基于 `readonly class` 与 `ext-curl` 的单文件客户端，见 [PHP 客户端生成](../../crates/plugins/docs/RPC-PHP.md) |
| gRPC 服务与 `.proto` | `rpc-grpc` + `GrpcProceduresPlugin::new().with_field_numbers_json(...)` | 自动挂载 `POST /kxed.rpc.Kxed/{Method}`（含服务端流订阅）、校验字段编号基线并导出 `.proto` 定义，见 [Procedure 的 gRPC 导出](../../crates/plugins/docs/RPC-GRPC.md) |
| JSON-RPC 2.0 双向桥接 | `rpc-jsonrpc` + `JsonRpcPlugin::new()` | 默认挂载 `POST /jsonrpc`（支持单条/批量、Notification、方法别名与前缀映射），另开 `http-client` 可用 `JsonRpcClient` 发起带 SSRF 防护的出站调用，见 [JSON-RPC 2.0 桥接](../../crates/plugins/docs/RPC-JSONRPC.md) |
| AI MCP 工具服务与治理模式 | `rpc-mcp` + `McpPlugin::new()`，当前源码另见[编译依赖](../../crates/plugins/docs/RPC-MCP.md#快速接入) | 在 `POST /mcp` 暴露平铺工具列表，或切至 `.with_governance_mode()` / `McpGovernanceConfig` 收敛为 `search_tools` 与 `execute_tools` 双元工具，按调用者权限过滤、高危 `risk = "high"` 引导 `dry_run` 并支持批量调用，见 [Procedure 的 MCP 工具导出](../../crates/plugins/docs/RPC-MCP.md) |

生成的 TypeScript 客户端直接按点分命名空间提供完整类型推导与异步迭代器订阅：

```ts
import { createRpc, wsTransport } from './rpc'

const rpc = createRpc({ transport: wsTransport('ws://127.0.0.1:8080/_rpc/ws', { token: () => bearerToken }) })
const created = await rpc.orders.create({ sku: 'BOOK-1', note: null })
for await (const event of rpc.orders.watch({ id: created.id })) {
  console.log(event.sku)
}
```
