# kxed 自有 HTTP 层设计方案（HTTP-Framework-Less）

> 日期：2026-12-25（Asia/Dubai, UTC+4）
> 状态：**用户已定稿放行（完整一次做完：`axum`、`axum-core`、`tower-http` 全部清零；5 处非 kxed 包纳入本轮最后单独上线）**
> 关联决策：方向与范围已定——彻底脱离 `axum`、`axum-core` 与 `tower-http`，不留过渡适配层，不 fork `axum`，不等 `axum 0.9`；正式改代码在 `rquickjs 0.15`、Rust `1.101.0` 与 `kxed` edition 2024 进 `main` 且完成会话 Cookie 互认原型与 axum 行为快照录制之后动工。

---

## 1. 边界划分与底层依赖退出策略

### 1.1 `kxed` 自己拥有的能力（不依赖任何第三方 HTTP 框架）

| 能力域 | 归属 Crate | 核心实现方式 | 预估净代码量 |
| :--- | :--- | :--- | ---: |
| 统一消息与流式体（`Body` / `Request` / `Response` / `BodyLimit`） | `kxed-core` | 基于 `http::Request<Body>` / `http::Response<Body>` 与 `http_body_util::combinators::UnsyncBoxBody` | ~180 行 |
| 请求提取与响应系统（`FromRequestParts` / `FromRequest` / `IntoResponse` / 0..16 `Handler` 宏） | `kxed-core` | 原生 RPITIT trait + `#[diagnostic::on_unimplemented]`，内置 `Json`/`Query`/`Form`/`Path`/`State`/`Extension`/`Bytes`/`String`/`OriginalUri`/`MatchedPath` 直接产出 `AppErr` | ~950 行 |
| URL 路由与方法分发（`Router` / `MethodRoute` / `route_layer` / `merge` / `fallback` / `HostDispatch`） | `kxed-core` + `kxed` | 基于 `matchit 0.9.2`（见 §3.1 选型对比），保持 `{param}`、`{*rest}`、`/bot{token}` 段内前后缀与严格尾斜杠语义 | ~450 行 |
| 原生中间件体系（`&self HttpService` / `Next` / `from_fn` / `from_fn_with_state` / `Guard`） | `kxed-core` | 无 `&mut self` / `poll_ready` 样板，零分配 `Guard` 升格为原生同步中间件原语，附 ~80 行薄 `tower` 适配层 | ~330 行 |
| 统一错误与格式化（`AppErr` / `ErrorFormatCtx`） | `kxed-core` | 直接产出 JSON 错误信封与 `Retry-After` / `WWW-Authenticate` 头，不再二次包装 `axum` Rejection | 复用改造 |
| WebSocket 统一升级与传输（`WsUpgrade` / `WsMessage` / `WsError`） | `kxed-core` + `kxed` | 扩展已有 `crates/kxed/src/protocol/ws/deflate/mod.rs` 的 RFC 6455 握手为统一入口，Plain 路径直连 `tokio-tungstenite 0.30`，Deflate 复用现有自研编解码；`kxed-core` 彻底删掉 `tungstenite` 依赖与 `axum::Error` downcast | ~220 行 |
| SSE 流式推送（`Sse` / `Event` / `KeepAlive`） | `kxed-core` + `kxed` | 自写 WHATWG 帧编码 + `tokio::time::Sleep` KeepAlive + `http_body::Body`，`kxed-runtime` 与 `kxed` 共用 | ~250 行 |
| Multipart 上传（`Multipart` / `Field` / `FileRule`） | `kxed-core` | 直接调用已在锁中的 `multer 3`，保留 `FileRule` 字节/字段数/魔数 MIME 校验 | ~140 行 |
| 单段 Range 解析 | `kxed-core` | 合并 `crates/plugins/src/site_mount/range.rs` 与 `crates/plugins/src/object_store/store/range.rs` 两份重复实现，自写 RFC 9110 单段解析，移除 `http-range-header` | ~60 行 |
| 限流中间件（替 `tower_governor`） | `kxed-plugins` | 直调已在锁中的 `governor 0.10.4` 写为原生中间件，彻底移除 `tower_governor` | ~80 行 |
| OpenAPI 路由收集（替 `utoipa-axum`） | `kxed-plugins` | 保留 `utoipa 6`，自写 `routes!` 宏收集 `#[utoipa::path]` 元数据与原生 `MethodRoute` | ~60 行 |
| Cookie / Session 中间件（替 `tower-sessions` / `tower-cookies`） | `kxed-plugins` | 保留零 `axum-core` 依赖的 `tower-sessions-core 0.15`（`default-features = false`）+ `cookie 0.18`，将现有 4 层壳合并为单层中间件，**彻底清零 `axum-core`** | ~300 行 |
| gRPC 分发（替 `tonic/router`） | `kxed-plugins` + `kxed` | 保留 `tonic`（关闭 `router` feature），按 `NamedService::NAME` 与 `content-type: application/grpc` 在原生 `HttpService` 中直接桥接分发 | ~90 行 |
| 静态文件服务、CORS 与流式压缩（替 `tower-http`） | `kxed` + `kxed-plugins` | 本轮一并自写替换 `ServeDir`（~400 行，内置 `ConfinedBackend` 防 symlink 逃逸与预压缩协商）、`CorsLayer`（~250 行，并入 `crates/plugins/src/security/guards/preflight.rs`）、`CompressionLayer`（~350 行，基于 `async-compression` + `http_body::Body`），彻底清零 `tower-http` 服务端依赖 | ~1,000 行 |
| 服务驱动、连接准入与优雅停机 | `kxed` | **已完全自研**（`protocol/http/{server,drive,negotiate,executor,signals,linger,write_deadline,admission,body_budget,deadline,handler_deadline}.rs`），仅把 `drive.rs` 的 `TowerToHyperService<...kxed::axum::Router>` 替换为原生 `HttpService` | ~60 行 |
| 测试客户端与测试服务（`TestApp` / `TestClient` / `kxed::http::serve`） | `kxed` | 提供零 axum 的 `kxed::http::serve(listener, router)` 供消费方 132 处测试 mock 直接迁移 | ~80 行 |

