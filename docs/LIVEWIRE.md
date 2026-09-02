# kxed Livewire 底座合同

## 1. 定位

`kxed-livewire` 是 kxed 的官方 UI/runtime engine crate，Rust crate 名为 `kxed_livewire`，通过 facade `livewire` feature 下的 `kxed::plugins::livewire` integration adapter 安装为静态 plugin。它提供 Filament 风格产品所需的服务端 UI 封装底座，但不实现 Admin、Resource、ORM CRUD、权限模型或完整设计系统。

调用方声明 page、component、字段和 handler，不编写 Livewire transport route、WebSocket loop、snapshot、morph、CSRF、Layout runtime 或 topic subscription glue。

```text
application -> kxed facade -> kxed-livewire -> kxed public plugin and transport contracts
```

engine crate 的 Cargo 依赖只有 `serde`、`serde_json`、`tokio` 的 `sync` feature 和 `getrandom`，不依赖 facade `kxed`、`kxed-core` 或 Fabric，避免 `kxed -> kxed-livewire -> kxed` 的 Cargo cycle。facade adapter 把公开 HTTP、WebSocket、Identity、Presence、topic、push 和 plugin lifecycle host contract 注入 engine。engine 和 adapter 当前都不直接依赖或访问 Fabric；多进程放置的目标设计与当前边界见「多进程与部署」和「kxed 通用接缝」。

## 2. 固定边界

底座拥有：

- page 和 component registry；
- `mount -> event -> render -> drop` 生命周期；
- server component state、URL state 和 validation state；
- HTML rendering、escaping、stable DOM identity 和 morph response；
- Layout、标准 CSS 文件、Alpine.js 和 Livewire browser runtime 资产；
- event、navigation、redirect、notification 和 realtime wire protocol；
- CSRF、revision、event deduplication、payload validation 和 private topic policy；
- connection recovery、subscription recovery 和 bounded session ownership。

kxed 拥有：

- listener、HTTP/WebSocket transport 和 request pipeline；
- plugin start、ready、drain、shutdown、health 和 managed task；
- `RequestContext`、`Identity`、Session、Authentication 和 Authorization；
- connection admission、outbound bounds、Presence、topic、push 和 broadcast；
- runtime shutdown、metrics 和 typed configuration repository。

组件树不直接执行 SQL。业务写操作发生在 page/component event handler，通过应用 service 或 kernel 完成。Admin 阶段再接 ORM，并消费同一套底座。

## 3. 前端合同

组件一次 render 同时生成：

- DOM；
- CSS class；
- Alpine 指令；
- server event 指令。

样式使用普通 CSS 文件、语义 class 或组件内 `style!`，不使用 Tailwind CSS、utility CSS framework 或 PostCSS。HTML 可使用普通 builder 或 `html!`，两者必须保持 text 与 attribute 的上下文 escape。

普通 builder 是 `HtmlAttributes`、`HtmlElement` 和 typed `HtmlXXXX`。`HtmlAttributes` 统一处理全局属性、boolean、`data-*`、`aria-*`、Alpine `x-*`、稳定排序和 attribute escape。container 元素只接收 `Html` 子节点，void 元素不提供 child；未单独建模的 container tag 使用 `HtmlElement`。

产品层按职责分为 `schema`、`fields`、`layouts` 和 `actions`。`Closure<T>` 属于 schema 求值内核，不属于某个字段；静态量和 `Fn(&ClosureCtx<'_>) -> T` 是同一种字段值，render 时才求值。`Schema` 保存产品节点而不是预先 render 的 HTML，`Section`、`Fieldset` 和 `Grid` 通过 `.schema(...)` 组合字段、布局和操作。产品组件组合 `HtmlXXXX`，不把 `.live()`、`.label()`、`.error()` 或 `.action()` 写进 HTML 层。

`LiveComponent::schema_state()` 提供当前 component 的结构化 schema 状态，默认是 `Value::Null`。通过 `RenderContext::render(...)` 求值产品组件时，`ClosureCtx` 同时暴露当前字段的 `name()`、字符串 `state()`、`validation_error(field)`、`viewer()` 和 `operation()`；`get(path)` 可读取 schema state 的直接 key、点分 object path 和数组下标。`RenderOperation` 区分 `Mount`、`Event` 和脱离 runtime 直接 render 的 `Direct`，因此 visible、required、label、format 和 action 参数闭包可以基于跨字段状态、身份和本次 render 阶段求值，而不把业务状态放进 Alpine。

```rust,ignore
use kxed_livewire::elements::{HtmlButton, HtmlH1, HtmlSection, ToHtml};

HtmlSection::new()
    .attr("x-data", "{open:true}")
    .child(HtmlH1::new().child(Html::text("Page A")))
    .child(TextInput::make("name").required().live().render())
    .child(
        HtmlButton::new()
            .r#type("button")
            .data("livewire-click", "save")
            .child(Html::text("Save")),
    )
    .to_html()
```

