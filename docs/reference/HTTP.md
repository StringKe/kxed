# HTTP 路由

[参考手册](README.md) · [请求与上传示例](../../examples/http-features/README.md)

先选请求入口。多个入口可以放进同一个 `App`，但各自的中间件和访问范围不同。

| 要做什么 | 入口 | 还要检查什么 |
| --- | --- | --- |
| 让同一函数接受 REST 和 RPC | [Procedure](PROCEDURE.md) | 登录要求、输入校验、是否能重试 |
| 接收原始请求、流式上传、返回 HTML | [`App::routes`](#路由与错误写法) | [中间件范围](#路由分组与局部中间件)、[上下文](#上下文的方法)、[幂等键](#幂等键请求头) |
| 多域名共用主端口 | [隔离路由或只切换站点策略](#域名隔离路由routerhost-与-routerhost_from_config) | 用不同 Host 请求同一路径，确认登录、Cookie 和 404 行为 |
| 给内部服务单开端口 | [`App::http_listener`](#独立-http-监听) | 绑定地址、身份验证、请求体限制与进程角色 |
| 提供静态站点 | [SPA 回退](#spa-的静态文件与回退) · [资源指纹和 PWA](#静态资源指纹与轻量-pwa-辅助) | 导航、缺失资源、缓存更新和 [TestApp 断言](#testapp-方法) |

## 路由与错误写法

`App::routes` 把 `&mut kxed::http::Router` 交给闭包。下面的 `no_store` 同时作用于 `/` 和 `/admin/stats`。

<!-- 不编译：示意顶层中间件、普通路由与 /admin 路由分组组合，index 与 stats 由应用定义 -->
```rust,ignore
use kxed::http::middleware::{from_fn, Next};
use kxed::http::{header::CACHE_CONTROL, HeaderValue, Request, Response};

async fn no_store(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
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

### 选择注册方式

| 场景需求 | `Router` 写法 | 说明 |
| --- | --- | --- |
| 注册单方法或多方法路由 | `route("/items", get(list).post(create))` | 接收 prelude 的 `get`、`post` 等返回的 `MethodRoute`（简写 `router.get(path, h)` 等价）；`./app routes` 自动列出全部方法，转底层写 `.into_core()` |
| 批量注册资源路由 | `resource("posts", ResourceRoutes::new().index(list).show(detail))` | 只挂已传的动作。该例生成 `GET /posts` 和 `GET /posts/{id}`，名称分别为 `posts.index` 和 `posts.show`。还可传 `create`、`store`、`edit`、`update`（PUT 与 PATCH）、`destroy` |
| 同步登记 OpenAPI（`openapi` feature） | `api(routes!(h))` | handler 标 `#[utoipa::path]`，单次 `routes!` 仅放同一路径上的 handler，见 [OpenAPI 文档](../guide/22-openapi-http-client.md#openapi-文档) |
| 不限方法或指定方法集合 | `any(path, h)` / `route(path, kxed::http::on(filter, h))` | `any` 同时接收 `GET`，读 Cookie 且有写副作用的回调请限定 `post` |
| 接入底层 `kxed_core::http::MethodRoute` | `route(path, kxed::http::MethodRoute::from_core(r))` | 直接传底层方法路由时用该转换写法 |
| 路由分组与局部中间件 | `group("/admin", \|g\| { g.layer(..).route(..); })` | 组内路径拼接在前缀后，`g.layer(..)` 仅作用于该组 |
| 按域名隔离的路由子树 | `host("ingest.example.com", \|h\| ..)` / `host_from_config("routing.ingest_host", \|h\| ..)` | 按规范化请求 `Host` 分发独立 HTTP/WS 路由与中间件，命中域名后未匹配路由直接返 `404`，绝不回退默认路由树 |
| 挂载或合并底层 `CoreRouter` | `nest_http(prefix, r)` / `merge_http(r)` / `map_http(\|r\| ..)` | `App::http_router(r)` 会丢弃传入 Router 自带的 fallback（如 tonic 的 `UNIMPLEMENTED`），`merge_http` 则保留它作为全局兜底 |
| 注册 WebSocket 或未匹配兜底 | `ws(path, handler)` / `fallback(handler)` | `ws` 等价于 `App::ws`；`fallback` 处理未命中任何路由的请求 |
| 规范化尾斜杠 | `trailing_slash(TrailingSlashPolicy::Trim)` | 默认 `Strict` 区分 `/a` 与 `/a/`。`Trim` 在主端口路由匹配前内部去尾斜杠，`Redirect308` 让客户端带原查询串重定向。根路径保持不变 |
| 挂载多语言页面 | `localized_routes(&["zh-CN", "en"], "en", build)` | 为每个语言标签建立前缀和单语言策略。用 `localized_root_redirect` 从组根路径跳转。标签重复、非法或缺默认语言会阻止启动 |

> [!IMPORTANT]
> 重复挂载相同 `(path, method)` 或同位置路径参数名不一致（如 `/notes/{id}` 与 `/notes/{note}`）会在启动与 `config check` 时报 `conflicting HTTP route <path>: ..`；原生路由合并冲突报 `conflicting http router: ..`。所有 handler 与 Fabric 内部通信共享 Tokio 工作线程，同步 I/O、重计算或长耗时阻塞锁必须放入 `tokio::task::spawn_blocking`（或 `PluginTasks::spawn_blocking`），否则会卡死同线程心跳与其他连接。

路径参数可以只占一段的一部分，例如 `/bot{token}/send` 匹配 `/botabc/send`，取到的值是 `abc`。

要让启动过程检查每条路由是否写明了访问意图，见[声明授权意图](#声明授权意图)。

进阶用法见 [HTTP 进阶](../guide/19-http-advanced.md)、[文件上传与对象存储](../guide/20-files-storage.md)、[多语言、模板与 SSE](../guide/21-i18n-templates.md) 和 [TLS 与 gRPC](../guide/25-tls-grpc.md)。

### 返回错误

处理器返回 `Result<T, AppErr>` 时，默认错误体是 JSON `ErrorBody`。对明确优先接收 HTML 的浏览器导航，框架可将 4xx、5xx 转成错误页。Task、Resident、Event 及常用插件错误可以用 `?` 转换，见[插件错误映射](SPEC.md#插件错误)和[调用结果分类](SPEC.md#12-有界接纳和错误语义)。

| 错误构造或输入异常 | HTTP 状态码与错误码 | 响应与重试语义 |
| --- | --- | --- |
| `AppErr::bad_request(m)` / `conflict(m)` / `unprocessable(m)` | `400` / `409` / `422` | 原样向客户端输出消息 `m` |
| `AppErr::unauthorized()` / `AppErr::forbidden()` | `401 unauthorized` / `403 forbidden` | 业务「未登录」与「无权限」标准响应 |
| `AppErr::not_found()` | `404 not_found` | 消息固定为 `not found`（procedure 的 `can` 拒绝且调用者没有 `view` 权限时，响应与它逐字节一致）；需自定义文案写 `AppErr::new(StatusCode::NOT_FOUND, m)` |
| `AppErr::internal(d)` / `?` 传播 `io::Error` 等 | `500`（消息固定 `internal error`） | 详细原因 `d` 仅写服务端日志；分类为结果未知，幂等调用与持久订阅会触发重试 |
| `AppErr::wiring(d)` / `AppErr::invariant(d)` | `500`（消息固定 `internal error`） | 分别表示「缺少插件/接线错误」与「库内数据违反不变量」；重试结果不变，分类为已决（不重发） |
| `.with_code(c)` / `.with_detail(k, v)` / `.with_field_error(f, m)` / `.with_retry_after(d)` | 保持原状态码 | 附加机器错误码、`details` 扩展键值、字段级错误映射或 `Retry-After` 响应头 |
| 请求提取失败（JSON / Form / Query / Path） | `400`（缺对应 `Content-Type` 返 `415 unsupported_media_type`） | 进入 handler 前直接拦截，分别返回 `invalid_json`、`invalid_form`、`invalid_query` 或 `invalid_path` |
| `kxed::http::extract::Valid<Json<T>>` 校验未通过 | `422 validation_failed` | `T` 派生 `Validate` 并标 `#[garde(..)]`（仅用自定义 `Context`/`inner` 写 `#[derive(garde::Validate)]` 时才需显式依赖 `garde 0.23`） |

动态查库字段校验（如邮箱已注册）在 handler 内构造 `FieldViolation` 传给 `ValidationRejection::new_localized`（配合 `HeaderMap` 与 `i18n` 插件自动按语言翻译 `validation-<rule>`，见 [i18n 校验文案](../../crates/plugins/docs/I18N.md#校验文案)）；SSR 表单失败回显见 [模板重渲染](../../crates/plugins/docs/TEMPLATES.md#表单校验失败后重渲染) 与 [Session 闪存](../../crates/plugins/docs/SESSION.md#闪存与表单回显)。

> [!WARNING]
> **写入后再调用其他服务时，避免让上游重复执行整笔业务。** 后续操作因队列已满等原因返回 503 时，客户端可能直接重发。若顺序允许，先做接纳检查。副作用已发生时，在后续调用上用 `.after_side_effect()?`，把 `NotExecuted` 改为 500 `Indeterminate`。仅凭 503 不能判断整笔业务是否执行，收到 `ledger_commit_indeterminate` 时先[查原单](ERRORS.md#写请求收到-503-或-504)。

<!-- 不编译：示意落库后通过 after_side_effect 防止 503 触发客户端重复下单 -->
```rust,ignore
async fn place_order(ctx: AppCtx, Json(order): Json<NewOrder>) -> Result<Json<OrderId>, AppErr> {
    let id = orders::insert(&ctx, &order).await?;
    ctx.emit(OrderPlaced { id }).await.after_side_effect()?;
    Ok(Json(id))
}
```

## 路由分组与局部中间件

`layer` 可以挂在顶层、路由组或单条路由。先执行外层，同一层按书写顺序执行。对具体记录的访问检查见 [Cedar 授权](../../crates/plugins/docs/AUTHZ.md)。

<!-- 不编译：各 handler 与 no_store 中间件由应用提供 -->
```rust,ignore
use kxed::http::middleware::from_fn;

App::new().routes(|router| {
    router
        .route("/", get(index))
        .route("/export", get(export).layer(from_fn(no_store)))
        .group("/admin", |admin| {
            admin
                .layer(from_fn(no_store))
                .route("/stats", get(stats))
                .route("/users", get(users));
        });
});
```

| 挂载位置 | 代码写法 | 作用边界与启动预检约束 |
| --- | --- | --- |
| 全部业务 HTTP 路由 | `router.layer(..)` | 包裹整张表内的全部业务 HTTP 路由（与书写行序无关）；表内含 `ws` 或无任何 HTTP 路由时启动直接报错 |
| 指定前缀路由组 | `router.group("/admin", \|g\| { g.layer(..); })` | 仅包裹该组（纯共享中间件前缀可写 `""`）；组可嵌套，但不可在组内调顶层专用的 `map_http` / `merge_http` / `fallback` / `require_route_auth_decls` |
| 单条路径路由 | `get(a).layer(x).post(b)` | 挂在 `MethodRoute` 上，包裹该路径下的全部 HTTP 方法（`GET` 与 `POST` 均经过 `x`） |

`layer` 仅在命中了具体业务 HTTP 路由后运行（不会把未匹配路径的 `404` 变成 `401`，也不作用于 `fallback`、插件自带路由与 WebSocket）。若应用同时有全局 HTTP 中间件与 WebSocket 路由，请把 HTTP 路由与 `layer` 放进 `router.group("", ..)`，将 `ws` 留在顶层。

### 声明授权意图

授权意图是一条随路由登记的说明，写明这条路由检查哪个动作，或者为什么公开。要保证新接口不会漏写，在顶层调用 `require_route_auth_decls()`。缺声明、动作 ID 为空或公开理由为空时，应用启动失败，`./app config check` 也不通过。两处的报错都一次列出全部有问题的路由。

<!-- 不编译：摘自 ../../crates/kxed/src/protocol/router/tests/mod.rs，是测试函数里的片段 -->
```rust,ignore
strict_router
    .require_route_auth_decls()
    .get("/records", || async { "list" })
    .action_id("Record::Action::List")
    .get("/status", || async { "ok" })
    .public("health_probe")
```

- `.action(动作枚举)`、`.action_id(..)`、`.public(理由)` 和 `.with_auth_decl(RouteAuthDecl)` 都标记紧前面那一次注册。一次注册里的全部方法共用这条声明，`resource` 与 `embedded_assets` 一次注册的多条路由也共用。前面没有路由，或紧前面是 `group`、`host`、`ws`、`fallback` 时，记为启动错误。
- 也可以把声明写在方法路由上，例如 `get(list).public("公开列表")`。`MethodRoute::with_auth_decl` 接收现成的 `RouteAuthDecl`，`auth_decl()` 读回它。
- `route_auth_decls()` 返回每条路由的路径、方法和声明，可用来导出权限表。`validate_route_auth_decls()` 返回全部问题的文字列表，适合写进测试。
- `group`、`host`、`hosts`、`host_from_config` 和 `host_pattern` 闭包里登记的路由同样要声明，声明写在闭包里那条路由上。组内路由在清单和报错里是完整路径，域名组的路径前带域名，例如 `host "a.example.com" /users`。
- `require_route_auth_decls()` 管整个应用，只能在顶层调用，写进组的闭包会编译失败。
- 用 `nest_http`、`merge_http`、`map_http` 或 `App::http_router` 挂进来的 `CoreRouter`，按挂载后的路径逐条进清单，方法列成 `*`。前三个后面紧跟的一条声明覆盖这次挂进来的全部路径，例如 `router.nest_http("/internal", api).action_id("Internal::Action::Read")`。`App::http_router` 后面没有地方写声明，开了严格检查时改用 `merge_http`。
- 清单不含 WebSocket 路由、gRPC 服务、`fallback`、静态目录、Procedure 和插件自带的路由，也不含 `App::http_listener` 与插件 `register_http_listener` 注册的[独立 HTTP 监听](#独立-http-监听)。`map_http` 给已有路径补的方法也看不出来。这些入口的访问控制要单独核对。
- 声明只用于检查和导出，不拦请求。实际访问控制仍由认证插件和[业务授权](../../crates/plugins/docs/AUTHZ.md)完成。

### 组合底层路由树

可复用的模块常返回一棵 `kxed::http::CoreRouter`。`CoreRouter` 是不带 kxed 路由表信息的底层路由器。先在它上面拼好，再用 `nest_http` 挂进应用。

<!-- 不编译：示意把子路由树挂到应用的 /internal 前缀下 -->
```rust,ignore
use kxed::http::router::get;
use kxed::http::CoreRouter;

let reports = CoreRouter::new().route("/daily", get(|| async { "daily" }));
let api = CoreRouter::new().nest("/reports", reports);

App::new().routes(|router| {
    router.nest_http("/internal", api);
});
```

| 要做什么 | `CoreRouter` 方法 | 出错时 |
| --- | --- | --- |
| 加一条路由 | `route`、`try_route` | `route` panic。`try_route` 返回 `Err`，原表不变 |
| 合并两棵树 | `merge`、`try_merge` | 路径方法重复，或两边都有自定义 `fallback` |
| 挂到前缀下 | `nest`、`try_nest` | 前缀不以 `/` 开头，或挂载后路径冲突 |
| 设置或清掉兜底 | `fallback`、`fallback_service`、`reset_fallback` | 后设置的兜底覆盖先设置的 |
| 不经 `App` 单独使用 | `into_service`、`call_oneshot` | 只在不带状态的 `Router<()>` 上可用 |

不带 `try_` 的方法把同样的冲突变成 panic。路由来自配置或插件列表时用 `try_` 版本，把错误交回启动流程。

`nest` 在进入子路由前去掉前缀，`OriginalUri` 仍保留完整路径。子路由的自定义 `fallback` 只在前缀内生效。前缀写 `/` 或空串等同于 `merge`，子路由的 `fallback` 这时会接管全站未匹配路径，挂载前先 `reset_fallback()`。

### SPA 的静态文件与回退

启用 `static-files`，配置 `static_files.spa.dir` 或 `static_files.spas[]`。自定义 `Router::fallback` 或重复的 `(host, route)` 会使配置检查失败。

1. 优先匹配业务路由、探针、RPC 和 OpenAPI 路径。
2. 去掉 Host 的端口并转成小写。先查绑定域名的站点，再查未绑定的站点。各组按路径段选择最长前缀。
3. 去掉站点前缀，在该目录查找文件。子站缺少资源时返回 404，不回到根站。导航到缺少末尾斜杠的子站根路径时，返回 308 并保留查询串。
4. 开启 `clean_urls` 后，对末段无点号的路径尝试 `<rel>.html`，再查 `<rel>/index.html`。符号链接也必须留在站点根目录。
5. 文件未命中时，按下表判断能否返回首页。

| 条件 | 结果 |
| --- | --- |
| 命中 `api_prefixes` 或方法不是 GET、HEAD | 404 |
| `Accept` 包含 `text/html`，且末段无点号或扩展名在 `fallback_extensions` 中 | 返回首页 |
| 开启 `navigation_accept_any`，路径为站点根或末段无点号，且缺少 `Accept` 或包含 `*/*` | 返回首页 |
| 其他 | 404 |

匹配 `immutable` 的文件缓存一年，其余文件用 `no-cache` 和 ETag 协商。静态页面沿用 Security 和 Session，允许匿名加载。业务接口仍执行认证策略。

### 域名隔离路由（`Router::host` 与 `Router::host_from_config`）

将采集服务放到 `ingest.example.com`，并从配置读取实时流的域名。两个入口各有自己的路由表。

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

| 需求 | 方法 | 如何匹配 |
| --- | --- | --- |
| 只有这个域名能访问一组路径 | `host`、`hosts`、`host_from_config` | 命中独立路由树后，缺少路径返回 404。顶层 `layer` 不作用于这棵树，在域名组内单独挂中间件 |
| 不同租户分别使用子域名 | `host_pattern("{slug}.edge.example.com", build)` | 先匹配精确域名。模式中的参数必须占完整的一段、名称唯一，并保留固定后缀。用 `kxed::http::extract::HostCaptures` 读 `slug` |
| 同一路由按域名要求登录或选择模板 | `host_site_policy`、`hosts_site_policy` | 只登记精确域名策略，继续用主路由、Livecell 与 Fly 页面。同一 Host 还有独立路由树时合并策略，路由仍隔离 |
| 统一域名 | `host_redirect(from, to, status)` | 源与目标必须不同，仅接受 301、302、307、308 |

例如在默认路由树注册 `/account/login`，给 `admin.example.com` 调用 `host_site_policy`，再给 `short.example.com` 调用 `host`。前者能访问登录页，后者只匹配短链组。可参照[多域名后台的请求与断言](../../crates/kxed/tests/multihost_root_panel.rs)。

绑定值只写主机名。域名忽略大小写，IPv6 写成 `[addr]`。端口、协议头、空白、路径和 `*` 会被拒绝。入站请求会去掉合法端口和尾点。多个 `Host`、畸形头或 `Host` 与 `:authority` 不一致返回 400。

`host_from_config` 自动认领指定键。空字符串或 `null` 停用该组，缺键、非字符串或域名非法会使 `config check`、`routes` 和启动失败。重复域名会合并路由，同一方法路径冲突、重复 WebSocket 或抢占探针路径则失败。`Router::into_http` 无法读取动态配置键。

用 `./app routes` 的 `host` 列核对已生效的域名。默认树的这一列为空。再核对 `--json` 输出中的 `unlisted_plugins` 和 `unexpanded_mounts`，动态构造的插件和挂载点下的子路由可能未列出。

#### 多 Host `SitePolicy` 的模板、品牌错误页与词库域

在顶层、域名组或路径组调用 `.with_site_policy(SitePolicy::new()...)`。框架先选择精确域名、域名模式或默认站点，再叠加该站点内最长匹配路径前缀的策略。

`with_auth(SiteAuthPolicy::Required)` 要求登录，保留框架登记的登录页和匿名资源。`Anonymous` 接受可选凭据。`Passthrough` 跳过认证插件的凭据解析并原样保留 `Authorization`，适合自行验签的端点。若该入口不使用会话，再配 `with_stateless_session()`。认证和会话分别由对应插件执行。

- **模板命名空间与品牌错误页（`SiteTemplatePolicy`）**：`with_template_namespace("brand-a")` 绑定 `[templates.sites.brand-a]` 或 `TemplatesPlugin::with_site_dir` / `with_site_embedded` 注册的独立模板环境；`with_error_pages_dir("brand-a/errors")` 覆写该站点错误页目录。`HttpStage::ErrorPages` 按「`SitePolicy.template.error_pages` -> 站点配置 `error_pages` -> 站点命名空间 + 全局 `error_pages` -> 基础默认错误页」逐级查找并回退。
- **词库域与语言边界（`SiteLocalePolicy`）**：`with_locale("zh-CN", ["zh-CN", "en"])` 约束站点可协商语言，`.with_locale_catalog("brand-a")` 绑定 `[i18n.sites.brand-a]` 或 `I18nPlugin::with_site_dir` / `with_site_catalog` 词库域。`RequestLanguage`、模板内建 `t()` 与 `ctx.site_i18n()` 均按「站点词库优先，未命中沿 `[locale, fallback, en]` 交错回退全局词库」查找。
- `TemplatesPlugin` 的请求上下文中间件位于 `Authorization` 之后、`HostDispatch` 之前，域名子树均可读取站点文案和模板配置。

按调用位置选择读取方式。`kxed::prelude::*` 已引入 `AppCtxSite` 扩展方法。

| 读取位置 | 返回类型 | 没有挂载策略时 |
| --- | --- | --- |
| `AppCtx` 上的 `ctx.site_policy()` | `Option<Arc<SitePolicy>>` | `None` |
| 中间件的 `SitePolicy::from_extensions(request.extensions())` | `Option<&Arc<SitePolicy>>` | `None` |
| HTTP 处理函数参数 `policy: SitePolicy` | 克隆后的 `SitePolicy` 值 | `SitePolicy::default()` |

## 独立 HTTP 监听

同一进程需要两个独立端口时，把底层路由（`CoreRouter`）交给 `kxed::http::HttpListenerService`。例如为内部查询开一个回环端口，主站继续使用自己的请求体上限。

<!-- 不编译：在应用的 App 构造链中插入，监听地址从下方配置读取 -->
```rust,ignore
use kxed::http::router::get;
use kxed::http::{CoreRouter, HttpListenerService};
use kxed::App;

let internal = CoreRouter::new().route("/ping", get(|| async { "pong" }));
let app = App::new().http_listener(
    "internal",
    HttpListenerService::new(internal).with_loopback_only(true),
);
```

把两个端口的上限写入 `config/server.toml`。已有 `[http]` 表时在原表内设置 `max_body_bytes`。

```toml
# config/server.toml
[http]
max_body_bytes = 524288

[http.listeners.internal]
bind = "127.0.0.1:9081"
max_body_bytes = 2097152
```

插件可在 `Plugin::start` 通过 `register_http_listener` 注册。应用和插件共享名称，不能重名。只写配置不会创建服务。启用公网连接时，找不到注册项的配置会阻止启动。`config check` 可以校验应用声明的地址，插件在启动时才登记，需实际启动核对。

| 监听策略 | 何时绑定 | 额外约束 |
| --- | --- | --- |
| 默认 `HttpListenerBindPolicy::PublicEnabled` | `all` 或 `web`，且 `server.public.enabled` 为真 | 仅加 `with_loopback_only(true)` 只限制地址，不改变启用条件 |
| `with_allow_when_public_disabled(true)` | 三种角色都绑定，即使关闭公网连接 | 同时设置 `with_loopback_only(true)`，最终地址必须是回环 |
| `with_worker_only()` | 仅 `server.role = "worker"` | 自动要求回环。直接用 `with_bind_policy(WorkerOnly)` 时仍需显式开启回环限制 |

`with_bind_addr` 和 `with_max_body_bytes` 分别覆盖同名配置。启用的监听必须有地址。普通 HTTP 请求的单次上限未指定时沿用 `server.http.max_body_bytes`。gRPC 按消息大小单独约束。

各端口共享进程并发与在途请求体预算。仅在代码里提高单次上限时，要确认 `server.http.max_in_flight_body_bytes` 足够，否则启动失败。示例中读取完整请求体的处理器在独立端口可接收 2 MiB，主口仍限 512 KiB。超出各自上限 1 字节返回 413。见[边界用例](../../crates/kxed/tests/dedicated_jsonrpc_listener/body_limits.rs)与[容量限制](LIMITS.md)。

独立端口提供请求上下文、准入、计时和排空，使用独立的明文 HTTP 路由。主站的 TLS、认证插件和路由中间件不会自动挂到这里。内部服务建议限制回环并自行验证调用者。需要 JSON-RPC 时见[可运行工程](../guide/32-jsonrpc-listener.md)与[协议选项](../../crates/plugins/docs/RPC-JSONRPC.md)。

启动后访问 `http://127.0.0.1:9081/ping` 应得到 `pong`。独立端口的 `/healthz`、`/readyz`、`/metrics` 始终返回 404，也不能在路由中占用。端口填 0 时，用 `Running::http_listener_addr("internal")` 或 `server.addr_file` 写出的 `http_listeners` 查实际地址。未绑定的名字查不到地址。

## 上下文的方法

`AppCtx`、`Ws`、`Tcp`、`Udp`、`TaskCtx`、`MapCtx`、`ReduceCtx` 与 `ResidentCtx` 共用同一套扩展方法（Livecell 页面动作先调 `LivecellPlugin::app_ctx()` 获取上下文，见 [页面动作调用能力](../../crates/livecell/docs/LIVECELL.md#页面动作调用-kxed-能力)）：

| 上下文方法 | 返回类型 | 用途说明 |
| --- | --- | --- |
| `require_state::<T>()` / `state::<T>()` | `Result<Arc<T>, AppErr>` / `Option<Arc<T>>` | 读取 `App::provide`、`provide_with` 或插件注入的共享依赖（缺失返 500 `state_not_registered`；路由表不使用 axum `State`） |
| `config::<T>()` / `environment()` | `Result<Arc<T>, ConfigError>` / `Result<String, ConfigError>` | 读取按类型缓存的 `ConfigSection` 配置段与当前 `KXED_ENV` 环境名 |
| `app()` | `&AppCtx` | 转为 `&AppCtx` 引用，便于编写跨 HTTP / Task / WS 通用的业务辅助函数 |
| `client_ip()` | `Option<IpAddr>` | 按 `security.trusted_proxy` 还原后的真实客户端 IP。HTTP handler 也可直接提取 `ClientIp`。不要自己读 `X-Forwarded-For`，客户端可以伪造它。TCP/UDP/Task/Resident 中为 `None` |
| `site_policy()` | `Option<Arc<SitePolicy>>` | 读取当前 HTTP 请求按 Host 与路径前缀叠加的策略，未挂载时返回 `None` |
| `require_identity().await` | `Result<Arc<Identity>, AppErr>` | 未登录返回 401，认证存储暂不可用返回 503 |
| `auth().authorize(action, &record).await` | `Result<AuthzDecision, AppErr>` | 检查当前用户能否操作该记录。详见[对象级授权](../guide/07-auth.md#对象级授权) |
| `crypto()` / `signer()` | `Result<Crypto, AppErr>` / `Result<Signer, AppErr>` | 基于 `app.key` 加解密数据、签发防篡改 URL 与令牌（见 [加密与签名](../guide/23-signing-webhooks.md#加密与签名)） |
| `http_drain_signal()` | `Result<Arc<HttpDrainSignal>, AppErr>` | 自定义 SSE 或长轮询监听 `draining()` 在停机排空时主动收尾（见 [SPEC 长响应](SPEC.md#server-sent-events-与长响应)） |
| 内置能力与官方插件句柄 | 对应句柄结果 | 内置 `submit`、`emit`、`resident`、`push`、`broadcast`、`disconnect_user`；开启插件后直接调 `db()`、`cache()`、`http()`、`notify(..)`、`render_template(..)`、`i18n()`、`accounts()` 等（见 [SPEC 公开名字](SPEC.md#公开名字与-prelude)） |

HTTP 请求上 `require_identity` 直接读取准入阶段已验明的身份；而在 WebSocket 连接上调用 `require_*` 会复查服务端认证记录，确保登出或吊销后及时拦截（详见 [认证撤销合同](../../crates/plugins/docs/AUTH.md#撤销与活动)）。纯内存或配置构造的单例用 `App::provide` / `provide_with` 注入；带连接池与停机排空的资源封装为 [Plugin](../../crates/core/docs/PLUGIN.md#1-五分钟跑通一个-plugin)。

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
- **按用户自动隔离作用域**：已登录请求自动绑定当前用户作用域；匿名请求共享匿名作用域（客户端应传随机 UUID）。手工拼键可调 `IdempotencyKeyHeader::scope(ctx.request_context(), &raw_key)?` 复用同一隔离规则（详见 [Task 幂等合同](../../crates/runtime/docs/TASK.md#4-deadlineretry-和幂等)）。

## SEO / AIO / GEO 与 SPA 首屏注入

`kxed::http` 与 `kxed::http::seo` 内置搜索引擎与生成式检索（AIO / GEO）原语，以及 CSR SPA 首屏 `<head>` 与初始态注入能力：

| 能力 | 公开符号 | 说明 |
| --- | --- | --- |
| Sitemap 多语言、图片与 XSL | `sitemap::SitemapWriter`、`SitemapIndexWriter`、`SitemapUrl`、`SitemapAlternate`、`SitemapImage` | 流式 50,000 条 / 50 MiB 分片，按需动态拼装 `xmlns:xhtml` 与 `xmlns:image`，支持 `.with_stylesheet(...)` 注入 XSL 样式表与 `push_localized_cluster(...)` 一键输出互链 `xhtml:link`（含 `x-default`） |
| `robots.txt` 构建器 | `RobotsTxt`、`AI_TRAINING_BOTS`、`AI_SEARCH_BOTS` | 按 `User-agent` 分组声明 `Allow`/`Disallow`/`Crawl-delay`/`Sitemap`，内置 `disallow_ai_training()` 与 `allow_ai_search()` 预设并实现 `IntoResponse` |
| `llms.txt` 与 Markdown 响应 | `LlmsTxt`、`LlmsSection`、`LlmsLink`、`strip_html_comments`、`EtaggedMarkdown`、`llms_response` | 按 `llmstxt.org` 生成索引与剥离内部注释的全量语料，返回 `text/markdown; charset=utf-8`、blake3 弱 `ETag` 与 `If-None-Match` 304 协商 |
| Markdown 内容协商 | `kxed::http::accepts_markdown` | 精确解析 `Accept: text/markdown`（忽略 `q=0`，拒绝子串与引号参数伪造），便于同路由为 AI 代理返回干净 Markdown |
| 响应头爬虫控制 | `XRobotsTag`、`XRobotsTagLayer` | 提供 `noindex()`、`noindex_nofollow()`、`none()` 与 `.layer()` 中间件，为后台、草稿或 404 响应统一附带 `X-Robots-Tag` |
| `<head>` 与 JSON-LD 增强 | `PageHead`、`HeadPreload`、`OpenGraph`、`ArticleJsonLd`、`SoftwareJsonLd` | 支持 `markdown_alternate`、`preload`、`OpenGraph` 图片尺寸与文章时间，以及防 `</script>` 注入的 `json_ld_breadcrumbs` / `json_ld_article` / `json_ld_faq` / `json_ld_software` |
| CSR SPA 首屏 `<head>` 与初始态注入 | `SpaHeadInjector`、`SpaInjection`、`inject_spa_html`、`SPA_HEAD_PLACEHOLDER`、`SPA_STATE_PLACEHOLDER` | 托管 `static_files.spa` 时按请求替换 `<!--kxed:head-->` 与 `<!--kxed:state-->`，安全转义 `window.__KXED_STATE__` 并输出 blake3 弱 ETag 与 304 |

<!-- 不编译：示意在路由中挂载 robots.txt、llms.txt、X-Robots-Tag 与 SPA 首屏注入 -->
```rust,ignore
use kxed::http::HeaderMap;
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
            .group("/preview", |g| {
                g.layer(XRobotsTag::noindex().layer())
                    .get("/draft", || async { "draft" });
            });
    });
```

## 静态资源指纹与轻量 PWA 辅助

只有少量静态文件时，用 `router.embedded_asset("/robots.txt", EmbeddedAsset::from_path("robots.txt", include_bytes!("robots.txt")))` 把内容编进程序。支持 GET、HEAD、强 ETag 和 304。默认缓存一小时，`immutable()` 适用于文件名包含内容指纹的资源。

多个文件用 `EmbeddedAssets::new().file(..)` 和 `router.embedded_assets("/assets", assets)`。前缀必须带前导斜杠且不能为根。`with_index_fallback("index.html")` 也会为缺失的资源路径返回首页，依赖浏览器导航条件时用[目录式 SPA](#spa-的静态文件与回退)。

- **静态资源 `blake3` 内容指纹（`kxed::http::AssetManifest`）**：启用 `static-files` 并配置 `static_files.mounts` 后，启动时自动递归扫描静态目录计算 8 位小写十六进制 `blake3` 指纹并注册 `AssetManifest` 至 `AppState`。模板内调用 `asset_url("/static/app.css")` 自动输出 `/static/app.css?h=<8hex>`；静态文件服务层收到与当前文件指纹匹配的 `?h=<hash>` 请求时，自动下发 `Cache-Control: public, max-age=31536000, immutable`（未带指纹或指纹不匹配时回退该挂载点的默认 `cache_control`）。
- **轻量 PWA 辅助（`kxed::http::pwa`）**：提供 `WebManifest`（含 `ManifestIcon`、`ManifestShortcut`、`ManifestScreenshot`、`ManifestRelatedApplication` 链式构建器，支持 `id`/`description`/`orientation`/`categories`/`shortcuts`/`screenshots`/`prefer_related_applications`/`related_applications`，实现 `IntoResponse` 返回 `application/manifest+json; charset=utf-8`、`Cache-Control: no-cache`、弱 `ETag` 与 `If-None-Match` 304 协商）与 `service_worker_response(js_body, scope)`（返回 `application/javascript; charset=utf-8`、`Cache-Control: no-cache` 及可选 `Service-Worker-Allowed` 头）。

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

启用 `testing` feature 后，`TestApp` 在本机随机回环端口启动完整应用。它默认隔离外部环境变量。启用 `task-sqlite` 后，测试任务库默认使用内存 SQLite。详见 [集成测试](TESTING.md)与[快照测试教程](../guide/29-snapshot-tests.md)。

| 类别 | 常用方法 | 说明 |
| --- | --- | --- |
| 启动、配置与停机 | `TestApp::start(app)`、`shutdown()`、`url(path)` | 覆盖单键配置传 `kxed::testing::config().with_override(k, v)?` 给 `App::config`；需读本地配置文件用 `kxed::testing::ephemeral(loader)` |
| 构造请求与身份 | `get` / `post` / `get_json` / `post_json`、`acting_as(p).await`、`session_client()`、`with_header(k, v)` | 返回 `TestRequest`（支持链式 `.header(..)`、`.with_token(..)`、`.idempotency_key(..)`、`.query(..)`、`.json(..)`）；`session_client()` 自动维护 Cookie 与同源 `Origin` |
| 响应断言与提取 | `assert_status`、`assert_success`、`assert_json`、`assert_json_path`、`assert_error_code`、`assert_validation_error`、`assert_header`、`assert_header_present`、`assert_no_header`、`assert_redirect`、`header`、`json_path::<T>`、`diagnosis` | `assert_json` 执行子集匹配；断言失败自动附 `diagnosis` 归因；含动态字段的响应配合 `json_redacted` 做快照比对 |
| 异步任务、事件与命令 | `drain_tasks()`、`submissions::<T>()`、`emitted::<E>()`、`broadcasts::<E>(t)`、`clock()`、`ws(path)`、`App::call(argv)` | 等待后台 Task 跑完、断言任务与事件、拨动虚拟时钟；`App::call` 返回 `CommandOutcome`（含 `assert_success`、`assert_code`、`assert_stdout_contains`、`assert_stderr_contains`、`json::<T>`）；多实例集群测试用 `TestCluster` |