### 1.2 底层保留的库、公开接口暴露情况与停更替换面

| 底层库 | 职责 | 是否出现在 `kxed` 公开接口 | 若上游停更，替换要改哪里 |
| :--- | :--- | :--- | :--- |
| **`http 1.x`** | 标准 `Method`/`Uri`/`StatusCode`/`HeaderMap`/`HeaderName`/`HeaderValue`/`Extensions`/`Request`/`Response` 词汇表 | **是**（通过 `kxed::http::*` 转出，替代原 `axum::http::*`） | 仅纯数据结构 crate（Rust HTTP 事实标准，0 运行时逻辑）；停更直接 vendor 进 `third_party/` |
| **`http-body 1.x` / `http-body-util`** | 流式体 trait `Body` 与 `UnsyncBoxBody` | **否**（封装在 `kxed::http::Body` 不透明结构体内部） | 仅改 `crates/core/src/http/` 中的体封装单文件 |
| **`hyper 1.x` / `hyper-util 0.1`** | HTTP/1、HTTP/2 帧解析、连接状态机、Upgrade | **否**（完全封装在 `crates/kxed/src/protocol/http/{drive,negotiate,server}.rs` 与 `ws` 升级层） | 仅改 `protocol/http/` 连接驱动层，业务与中间件零感知 |
| **`matchit 0.9.2`** | 零拷贝 radix tree 路径匹配（0 传递依赖） | **否**（封装在 `kxed::http::Router` 内部） | 源码仅 6 文件 2,236 行、0 依赖；停更或需定制直接 vendor 进 `third_party/matchit`（去掉 `at_mut` 即可 0 `unsafe`） |
| **`rustls 0.23` + `aws-lc-rs`** | TLS 1.2/1.3 握手与加密 | **否**（封装在 `crates/kxed/src/protocol/tls/` 与 `crates/runtime/src/tls_client.rs`） | 仅改 TLS 适配层，与 HTTP 抽象无关 |
| **`tokio-tungstenite 0.30` / `tungstenite 0.30`** | Plain WebSocket 帧编解码 | **否**（对外只暴露 `kxed_core::ws::{WsMessage, WsError}`） | 仅改 `crates/kxed/src/protocol/ws/` 适配层，或扩展已有自研 `crates/kxed/src/protocol/ws/deflate/codec.rs` 覆盖 Plain 路径 |
| **`multer 3`** | Multipart 流式解析 | **否**（封装在 `kxed_core::handler::multipart`） | 仅改 `crates/core/src/handler/multipart/mod.rs` 单文件 |
| **`tower`（`tower-service` / `tower-layer` 0.3）** | 仅 `tonic` gRPC 内部使用 | **否**（`kxed` 原生中间件改用 `&self HttpService` + `Next` + `Guard`，不保留 `tower-http` 过渡适配层） | `tonic` 内部实现细节，与 `kxed` HTTP 层零耦合 |
| **`tower-http`（本轮彻底移除）** | 全部替换为 `kxed` 自研（`ServeDir` / `Cors` / `Compression`），移除 `crates/kxed/src/lib.rs:50` 的 `pub use tower_http;`（注：客户端 `reqwest 0.13` 传递依赖的 `tower-http 0.6` 与服务端无关） | **否** | 已彻底退出服务端依赖树 |
| **`tower-sessions-core 0.15` + `cookie 0.18`** | Session 模型与 Cookie 签名/加密 | 仅 `Expiry` / `SessionStore` trait | 纯数据结构与 trait，关 `axum-core` 后零框架耦合 |
| **`tonic 0.14`（无 `router`）** | gRPC 编解码与服务端 trait | 仅 gRPC 插件内部 | 关 `router` 后零 `axum` 依赖 |

---

## 2. 现状盘点（含可复现统计命令）

### 2.1 `kxed` 仓库现状（基于 `kxed` 主干）

复现命令：
```bash
# 全仓 crates/ 命中 axum:: 总次数
rg -o '\baxum::[a-zA-Z0-9_]+' -t rust crates/ | wc -l
# 非测试路径命中按一级符号分布
rg -o --no-filename '\baxum::[a-zA-Z0-9_]+' -t rust \
  --glob '!**/tests/**' --glob '!**/examples/**' --glob '!**/benches/**' \
  --glob '!*tests.rs' --glob '!*test.rs' crates/ | sort | uniq -c | sort -nr
```

- **裸扫描与剔除注释后的两套口径**：
  - 上述 `rg` 裸命令（含注释与文件内 `#[cfg(test)]`）命中 **3,435 处（972 个文件）**，`rg -n 'axum::serve' -t rust crates/` 命中 **50 处**（全部在测试内，生产代码 **0 处**；另 `crates/kxed/examples/dns-records/main.rs` 有 1 处示例）。
  - 剔除注释行与文件内 `#[cfg(test)]` 块后：非测试代码 **1,383 处（447 文件）**，测试/示例 **2,022 处（557 文件）**，合计 **3,405 处**；若计入 `axum_core`/`utoipa_axum`/`tower_governor`/`tower_cookies`/`tower_sessions` 全部需改文件，共覆盖 **10 / 17** 个 crate、**1,010 个 `.rs` 文件**。