产品 action 使用结构化 call，不把业务参数拼入 action 名称：

```rust,ignore
Button::make("Load view")
    .action("loadUserView")
    .arguments([
        serde_json::json!(142),
        serde_json::json!({"tableFilters": {"country": {"values": ["us", "ca"]}}}),
    ])
    .metadata(|ctx| serde_json::json!({"operation": format!("{:?}", ctx.operation())}))
```

需要确认或附加字段的操作使用同一 action call，只把开合留在 Alpine：

```rust,ignore
Action::make("deleteUser")
    .label("Delete")
    .arguments([serde_json::json!(142)])
    .modal(
        Modal::make("Delete user")
            .description("This cannot be undone")
            .schema(Schema::new().component(TextInput::make("reason").live())),
    )
```

`Action` 没有 modal 时直接 render 为结构化 call。modal 的 open/close 是 Alpine local state，字段仍是 server state；只有匹配该 action 的 `message.completed` hook（browser runtime 同时以 `kxed:message.completed` window event 派发）才关闭默认 modal，失败和 validation 不会被浏览器伪装成成功。默认 Modal 只是可替换产品 UI，第三方仍可用 hook、directive 和 `HtmlXXXX` 实现自己的 overlay。

`arguments(...)` 接静态 `Value` 序列，`arguments_with(...)` 接 `Closure<Vec<Value>>`，`metadata(...)` 接 `Closure<Value>`，其中 metadata 只有求值为非空 JSON object 时才输出。Button render 为经过 attribute escape 的 `data-livewire-params` 和 `data-livewire-metadata`；browser 委托层解析后写入 `calls[].params/metadata`。handler 以 `ComponentOperation::Call { params, metadata }` 读取规范结构，事件参数始终视为不可信输入。

`HtmlXXXX` 只建模 tag、全局属性、已实际使用的元素专用属性和子节点。`TextInput`、`Textarea`、`Select`、`Checkbox`、`Radio`、`Toggle`、`Button` 和 `Link` 才拥有字段外壳、默认语义 class 与 Livewire binding。`html!` 继续作为手写 markup 入口，`HtmlXXXX` 不替代它，也不构成新的语言级 DSL。

`Style` 与 `Script` 共用 `AssetSource::File`、`Inline`、`Remote`。`file:` 只接受相对调用方 crate 根的字符串字面量，宏展开为 `include_str!`，所以 rust-analyzer 可跳文件且缺文件会编译失败；不允许运行时磁盘路径。可维护的 CSS/TypeScript 一律放文件，inline 只用于少量覆盖。Layout 先输出全部 Style，再输出 Script，并按 file content hash、inline content hash 或 remote URL 去重。

首屏资产标签带稳定的 `data-kxed-asset` key。导航响应在顶层 `assets` 中传递结构化 descriptor，File 使用相对 Livewire endpoint 的 content-hash URL，Inline 传正文，Remote 传 URL；browser asset registry 在 morph 前安装并复用已有 key。动态导航只能新增 Application script；首屏未加载的 BeforeAlpine 或 Alpine script 会拒绝该响应，因为 Alpine 启动后已无法满足插件先于 core 注册的顺序合同。

浏览器 runtime 以 TypeScript 维护，由 Vite+ library packaging 从唯一的 `browser/index.ts` 生成 ES2017 IIFE 和 source map，同一个 bundle 的公开类型从 `browser/api.ts` 生成 `assets/api.d.ts`。源码按 `assets/`、`client/`、`protocol/`、`transports/`、`dom/` 和 `extensions/` 分责，目录 barrel 统一使用 `index.ts`。`PageSession` 编排页面状态，`KxedClient` 是 `$kxed` facade，GET、QUERY、POST 和 WebSocket adapter 分别拥有自己的运输行为。第三方脚本通过全局 `$kxed` 和 lifecycle event 接入，不存在独立 SDK bundle，也不能 import 第二份 runtime。Layout 只加载打包后的一个 `runtime.js`。Alpine 与 Morph 使用钉版本（`ALPINE_VERSION` 为 `3.14.1`）、已提交到 `assets/vendor/alpine-morph.min.js` 和 `assets/vendor/alpine.min.js` 的官方 IIFE，不从 npm import，也不打进 runtime bundle；页面顺序固定为 Morph -> Alpine -> runtime。

