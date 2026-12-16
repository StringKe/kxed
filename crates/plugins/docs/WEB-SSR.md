# 嵌入式 Web 服务端渲染（web_ssr）

启用 `web-ssr`，注册 `WebSsrPlugin`，在 `kxed` 进程内通过嵌入式 QuickJS-NG（`rquickjs`）与白名单 `llrt_*` Web 标准库运行任意前端框架（SolidJS、React、Vue、Svelte 等）的 ESM 产物（`server/` 下的 `ssr.js`），公开 API 不暴露任何 `rquickjs` 或 `llrt_*` 类型。

| 目标 | 做法 |
| --- | --- |
| 挂载 SSR 站点 | `WebSsrPlugin::new().with_dir("dist").with_origin("https://app.example.com")` |
| 暴露业务 Cookie | `.with_cookie_policy(SsrCookiePolicy::new().allow_cookies(["theme", "locale"]))` |
| 扩展上下文与 HTML 槽位 | `.with_contributor(...)` 与 `.with_document_hook(...)`（5 槽位，自动绑定 `cspNonce`）；未渲染壳页路由通过覆写 `SsrDocumentHook::apply_to_unrendered` 或 `.with_unrendered_document_hook(...)` 同样生效 |
| 跳过部分前端路由直出 | `.with_unrendered_routes(["/settings", "/login"])` |
| 自动注入 CSP Nonce 响应头 | `.with_csp_nonce_header(true)` 或 `.with_csp_policy("...")`（缺省模板自动继承 `SecurityPlugin` 生效 CSP） |
| 开发期热重载与 Vite 客户端 | `.with_dev_vite()`（监听 `server/` 与 `web/` 下的 `index.html` 并注入 `/@vite/client`） |
| 构建期离线沙箱冒烟自检 | 调用 `smoke_check_ssr_bundle` / `verify_ssr_bundle_file`（带 `SmokeOptions`）或执行 `<app> web-ssr check <ssr.js> [--request <json>] [--stack-limit <bytes>]` |
| 自检带上首屏所需数据与栈上限 | `--request` 指向 JSON 对象文件，只读 `url`（须是带协议头的绝对地址，如 `https://example.com/admin`，相对路径报 usage 错误）与 `context.plugins`，用来替换默认的 `http://127.0.0.1/` 与空 plugins；`--stack-limit` 为正整数字节数，覆盖冒烟栈上限（debug 构建默认 1.5 MiB，即 `DEFAULT_DEBUG_STACK_LIMIT_BYTES`），传 0 会报 usage 错误 |

完整可运行示例见 [SolidJS + PWA 示例](../../kxed/examples/web-ssr-solid/README.md)。

## 快速接入

<!-- 不编译：演示插件装配片段，完整可运行入口见 SolidJS + PWA 示例的 main.rs。 -->
```rust,ignore
use kxed::plugins::web_ssr::{SsrCookiePolicy, WebSsrPlugin};
use kxed::prelude::*;

App::new()
    .plugin(
        WebSsrPlugin::new()
            .with_dir("web/dist")
            .with_origin("https://app.example.org")
            .with_cookie_policy(SsrCookiePolicy::new().allow_cookies(["theme", "locale"]))
            .with_unrendered_routes(["/admin"])?,
    )
    .run()
    .await
```

## 运行时隔离、并发与限额

1. 启动期预热 `pool_size`（默认 `min(num_cpus, 4)`）个 `AsyncRuntime` Worker 并预编译校验 `server/` 下的 `ssr.js`。
2. 每次请求新建完全隔离的 `AsyncContext`，执行 `render(req)` 后立即销毁，每 16 次请求或内存超 50% 上限触发 GC，并在插件关闭时排空 GC。
3. 硬资源边界：单 Worker 默认内存上限 `64 MiB`、栈上限 `512 KiB`（debug 构建无显式覆盖时自动升至 `1.5 MiB` 即 `DEFAULT_DEBUG_STACK_LIMIT_BYTES`，且 debug 构建或栈上限超 `1 MiB` 时自动将 QuickJS 投递到专用 `8 MiB` 大栈线程执行）；并发由 `Semaphore`（默认 `4`）控制，满额时在本次预算内排队，排队人数超过 `max_queued`（默认并发数的 4 倍）才返回 `503`；单次请求受 Tokio 预算（默认 `2s`，排队时间也算在内）与 QuickJS `interrupt_handler` 双重保护，超时返回 `504`。
4. 浏览器导航（`Accept` 含 `text/html`）渲染失败时，响应体退回未渲染的 `index.html`，由客户端接手渲染，状态码保持 `500` / `503` / `504`，`Cache-Control: no-store`，并写一条 `warn`（target = `kxed::web_ssr`）；`fetch`、探活等非导航请求照旧拿到错误信封。