- **结构分布**：非测试代码中 `axum::http` 占 **45.4%**（628 处，本质只是转出 `http 1.x` 类型）；`axum::response` 16.7%（231）、`axum::extract` 14.7%（203）、`axum::body` 5.6%（77）、`axum::Router` 5.4%（74）、`axum::routing` 3.7%（51）。生产 HTTP/1、HTTP/2、h2c 嗅探、Rapid Reset 防护、连接准入与优雅停机已全部由 `crates/kxed/src/protocol/http/{server,drive,negotiate}.rs` 直接驱动 `hyper 1.x` 实现。
- **公开出口清单**：
  - `crates/kxed/src/lib.rs:45`（`pub use axum;`）、`:50`（`pub use tower_http;`）、`:128-129,145`（`StatusCode`/`MethodFilter`/`MultipartError`）
  - `crates/kxed/src/protocol/http/sse.rs:9`（`Event`/`KeepAlive`）
  - `crates/plugins/src/openapi/mod.rs:33,37`（`Routes = UtoipaMethodRouter`、`__private`）
  - `crates/plugins/src/session/mod.rs:64,88`（`pub use tower_sessions`）
  - `crates/kxed/src/protocol/router/{mod,top_level,group,mount}.rs` 与 `crates/core/src/request/pipeline.rs`（`Router`、`MethodRoute`、`PublicHttpGraphs`、`HttpListenerService`）

### 2.2 `growth-workspace` 消费方现状（21+ 个应用与共享 crate）

复现命令：
```bash
rg -c -P '(?<!::)\baxum::' --glob '*.rs' --glob '!**/vendor/**' apps crates tools/gwd
rg -c 'kxed::axum::' --glob '*.rs' --glob '!**/vendor/**' apps crates tools/gwd
rg -c 'kxed::http::' --glob '*.rs' --glob '!**/vendor/**' apps crates tools/gwd
```

- **全量覆盖**：workspace 共 27 个成员 + `tools/gwd`（4 crate），其中 **24 个真实业务/工具包**使用 `kxed` 或 `axum`（另 1 个为 `workspace-hack`）：
  - **随 `kxed` 升锁必改的 18 个 crate**：**15 个**有源码改动的 `apps/gw-*` + **2 个**共享 crate（`gw-proto`、`gw-game-runtime`）+ **1 个** `crates/workspace-hack`（另有 `gw-game-provider`、`gw-game-teen-patti` 2 个 `gw-*` 源码 0 命中，仅随根锁重编译验证）。其中 17 个 `gw-*` 生产代码 **0 处**直接依赖外部 `axum` / `tower` / `tower-http` / `http` / `hyper`，**100% 通过 `kxed::axum::`（src 588 / tests 628）、`kxed::http::`（src 96 / tests 8）、`kxed::prelude::`（577）间接消费**；但有 **4 个 `gw-*` 应用**（`gw-attr`、`gw-igaming`、`gw-game-aggregator`、`gw-game-director`）在 `[dev-dependencies]` 直接声明了 `axum.workspace = true`（28 个测试文件），本次一并迁到 `kxed::http::serve` 并删除该 dev 依赖。合计涉及 **414 个 `.rs` 文件**（src 213 / test 201）。
  - **4 个非 kxed 包 + 1 个独立工具**：`apps/okcall-core`（src 10 / test 4）、`apps/okcall-rt`（test 6）、`apps/okcall-sms`（test 7）、`crates/gw-sms`（test 7）、`tools/gwd/crates/gwd-agent`（src 12）直接依赖 `axum`，合计仅 **8 个 workspace `.rs` 文件 + 1 个 gwd 文件**，**不阻塞 `kxed` 升锁**。
- **特性使用高度收敛**：
  - **零使用**：`nest` / `nest_service` / `route_service` / `fallback_service`、`TypedHeader`、`MatchedPath`、`extract::Host`、`AppendHeaders`、`Sse`、`ServiceBuilder`、任何 `tower_http::*` Layer、`tower::ServiceExt::oneshot`。
  - **仅 5 个应用使用 `ctx.http_transform` 逃生口**：`gw-igaming`、`gw-hub`、`gw-gamestore`、`gw-bethow`、`gw-miniapp-shubh-oracle`。
  - **其余稀有特性**：`route_layer` 仅 `gw-igaming`（4 处）；`WebSocketUpgrade` 仅 `gw-igaming` 实时路由（1 处）；`Multipart` 仅 `gw-miniapp-shubh-oracle`（2 处）；自定义 `FromRequestParts` 仅 3 处（`gw-tg`、`gw-igaming`、`gw-isobay`）；`kxed::axum::serve` 132 处全部用于测试 mock server。
- **路由语法 100% 统一**：两仓 `{param}` 439 处、`{*wild}` 38 处，遗留 `:param` / `*wild` 为 **0 处**；但存在 **33 处段内前缀参数**（如 `/bot{token}/sendMessage`）和 **23 处显式尾部斜杠路由**（如 `/admin` 与 `/admin/` 并存）。

---

## 3. 公开接口设计与真实应用改前/改后对照

### 3.1 URL 路由器选型对比结论