browser toolchain 统一使用 `vp run bundle`、`vp test` 和 `vp check`。bundle task 对 browser source、配置、lockfile、`runtime.js`、source map 和 `api.d.ts` 做 Vite Task 缓存；一次 `vp pack` 产生页面 IIFE，并以 dts-only 输出从 `browser/api.ts` 生成声明，不额外维护 types tsconfig；`vp test` 使用 Vite+ 内置 Vitest；`vp check` 执行 Oxfmt 和 Oxlint，Oxfmt 使用 `printWidth = 320`。TypeScript 由 pack 和 dts 生成路径编译，也可以用仓库唯一的 `tsconfig.json` 执行 `tsc --noEmit`。

浏览器公开 API 统一为 `window.$kxed`，同时注册 Alpine magic `$kxed`。业务 HTML 可调用并等待 `$kxed.send("save")` 或 `$kxed.navigate("/next")`，也可用 `$kxed.request.get/query/post/websocket/call/update/batch/upload` 表达运输策略、结构化操作和文件上传；Promise 返回首个 `value`、完整 `returns` 和响应 `revision`，不能构造 transport envelope。服务端 terminal command error 会在先应用 authoritative revision、assets 和 morph 后拒绝 Promise，并以 `KxedCommandError` 暴露 `code`、`operationIndex`、`target`、`returns` 和 `revision`。第三方用 `$kxed.use(plugin)` 幂等安装有名称的 plugin，并在 disposer 或 runtime drop 时释放资源；plugin 通过带 priority 的 `hook`、`directive` 和 `effect` 扩展文档行为，所有 core hook 永远先于 extension hook。核心 runtime 只负责通信、委托交互、loading、history 和通用 effect application；`notify`、realtime、broadcast 和具体 UI 由独立 server capability 或 `script!(file:)` 扩展接入，不能把产品 UI 分支写回核心 `applyEffect`。

本地交互只使用 Alpine.js。纯 UI 状态，例如菜单开合，保存在 Alpine；表单值、页码和 validation 保存在 server component；筛选、tab、id 等可分享状态写入 URL；身份来自经过认证的 request 或 WebSocket upgrade；realtime subscription 在 mount 建立，在显式 drop 或 resume TTL 过期时释放。

浏览器不使用 WASM、React、Vue、Leptos hydration 或 Dioxus VDOM。Layout 集中注入 Alpine、CSS 和 Livewire runtime，component 不拥有独立 JS 工程。

## 4. Transport 合同

统一入口是 `/_livewire`（可通过 `LivewirePlugin::endpoint` 改为其他绝对路径）：

| 请求 | 用途 |
|---|---|
| `GET /_livewire` | 返回 `protocol` version 和 `transport` 数组 `get/query/post/websocket`；不执行 component handler |
| `QUERY /_livewire` | 带 request content 的只读 component query，不允许 update、action、副作用或 revision 增长 |
| `POST /_livewire` | HTTP event、update、navigation、drop 和 render response |
| `POST /_livewire/upload` | 原始文件字节上传；成功后的 descriptor 通过普通 update 进入组件状态 |
| `GET /_livewire` with WebSocket Upgrade | 默认双向 event、patch、notify、navigation 和 realtime transport |

页面首屏使用业务 URL 的 GET route，不把所有页面伪装成 `/_livewire`。WebSocket 是默认 mutation transport，未连接时同一个 logical message 可以走 POST fallback。GET 不执行 component handler。QUERY 使用独立 `QueryContext` 和不可变 component receiver，协议拒绝 `updates`，响应不自动 morph，也不增加 revision。

业务页面 GET 通过 `HttpOnly`、`SameSite=Lax` 的 Livewire session cookie 复用同一 browser session，cookie token 仍与 request identity 绑定。多个 tab 因此能拥有不同 page id 和 connection，同时共享 session notification mailbox；DOM 不暴露该 session token。

QUERY、POST 和 WebSocket 共享同一个 versioned message、response decoder 和 effect pipeline，但各 adapter 保留自己的 method、连接和副作用约束，不形成第二套 DOM 模型。browser API 中，`$kxed.request.get()` 发现 capability，`query(...)` 强制只读 QUERY，`post(...)` 强制 HTTP mutation，`websocket(...)` 强制已连接的 WebSocket mutation，连接未 ready 时该命令立即以 `Livewire WebSocket is unavailable` 拒绝；`call/update/batch` 的默认 `auto` 策略优先使用 WebSocket，连接不可用时以同一个 event id 和同一份 wire message 走 POST。

文件字节不编码进 JSON 或 WebSocket frame。`FileUpload` 输出 `data-livewire-upload`，官方 `kxed:upload` extension 通过 `$kxed.request.upload` 上传原始 bytes 并提供 `upload.started/progress/completed/failed` hook；上传成功得到 `UploadedFile { token, name, content_type, size }` 后，通过现有 `$kxed.request.update` 写入字段并触发正常 validation、revision 和 morph。`UploadHandler` 是应用注入的异步存储边界，底座不读取任意磁盘路径，也不决定本地磁盘、对象存储或临时文件策略。上传前后都重新校验 page、connection、CSRF、revision 和 viewer，页面已关闭或 revision 已变化时 fail closed。

