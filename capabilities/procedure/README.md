# Procedure 能力（`kxed-procedure`）

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

`kxed-procedure` 是 kxed 的类型化业务接口引擎，将 `#[query]`、`#[mutation]`、`#[subscription]` 函数统一纳入固定 8 步安全流水线，并同时暴露标准 REST 路由、`/_rpc` HTTP/SSE 接口与 `/_rpc/ws` 多路复用长连接。日常使用 `kxed` 主包开发时，直接通过 `use kxed::prelude::*;` 即可声明与调用，详见 [Procedure 参考](../../docs/PROCEDURE.md) 与 [产品规格第 4 节](../../docs/SPEC.md#4-入站执行模型)。

## 快速上手

使用 `kxed` 主包时已默认内置本能力（`Cargo.toml` 写 `kxed = "0.0.1-alpha"`），`kxed::prelude::*` 已导出三类契约宏、`Validate`、`Serialize`、`Deserialize` 与 `ToSchema`。若脱离主包单独依赖底层库，可引入 `kxed-procedure = "0.0.1-alpha"`：

```toml
[dependencies]
kxed = "0.0.1-alpha"
```

<!-- 不编译：facade 单依赖写法，kxed::prelude 由上层 kxed crate 提供 -->
```rust,ignore
use kxed::prelude::*;

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct CreateOrder {
    #[garde(length(chars, min = 1, max = 64))]
    pub sku: String,
    #[garde(range(min = 1, max = 100))]
    pub qty: u32,
    pub note: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct OrderCreated {
    pub id: i64,
    pub sku: String,
}

#[mutation(name = "orders.create", public, post = "/api/orders", status = 201)]
pub async fn create_order(_ctx: &AppCtx, input: CreateOrder) -> Result<OrderCreated, AppErr> {
    Ok(OrderCreated { id: 1, sku: input.sku })
}
```

- **零样板 `Validate`**：`#[derive(Validate)]` 自动展开内置 `garde` 规则（如 `length`、`range`、`email`、`url`、`pattern`、`dive`、`custom`），未标注 `#[garde(..)]` 的字段默认放行，无需手动标注 `skip` 或 `allow_unvalidated`。
- **底层独立组装**：直接依赖 `kxed-procedure` 时，使用 `kxed_procedure::{query, mutation, subscription}` 并配合 `garde::Validate` 与 `utoipa::ToSchema`：

```rust
use axum::http::Method;
use kxed_core::{AppCtx, AppErr};
use kxed_procedure::{matches_public_http, mutation, query, ProcedureTransportEndpoint};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct LookupOrder {
    #[garde(range(min = 1))]
    pub id: i64,
}

#[query(name = "orders.lookup", public, get = "/api/orders/{id}")]
pub async fn lookup_order(_ctx: &AppCtx, input: LookupOrder) -> Result<i64, AppErr> {
    Ok(input.id)
}

#[mutation(name = "orders.archive", public, post = "/api/orders/{id}/archive", status = 202)]
pub async fn archive_order(_ctx: &AppCtx, input: LookupOrder) -> Result<(), AppErr> {
    let _ = input.id;
    Ok(())
}

assert!(matches_public_http(&Method::GET, "/api/orders/42"));
assert!(!matches_public_http(&Method::DELETE, "/api/orders/42"));

let grpc = ProcedureTransportEndpoint::prefix_post("/kxed.rpc.Kxed");
assert!(grpc.matches(&Method::POST, "/kxed.rpc.Kxed/OrdersLookup"));
```

## 核心入口

| 入口 | 作用 |
| --- | --- |
| `#[query]`、`#[mutation]`、`#[subscription]` | 声明只读查询、写操作与实时事件流契约，编译期生成实现 `Procedure` 的同名单元结构 |
| `Validate`（`kxed::prelude::Validate`） | 输入参数校验派生宏，未标注规则的字段默认跳过 |
| `ProcedurePlugin` | 挂载绑定的 REST 路径、`POST /_rpc/{name}`、`GET /_rpc/_describe`、`GET /_rpc/_client.js` 与 `/_rpc/ws`，并注册 `rpc list/describe/plan` 命令 |
| `AppCtxProcedures`、`SystemCall` | 进程内按当前调用者身份执行 `ctx.call`，或以系统身份执行 `ctx.system().call` |
| `matches_public_http`、`ProcedureTransportEndpoint` | 供认证与授权层按精确 `(Method, canonical_path)` 放行匿名入口与 MCP / gRPC 等多路协议端点 |
| `RpcRouter`（`client` feature，主包为 `procedure-client`） | 按 `rpc.local` 与 `rpc.remote` 前缀分流本机执行与远程转发 |

## 关键行为规则

### 原生 REST 路由投影

- **HTTP 方法与状态码**：`#[query]` 与 `#[subscription]` 支持 `get = "/..."`（`subscription` 输出标准 SSE 流并支持 `Last-Event-ID` 续订）；`#[mutation]` 支持 `post`、`put`、`patch`、`delete = "/..."`；`query` 与 `mutation` 可通过 `status = 201..299` 指定成功状态码。
- **Query 转型与空请求体合成**：`GET` / `HEAD` 拒绝非空请求体，并按输入 Schema 自动将 Query 字符串转为数字、布尔值或标量数组；写请求在请求体为空且输入为对象结构时自动按 `{}` 合成。
- **路径参数覆盖与冲突预检**：路径 `{param}` 严格执行百分号解码与 UTF-8 校验（非法字节回 400 `invalid_request_path`），转型后优先覆盖同名 Query 或 Body 字段；启动期与 `config check` 自动拦截保留路径占用、路由冲突及非标量路径参数。

### 公开路径匹配与 `/_rpc/ws` 多路复用

- **精确匿名放行**：`matches_public_http` 仅放行 `/_rpc/_client.js`、`GET /_rpc/ws`、`POST /_rpc/{public_name}`，以及标有 `public` 的 procedure 绑定的特定 HTTP 方法与路径；`ProcedureTransportEndpoint` 放行 `/mcp` 或 `/kxed.rpc.Kxed` 等多路协议入口后，仍由会话在 `execute` 流水线逐次校验目标 procedure 权限。
- **单连接并发与取消**：`/_rpc/ws` 按客户端 `corr` 编号在单连接上并发复用至多 64 个调用（超限回 `busy` 错误帧且不断连），上行发 `call` 发起调用、发 `cancel` 即刻中止对应在途协程，下行回传 `item`、`error`、`done` 帧。
- **连接内令牌轮换与在线绑定**：握手子协议或运行期发送的 `{"kind":"auth","bearer":"<token>"}`（`ClientFrame::Auth`）通过 `BearerResolution` 验证后，自动调用 `ws.sink().bind(identity.uid())` 绑定用户在线路由，并无缝更新后续新调用的身份凭据。

## 本地验证

```bash
cargo test --locked -p kxed-procedure --all-features
cargo doc --locked -p kxed-procedure --no-deps
```