| 路线 | 维护现状（2026-12 实测） | 语法兼容性 | 零拷贝 / 依赖 / 性能 | 结论 |
| :--- | :--- | :--- | :--- | :--- |
| **直接依赖 `matchit 0.9.2`** | **仍在维护**（2026-04-08 发布，90 天 2.21 亿下载） | **100% 兼容**（含 `/bot{token}` 段内前后缀与严格尾斜杠） | 零拷贝 / **0 依赖** / 130 路由 ~2.45 µs（最快） | **首选** |
| **仓内 vendor `matchit 0.9.2`** | 源码仅 6 文件 2,236 行，MIT/BSD-3 | 100% 兼容 | 0 依赖；删 `at_mut` 可去除全部 6 处 `unsafe` | **随时可切的后备** |
| `wayfind 1.2.0` / `path-tree 0.8.3` | 活跃 / 21 个月未发 | **不兼容**（`<id>` / `:id`） | 需改两仓 477 处路由语法 | 淘汰 |
| `xitca-router 0.5.0` | 活跃（实为 matchit fork） | 兼容 | 放弃零拷贝 + 引入 unsafe 依赖 | 不如直用/fork matchit |
| 从零自写 radix tree | 需自维护 1,500–2,500 行 | 可兼容 | 回溯与冲突检测边界风险高，ROI 为负 | 淘汰 |

### 3.2 新公开接口约定（零 `axum` 命名空间）

- 统一入口全部收口到 **`kxed::http::*`**（与 `kxed::prelude::*`）：
  - 基础词汇（重导出 `http 1.x`）：`kxed::http::{Method, StatusCode, HeaderMap, HeaderName, HeaderValue, Uri, Extensions, header}`
  - 消息与体：`kxed::http::{Body, Request, Response, BodyLimit, to_bytes}`
  - 路由：`kxed::http::{Router, MethodRoute, get, post, put, patch, delete, any, on, serve}`（`Router` 原生支持 `.route`、`.merge`、`.fallback`、`.layer`、`.route_layer`、`.with_state`，彻底删除 `from_axum`/`into_axum`/`map_axum`/`merge_axum`/`nest_axum`）
  - 提取与响应：`kxed::http::extract::{FromRequest, FromRequestParts, OptionalFromRequest, OptionalFromRequestParts, Path, Query, Form, Json, State, Extension, RawQuery, OriginalUri, Multipart, RequestOrigin}`、`kxed::http::response::{IntoResponse, IntoResponseParts, Html, Redirect}`
  - 中间件：`kxed::http::middleware::{HttpService, Middleware, Next, Guard, from_fn, from_fn_with_state, map_request, map_response}`
  - 实时协议：`kxed::http::ws::{WsUpgrade, WsMessage, WsError}`、`kxed::http::sse::{Sse, Event, KeepAlive}`

### 3.3 真实应用改前 / 改后对照：`apps/gw-igaming`

#### (1) 路由与中间件装配（`apps/gw-igaming/src/http/mod.rs:67-115`）

**改前（混用 `kxed::http::Router` 与 `kxed::axum::Router`）**：
```rust
use kxed::axum::{
    middleware::from_fn,
    routing::{get as axum_get, post as axum_post},
    Router,
};

pub fn api_v1_router(idempotency: IdempotencyLayer) -> Router {
    let non_funds_routes = Router::new()
        .route("/api/v1/targets/list", axum_get(gateway::list_targets))
        .route("/api/v1/wg/{target}/members/lookup", axum_get(platform_routes::wg_members_lookup))
        .route_layer(idempotency);

    let funds_routes = Router::new()
        .route("/api/v1/wg/{target}/payouts/create", axum_post(platform_routes::wg_payouts_create));

    Router::new()
        .merge(non_funds_routes)
        .merge(funds_routes)
        .route_layer(from_fn(middleware::api_v1_middleware))
}
```

**改后（统一 `kxed::http::Router`，零 `axum` 导入）**：
```rust
use kxed::http::{get, post, middleware::from_fn, Router};

pub fn api_v1_router(idempotency: IdempotencyLayer) -> Router {
    let non_funds_routes = Router::new()
        .route("/api/v1/targets/list", get(gateway::list_targets))
        .route("/api/v1/wg/{target}/members/lookup", get(platform_routes::wg_members_lookup))
        .route_layer(idempotency);

    let funds_routes = Router::new()
        .route("/api/v1/wg/{target}/payouts/create", post(platform_routes::wg_payouts_create));

    Router::new()
        .merge(non_funds_routes)
        .merge(funds_routes)
        .route_layer(from_fn(middleware::api_v1_middleware))
}
```

#### (2) Handler 与自定义提取器（`apps/gw-igaming/src/http/platform_routes.rs:78-80`）

**改前 / 改后对比**：函数签名**零改动**，仅将顶部 `use kxed::axum::{extract::{Extension, Path, Json}, http::StatusCode};` 改为 `use kxed::http::{extract::{Extension, Path, Json}, StatusCode};`：
```rust
pub async fn wg_payouts_create(
    ctx: AppCtx,
    Extension(auth): Extension<AuthContext>,
    idem: IdempotencyKeyHeader, // impl<S> kxed::http::extract::FromRequestParts<S>
    Path(t): Path<String>,
    Json(b): Json<Value>,
) -> Result<(StatusCode, Json<Value>), GatewayError> {
    handle_async_command(ctx, auth, idem, "wg", &t, "payouts.create", b).await
}
```

#### (3) 异步中间件（`apps/gw-igaming/src/http/middleware.rs:38-169`）

**改前 / 改后对比**：函数体与签名基本不变，仅将 `kxed::axum::{body::{Body, to_bytes}, extract::Request, middleware::Next, response::{IntoResponse, Response}}` 替换为 `kxed::http::{Body, Request, Response, to_bytes, middleware::Next, response::IntoResponse}`。

### 3.4 小型原型实跑验证（`/private/tmp/kxed-http-proto`，不进仓库）