## 5. Wire protocol

每个 client request 至少包含：

```json
{
  "version": 1,
  "connection": "opaque",
  "page": "opaque",
  "csrf": "opaque",
  "revision": 7,
  "event_id": "opaque",
  "kind": "event",
  "target": "component-root",
  "payload": {},
  "updates": [
    {"path": "field:query", "value": "rust"}
  ],
  "calls": [
    {"method": "loadUserView", "params": [142], "metadata": {}}
  ]
}
```

server response 必须包含 `version/page/revision/assets/effects`；`connection/csrf/event_id/returns/dispatches/error` 按 response 类型和内容出现。例如：

```json
{
  "version": 1,
  "page": "opaque",
  "revision": 8,
  "assets": [],
  "returns": [null],
  "dispatches": [
    {"name": "advanced-search-reset", "params": [], "self": false}
  ],
  "effects": [
    {
      "kind": "morph",
      "target": "counter",
      "html": "<div data-livewire-id=\"counter\">...</div>"
    }
  ]
}
```

`error` 是可选 terminal command outcome。batch 前序操作已经改变状态而后续操作失败时，服务端不会伪造事务回滚，而是消费一次 revision、morph 当前真实状态、缓存该 event id 的失败结果，并返回 `error.code/message/operation_index/target`。相同请求重放得到相同 outcome，不重复前序副作用。

`updates` 表达字段状态同步，`calls` 表达显式方法调用，`returns` 与 `calls` 按顺序对应。handler 使用 `EventContext::return_value` 返回值，使用 `dispatch` 或 `dispatch_self` 产生浏览器事件。一批操作在同一 page revision 内顺序执行，共用一个 `EventContext`，最后只做一次整批 render decision。Event 和 Query 必须携带至少一个结构化 operation，服务端不会回退到 `target/payload` 调用 component；connect、navigate 和 drop 不携带 operation。Button 的 `arguments/metadata` 和 `$kxed.request.call/batch` 都进入同一 `calls` 结构，不存在另一套 action payload。

服务端持有 Rust component，因此不把完整组件状态序列化到浏览器，也不复制 PHP Livewire 的客户端 snapshot。`page`、`connection` 和 `revision` 共同定位并校验服务端状态。

核心 effect 集合是 `morph`、`redirect`、`navigate`、`validation` 和 `event`。其他 `kind` 在服务端表示为 `Effect::Custom`，浏览器先交给 `$kxed.effect(kind, handler)`；没有 handler 时派发 `kxed:effect`，核心不猜测第三方 UI。未知 version、request kind、target 或超限 payload 必须 fail closed。

响应中的 `assets` 是结构化 Style/Script descriptor。浏览器必须在任何 morph 前按 Style、BeforeAlpine、Alpine、Application 顺序安装并按稳定 key 去重；动态页面不能补装错过启动时机的 Alpine 前置脚本。单个 WebSocket 文本帧仍受 kxed 的 64 KiB 上限，大响应由 Livewire transport 使用 24 KiB 原始数据的有界 hex chunk frame 重组为同一个 `ServerMessage`，不改变 effect 或 DOM 模型。

默认 server 限额和 browser 硬上限是协议合同的一部分：

| 资源 | server 默认 | browser 硬上限 |
|---|---:|---:|
| request JSON | 64 KiB | 由 HTTP/WebSocket request transport 限制 |
| 单文件上传 | 32 MiB | server hard cap 64 MiB |
| 单批 `updates + calls` | 128 | 不适用 |
| 完整 response JSON | 12 MiB | 16 MiB |
| 单段 morph HTML | 8 MiB | 8 MiB |
| `returns` / `assets` | 各 128 | 各 128 |
| `effects` / `dispatches` | 各 256 | 各 256 |
| WebSocket chunks | 512 | 512 |

browser decoder 还限制 JSON depth 32、总 node 65,536、单 object 256 properties、单 array 4,096 items、通用 string 1 MiB、单 dispatch 128 params、wire field 256 UTF-8 bytes、effect kind 64 bytes、URL 16 KiB 和 asset key 1 KiB。server `LivewireLimits` 暴露对应的 request、response、HTML、数量和 chunk 限额；custom config 不能超过 64 KiB request、128 operations、browser 的 16 MiB response、8 MiB HTML、128 returns、128 assets、256 effects、256 dispatches 和 512 chunks 硬上限，response limit 不能低于 8 KiB，HTML 同时不能超过 server response limit。kxed adapter 还要求 response limit 不超过 `max_websocket_chunks × 24 KiB`，所以默认 512 chunks 对应 12 MiB WebSocket response capacity。超限 command 返回可发送的 terminal `resource_limit` outcome；navigation 额外预留 4 KiB 给失败结果，不能生成一个客户端无法接收的错误响应。