| 情形 | HTTP 状态 | 说明 |
| --- | --- | --- |
| 并发名额与排队都已满 | `503` | 不创建 `AsyncContext`；`max_queued = 0` 时满额即返回 |
| 排队到预算耗尽仍未轮到 | `504` | 排队时间计入单次预算 |
| CPU 死循环或 Promise 挂起超时 | `504` | `interrupt_handler` 立即打断并取消请求级定时器 |
| 单页 `__kxed_ssr_call` 超 `32` 次 | `500` | 阻断 N+1 RPC 风暴 |
| 非同源跳转或模板/脚本损坏 | `500` | `redirect` 仅允许相对路径或与 `origin` 同源的 URL |
| JS 通过 `__kxed_ssr_response` 声明 | `200` / `302` / `404` / `410` | 仅接受上述状态码或同源重定向 |

## 沙箱白名单与 4 宿主原语

运行时只挂载与网络、文件、进程无关的 Web 标准能力：`url`、`buffer`、`crypto`（`ring` 纯密码学随机与摘要）、`events`、`stream/web`、`util`（`TextEncoder`/`TextDecoder`）、`AbortController`、`Intl` 与随请求自动取消的 `setTimeout` / `setInterval` / `setImmediate` / `queueMicrotask`。与浏览器一致，`clearTimeout` / `clearInterval` / `clearImmediate` 收到 `undefined`、`null` 或其他非法 id 时什么也不做，不抛错。

渲染结束时仍没人处理的 Promise rejection 写一条 `warn`（target = `kxed::web_ssr`，字段 `request_id`、`error`、`stack`），渲染结果不变。渲染卡到预算耗尽回 `504` 时，先查这条日志。先被拒、之后才挂上处理器的 promise 不记。

严格禁用并在静态冒烟阶段拦截 `fs`、`net`、`http`、`https`、`os`、`dgram`、`child_process`、`tls`、`dns`、`dns_cache`、`process` 等（含 `node:` 与 `llrt:` 前缀）。浏览器全局（`window`、`document`、`localStorage`、`sessionStorage`、`navigator`、`fetch`）保持 `typeof === "undefined"`，但直接访问属性或调用时会抛出明确的 SSR 诊断提示。

宿主向隔离上下文注入 4 类原语：

1. `__kxed_ssr_call(name, inputJson, metaJson)`：在当前请求真实 `AppCtx` 上通过 `procedure::Session::open` 直调同进程 Procedure，严格沿用 Cookie/Bearer/租户身份，绝不提权为系统身份；成功调用按 `name + ":" + canonicalInputJson` 写入 `#__KXED_DATA__.calls` 并收集 Procedure 产生的 `Set-Cookie`。
2. `__kxed_ssr_response(metaJson)`：回传 `status`（`200` / `404` / `410`）、`redirect`（同源 `302`）、`head`、`headers`、`setCookies` 与 `htmlAttrs`。
3. `console.{log,warn,error}`：结构化转发至 `tracing`（target = `kxed::web_ssr`），自动附带 `trace_id`。
4. 误触浏览器全局诊断与静态黑名单导入拦截。

## Cookie、上下文与扩展钩子