已于 2026-12-25 16:52 在 Rust 1.101.0 下完成零 `axum` 原型编译与端到端实跑（日志：`.local/work/repo/rust-1.101/evidence/http-proto-test.log`，`PROTO_EXIT=0`，`1 passed`）：
- **依赖验证**：锁文件中 `matchit 0.9.2`、`tokio-tungstenite 0.30.0`、`tungstenite 0.30.0`、`hyper 1.13.1`、`http 1.6.0` 全部单版本，零 `axum` / `axum-core`。
- **场景验证**：`/bot{token}/sendMessage` 段内前缀参数与 `%3A` 解码、`/admin` 与 `/admin/` 严格尾斜杠区分、`Extension`+`Path`+`Json` 多参 Handler 宏、默认 2 MiB `BodyLimit` 拦截返回 413、原生 `&self HttpService`/`Next` 中间件、零 axum `WsUpgrade` 握手与回显、自写 SSE 多行数据 + KeepAlive 注释帧。
- **原型提前暴露的 Rust 2024 坑点**：`http_body_util::Limited::collect().await` 在 RPITIT `FromRequest::from_request`（带 `+ Send`）的 `async fn` 状态机中会触发 rustc HRTB 错误（`implementation of From is not general enough`）。解法：在 `Body::collect_limited` 中直接用 `self.0.frame().await` 逐帧累加并检查上限，代码更简洁且彻底避开该编译器问题。

---

## 4. 安全限制与协议边界守卫矩阵

去掉 `axum` 后，必须显式守住以下 6 类协议边界（含本次核查发现的 5 项易遗漏兜底加固）：

| 边界项 | 当前配置/默认值 | 新架构归属层 | 必须补齐的加固项与守卫用例 |
| :--- | :--- | :--- | :--- |
| **1. 请求体上限** | 全局 `max_body_bytes = 2 MiB`（`1..=1 GiB`）、在途预算 `max_in_flight_body_bytes = 64 MiB`、站点覆写 `BodyLimits`、Multipart `FileRule` | 自有准入层（`DeadlineBody` + `BodyBudget` + `MessageLimit`）+ **自有 Extractor（`BodyLimit` extension，兜底 2 MiB）** | **易漏兜底**：去掉 `axum::extract::DefaultBodyLimit` 后，自有 `Json`/`Form`/`Bytes`/`String` 必须在 `collect_limited` 中读取 `BodyLimit` extension 并默认兜底 2 MiB，防单测或绕过准入层时 OOM。<br>**用例**：无 extension 超 2 MiB 拒 413；放宽到 4 MiB 可读 3 MiB；chunked 超限实时截断 413 + `Connection: close`；并发超预算 503 且释放归零；HTTP/1.1 伪造 `application/grpc` 不能绕过上限；Multipart 超 `max_fields`/`max_bytes` 拒 413。 |
| **2. 超时与慢连接** | H1 `header_read_timeout = 30s`、H2 `idle_timeout = 60s`、`keep_alive = 20s/20s`、`body_idle = 30s`、`body_total = 5m`、`handler = 30s`、`write_idle = 60s`、`drain = 5s/5s/3s` | **hyper 层**（H1 header/keep-alive、H2 ping）+ **自有 HTTP 层**（`WriteDeadline`、`LingeringClose`、`DeadlineBody`、`HandlerDeadline`、`TrackedExecutor`、`probe_only`） | **易漏兜底**：`http1::Builder` 必须保留 `.timer(TokioTimer::new())`（否则 `header_read_timeout` 静默失效）；满载探针槽位在自有层等价实现 `probe_only`（关 H2/keep-alive，仅放 `/healthz`/`/readyz`）。<br>**用例**：Slowloris 慢头断连；慢体/涓流 408；Handler 挂起 504（读体期暂停计时）；慢读触发 `WriteDeadline` 释放 permit；H2 空闲 GOAWAY；停机 drain 不泄漏 task。 |
| **3. 请求头上限** | H1 `max_buf_size = 16 KiB`、H2 `max_header_list_size = 16 KiB`、H1 `max_headers` 当前隐式 100 | **hyper 层**（`http1::Builder` / `http2::Builder`） | **加固**：在 `drive.rs` 显式调用 `.max_headers(100)`，不依赖 hyper 隐式默认值。<br>**用例**：H1 头超 16 KiB 返回 431；超 100 头拒；H2 超 `max_header_list_size` 拒；CRLF/控制字符畸形头返回 400。 |
| **4. 路径解码、规范化与 Host 校验** | `canonical_path`、`decode_non_ascii_path`、`TrailingSlashLayer`、`ConfinedBackend`（`canonicalize` + `starts_with`）、`HostDispatch`、`HostGuard` | **自有 Router + `kxed-core::request::path` + `SecurityPlugin`**（静态文件本轮一次自研清零，内置 `ConfinedBackend` 防 symlink 逃逸，不保留 `ServeDir`） | **加固**：`canonical_path` 当前未显式拒 `%00`（NUL）与 ASCII 控制字符，升级时一并补齐；路由按 raw path 匹配、参数提取再 percent-decode。<br>**用例**：`../`、`%2e%2e%2f`、`%5c`、`%00`、`//`、`/%ZZ` 穿越矩阵；symlink 逃逸返回 404；`//evil.com/` 不输出协议相对 `Location`；重复 `Host` / `:authority` 冲突返回 400；`/%70ublic` 不能绕过鉴权。 |
| **5. HTTP/2 限制** | `max_concurrent_streams = 128`、`initial_stream_window_size = 1 MiB`、`max_send_buffer_bytes = 1 MiB`、Rapid Reset `20`、MadeYouReset `64` | **hyper 层**（`negotiate.rs`）+ `TrackedExecutor` | **加固**：显式设置 `max_frame_size(16 * 1024)` 与 `initial_connection_window_size`（如 `min(stream_window * 2, 16 MiB)`），避免依赖 h2 默认 64 KiB 连接窗口。<br>**用例**：超 128 并发流 `REFUSED_STREAM`；Rapid Reset（>20）与 MadeYouReset（>64）触发 `GOAWAY` 断连；超大帧拒。 |
| **6. WebSocket 握手与分帧** | `MAX_WEBSOCKET_PAYLOAD = 64 KiB`、`READ_BUFFER = 8 KiB`、`read_idle = 60s`、`WebsocketOrigin`（CSWSH） | **自有统一 `WsUpgrade`** + Plain 走 `tokio-tungstenite 0.30` / Deflate 走现有自研 `codec.rs` | **加固**：统一握手层补齐 `Sec-WebSocket-Key` base64 解码严格 16 字节与防重复头校验；Plain 路径显式写死 `accept_unmasked_frames = false`、`max_message_size = Some(64 KiB)`、`max_frame_size = Some(64 KiB)`；`is_websocket_upgrade` 统一按多值/逗号 token 解析。<br>**用例**：非法方法/版本/非 16 字节 Key 拒 400/426；CSWSH 拒 403；未加 mask 帧（Plain & Deflate）立即断连；>64 KiB 帧/重组/zip bomb 截断；畸形控制帧断连；半开连接超时回收；`bearer.*` 子协议绝不回显。 |
| **7. HTTP 语义与连接身份（原 axum 自动兜底）** | `Json` 严格校验 `Content-Type: application/json`（415，防简单请求 CSRF）；`GET` 路由自动响应 `HEAD` 并剥离响应体；`405` 自动生成 `Allow` 头；`drive.rs:20` 每连接注入 `ConnectInfo<SocketAddr>` 供 `PeerAddr`/`ClientIp` 防伪造 `X-Forwarded-For` | **自有 Extractor + 自有 Router + 连接驱动层（`drive.rs`）** | **易漏兜底**：自有 `Json` 必须强制校验 `Content-Type` 媒体类型（拒 `text/plain` 返 415）；自有 `MethodRoute` 注册 `GET` 时自动处理 `HEAD` 并清零响应体保留头；405 必须输出规范 `Allow` 头；`drive.rs` 直接向 `request.extensions_mut()` 注入自有 `PeerAddr`/`ConnectInfo<SocketAddr>`。<br>**用例**：`text/plain` 打 JSON 端点返 415；`HEAD` 命中 `GET` 路由返 200 空体保留 `Content-Length`；错误方法返 405 且含准确 `Allow` 头；不可信代理伪造 `X-Forwarded-For` 时 `ClientIp` 仍取真实连接对端 IP。 |
| **8. 异常、协商、流控与连接中止边界（总控审阅补齐）** | Handler panic 捕获、HTTP/1 `Expect: 100-continue`、HTTP/2 扩展 CONNECT（WebSocket）、非法 `%XX`/非 UTF-8 路径参数、重复 `Content-Length`/`Transfer-Encoding`、`OPTIONS` 与 CORS 预检、压缩与 SSE 共存不缓冲、客户端中途断连取消 handler | **hyper 层 + 自有 HTTP 层 + `SecurityPlugin` + 自研压缩层** | **用例（全部纳入改前 axum 行为快照）**：Handler panic 返回 500 JSON 且不拖垮同连接/进程；`Expect: 100-continue` 正常回 `100 Continue`（超体上限直接 413）；HTTP/2 扩展 CONNECT（若启用）行为一致；路径参数含 `%ZZ` 或非法 UTF-8 返回 400；重复且冲突的 `Content-Length` 被 hyper 拒 400，`Content-Length` 与 `Transfer-Encoding: chunked` 并存时 hyper 1.x 按 RFC 9112 §6.3 优先按 chunked 解析返 200、响应头强制附带 `Connection: close` 并在响应后关闭底层连接（已实测并写入快照硬断言）；`OPTIONS` 预检返回 200/204 及完整 CORS 头；SSE 响应强制绕过压缩层实时逐帧 flush 不缓冲；客户端中途关闭 socket 后 handler future 被 drop 取消并释放资源。 |