`connection`、`page` 和 CSRF 都是 opaque、不可预测并与 session/identity 绑定的值：三者各由 16 字节 `getrandom` 随机数编码为 32 个 hex 字符，不编码节点、generation、进程地址或任何可推导的信息。`revision` 只在同一个 page 内单调递增；navigate 挂载新 page 后可以从 0 重新开始，浏览器不得跨 page 比较 revision。过期 request 返回 conflict。`event_id` 在有界窗口内去重，重复提交不能重复执行业务 action。page 级 revision 要求客户端同一时间只发送一个命令；尚未发送的同 target `live` event 可以替换，已经发送的 event 不能假装被浏览器取消。

## 6. Render 和 morph

公开 component API 以普通 Rust builder 和 trait 表达，不创建编程语言级 DSL。初始能力包括：

```rust,ignore
TextInput::make("name").required().live()
TextInput::make("query").live_with(LiveBinding::new().on_change().on_blur().on_focus().debounce(200))
TextInput::make("email")
    .label(|ctx| format!("Email ({})", ctx.name()))
    .placeholder(|ctx| format!("Enter {}", ctx.name()))
    .value(|ctx| default_for(ctx.name()))
    .required_if(|ctx| ctx.state().unwrap_or_default().is_empty())
```

底座同时支持：

1. 配置链；
2. 全部取值方法上的 `Closure<T>`（静态量或 `Fn(&ClosureCtx<'_>) -> T`）；
3. 自定义 component 或整页 component。

HTML text、attribute、URL 和 JSON script context 分别 escape，不能共用一个不区分上下文的 escape 函数。当前 `LiveComponent::event` 和 `query` 显式匹配 `ComponentEvent.target`；target、params 和 metadata 都来自不可信 request，未识别的 operation 必须由 component handler 明确拒绝。声明式 action registry 不属于当前底座公开 API，底座也不把任意字符串反射成 Rust 方法。

每个可 morph 的 region 使用稳定、安全的 token，同时输出 `id="lw-{token}"` 和 `data-livewire-id="{token}"`。browser runtime 使用 `getElementById` 定位，并在同一 animation frame 内按 target 合并 morph。Alpine Morph 的 key 优先级是 `data-livewire-key`、`data-livewire-id`、`id`：同一 page 和同一 region 的稳定 key 保留未被替换的 Alpine state、焦点、selection 和 dirty input；站内导航产生新的 page id，page root key 改变并替换旧 subtree，因此旧页面的 Alpine local state 不会留到新页面。

`EventContext` 默认启用 page render，并公开四个明确的 render control：

- `morph(target, html)` 登记指定 region 的 `morph`，但不关闭默认 page render；响应先应用 page root，再应用显式 region。
- `patch(target, html)` 等价于登记该 region morph 并关闭默认 page render，适合 handler 已经能够权威 render 该 region 的场景。
- `skip_render()` 只关闭自动 page root render，已经登记的 effect、dispatch 和 notification 仍会交付。
- `render_page()` 重新启用自动 page root render，可在同一批操作中覆盖更早的 `patch` 或 `skip_render` 选择。

底座不扫描字段依赖，也不猜测 event target 对应哪个 DOM region。没有显式 render control 时，event 产生完整 page root morph；选择 `patch` 时，region HTML 必须由 handler 明确提供。command handler 返回 error、`invalidate(...)` 产生 validation error，或 handler 显式登记 `Effect::Validation` 时，server 无条件 render 当前真实 page state 和 validation state，即使此前调用过 `patch` 或 `skip_render`。该权威响应移除同一 command 中非 notification 的显式 region morph，以 page root 为准，避免部分成功状态或过期局部 HTML 覆盖错误页面。

`Html` 同时携带 markup 和去重后的 `Assets`。完整 component render、`EventContext::morph/patch`、`NotificationRenderer` 返回值和 `LivewireRuntime::realtime(topic, target, html)` 都把动态 Style/Script descriptor 放入同一响应或 push，server 先校验并登记资产，browser 再在 morph 前安装。validation 或 command error 丢弃被撤销的 partial morph 及其专属 assets，改用权威 page render 的 assets。直接构造 `Effect::Morph`、`push(topic, effect)` 或 `broadcast(effect)` 不携带 `Html` 的 asset metadata；需要动态 HTML 资产时必须使用接收 `Html` 的 API。

