# 嵌入式 Web 服务端渲染（web_ssr）

[官方插件](README.md)

需要首屏 HTML 并由浏览器继续接管交互时，启用 `web-ssr`，注册 `WebSsrPlugin`。插件在应用进程中用 QuickJS-NG 执行前端构建的 ESM 文件。前端要导出 `render(req)`，依赖的浏览器 API 和 Node.js 模块需符合[沙箱限制](#沙箱白名单与-4-宿主原语)。

| 目标 | 做法 |
| --- | --- |
| 挂载 SSR 站点 | `WebSsrPlugin::new().with_dir("dist").with_origin("https://app.example.com")` |
| 暴露业务 Cookie | `.with_cookie_policy(SsrCookiePolicy::new().allow_cookies(["theme", "locale"]))` |
| 扩展上下文与 HTML 槽位 | `.with_contributor(...)` 与 `.with_document_hook(...)`（5 槽位，自动绑定 `cspNonce`）；未渲染壳页路由通过覆写 `SsrDocumentHook::apply_to_unrendered` 或 `.with_unrendered_document_hook(...)` 同样生效 |
| 跳过部分前端路由直出 | `.with_unrendered_routes(["/settings", "/login"])` |
| 自动注入 CSP Nonce 响应头 | `.with_csp_nonce_header(true)` 或 `.with_csp_policy("...")`（缺省模板自动继承 `SecurityPlugin` 生效 CSP） |
| 开发期热重载与 Vite 客户端 | `.with_dev_vite()`（监听 `server/` 与 `web/` 下的 `index.html` 并注入 `/@vite/client`） |
| 构建期离线沙箱冒烟自检 | 调用 `smoke_check_ssr_bundle` / `verify_ssr_bundle_file`（带 `SmokeOptions`）或执行 `<app> web-ssr check <ssr.js> [--request <json>] [--stack-limit <bytes>]` |
| 离线测试带业务数据的页面 | 给 `web-ssr check` 传 `--request`，见[产物校验](#产物校验离线自检与配置项) |

完整可运行示例见 [SolidJS + PWA 示例](../../kxed/examples/web-ssr-solid/README.md)。

## 快速接入

`with_dir` 指向构建产物的根目录。以 `web/dist` 为例，启动前检查以下文件。

| 文件 | 服务如何使用 |
| --- | --- |
| `web/` 下的 `index.html` | 浏览器入口和渲染模板。可放 `<div id="app"></div>`、`<div id="root"></div>`、`<!--app-html-->` 或 `<!--ssr-outlet-->`。都没有时在 `</body>` 前插入 HTML |
| `server/` 下的 `ssr.js` | 导出异步 `render` 函数。只在服务端加载 |
| `server/` 下的 `build-id` | 用来核对构建清单或 SHA-256 摘要 |

最小渲染入口如下。业务代码还可以读取 `req.url`、`method`、`headers`、`cookies` 和 `context`，完整定义见 [KxedSsrRequest 和 KxedSsrResult](../src/web_ssr/context.rs)。

```js
export async function render(req) {
  return {
    status: 200,
    html: "<main>服务已就绪</main>",
    htmlAttrs: { lang: req.context.locale }
  }
}
```

下面把 `/admin` 交给浏览器渲染。规则按完整路径段匹配，`/admin/orders` 同样跳过 SSR，`/administrator` 仍会渲染。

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

## 渲染库调用（SsrRenderer）

不需要 HTTP 插件，只想在应用代码里执行已登记的模板并产出整页 HTML（例如网站构建、编辑器预览）时，使用渲染库。它和 `WebSsrPlugin` 共用 Worker 池实现、白名单沙箱、内存与栈上限以及渲染超时，入参和返回沿用 `KxedSsrRequest` 与 `KxedSsrResult`。

<!-- 不编译：渲染库最小用法，完整可运行入口见 crates/kxed/examples/ssr-render/main.rs -->
```rust,ignore
use kxed::plugins::web_ssr::{SsrRenderConfig, SsrRenderer};

let renderer = SsrRenderer::new(SsrRenderConfig::default()).await?;
let template = renderer.compile(ssr_js_source).await?;
let result = template.render(request).await?;
```

最小可运行示例见 [ssr-render](../../kxed/examples/ssr-render/README.md)，用 `cargo run --locked -p kxed --features web-ssr --example ssr-render` 运行。

| 步骤 | 行为 |
| --- | --- |
| `SsrRenderer::new(config)` | 按 `pool_size` 预热 Worker，等待池就绪。需要 Tokio 运行时 |
| `compile(source)` | 扫描黑名单导入并编译模板 `render(req)` 字节码，放入独立 Runtime，不占池内 Worker。源码为空返回 `Runtime` 错误，黑名单导入返回 `SandboxViolation` |
| `template.render(req)` | 每个模板可克隆并跨并发共享，编译一次可连续渲染多页多语言。每次渲染新建 `AsyncContext` 并在结束时销毁，不保留跨次状态，模板不得依赖模块级变量 |
| `render_source(source, req)` | 编译并渲染一次，适合冒烟 |
| `shutdown()` | 回收池内 Worker 的临时内存，渲染器之后仍可继续使用 |

- 并发与排队：`with_concurrency` 限制同时在渲染的调用数，`with_max_queued` 限制等待名额的调用数；排队已满返回 `WebSsrError::Busy`，排队与渲染超过 `with_budget` 返回 `WebSsrError::Timeout`。默认并发 4、排队 16、预算 2 秒。
- 内存与栈：`with_max_memory_bytes` 默认 64 MiB，超出时返回 `WebSsrError::Runtime`；`with_max_stack_bytes` 默认 512 KiB，超过 1 MiB 或调试构建改用专用大栈线程。
- 沙箱能力与插件一致：允许白名单模块与受控定时器，`fetch`、`XMLHttpRequest`、`WebSocket`、`localStorage` 等浏览器全局不可用。渲染库不接应用上下文，模板调用 `__kxed_ssr_call` 一律失败，返回值里只有 `html`、`htmlAttrs`、`status` 等结果字段，宿主不据此写 Cookie 或响应头。
- 模板抛出的异常以 `WebSsrError::Runtime` 返回，消息包含 JS 栈；死循环或未完成的 Promise 由 `interrupt_handler` 打断并返回 `Timeout`。

## 运行时隔离、并发与限额

启动时预热 Worker 并预编译 `server/` 下的 `ssr.js`。每次请求创建独立的 `AsyncContext`，完成后销毁。每处理 16 次请求或内存用量超过上限一半时触发垃圾回收，关闭插件时再次清理。

- 单个 Worker 默认内存 64 MiB、栈 512 KiB。调试构建未指定栈上限时提升为 1.5 MiB。调试构建或设置超过 1 MiB 的栈上限时，QuickJS 使用专用的 8 MiB 栈线程。
- 默认最多 4 个并发请求，额外允许 16 个排队请求。默认总预算为 2 秒，包括排队和渲染。调高 `max_queued` 只会增加允许等待的请求数。
- `Accept` 含 `text/html` 的请求若渲染失败并产生 5xx，响应正文改为供浏览器接管的 `index.html`。原状态码保留，附加 `Cache-Control: no-store`。其他请求仍得到错误响应。检查状态码和 `kxed::web_ssr` 日志，不能只看页面是否打开。见[降级测试](../src/web_ssr/tests/degrade.rs)。

| 情形 | HTTP 状态 | 说明 |
| --- | --- | --- |
| 并发名额与排队都已满 | `503` | 不创建 `AsyncContext`；`max_queued = 0` 时满额即返回 |
| 排队到预算耗尽仍未轮到 | `504` | 排队时间计入单次预算 |
| CPU 死循环或 Promise 挂起超时 | `504` | `interrupt_handler` 立即打断并取消请求级定时器 |
| 单页调用次数超过 `max_calls_per_render` | 调用返回 429 `web_ssr_calls_exceeded` | 默认为 32 次，优先合并首屏查询。脚本未处理失败时还可能导致整页渲染失败 |
| 非同源跳转或模板/脚本损坏 | `500` | `redirect` 仅允许相对路径或与 `origin` 同源的 URL |
| JS 通过 `__kxed_ssr_response` 声明 | `200` / `302` / `404` / `410` | 仅接受上述状态码或同源重定向 |

## 沙箱白名单与 4 宿主原语

脚本可以导入 `url`、`buffer`、`crypto`、`events`、`stream/web` 和 `util` 模块。全局对象包括 `AbortController`、`Event`、`EventTarget`、`CustomEvent`、`DOMException`、`Blob`、`File`、`atob`、`btoa`、`crypto`、`performance` 和 `Intl`。`setTimeout`、`setInterval`、`setImmediate` 和 `queueMicrotask` 随请求清理。向 `clearTimeout`、`clearInterval`、`clearImmediate` 传入无效 ID 会被忽略。

`Intl` 有下列成员，第一次读取时才装入，`Intl.Collator`、`Intl.DisplayNames` 等其他成员不存在：

| 成员 | 能用的写法 |
| --- | --- |
| `getCanonicalLocales` | 语言、文字、地区和变体，不接受 `-u-` 扩展 |
| `NumberFormat` | `style` 为 `decimal` 或 `currency`，`useGrouping`，`decimal` 的最少和最多小数位，`numberingSystem` 只接受 `latn`。`notation`、`unit` 等没有实现的选项抛 `RangeError` |
| `PluralRules` | `cardinal` 与 `ordinal`，最少和最多小数位 |
| `DateTimeFormat` | 时区和按字段输出。`dateStyle` 只在时区为 UTC、长度为 `short`、`medium`、`long`，且 `timeStyle` 不写或为 `medium` 时生效，其他组合被忽略。这种写法的 `numberingSystem` 也只接受 `latn` |

语言列表只取第一个，没有数据时按 `en` 输出。数据与 [`kxed-i18n`](../../i18n/README.md#数字金额与日期) 相同，所以 `@kxed/fluent` 可以直接在直出里使用。浏览器自带的数据版本可能不同，个别语言水合前后文字会有差别。

`fs`、`net`、`http`、`https`、`os`、`dgram`、`child_process`、`tls`、`dns`、`dns_cache`、`process` 等模块不能导入，带 `node:` 或 `llrt:` 前缀也一样。静态冒烟检查会拦下这些导入。

### 浏览器全局

沙箱不定义浏览器全局。`window`、`document`、`location`、`navigator`、`history`、`self`、`screen`、`structuredClone`、`Headers`、`Request`、`Response`、`TextDecoderStream`、`MessageChannel`、`requestAnimationFrame`、`matchMedia`、`MutationObserver`、`ResizeObserver`、`IntersectionObserver`、`HTMLElement` 等名称都是 `undefined`。

- `typeof window === "undefined"`、`typeof document === "undefined"` 这类服务端判断保持成立，库代码可以照常用它分派。
- 直接读取 `location`、`navigator`、`history`、`self`、`structuredClone` 等缺失全局会抛 `ReferenceError`。渲染失败时错误信息在原生消息后追加一行诊断，写明缺失的全局名和改法：

```text
ReferenceError: location is not defined
kxed web_ssr: browser global 'location' is not available during SSR; read it in an effect callback / onSettled or guard with isServer
    at render (ssr.js:12:20)
```

- `localStorage`、`sessionStorage`、`indexedDB` 是抛错的代理；`fetch`、`XMLHttpRequest`、`WebSocket`、`alert`、`confirm`、`prompt`、`require` 是抛错的桩函数，错误信息以 `kxed web_ssr:` 开头。

Solid 2 在直出时也会执行 `createEffect` 的计算函数。在计算函数里读 `location`、`navigator` 等浏览器全局会让整页渲染失败，即使浏览器端看起来一切正常。把这类读取移到 `onSettled`、effect 回调或 `onMount` 内，或用 `isServer` / `typeof window` 守住。

### 渲染失败诊断

渲染脚本抛错（同步抛出、Promise 拒绝或模块求值失败）时，返回给调用方的 [`WebSsrError::Runtime`](../src/web_ssr/error.rs) 文本和 `kxed::web_ssr` 的 `error` 日志都带异常类型、message、JS 堆栈与 `cause` 链：

```text
Error: boom
    at render (ssr.js:1:37)
    at <anonymous> (__kxed_runner.js:50:39)
```

- 错误日志字段：`request_id`、`name`（如 `ReferenceError`）、`message`、`error`（完整文本，含堆栈）与 `stack`。
- 非 `Error` 的抛出值不会丢：`throw {}` 记为 `Uncaught object: {}`，`throw "str"` 记为 `Uncaught string: str`，并附上调用点的 JS 堆栈。跨 realm 或鸭子类型的错误对象只要有 `name`、`message`、`stack` 属性就按错误处理。
- `console.log` / `console.error` 转发 Error 对象时同样展开为 `name: message` 与堆栈，不再输出 `{}`。
- 插件 HTTP 渲染失败时，非导航请求得到 500 错误信封，导航请求退回客户端渲染的 `index.html` 并记 `warn`；两条路径的 `error` 日志都含上述文本。
- 未做源码映射：堆栈里的位置指向构建产物 `ssr.js`。需要定位源码时按构建工具生成的 source map 对照该文件行号。

渲染结束时仍没人处理的 Promise rejection 写一条 `warn`（target = `kxed::web_ssr`，字段 `request_id`、`name`、`error`、`stack`），渲染结果不变。渲染卡到预算耗尽回 `504` 时，先查这条日志。先被拒、之后才挂上处理器的 promise 不记。

宿主向隔离上下文注入 4 类原语：

1. [`__kxed_ssr_call(name, inputJson, metaJson)`](../src/web_ssr/bridge.rs) 在当前请求身份下调用本进程 Procedure。流式过程返回 400 `rpc_stream_unsupported`。成功的单值调用按 `name + ":" + canonicalInputJson` 写入 `#__KXED_DATA__.calls`。只向首屏传可交给当前浏览器的参数与结果。
2. `__kxed_ssr_response(metaJson)`：回传 `status`（`200` / `404` / `410`）、`redirect`（同源 `302`）、`head`、`headers`、`setCookies` 与 `htmlAttrs`。
3. `console.{log,warn,error}`：结构化转发至 `tracing`（target = `kxed::web_ssr`），自动附带 `trace_id`。
4. 误触浏览器全局诊断与静态黑名单导入拦截。

## Cookie、上下文与扩展钩子

### 控制浏览器能收到的数据

- `SsrCookiePolicy` 按 Cookie 名称过滤。默认排除已知认证 Cookie 和站点覆盖的会话 Cookie。自定义敏感 Cookie 应显式排除，或用 `allow_cookies` 只选页面需要的值。`deny_cookies` 优先，`expose_all_cookies(true)` 会取消对认证 Cookie 的默认过滤。见 [Cookie 策略](../src/web_ssr/cookie.rs)。
- `KxedSsrContext.serverOnly` 提供 `csrfToken` 和本次请求的 `cspNonce`。默认读取已有 CSRF 令牌，只有站点采用 `SiteCsrfPolicy::SynchronizerToken` 才会按需创建新令牌。参见 [CSRF 测试](../src/web_ssr/tests/csrf.rs)。
- 发送给浏览器的 `__KXED_DATA__` 会剥离 `serverOnly`。上下文保留语言、租户、查看者、特性标志、追踪标识、构建和 API 版本，以及标记 `hydrate = true` 的插件数据。脚本标签中的 JSON 会转义 `<`、`>`、`&` 和两个 Unicode 行分隔符。避免把私密字段复制到渲染结果或公开插件数据。

### 响应头和 Cookie 的合并顺序

渲染结果、`__kxed_ssr_response`、`SsrContributor` 和 Procedure 的 `push_response_cookie` 均可追加 `Set-Cookie`。根据[响应处理](../src/web_ssr/http.rs)，排查缓存时按以下顺序检查。

| 条件 | 处理 |
| --- | --- |
| 请求有身份、调用了非 `public` 的过程或响应写 Cookie | 强制 `Cache-Control: private, no-store` |
| 过滤后的 `req.cookies` 非空 | 至少追加 `Vary: Cookie` |
| 匿名响应已有明确缓存策略 | 保留页面设置 |
| 匿名响应没有明确策略 | 配置 `anonymous_cache_control` 后使用它作为默认值 |

### 扩展上下文和文档

`SsrContributor` 按 `priority` 升序（同优先级按注册顺序）向 `context.plugins[namespace]`、响应头和 Cookie 提供数据；多个贡献者写入同一 `namespace` 时，后者同时覆盖数据和 `hydrate` 开关（最终 `hydrate = false` 的命名空间不会写入 `__KXED_DATA__`）。`SsrDocumentHook` 支持 `HtmlAttrs`、`HeadStart`、`HeadEnd`、`BodyStart`、`BodyEnd` 五个插入位置。要在跳过 SSR 或失败后的入口页也运行，覆写 `apply_to_unrendered` 返回 `true`，或使用 `with_unrendered_document_hook`。

`req.url` 和同源重定向校验优先使用本次请求的 `RequestOrigin`，包括 [SecurityPlugin](HTTP-SECURITY.md) 信任的协议和转发主机信息。无法取得有效 Host 时才使用 `origin`。设置 `with_csp_nonce_header(true)` 后，响应头会加入本次请求的 nonce。可用 `with_csp_policy` 设置带 `{nonce}` 的模板，未提供时继承站点的 CSP。

## 产物校验、离线自检与配置项

启动时核对 `web/` 下的 `index.html`、`server/` 下的 `ssr.js` 和 `server/build-id`。使用 [Vite](VITE.md) 生成的 JSON 清单时，逐项核验脚本和清单中的文件。纯文本摘要接受 64 个十六进制字符，核验方式见[产物校验实现](../src/web_ssr/smoke.rs)。校验失败后应从同一次构建重新发布整套文件。

构建阶段可以先单独执行渲染脚本，省去启动应用的等待。准备一个名为 `request.json` 的文件。

```json
{"url":"https://app.example.org/orders","context":{"plugins":{"theme":{"mode":"dark"}}}}
```

```bash
./app web-ssr check web/dist/server/ssr.js --request request.json
```

`--request` 只读取绝对地址 `url` 和 `context.plugins`，默认地址为 `http://127.0.0.1/`。可用 `--stack-limit` 传入正整数字节数。还可直接调用 `smoke_check_ssr_bundle` 或 `verify_ssr_bundle_file` 并传入 `SmokeOptions`。离线检查使用模拟请求，需另行验证真实认证、站点和业务查询。

`web-ssr check` 冒烟与生产渲染走同一条路径：`QuickJsSsrPool` 和 `WebSsrPlugin` 都用 `create_configured_runtime`、`compile_bundle` 与 `execute_in_worker`，装载同一套沙箱全局和浏览器全局诊断。差别只有单次预算固定 2 秒、请求固定为 `trace_id = "smoke-check"`，以及 debug 构建默认提高 JS 栈上限。读取缺失浏览器全局、脚本抛错时的错误文本和日志字段与生产一致，可把它当作本地冒烟入口；它不会访问真实认证、站点或数据库。

只有 `web/` 下的静态文件可通过 HTTP 读取。响应携带强 `ETag`，匹配 `If-None-Match` 时返回 304。明确有内容哈希的文件使用一年缓存和 `immutable`，`/assets/icon-192.png`、`/sw.js`、`/manifest.webmanifest` 等普通文件使用 `no-cache`。与安全插件联用时，静态路径会登记 CORS 豁免。见[静态资源测试](../src/web_ssr/tests/static_assets.rs)。

### 配置

以下字段写在 `config` 目录的 `web_ssr.toml` 中。

| 字段 | 默认值 | 说明 |
| --- | --- | --- |
| `dir` | 无（必填或 builder 指定） | 构建产物根目录（含 `web/` 与 `server/`） |
| `origin` | 无（缺省回退 `http://127.0.0.1`） | 请求缺少或无法解析 `RequestOrigin` 时使用的兜底 HTTP(S) Origin |
| `mount_path` | `"/"` | SSR 挂载前缀 |
| `public` | `true` | 页面与静态资源是否匿名可访问。设为 `false` 时由认证层拦截未登录请求；builder 为 `.with_public(...)` |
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