---

## 5. 迁移策略、不停服换版与回退

原则：**不写兼容层，不保留 `#[deprecated]` 别名，一次替换完。**

### 5.1 `kxed` 侧提交拆分（单分支 10~12 个逻辑提交，自底向上）
1. `feat(core): 落地零 axum 的 Body、提取器、响应、Handler 宏与原生中间件`（~93 文件）
2. `refactor(http): 外围 crate 迁移至自有 HTTP 抽象（view-core/cli-ops/web-site）`（13 文件）
3. `refactor(runtime): procedure HTTP/SSE/WS 传输迁移至自有 HTTP 层`（23 文件）
4. `refactor(openapi): 自写 routes! 宏并移除 utoipa-axum`
5. `refactor(security): 基于 governor 0.10 重写限流并移除 tower_governor`
6. `refactor(session): 基于 tower-sessions-core 与 cookie 0.18 重写单层中间件并移除 tower-sessions/tower-cookies`
7. `refactor(grpc): 关闭 tonic/router 并在原生 HttpService 中按 NamedService 分发`
8. `refactor(plugins): 迁移 auth/livecell/web_ssr/rpc 等其余插件`（按域拆 2~3 提交，659 文件）
9. `refactor(spreadsheet): 流式响应迁移至自有 Body`（12 文件）
10. `refactor(kxed): 主包 protocol/http 切换原生 HttpService、移除 axum 与 axum-core 依赖、升级 matchit 0.9.2 与 tungstenite 0.30.0`（210 文件 + 锁文件更新）