Alpine 未 ready 时 morph effect 排队。目标缺失或普通 command morph 失败时，runtime reject command、派发 `livewire:error` 并 fail closed，不自动 `reload` 或 `assign` 当前页面；navigation response 应用失败时，只有存在经过同源和无 hash 校验的 `navigate` effect 才执行 navigation-specific 整页恢复。morph 完成后 runtime 重新取得当前 page root，再向它派发 `dispatch_self` 事件，避免把事件交给已被替换的旧 DOM。

## 7. 页面和状态生命周期

```text
initial GET -> mount -> render -> connect
event -> validate -> handle -> render decision -> effects
navigate -> mount new -> finalize session state -> drop old -> morph -> update URL/history
disconnect -> retain within bounded resume window or drop
resume -> authenticate -> restore subscriptions -> continue
expiry/shutdown -> drop -> leave all topics -> release state
```

站内导航必须更新 path/query 和 History API。`popstate` 重新请求目标 page。redirect 与 navigate 分开：redirect 执行浏览器级跳转，navigate 挂载新 server page 并返回新 connection、CSRF、assets 和 HTML，再由浏览器更新 History。`EventContext::navigate` 是 deferred lifecycle outcome，只有整批 operation 无 command error 和 validation error 时才执行；失败响应保留旧 page，不能只改变 URL。导航 morph 的新 page root 使用新 page id，确保旧页面的 Alpine local state 和 pending live timer 一起退出。404 与 403 是 page outcome，不伪装为成功空页面。

`LivewireLimits` 对全局 page、每 session page、每 page topic、request/response/HTML、每批 operation、dedup/retired event、session notification、notification channel、resume TTL 和 sweep 周期设置显式上限。默认值：

| 字段 | 默认 |
|---|---:|
| `max_pages` | 4096 |
| `max_pages_per_session` | 32 |
| `max_topics_per_page` | 64 |
| `max_dedup_events` | 128 |
| `max_retired_events` | 4096 |
| `max_notifications_per_session` | 128 |
| `notification_channel_capacity` | 128 |
| `resume_ttl` | 300 s |
| `sweep_interval` | 30 s |

自定义配置只能通过 `LivewireRuntime::try_new` 或 `LivewirePlugin::with_config` 进入运行时，零容量、零时长和超出 browser protocol 硬上限的组合会在启动前返回错误；facade adapter 在 plugin build 阶段再次执行同一校验并追加 WebSocket chunk capacity 检查。任意业务 component 内部 Rust state 的内存大小不由 Livewire 自动计量，component 自身仍必须采用有界集合。resume lease 按 page 记录最近有效请求时间和活动连接数，page 在仍有连接或距最近活动不足 `resume_ttl` 时视为存活；同一 session 的在线 page 不能延长其他 page 的生命周期。facade adapter 以 `livewire-page-sweep` managed task 按 `sweep_interval` 周期调用 `sweep_expired`，runtime 自身也在 mount、connect、command handle 和 topic push 前先清理过期 page；断线不能永久保留 component 或 topic membership。

## 8. 多进程与部署

### 8.1 状态位置

`LivewireRuntime` 把全部运行状态保存在持有该 page 的进程内存中：

- page 表：每个 page 的 `connection`、`csrf`、`revision`、viewer、所属 session、topic 列表、Rust component 实例、field store 和有界的已处理 outcome 队列；
- session 表：每个 browser session 的 viewer、page lease（最近活动时间与活动连接数）、notification mailbox 和 push channel；
- retired event 队列、动态 asset registry 与 route registry。

框架不跨进程复制、同步或搬运这些状态。page token、connection token 和 CSRF token 只是随机值，不编码节点身份，任何进程都无法从 token 推导出 page 在哪个进程。`LivewireRuntime::push`、`realtime` 和 `broadcast` 只遍历本进程内存中的 page 与 session，其他进程上订阅同一 topic 的 page 不会收到本进程发起的 push。

### 8.2 sticky session 是「N>1 只增加执行面」的例外

kxed 总则是增加同一 binary 的进程只增加执行面，不改变业务代码；入站规则见 `docs/SPEC.md` 的「入站执行模型」和 `docs/MODEL.md` 的「WebSocket」：连接固定在接受它的进程，进程退出时客户端负责重连，kxed 不热迁移 socket。Livewire 在此之上还要求 page 状态所在的进程与后续每一个请求所到达的进程相同，因此 Livewire 是这条总则的明确例外：

