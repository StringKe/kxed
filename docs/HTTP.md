# HTTP 参考

本文是原生 HTTP 路由层（`App::routes`）的速查手册，涵盖路由挂载、`AppErr` 错误映射、分组中间件、上下文方法、幂等键提取器与 `TestApp` 集成测试。常规业务 JSON 接口优先写成 [Procedure](PROCEDURE.md)；处理第三方 Webhook 原始字节验签、multipart 流式上传、HTML 模板、静态目录或自定义 Axum 中间件时使用本文接口（入门步骤见 [HTTP 路由教程](guide/18-http.md)）。

```mermaid
flowchart LR
    req["入站 HTTP 请求"] --> admit["连接准入与 ClientIp 还原"]
    admit --> sec["Security 与 Auth 管线"]
    sec --> hit{"命中业务路由?"}
    hit -- "否" --> fb["fallback 或 404"]
    hit -- "是" --> mw["范围 layer（顶层 -> group -> 单路由）"]
    mw --> ext["提取器解析与 Valid 校验"]
    ext --> h["执行 Handler 返回 Result"]
```

## 路由与错误写法

`App::routes` 将 `&mut kxed::http::Router` 传给闭包配置路由与中间件：

<!-- 不编译：示意顶层中间件、普通路由与 /admin 路由分组组合，index 与 stats 由应用定义 -->
```rust,ignore
use kxed::axum::extract::Request;
use kxed::axum::middleware::{from_fn, Next};
use kxed::axum::response::Response;

async fn no_store(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response.headers_mut().insert(
        kxed::axum::http::header::CACHE_CONTROL,
        kxed::axum::http::HeaderValue::from_static("no-store"),
    );
    response
}

App::new().routes(|router| {
    router
        .layer(from_fn(no_store))
        .route("/", get(index))
        .group("/admin", |admin| {
            admin.route("/stats", get(stats));
        });
});
```

`kxed::http::Router` 常用挂载方法速查：