### 5.2 `growth-workspace` 侧迁移与分批上线顺序
因 `growth-workspace` 根 `Cargo.toml` 单一锁定 `kxed`，代码仓库需一次升锁并同步改过 18 个必改 crate（15 个改源码的 `gw-*` + `gw-proto` + `gw-game-runtime` + `workspace-hack`，含清理 4 个 `gw-*` 的 `[dev-dependencies]` `axum`；另 2 个 `gw-*` 仅重编验证），按 4 批组织提交与 Nomad 灰度发布：
1. **批 1（共享底座，1 提交）**：`crates/gw-proto`（4f）、`crates/gw-game-runtime`（11f）、重跑 `mise run rust:hakari`。
2. **批 2（6 个未部署应用，1~2 提交，零线上风险验证）**：`gw-scout`、`gw-game-director`、`gw-game-aggregator`、`gw-bethow`、`gw-game-provider`、`gw-game-teen-patti`。
3. **批 3（5 个边缘/轻量生产应用，逐个灰度）**：`gw-isobay` → `gw-miniapp-shubh-oracle` → `gw-analytics` → `gw-scrm` → `gw-tg`。
4. **批 4（6 个核心/重流量生产应用，逐个灰度）**：`gw-attr` → `gw-gamestore` → `gw-binedge` → `gw-websites` → `gw-hub` → `gw-igaming`（压轴）。
5. **批 5（本轮必做，非 kxed 独立包，排最后单独上线）**：`okcall-core`（2f）、`okcall-rt`（1f test）、`okcall-sms`（2f test）、`gw-sms`（3f test）、`gwd-agent`（1f）。

### 5.3 不停服换版与秒级回退
- **Nomad 滚动机制**：全部 11 个已部署 `gw-*` web 服务已配 `max_parallel = 1`、`healthy_deadline = 3m`、`auto_revert = true`、管理口双探针 `/healthz` + `/readyz`；常规配置为 `min_healthy_time = 60s`、`kill_timeout = 70s`、`DRAIN_DELAY = 35s`（其中 `gw-isobay` 为 `10s / 45s / 15s`，`gw-binedge` 的 `kill_timeout = 95s`）。
- **双版本并存期协议一致性（关键风险点）**：
  - **Session Cookie 双路径线格式**：
    1. 后端存库模式（`crates/plugins/src/session/layer/stack.rs` + `crates/plugins/src/session/cookie_keys/mod.rs`）：必须保持 `DERIVED_PURPOSE = "session cookie"` 从 `app.key` 派生 64 字节 `Key`、`cookie 0.18` 的 `CookieJar::signed` / `private`、`current`/`previous` 多密钥轮换与 `Reissue` 重签、`cycle_id_keep_old`、`ensure_partitioned` 及 `CookieSpec`（`Path`/`Domain`/`SameSite`）零漂移；
    2. 无状态 Cookie 后端模式（`crates/plugins/src/session/store/cookie/cipher.rs`）：保持 `kxed_core::crypto::Crypto`（AES-256-GCM + AAD `"kxed cookie session v1:"` + `CookiePayload` JSON）不变。
    确保旧节点签发的 Cookie 在新节点可无感解密验证、反之亦然，避免滚动期间掉登录。
  - 错误信封（`AppErr` JSON）、404/405（含 `Allow`）/413/415/429/503 状态码、`Retry-After` / `x-ratelimit-after`、`TrailingSlashLayer` 308 行为与旧版字节一致。
  - 发布顺序：每个应用先 `deploy-kxed.sh --no-worker --no-migrate <app>` 滚动 web 观察 5~10 分钟，稳定后再 `--worker-only --tag <rev>` 滚 worker。
  - **灰度窗口期热修流程（已实操演练）**：因单仓单锁，升锁前先在 `growth-workspace` `main` 打基线 tag（如 `pre-native-http-<YYYYMMDD>`）；批 3→批 4 灰度期间若未升级应用需紧急热修，按以下步骤隔离构建发布，绝不提前混带新 HTTP 层：
    1. 从旧 tag 切独立热修 worktree：`git worktree add -b hotfix/<app>-<desc> .claude/worktrees/hotfix-<app> pre-native-http-<YYYYMMDD>`；
    2. 仅在该分支合入/编写最小修复并提交，按该 tag 对应的工具链显式构建与验证（注意点：临时 worktree 不在 mise 默认信任路径时可能回退到宿主旧 `rustc`，须先 `mise trust` 或显式设置 `RUSTUP_TOOLCHAIN=<旧版>` 再执行 `mise run <app>:test` / `mise run <app>:build`）；
    3. 按该热修分支 commit 构建推送镜像并单独滚动 `<app>`（`deploy/nomad/deploy-kxed.sh --tag <hotfix-12位rev> <app>`），同时把业务修复 cherry-pick 回 `main`，完成后清理热修 worktree。
    4. **演练实证（2026-12-25 18:17 +04）**：在未部署应用 `gw-scout` 上从旧提交 `0c61ea0a34` 切出独立 worktree，验证发现不指定工具链会触发旧全局 `rustc 1.96.0` 拦截；显式设置 `RUSTUP_TOOLCHAIN=1.99.1 CARGO_BUILD_JOBS=2 cargo build --locked -p gw-scout` 后退出码 0，产出 `target/debug/gw-scout`（179M），并干净移除临时 worktree。
- **回退**：探针失败由 Nomad `auto_revert = true` 自动切回；探针绿但业务异常时，直接执行 `deploy/nomad/deploy-kxed.sh --tag <旧12位commit> --no-migrate <app>`（复用已推送旧镜像 `max_parallel = 1` 滚动回滚）或 `nomad job revert <app> <prev-version>`。

---

## 6. 验收标准（对照测试、性能与单版本锁校验）