- 多进程部署必须在 load balancer 或反向代理配置 sticky session（LB 亲和），把同一浏览器会话的业务页面 GET、`/_livewire` 的 GET/QUERY/POST、`/_livewire/upload` 和 WebSocket upgrade 全部固定到同一进程。亲和键由部署设施决定，Livewire 的 session cookie 只用于把多个 tab 归入同一 session，不是 LB 亲和的必要条件，也不会被框架自动用作亲和键。
- 没有 sticky session 时，同一页面的 POST fallback、upload 或重连会落到不持有该 page 的进程，得到与进程退出相同的失败结局。
- 仓库 `deploy/` 示例配套的是非 Livewire 的 `examples/full-backend`，不包含 sticky session 配置；Livewire 应用的部署拓扑必须自行补充亲和规则。

### 8.3 持有 page 的进程退出后的客户端结局

同一进程原地重启与 N>1 下的进程退出结局相同，因为 page 只存在于内存：

- 服务端：新进程或重启后的进程在 `connect`、`handle` 或 upload 中找不到 page，返回 `RuntimeError::PageNotFound`。facade adapter 把它映射为 HTTP 404；POST 与 QUERY 得到 `{"error": "PageNotFound"}` JSON，WebSocket handler 以该错误返回，kxed 记录 `protocol handler failed` 后走统一终止路径关闭连接，不向客户端发送任何 remount 指令或错误帧。
- 浏览器：`WebSocketTransport` 在 socket 关闭后派发 `livewire:disconnected`，并以 `250 ms × 2^n`、上限 30 s 的指数退避重连，没有次数上限；每次重连成功后先发送携带原 `page/connection/csrf/revision` 的 `connect`，被新进程拒绝后 socket 再次关闭，循环继续。此期间 `auto` 策略命令因 WebSocket 未 ready 走 POST，收到 404 后以 `LivewireHttpError` 拒绝 Promise 并派发 `livewire:error`；`websocket` 策略命令直接以 `Livewire WebSocket is unavailable` 拒绝。runtime 没有 remount 信号，不会自动 `reload`，也不会自动重新 mount；唯一的整页跳转是 `popstate` 触发的 navigate 失败时执行 `window.location.assign(window.location.href)`。
- 用户：必须手动刷新页面。业务 URL 的 GET 在新进程上 mount 一个全新的 page，未提交的表单值、未落库的 component 内存状态和旧 page 的 notification 可见性一并丢失；已经通过应用 service 写入业务存储的数据不受影响。

drain 阶段（`LivewireRuntime::begin_drain`）只拒绝新 mount，返回 `MountError::Draining` 并映射为 503；既有 page 继续服务到 shutdown，shutdown 时 drop 全部 component 并释放 topic membership。

### 8.4 目标设计：Pinned 放置（未落地）

`crates/fabric/src/placement.rs` 为不可从业务存储重建的实体提供 Pinned 放置内核：`pinned_tag(node, generation)` 把一个进程 incarnation 压成 8 字节 tag，`pinned_resolve(tag, live)` 在当前存活成员集合中按 `(NodeId, generation)` 精确匹配。它不重新打分，成员加入或其他成员离开都不改变结果，只有该 incarnation 自身消失才失配，这是相对 HRW 的「加入零重排」来源。Fabric 同时预留了 `KIND_LIVEWIRE`（kind 29）：要求目标具备 `PUBLIC_CONNECTIONS` capability、允许 metadata 分段、并在 drain 期间仍被接受，以便既有 page 在退出窗口内继续服务。

目标设计：facade adapter 在 mount 时把本进程 incarnation 的 Pinned tag 编码进 page token；其他进程收到该 page 的 connect、POST、QUERY 或 upload 时先 `pinned_resolve`，owner 仍存活则经 Fabric 以 `KIND_LIVEWIRE` frame 转发到 owner 或直接要求客户端 remount，owner incarnation 已消失则立即返回明确的 remount 信号，browser runtime 据此重新 mount 而不是无限重连。

当前状态：以上设计未落地。`plugins/livewire` 与 `crates/kxed` 对 `pinned_tag`、`pinned_resolve` 和 `KIND_LIVEWIRE` 零消费（Fabric 内部只有 kind policy、mailbox 分段测试和 placement 测试引用它们）；page token 仍是纯随机值；wire protocol 没有 remount 信号；browser runtime 没有对应处理。落地前 sticky session 是多进程部署的唯一正确方式。

## 9. 安全合同

- WebSocket upgrade 和每个 HTTP request 都经过 kxed Security、Session、Authentication 和 Authorization pipeline。
- WebSocket identity 在 upgrade 时固定并存入 connection context，不能从 client frame 声明或替换。
- private topic subscription 由 server policy 使用 connection identity 判定；topic 字符串本身不是授权证明。
- POST event 验证 CSRF；WebSocket handshake 绑定同一 session 和 CSRF proof，重连重新验证。
- event payload、component id、page id、revision、URL、redirect 和 notification action 全部不可信。
- upload field、文件名、content type、字节长度和存储 handler 返回值全部不可信；`accept` 只是浏览器提示，业务允许类型必须由 `UploadHandler` 重新校验。
- client 不能用新 `event_id` 猜测性重试 action；POST response-loss recovery 只能重放相同 `event_id` 和原始 message，browser runtime 在 8 s command timeout 后最多重放一次，server deduplication 返回原 outcome 而不重复执行业务副作用。
- error response 不泄露 snapshot secret、CSRF、session id、Identity metadata 或业务 payload。