| 场景需求 | `Router` 写法 | 说明 |
| --- | --- | --- |
| 注册单方法或多方法路由 | `route("/items", get(list).post(create))` | 接收 prelude 的 `get`、`post` 等返回的 `MethodRoute`（简写 `router.get(path, h)` 等价）；`./app routes` 自动列出全部方法，转原生写 `.into_axum()` |
| 同步登记 OpenAPI（`openapi` feature） | `api(routes!(h))` | handler 标 `#[utoipa::path]`，单次 `routes!` 仅放同一路径上的 handler，见 [OpenAPI 文档](guide/22-openapi-http-client.md#openapi-文档) |
| 不限方法或指定方法集合 | `any(path, h)` / `route(path, kxed::http::on(filter, h))` | `any` 同时接收 `GET`，读 Cookie 且有写副作用的回调请限定 `post` |
| 接入现成 axum `MethodRouter` | `route(path, kxed::http::MethodRoute::from_axum(r))` | 直接传 `MethodRouter` 会编译报错并提示该转换写法 |
| 路由分组与局部中间件 | `group("/admin", \|g\| { g.layer(..).route(..); })` | 组内路径拼接在前缀后，`g.layer(..)` 仅作用于该组 |
| 按域名隔离的路由子树 | `host("ingest.example.com", \|h\| ..)` / `host_from_config("routing.ingest_host", \|h\| ..)` | 按规范化请求 `Host` 分发独立 HTTP/WS 路由与中间件，命中域名后未匹配路由直接返 `404`，绝不回退默认路由树 |
| 挂载或合并现成 `axum::Router` | `nest_axum(prefix, r)` / `merge_axum(r)` / `map_axum(\|r\| ..)` | `App::axum_router(r)` 会丢弃传入 Router 自带的 fallback（如 tonic 的 `UNIMPLEMENTED`），`merge_axum` 则保留它作为全局兜底 |
| 注册 WebSocket 或未匹配兜底 | `ws(path, handler)` / `fallback(handler)` | `ws` 等价于 `App::ws`；`fallback` 处理未命中任何路由的请求 |

> [!IMPORTANT]
> 重复挂载相同 `(path, method)` 或同位置路径参数名不一致（如 `/notes/{id}` 与 `/notes/{note}`）会在启动与 `config check` 时报 `conflicting HTTP route <path>: ..`；原生路由合并冲突报 `conflicting axum router: ..`。所有 handler 与 Fabric 内部通信共享 Tokio 工作线程，同步 I/O、重计算或长耗时阻塞锁必须放入 `tokio::task::spawn_blocking`（或 `PluginTasks::spawn_blocking`），否则会卡死同线程心跳与其他连接。

进阶扩展见 [HTTP 进阶](guide/19-http-advanced.md)、[文件上传与对象存储](guide/20-files-storage.md)、[多语言、模板与 SSE](guide/21-i18n-templates.md) 及 [TLS 与 gRPC](guide/25-tls-grpc.md)。

### 返回错误

handler 统一返回 `Result<T, AppErr>`，框架自动序列化为标准 JSON `ErrorBody`；Task、Resident、Event、`CacheError`、`AuthError`、`ObjectStoreError`、`SessionError` 与 SeaORM `DbErr` 均可直接用 `?` 传播（映射规则见 [SPEC 第 3.2 节](SPEC.md#32-官方插件和请求-pipeline) 与 [第 12 节](SPEC.md#12-有界接纳和错误语义)）。

| 错误构造或输入异常 | HTTP 状态码与错误码 | 响应与重试语义 |
| --- | --- | --- |
| `AppErr::bad_request(m)` / `conflict(m)` / `unprocessable(m)` | `400` / `409` / `422` | 原样向客户端输出消息 `m` |
| `AppErr::unauthorized()` / `AppErr::forbidden()` | `401 unauthorized` / `403 forbidden` | 业务「未登录」与「无权限」标准响应 |
| `AppErr::not_found()` | `404 not_found` | 消息固定为 `not found`（与 `Decision::NotFound` 逐字节一致）；需自定义文案写 `AppErr::new(StatusCode::NOT_FOUND, m)` |
| `AppErr::internal(d)` / `?` 传播 `io::Error` 等 | `500`（消息固定 `internal error`） | 详细原因 `d` 仅写服务端日志；分类为结果未知，幂等调用与持久订阅会触发重试 |
| `AppErr::wiring(d)` / `AppErr::invariant(d)` | `500`（消息固定 `internal error`） | 分别表示「缺少插件/接线错误」与「库内数据违反不变量」；重试结果不变，分类为已决（不重发） |
| `.with_code(c)` / `.with_detail(k, v)` / `.with_field_error(f, m)` / `.with_retry_after(d)` | 保持原状态码 | 附加机器错误码、`details` 扩展键值、字段级错误映射或 `Retry-After` 响应头 |
| 请求提取失败（JSON / Form / Query / Path） | `400`（缺对应 `Content-Type` 返 `415 unsupported_media_type`） | 进入 handler 前直接拦截，分别返回 `invalid_json`、`invalid_form`、`invalid_query` 或 `invalid_path` |
| `kxed::http::extract::Valid<Json<T>>` 校验未通过 | `422 validation_failed` | `T` 派生 `Validate` 并标 `#[garde(..)]`（仅用自定义 `Context`/`inner` 写 `#[derive(garde::Validate)]` 时才需显式依赖 `garde 0.23`） |

动态查库字段校验（如邮箱已注册）在 handler 内构造 `FieldViolation` 传给 `ValidationRejection::new_localized`（配合 `HeaderMap` 与 `i18n` 插件自动按语言翻译 `validation-<rule>`，见 [i18n 校验文案](../crates/plugins/docs/I18N.md#校验文案)）；SSR 表单失败回显见 [模板重渲染](../crates/plugins/docs/TEMPLATES.md#表单校验失败后重渲染) 与 [Session 闪存](../crates/plugins/docs/SESSION.md#闪存与表单回显)。

> [!WARNING]
> **产生数据库写入等副作用后，切勿直接用 `?` 传播可能返回 503 的调用**（如 `ctx.emit` 队列满返回 `Reject::Busy`）：HTTP 503 代表「请求确定未执行」，网关或客户端自动重发会导致重复下单。请把可能过载的调用移到落库前，或在落库后改写 `.after_side_effect()?` 将 503 转为 500：

<!-- 不编译：示意落库后通过 after_side_effect 防止 503 触发客户端重复下单 -->
```rust,ignore
async fn place_order(ctx: AppCtx, Json(order): Json<NewOrder>) -> Result<Json<OrderId>, AppErr> {
    let id = orders::insert(&ctx, &order).await?;
    ctx.emit(OrderPlaced { id }).await.after_side_effect()?;
    Ok(Json(id))
}
```

## 路由分组与局部中间件

通过 `layer` 在顶层、分组或单条路由三个粒度挂载中间件（外层先于内层执行，同层按书写顺序执行；`require_role` 与 `require_permission` 已在 prelude 导出，在解析请求体前拦截未授权访问）：

<!-- 不编译：示意单条路由 layer 与分组角色守卫组合 -->
```rust,ignore
use kxed::axum::middleware::from_fn;

App::new().routes(|router| {
    router
        .route("/", get(index))
        .route("/export", get(export).layer(from_fn(no_store)))
        .group("/admin", |admin| {
            admin
                .layer(require_role("admin"))
                .route("/stats", get(stats))
                .route("/users", get(users));
        });
});
```

| 挂载位置 | 代码写法 | 作用边界与启动预检约束 |
| --- | --- | --- |
| 全部业务 HTTP 路由 | `router.layer(..)` | 包裹整张表内的全部业务 HTTP 路由（与书写行序无关）；表内含 `ws` 或无任何 HTTP 路由时启动直接报错 |
| 指定前缀路由组 | `router.group("/admin", \|g\| { g.layer(..); })` | 仅包裹该组（纯共享中间件前缀可写 `""`）；组可嵌套，但不可在组内调顶层专用的 `map_axum` / `merge_axum` / `fallback` |
| 单条路径路由 | `get(a).layer(x).post(b)` | 挂在 `MethodRoute` 上，包裹该路径下的全部 HTTP 方法（`GET` 与 `POST` 均经过 `x`） |

`layer` 仅在命中了具体业务 HTTP 路由后运行（不会把未匹配路径的 `404` 变成 `401`，也不作用于 `fallback`、插件自带路由与 WebSocket）。若应用同时有全局 HTTP 中间件与 WebSocket 路由，请把 HTTP 路由与 `layer` 放进 `router.group("", ..)`，将 `ws` 留在顶层。

启用 `static-files` feature 并配置 `static_files.spa.dir` 或 `static_files.spas[]` 后，框架会在无任何业务路由命中时提供单/多 SPA 静态托管、伪静态解析与历史路由回退（详见 [配置参考](CONFIGURATION.md)）：

- **路由优先级与冲突**：不影响 `/healthz`、`/readyz`、`/metrics`、`/_rpc/*`、`/openapi.json` 与业务路由；若应用同时注册了自定义 `Router::fallback`，或合并 `static_files.spa` 与 `static_files.spas[]` 后存在重复 `(host, route)`，`config check` 与启动期均 fail-closed 报错。
- **多 SPA 分派与隔离**：先按请求 `Host`（去端口、小写）在绑定该 `host` 的 SPA 组内按路径段边界做最长 `route` 前缀匹配，未命中再匹配无 `host` 组。一旦命中子 SPA（如 `/games/wingo`），仅在该子 SPA 目录内剥离前缀处理，缺失资源或命中 `api_prefixes` 直接返回 404，绝不穿透回退到根 SPA。非根子 SPA 在 `GET`/`HEAD` 精确请求无尾斜杠路径且属于页面导航（`Accept` 含 `text/html`，开启 `navigation_accept_any` 时也含 `*/*` 或缺 `Accept`）时返回 `308 Permanent Redirect` 到带尾斜杠路径（保留 query string）。
- **伪静态与回退查找链**：先查精确文件 `<dir>/<rel>`（命中 `immutable` glob 的返回 `public, max-age=31536000, immutable`，其余返回 `no-cache` 与 blake3 内容哈希 ETag 支持 304）；开启 `clean_urls` 时再依次探测 `<dir>/<rel>.html`（末段不含 `.`）与 `<dir>/<rel>/index.html`（直返 200、`no-cache`、blake3 ETag、SPA CSP、`Vary: Accept`，均受符号链接根边界约束）；仍未命中时，仅对 `GET`/`HEAD`、`Accept` 含 `text/html`、不在 `api_prefixes` 下且末段无 `.` 或后缀在 `fallback_extensions` 白名单内的请求回退 `index.html`；开启 `navigation_accept_any` 时，站点根与末段无 `.` 的路径在 `Accept` 缺失或含 `*/*` 时也回退，其余恒返回 404。
- **安全与认证协同**：SPA fallback 经过与业务路由同一组 `Security`（含 `trusted_hosts`、安全响应头与限流）和 `Session` 层，同时在启用 `AuthPlugin` 时允许匿名加载 SPA 页面与静态资源，业务路由与 `/_rpc/*` 仍受 `auth.default_policy` 保护。

### 域名隔离路由（`Router::host` 与 `Router::host_from_config`）

当单个二进制需要按不同域名提供隔离入口（如采集域名 `ingest.example.com` 与主站域名隔离）时，使用 `Router::host` 或从配置读取域名的 `Router::host_from_config`：

<!-- 不编译：示意静态域名路由与配置键动态绑定域名路由子树，ingest 与 metrics_ws 由应用定义 -->
```rust,ignore
App::new().routes(|router| {
    router
        .route("/", get(index))
        .host("ingest.example.com", |ingest| {
            ingest
                .layer(from_fn(no_store))
                .route("/events", post(ingest_events));
        })
        .host_from_config("routing.ws_host", |ws| {
            ws.ws("/stream", stream_ws);
        });
});
```

域名路由遵循四条隔离不变量与预检规则：

- **主机名规范化与请求校验**：绑定域名不区分大小写，IPv6 统一规范化为 `[addr]`，拒绝空串、空白、端口、协议头、路径与 `*` 通配符；入站请求同时解析 HTTP/1.1 `Host` 头与 HTTP/2 `:authority`，自动剥离合法 `:port` 与尾点，遇多个 `Host` 头、畸形值或 `Host` 与 `:authority` 不一致统一返 `400 Bad Request`。
- **强隔离不回退**：命中已注册域名的请求只在该域名路由树内匹配，未命中直接返回 `404`，绝不回退默认路由树或插件默认路由；顶层 `router.layer(..)` 不作用于域名子树，需在闭包内对 `RouteGroup` 单独调用 `layer(..)`。
- **配置键动态开关与冲突拦截**：`host_from_config` 启动前自动认领该精确键路径（不触发 `config.strict` 未认领报错），配置值为 `""` 或 `null` 时禁用该组，缺键、非字符串或非法域名在 `config check`、`routes` 与启动期统一报配置错误；重复绑定同一域名会自动合并路由（冲突路径、重复 WS 或抢占 `/healthz`、`/readyz`、`/metrics` 直接报错），`Router::into_axum` 仅支持静态 `Router::host`。
- **`./app routes` 输出 `host` 列**：存在至少一条生效的域名路由时，`./app routes` 表格自动追加 `host` 列（`--json` 条目同步附带 `host` 字段），默认路由树上的条目该列为空。

#### 多 Host `SitePolicy` 的模板、品牌错误页与词库域

在 `Router::host`、`Router::hosts`、`Router::host_pattern` 或路径分组上调用 `.site_policy(SitePolicy::new()...)` 时，可一并声明该站点的模板命名空间、品牌错误页目录与 i18n 词库域，由前置阶段按「Host 策略 -> 路径前缀策略」顺序叠加（`merge_overlay`）后写入请求扩展：

- **模板命名空间与品牌错误页（`SiteTemplatePolicy`）**：`with_template_namespace("brand-a")` 绑定 `[templates.sites.brand-a]` 或 `TemplatesPlugin::with_site_dir` / `with_site_embedded` 注册的独立模板环境；`with_error_pages_dir("brand-a/errors")` 覆写该站点错误页目录。`HttpStage::ErrorPages` 按「`SitePolicy.template.error_pages` -> 站点配置 `error_pages` -> 站点命名空间 + 全局 `error_pages` -> 基础默认错误页」逐级查找并回退。
- **词库域与语言边界（`SiteLocalePolicy`）**：`with_locale("zh-CN", ["zh-CN", "en"])` 约束站点可协商语言，`.with_locale_catalog("brand-a")` 绑定 `[i18n.sites.brand-a]` 或 `I18nPlugin::with_site_dir` / `with_site_catalog` 词库域。`RequestLanguage`、模板内建 `t()` 与 `ctx.site_i18n()` 均按「站点词库优先，未命中沿 `[locale, fallback, en]` 交错回退全局词库」查找。
- **上下文读取与中间件位置**：handler 可通过 `ctx.site_policy()` 读取当前请求生效的 `Option<&SitePolicy>`；`TemplatesPlugin` 请求上下文中间件挂接在 `Authorization` 之后、`HostDispatch` 之前，保证全部域名子树均可读取完整 `kxed` 上下文与站点分层 `t()`。

## 上下文的方法

`AppCtx`、`Ws`、`Tcp`、`Udp`、`TaskCtx`、`MapCtx`、`ReduceCtx` 与 `ResidentCtx` 共用同一套扩展方法（Livecell 页面动作先调 `LivecellPlugin::app_ctx()` 获取上下文，见 [页面动作调用能力](../crates/livecell/docs/LIVECELL.md#页面动作调用-kxed-能力)）：

| 上下文方法 | 返回类型 | 用途说明 |
| --- | --- | --- |
| `require_state::<T>()` / `state::<T>()` | `Result<Arc<T>, AppErr>` / `Option<Arc<T>>` | 读取 `App::provide`、`provide_with` 或插件注入的共享依赖（缺失返 500 `state_not_registered`；路由表不使用 axum `State`） |
| `config::<T>()` / `environment()` | `Result<Arc<T>, ConfigError>` / `Result<String, ConfigError>` | 读取按类型缓存的 `ConfigSection` 配置段与当前 `KXED_ENV` 环境名 |
| `app()` | `&AppCtx` | 转为 `&AppCtx` 引用，便于编写跨 HTTP / Task / WS 通用的业务辅助函数 |
| `client_ip()` | `Option<IpAddr>` | 按 `security.trusted_proxy` 还原后的真实客户端 IP（HTTP handler 也可直接提取 `ClientIp`，切勿手读 `X-Forwarded-For`；TCP/UDP/Task/Resident 中为 `None`） |
| `site_policy()` | `Option<&SitePolicy>` | 读取当前 HTTP 请求按 Host 与路径前缀叠加后的前置站点策略（包含会话、安全、语言与模板覆写；非 HTTP 场景为 `None`） |
| `require_identity().await` / `grants().await` | `Result<Arc<Identity>, AppErr>` / `Result<Grants, AppErr>` | 获取已登录身份与权限集（未登录 401，认证存储暂不可用返带 `Retry-After` 的 503；Task 与 Resident 不继承请求身份，调用恒返 401） |
| `require_role(r).await` / `require_permission(p).await` | `Result<(), AppErr>` | 校验角色或权限，缺失返 `403 forbidden`（支持 `*_of(guard)` 多域变体） |
| `authorize(action, &obj).await` / `can(action, &obj).await` | `Result<(), AppErr>` / `Result<bool, AppErr>` | 执行 `App::policy` 注册的对象级授权判定（见 [认证教程](guide/07-auth.md#对象级授权)） |
| `crypto()` / `signer()` | `Result<Crypto, AppErr>` / `Result<Signer, AppErr>` | 基于 `app.key` 加解密数据、签发防篡改 URL 与令牌（见 [加密与签名](guide/23-signing-webhooks.md#加密与签名)） |
| `http_drain_signal()` | `Result<Arc<HttpDrainSignal>, AppErr>` | 自定义 SSE 或长轮询监听 `draining()` 在停机排空时主动收尾（见 [SPEC 长响应](SPEC.md#server-sent-events-与长响应)） |
| 内置能力与官方插件句柄 | 对应句柄结果 | 内置 `submit`、`emit`、`resident`、`push`、`broadcast`、`disconnect_user`；开启插件后直接调 `db()`、`cache()`、`http()`、`notify(..)`、`render_template(..)`、`i18n()`、`accounts()` 等（见 [SPEC 公开名字](SPEC.md#公开名字与-prelude)） |

HTTP 请求上 `require_identity` 直接读取准入阶段已验明的身份；而在 WebSocket 连接上调用 `require_*` 会复查服务端认证记录，确保登出或吊销后及时拦截（详见 [认证撤销合同](../crates/plugins/docs/AUTH.md#撤销与活动)）。纯内存或配置构造的单例用 `App::provide` / `provide_with` 注入；带连接池与停机排空的资源封装为 [Plugin](../crates/core/docs/PLUGIN.md#1-五分钟跑通一个-plugin)。

## 幂等键请求头

接收客户端重试请求的写接口可直接提取 `IdempotencyKeyHeader`（或可选的 `Option<IdempotencyKeyHeader>`），传给 Task 或 Event 的 `.maybe_key(..)`：

<!-- 不编译：示意提取 Idempotency-Key 请求头并绑定到后台任务提交 -->
```rust,ignore
use kxed::http::extract::IdempotencyKeyHeader;
use kxed::task::TaskId;

async fn submit_order(
    ctx: AppCtx,
    key: Option<IdempotencyKeyHeader>,
    Json(order): Json<NewOrder>,
) -> Result<Json<TaskId>, AppErr> {
    let handle = ctx.submit(PlaceOrder::from(order)).maybe_key(key).await?;
    Ok(Json(handle.id()))
}
```

- **格式校验**：参数写成必填 `IdempotencyKeyHeader` 时缺头、空值、含不可见 ASCII 或拼接作用域后超出 `kxed::limits::MAX_IDEMPOTENCY_KEY_BYTES` 均返回 `400 task_invalid_idempotency_key`。
- **按用户自动隔离作用域**：已登录请求自动绑定当前用户作用域；匿名请求共享匿名作用域（客户端应传随机 UUID）。手工拼键可调 `IdempotencyKeyHeader::scope(ctx.request_context(), &raw_key)?` 复用同一隔离规则（详见 [Task 幂等合同](../crates/runtime/docs/TASK.md#4-deadlineretry-和幂等)）。

## SEO / AIO / GEO 与 SPA 首屏注入

`kxed::http` 与 `kxed::http::seo` 内置搜索引擎与生成式检索（AIO / GEO）原语，以及 CSR SPA 首屏 `<head>` 与初始态注入能力：

| 能力 | 公开符号 | 说明 |
| --- | --- | --- |
| Sitemap 多语言、图片与 XSL | `sitemap::SitemapWriter`、`SitemapIndexWriter`、`SitemapUrl`、`SitemapAlternate`、`SitemapImage` | 流式 50,000 条 / 50 MiB 分片，按需动态拼装 `xmlns:xhtml` 与 `xmlns:image`，支持 `.with_stylesheet(...)` 注入 XSL 样式表与 `push_localized_cluster(...)` 一键输出互链 `xhtml:link`（含 `x-default`） |
| `robots.txt` 构建器 | `RobotsTxt`、`AI_TRAINING_BOTS`、`AI_SEARCH_BOTS` | 按 `User-agent` 分组声明 `Allow`/`Disallow`/`Crawl-delay`/`Sitemap`，内置 `disallow_ai_training()` 与 `allow_ai_search()` 预设并实现 `IntoResponse` |
| `llms.txt` 与 Markdown 响应 | `LlmsTxt`、`LlmsSection`、`LlmsLink`、`strip_html_comments`、`EtaggedMarkdown`、`llms_response` | 按 `llmstxt.org` 生成索引与剥离内部注释的全量语料，返回 `text/markdown; charset=utf-8`、blake3 弱 `ETag` 与 `If-None-Match` 304 协商 |
| Markdown 内容协商 | `kxed::http::accepts_markdown` | 精确解析 `Accept: text/markdown`（忽略 `q=0`，拒绝子串与引号参数伪造），便于同路由为 AI 代理返回干净 Markdown |
| 响应头爬虫控制 | `XRobotsTag`、`XRobotsTagLayer`、`XRobotsTagService` | 提供 `noindex()`、`noindex_nofollow()`、`none()` 与 `.layer()` 中间件，为后台、草稿或 404 响应统一附带 `X-Robots-Tag` |
| `<head>` 与 JSON-LD 增强 | `PageHead`、`HeadPreload`、`OpenGraph`、`ArticleJsonLd`、`SoftwareJsonLd` | 支持 `markdown_alternate`、`preload`、`OpenGraph` 图片尺寸与文章时间，以及防 `</script>` 注入的 `json_ld_breadcrumbs` / `json_ld_article` / `json_ld_faq` / `json_ld_software` |
| CSR SPA 首屏 `<head>` 与初始态注入 | `SpaHeadInjector`、`SpaInjection`、`inject_spa_html`、`SPA_HEAD_PLACEHOLDER`、`SPA_STATE_PLACEHOLDER` | 托管 `static_files.spa` 时按请求替换 `<!--kxed:head-->` 与 `<!--kxed:state-->`，安全转义 `window.__KXED_STATE__` 并输出 blake3 弱 ETag 与 304 |

<!-- 不编译：示意在路由中挂载 robots.txt、llms.txt、X-Robots-Tag 与 SPA 首屏注入 -->
```rust,ignore
use kxed::axum::http::HeaderMap;
use kxed::http::seo::{llms_response, LlmsTxt, RobotsTxt, SpaHeadInjector, SpaInjection, XRobotsTag};
use kxed::http::{PageHead, SoftwareJsonLd};
use kxed::prelude::*;

let robots = RobotsTxt::new()
    .user_agent("*")
    .allow("/")
    .disallow("/admin/")
    .allow_ai_search()
    .sitemap("https://example.com/sitemap.xml");

let llms = LlmsTxt::new("my-app")
    .summary("单二进制全栈 Rust 应用")
    .render();

let spa_injector = SpaHeadInjector::new(|uri, _headers| async move {
    let head = PageHead::new()
        .title(format!("Page {}", uri.path()))
        .json_ld_software(&SoftwareJsonLd::new("my-app").url("https://example.com/"));
    Some(SpaInjection::head(head).with_state(serde_json::json!({ "path": uri.path() })))
});

App::new()
    .plugin(spa_injector)
    .routes(move |router| {
        let robots = robots.clone();
        let llms = llms.clone();
        router
            .route("/robots.txt", get(move || async move { robots.clone() }))
            .route("/llms.txt", get(move |headers: HeaderMap| async move { llms_response(&headers, llms.clone()) }))
            .group("/preview", |g| g.layer(XRobotsTag::noindex().layer()));
    });
```

## 静态资源指纹与轻量 PWA 辅助

- **静态资源 `blake3` 内容指纹（`kxed::http::AssetManifest`）**：启用 `static-files` 并配置 `static_files.mounts` 后，启动时自动递归扫描静态目录计算 8 位小写十六进制 `blake3` 指纹并注册 `AssetManifest` 至 `AppState`。模板内调用 `asset_url("/static/app.css")` 自动输出 `/static/app.css?h=<8hex>`；静态文件服务层收到与当前文件指纹匹配的 `?h=<hash>` 请求时，自动下发 `Cache-Control: public, max-age=31536000, immutable`（未带指纹或指纹不匹配时回退该挂载点的默认 `cache_control`）。
- **轻量 PWA 辅助（`kxed::http::pwa`）**：提供 `WebManifest`（含 `ManifestIcon` 链式构建器，实现 `IntoResponse` 返回 `application/manifest+json; charset=utf-8`、弱 `ETag` 与 `If-None-Match` 304 协商）与 `service_worker_response(js_body, scope)`（返回 `application/javascript; charset=utf-8`、`Cache-Control: no-cache` 及可选 `Service-Worker-Allowed` 头）。

<!-- 不编译：示意注册 manifest.webmanifest 与 sw.js 路由 -->
```rust,ignore
use kxed::http::pwa::{service_worker_response, ManifestIcon, WebManifest};
use kxed::prelude::*;

let manifest = WebManifest::new("My App")
    .short_name("MyApp")
    .start_url("/")
    .display("standalone")
    .theme_color("#111827")
    .icon(ManifestIcon::new("/static/icon-192.png").sizes("192x192").media_type("image/png"));

App::new().routes(move |router| {
    let manifest = manifest.clone();
    router
        .route("/manifest.webmanifest", get(move || async move { manifest.clone() }))
        .route("/sw.js", get(|| async { service_worker_response(include_str!("sw.js"), Some("/")) }));
});
```

## TestApp 方法

启用 `testing` feature 后，`TestApp` 在本机随机回环端口启动完整应用（默认使用内存 SQLite 且隔离外部环境变量，详见 [testing 说明](../crates/kxed/src/testing/README.md) 与 [快照测试教程](guide/29-snapshot-tests.md)）：

| 类别 | 常用方法 | 说明 |
| --- | --- | --- |
| 启动、配置与停机 | `TestApp::start(app)`、`shutdown()`、`url(path)` | 覆盖单键配置传 `kxed::testing::config().with_override(k, v)?` 给 `App::config`；需读本地配置文件用 `kxed::testing::ephemeral(loader)` |
| 构造请求与身份 | `get` / `post` / `get_json` / `post_json`、`acting_as(p).await`、`session_client()`、`with_header(k, v)` | 返回 `TestRequest`（支持链式 `.header(..)`、`.with_token(..)`、`.idempotency_key(..)`、`.query(..)`、`.json(..)`）；`session_client()` 自动维护 Cookie 与同源 `Origin` |
| 响应断言与提取 | `assert_status`、`assert_success`、`assert_json`、`assert_json_path`、`assert_error_code`、`assert_validation_error`、`assert_header`、`assert_header_present`、`assert_no_header`、`assert_redirect`、`header`、`json_path::<T>`、`diagnosis` | `assert_json` 执行子集匹配；断言失败自动附 `diagnosis` 归因；含动态字段的响应配合 `json_redacted` 做快照比对 |
| 异步任务、事件与命令 | `drain_tasks()`、`submissions::<T>()`、`emitted::<E>()`、`broadcasts::<E>(t)`、`clock()`、`ws(path)`、`App::call(argv)` | 等待后台 Task 跑完、断言任务与事件、拨动虚拟时钟；`App::call` 返回 `CommandOutcome`（含 `assert_success`、`assert_code`、`assert_stdout_contains`、`assert_stderr_contains`、`json::<T>`）；多实例集群测试用 `TestCluster` |