1. **前置门禁（动手改正式代码前必须完成）**：
   - `rquickjs 0.15`（已进 `main`）、Rust `1.101.0` 工具链与 `kxed` edition 2024 先进 `main`，HTTP 层在独立分支进行。
   - **会话 Cookie 固定样例与互认回归**：已在 `crates/plugins/src/session/tests/compat/` 建立存库（signed/private）、多密钥轮换重签、无状态 Cookie 后端、属性与注销删除契约测试，并以 `656f13987` 基线版本固化的真实样例文件 `crates/plugins/src/session/tests/compat/fixtures/legacy_session_cookies_656f13987.json` 验证「旧版签、新版读与轮换重签」；**反向（新版签、旧版读）**：由于加密与无状态模式每次密文不同，正式改造完成后须在 `656f13987` 独立 worktree 中用旧 `SessionPlugin` 读取新版产出的 Cookie 并留存验证日志。
   - **行为快照先于重写**：在当前 `axum 0.8.9` 版本上录制全部核心场景与 §4 第 1–8 类边界的「请求 → `(status, normalized_headers, body)`」快照并提交入库作为回归用例（绝不由新实现生成快照），完整 18 项覆盖矩阵见 [HTTP 行为快照与回归覆盖对照表](HTTP-BEHAVIOR-COVERAGE.md)。
   - **模糊测试目标**：在 `fuzz/` 中新增 4 个目标——路由分发、单段 Range 解析、WebSocket 握手解析、会话 Cookie 解析。
   - **锁文件清零 CI/xtask 门禁**：在 `xtask` 新增防回归检查，若 `kxed` 依赖树再次出现 `axum`、`axum-core` 或服务端 `tower-http` 直接失败。
2. **改前/改后请求快照对照（Golden HTTP Diff）**：
   - 在迁移前对 `kxed` 核心场景（正常 JSON/Query/Form/Path、缺参/非法 JSON 400、超 2 MiB 413、404/405、308 尾斜杠、带签名/加密 Cookie 的 Session 读写、429 限流含 `Retry-After`、Multipart 上传与 MIME 拒绝、206/416 Range、SSE 帧与 KeepAlive、WebSocket 文本/二进制/Deflate/超长 1009、gRPC 调用、OpenAPI JSON 文档）录制「请求 → `(status, normalized_headers, body)`」快照集。
   - 迁移后跑同一套请求，断言状态码、关键响应头与响应体 100% 一致（特别断言旧版签发的加密 Session Cookie——含 `previous_keys` 轮换与 `backend = "cookie"` 无状态模式——可被新版解密，反之亦然）。
2. **性能对比**：
   - 使用 `kxed` 现有 `benchmark/`（`kxed-saturate`）在同机同配置下对比改前（axum 0.8.9）与改后（自有 HTTP 层）的纯路由吞吐（RPS）、P50/P99 延迟、单请求堆分配次数与内存占用，目标：P99 延迟与 RPS 不劣于改前，堆分配减少（得益于去 `&mut self` clone 与零分配 `Guard`）。
3. **锁文件单版本与清零门禁**：
   - `cargo tree --locked -i axum` 与 `cargo tree --locked -i axum-core` 在 `kxed` 以及 `growth-workspace` 全部 `gw-*` 依赖树中均返回 **0 命中**（`growth-workspace` 全仓 `Cargo.lock` 在批 5 清理 4 个非 kxed 包后彻底清零）。
   - `cargo tree --locked -i matchit` 仅剩 **1 份** `0.9.2`；`cargo tree --locked -i tungstenite` 与 `tokio-tungstenite` 均仅剩 **1 份** `0.30.0`。
   - `kxed` 必过：`cargo test --locked -p xtask`、`cargo xtask code-shape`、各改动包定向与集成测试；`growth-workspace` 必过：全部受影响应用 `:lint` 与带库集成测试。

---

## 7. 工作量估算（按提交数与文件数，不拍天数）

| 仓库 | 改动 Crate 数 | 改动 `.rs` 文件数（src / test） | 预估提交数 | 性质拆解 |
| :--- | :---: | :---: | :---: | :--- |
| **`kxed`** | 10 / 17 | **1,010**（547 / 463）+ 10 `Cargo.toml` | 10~12 | 核心重写 ~3,000 行（底座 + 4 个插件去第三方胶水）；其余 ~700+ 文件主要为 `axum::http::` → `kxed::http::` 路径替换 |
| **`growth-workspace`（随 kxed 必改）** | 18 / 27 | **414**（213 / 201） | 8~11 | 绝大部分为 `use kxed::axum::` → `use kxed::http::` 机械替换；实质逻辑调整集中在 5 处 `http_transform`、3 处自定义 `FromRequestParts`、1 处 WS、1 处 Multipart |
| **`growth-workspace` + `gwd`（本轮必做非 kxed，排最后单独上线）** | 5 | **9**（2 / 7） | 1 | `okcall-core`、`gwd-agent` 及 3 个测试 mock |
| **合计** | **33** | **1,433** | **19~24** | — |

---

## 8. 已定稿决策记录（2026-12-25 17:33 用户拍板 + 总控放行）

1. **URL 路由器**：直接依赖 `matchit 0.9.2`（0 依赖、持续维护、100% 语法兼容），必要时随时 vendor。
2. **`tower-sessions` / `tower-cookies`**：本轮同步替换为 `tower-sessions-core`（无 `axum-core`）+ `cookie 0.18` 单层中间件，彻底清零 `axum-core`。
3. **`tower-http`（`ServeDir`/`Cors`/`Compression`）**：**本轮一次清零**，全部自写替换，不留过渡适配层。
4. **5 处非 kxed 包（`okcall-core`、`okcall-rt`、`okcall-sms`、`gw-sms`、`gwd-agent`）**：纳入本轮范围，排在最后单独提交、单独上线，不与 `gw-*` 混发。