## 10. 通知和 realtime

`notify` 的记录和分发属于 session，但可见性绑定通知产生时已经打开的 page。新开的并行 page 不追溯继承旧通知；站内导航也不会把旧 page 已显示的 toast 迁移到 new page，old page 从可见集合移除后，无其他可见 page 的旧通知会被清理。handler 在同一个成功 navigation event 中产生的新通知由 server 挂到 new page，并随导航响应显示；其他当时已经打开的 page 同时收到各自的通知 morph。导航后的 new page 继续属于同一 session，仍会收到之后产生的通知。关闭和已读是结构化、经过验证的 call。

page 在 mount 声明 topic subscription，底座在认证后授权。显式 page drop、page lease expiry 和 plugin drain 释放订阅；瞬时 WebSocket 断线只在有界 resume TTL 内保留对应 server page。reconnect 必须重新验证同一 identity、CSRF、revision 和服务端保存的 topic，不能盲信 client 提交的 topic 集合。session push channel 的容量是 `notification_channel_capacity`，消费落后时 adapter 向该连接投递 `livewire:realtime-lagged` client event 而不是静默丢弃。

topic 消息转换为核心可消费的结果：

- `morph`：`LivewireRuntime::realtime` 接收 `Html` 并更新指定 realtime region，同时交付该 HTML 登记的动态 assets；
- notification：先写入 session mailbox，由可替换的 Rust `NotificationRenderer` 生成 `Html`，再把 markup 和动态 assets 作为一次 `morph` delivery 投递；
- `event`：向 Alpine/browser 派发受限 client event。

以上投递都只覆盖本进程内存中的 page；跨进程的 topic 投递属于「多进程与部署」中未落地的目标设计。

## 11. kxed 通用接缝

kxed adapter 通过两个不绑定 Livewire 产品语义的通用能力接入 engine：

1. official/application plugin 能在 Transport graph seal 前注册由 kxed 管理的 typed WebSocket route（`PluginRoutes::ws_with_get`），并与 HTTP route 一起经过完整 pipeline、listener、admission、budget 和 shutdown；
2. `ConnCtx` 暴露 upgrade 时捕获的 `request_context()`、`identity()` 和 typed `state::<T>()` lookup。

这些能力属于通用 protocol plugin SPI。当前边界：`LivewirePlugin` 不访问 `Runtime`、`FabricState`、`NodeId`、内部 connection map 或 TransportPlugin concrete state，engine 只见 opaque token 与 `Viewer`。Pinned 放置落地时，tag 的编码、`pinned_resolve` 和转发或 remount 决策都放在 facade adapter（`crates/kxed/src/plugins/livewire`）一侧，由 facade 内部拿到本进程 incarnation 与存活成员集合；engine 继续只依赖 `serde`、`tokio` sync 和 `getrandom`，不引入 Fabric 依赖，`NodeId` 也不进入 `kxed_livewire` 公开 API。

## 12. 底座验收

1. 两页 A/B 可站内切换和后退，URL、Alpine 下拉和输入状态符合合同。
2. `live` 输入到 server，validation error 留在当前页并正确 morph。
3. 保存成功产生 redirect，重复 event id 不重复保存。
4. topic push 更新指定 region，Alpine 开合、焦点和输入不丢。
5. A 页 `notify` 出 toast，切到 B 后不保留 A 的旧 toast；B 仍能接收同一 session 后续产生的通知。
6. page close/drop 后退订，后续 push 不投递到已关闭 page。
7. WebSocket 断线重连、重新认证和订阅后能接收下一条消息。
8. anonymous connection 订阅 private topic 得到明确拒绝且没有 membership 残留。
9. 未连接的 page 在 `resume_ttl` 后被 managed sweep 丢弃，`drop_component` 被调用。

多进程场景（进程退出后重连、无 sticky session 的跨进程请求）的验收是 UNKNOWN：仓库测试只覆盖单进程 harness，没有多进程 Livewire 用例；影响是 8.3 的结局仅由代码路径推导，解决条件是新增跨进程 runtime 测试观察 404、`livewire:disconnected` 与手动刷新后的重新 mount。

通过以上验收后，才能在独立阶段实现共享 schema 驱动的 `form()`、`table()` 和 List/Create/Edit/View Admin Resource。