- **`SsrCookiePolicy`**：默认自动剔除框架 `HttpOnly` 认证会话 Cookie（如 `id`、`kxed_session` 及站点覆盖会话 Cookie），防止认证令牌进入 `#__KXED_DATA__` 脱水 JSON；支持 `.allow_cookies(...)`、`.deny_cookies(...)` 与 `.expose_all_cookies(true)`。
- **响应头与三路 `Set-Cookie`**：自动合并 `render` / `__kxed_ssr_response`、`SsrContributor` 以及 `__kxed_ssr_call` 内 Procedure 调用 `push_response_cookie` 产生的全部 `Set-Cookie`。只要读取到非空 `req.cookies` 就至少附加 `Vary: Cookie`；若请求已鉴权或本次下发了 `Set-Cookie`，强制覆盖 `Cache-Control: private, no-store`。未鉴权且未下发 `Set-Cookie` 时，若配置了 `anonymous_cache_control`（或 `WebSsrPlugin::with_anonymous_cache_control`）且页面未显式设置 `Cache-Control`，自动写入该默认值（由 `apply_cache_and_vary_headers_with_default` 执行）。
- **`KxedSsrContext`**：服务端可读取 `serverOnly.csrfToken` 与当次随机 `serverOnly.cspNonce`。`csrfToken` 只取会话里已有的令牌；仅当站点 CSRF 策略为 `SiteCsrfPolicy::SynchronizerToken` 时才在直出时新建，匿名访客因此不会仅因直出就被下发会话 Cookie、页面也不会被强制成 `private, no-store`；序列化到 `<script id="__KXED_DATA__" type="application/json" nonce="...">` 时强制剥离 `serverOnly`，仅保留 `locale`、`fallbackLocale`、`tenant`、`viewer`、`flags`、`traceId`、`buildId`、`apiVersion` 与标记 `hydrate = true` 的 `plugins[namespace]`，并对 `<`、`>`、`&`、`\u2028`、`\u2029` 执行 XSS 转义。
- **`SsrContributor` 与 `SsrDocumentHook`**：支持按优先级向 `context.plugins[namespace]` 注入业务数据与响应头/Cookie；`SsrDocumentHook` 提供 `HtmlAttrs`、`HeadStart`、`HeadEnd`、`BodyStart`、`BodyEnd` 5 个文档槽位并注入 `csp_nonce`。覆写 `SsrDocumentHook::apply_to_unrendered() -> true` 或使用 `WebSsrPlugin::with_unrendered_document_hook` 可让指定钩子在 `unrendered_routes` 及 SSR 失败降级壳页同样执行。
- **动态请求源与自动 CSP Nonce**：渲染上下文 `req.url` 与同源重定向校验默认优先从请求 `RequestOrigin` 解析（复用 `SecurityPlugin` 授信的 `RequestScheme` 与 `TrustedForwardedHost`），请求缺失或非法 `Host` 时回退配置 `origin`。开启 `csp_nonce_header` 后，SSR 响应与未渲染壳页自动在 HTTP `Content-Security-Policy` 响应头注入当次请求 `'nonce-<nonce>'`（支持 `{nonce}` 占位符，未指定模板时自动继承 `SecurityPlugin` 生效 CSP）。

## 产物校验、离线自检与配置项

启动期同时核验 `web/` 下的 `index.html` 与 `server/` 下的 `ssr.js`、`build-id`（支持 `kxed-vite` 生成的 JSON 清单或 64 位 SHA-256 摘要）。静态路由仅暴露 `web/`，统一返回强 `ETag` 并按 RFC 9110 弱比较响应 `If-None-Match` 304；仅明确内容哈希文件下发 `immutable`，普通连字符文件（如 `/assets/icon-192.png`、`/sw.js`、`/manifest.webmanifest`）下发 `no-cache`，且自动向 `SecurityPlugin` 声明静态目录与根静态文件 CORS 豁免，避免 `Vary: Origin` 破坏 PWA 离线缓存。任何对 `server/` 或路径穿越的 HTTP 访问均拒绝。

`[web_ssr]` 配置项：

| 字段 | 默认值 | 说明 |
| --- | --- | --- |
| `dir` | 无（必填或 builder 指定） | 构建产物根目录（含 `web/` 与 `server/`） |
| `origin` | 无（缺省回退 `http://127.0.0.1`） | 请求缺少或无法解析 `RequestOrigin` 时使用的兜底 HTTP(S) Origin |
| `mount_path` | `"/"` | SSR 挂载前缀 |
| `pool_size` | `min(num_cpus, 4)` | 预热 QuickJS Worker 数量 |
| `max_concurrency` | `4` | 并发信号量上限 |
| `max_queued` | `max_concurrency` 的 4 倍 | 名额满时最多排队的请求数，`0` 表示满额立即 `503`；builder 为 `.with_max_queued(n)` |
| `render_timeout` | `"2s"` | 单次请求硬预算（`> 0` 且 `<= 60s`） |
| `max_memory_bytes` | `67108864`（64 MiB） | 单 Worker 内存上限 |
| `max_stack_bytes` | `524288`（512 KiB） | 单 Worker JS 调用栈上限；debug 无显式覆盖时自动升至 `1.5 MiB`（`DEFAULT_DEBUG_STACK_LIMIT_BYTES`）并启用 `8 MiB` 专用栈线程 |
| `max_calls_per_render` | `32` | 单页 `__kxed_ssr_call` 最大次数 |
| `dev_vite_client` | 无 | 开发期注入的 Vite 客户端脚本路径（如 `/@vite/client`） |
| `csp_nonce_header` | `false` | 是否自动将每请求 `csp_nonce` 注入 HTTP `Content-Security-Policy` 响应头 |
| `csp_policy` | 无 | 自动 CSP nonce 的基准策略模板（支持 `{nonce}` 占位符，缺省继承 `SecurityPlugin` 生效 CSP） |
| `anonymous_cache_control` | 无 | 匿名页（未鉴权、未下发 `Set-Cookie` 且页面未显式设置）默认写入的 `Cache-Control` 响应头值；builder 为 `.with_anonymous_cache_control(...)` |
