# kxed-livecell

`kxed-livecell` 是 Server-Driven UI (SDUI) framework 的组件 runtime 层：页面结构、验证和交互由服务端 Rust 定义，浏览器只做 morph 与事件回传。它提供 component lifecycle、类型化 HTML 构建、版本化 wire protocol、字段值存储、session notification、topic push 和内嵌 browser assets，不依赖 `kxed` facade 或 Fabric。

字段、布局、动作和主题槽位由 `kxed-livecell-sdui` 提供，Resource 与 CRUD 应用逻辑由其上的独立 crate `kxed-livecell-fly` 提供。只写自有 HTML 的应用可以只依赖 runtime 层。

```toml
[dependencies]
kxed-livecell = "0.1"
```

应用可以直接把 `LivecellRuntime` 和 `Layout` 接入自己的 transport，也可以启用 `kxed` 的 `livecell` feature，使用 `kxed::plugins::livecell::LivecellPlugin` 便利 adapter。自定义配置必须通过 `LivecellRuntime::try_new` 或 `LivecellPlugin::with_config` 构造，超出 browser protocol 上限或包含零容量的配置会在启动前返回错误。第三方 adapter、component 和 plugin 可以任意组装或替换 facade adapter。

自定义页面从 `kxed_livecell::elements` 使用 `HtmlAttributes`、typed `HtmlXXXX` 或 `HtmlElement`；crate 根只导出 runtime API，不把 HTML tag 混进同一套 glob。runtime 层不认识任何字段或布局类型：`LiveComponent::schema_state()` 返回 `serde_json::Value`，`RenderContext` 只透传它，另外提供 `component_id()`、`revision()`、`viewer()`、`validation_errors()` 和区分 `Direct/Mount/Event` 的 `RenderOperation`。字段、布局、动作与 `Closure<T>` 求值内核在 `kxed-livecell-sdui`，那里的扩展 trait `SchemaRender` 为 `RenderContext` 补上 `render(component)`。

```rust,ignore
use kxed_livecell::elements::{HtmlButton, HtmlH1, HtmlSection, ToHtml};
use kxed_livecell::{Html, RenderContext};

fn view(context: RenderContext<'_>) -> Html {
    HtmlSection::new()
        .data("livecell-id", context.component_id())
        .child(HtmlH1::new().child(Html::text("Profile")))
        .child(
            HtmlButton::new()
                .r#type("button")
                .data("livecell-click", "save")
                .child(Html::text("Save")),
        )
        .to_html()
}
```

wire 的 `calls[].params` 与 `calls[].metadata` 承载结构化 action 参数，业务参数不拼进 action 名称。browser runtime 通过 `data-livecell-*` 委托 input/change/focus/blur、action 和 navigation；同 target live update 会合并。Alpine Morph 对同 page 的稳定 key 保留 local state，navigation 使用新 page id 替换 page root，因此旧页面的 Alpine local state 不跨页保留。

HTML 元素与 `HtmlAttributes` 提供 `.on(DomEvent, EventAction)`，支持 click、dblclick、submit、input、change、focus、blur、keydown 和 keyup。`EventAction::new("search").key("Enter").value().prevent_default()` 在 Enter 时把控件值作为参数发送。动作可设置结构化 arguments/metadata、debounce、throttle 与 self-only，不解析 JavaScript 表达式。原生 click/submit 自动阻止默认行为，其他事件可显式选择。字段更新与同事件动作合批；输入法组合期间不发送中间输入，页面切换清理定时器。

event 默认 render 权威 page root。`EventContext::morph(target, html)` 在默认 page render 之外追加明确的 region morph，`patch(target, html)` 登记 region morph 并关闭默认 page render，`skip_render()` 只关闭自动 page render，`render_page()` 可重新启用它。validation error、显式 `Effect::Validation` 或 handler error 始终覆盖 partial/skip 选择，移除非 notification 的 partial morph，并 render 当前真实 page state。底座不扫描字段依赖或猜测 target 对应的 DOM region。

`Html` 携带 markup 与去重后的 assets。完整 event render、`EventContext::morph/patch`、`NotificationRenderer` 和 `LivecellRuntime::realtime` 都把动态 assets 随响应或 push 交付并在 morph 前安装；直接传递 `Effect` 的 `push/broadcast` 不携带 `Html` asset metadata。

资产按 local path > binary 三层解析。`Layout::override_assets_from(dir)` 用本地目录里的同名文件替换内嵌资产，`Layout::publish_assets_to(dir)` 把当前生效的内容导出成 `<hash>/<public path>`，`Layout::asset_base_url(prefix)` 改写 `<link>` 与 `<script>` 的引用前缀。hash 按实际生效的内容算，换了本地文件 URL 就变，`immutable` 缓存头因此仍然安全。三步都在启动时执行一次，改了本地文件要重启进程；本地覆盖目录必须全集群一致，否则各节点算出的 hash 不同。只有已注册资产的 logical path 参与磁盘拼接，浏览器请求路径从头到尾不参与。

`Document` 除必需的 `main` 之外接受 `sidebar`、`topbar` 与 `breadcrumb` 三个具名 slot，`set_body_attribute` 往 `<body>` 写属性，重名 slot 报 `DocumentError::DuplicateSlot`。`<head>` 末尾内联一段深色模式脚本，在首次绘制前把偏好写进 `THEME_ATTRIBUTE`（`data-kxed-theme`），存储键是 `THEME_STORAGE_KEY`（`kxed-theme`），写入的是 `system`、`light`、`dark` 三个偏好值本身。`LiveComponent::title/heading/subheading` 默认返回 `None`，`PageChrome::capture` 在 mount 之后抓一次交给 Layout。`Viewer` 只带 subject 与 tenant，显示名、头像、角色与租户列表由宿主用 `install_viewer_profile_source` 注入一次，未注入时 `Viewer::profile()` 返回空值。

`$kxed.request.get()` 查询 `GET /_livecell` capability，`query(...)` 使用只读 QUERY，`post(...)` 强制 HTTP mutation，`websocket(...)` 强制已连接的 WebSocket mutation；`call/update/batch` 默认优先 WebSocket，连接不可用时以同一个 event id 和 wire message 走 POST。四种 request mode 共用一套 response decoder 和 effect pipeline。

`FileUpload` 通过 `POST /_livecell/upload` 发送原始 bytes，并把 `UploadedFile` descriptor 交回普通结构化 update。应用使用 `UploadHandler` 决定存储和业务校验；browser 暴露 `$kxed.request.upload` 以及 `upload.started/progress/completed/failed` hook。`Action` 和 `Modal` 在产品层组合同一 call/schema，modal 开合由 Alpine 管理，不向核心 effect pipeline 增加 UI 分支。

普通 morph 失败会 reject command 并派发 `livecell:error`，不会自动刷新当前页面；只有 navigation response 带有通过同源和无 hash 校验的 `navigate` effect 时，才允许 navigation-specific 整页恢复。session notification 只对通知产生时已经打开的 page 可见，不把旧 toast 迁移到新 page；同一个成功 navigation event 产生的新通知随 new page 响应显示，new page 也继续接收同一 session 后续产生的通知。

默认 server 上限是 64 KiB request、128 operations、12 MiB response、8 MiB 单段 HTML、128 returns、128 assets、256 effects、256 dispatches 和 512 WebSocket chunks。browser response decoder 的总上限是 16 MiB，HTML 8 MiB，JSON depth 32、node 65,536；kxed adapter 以每 chunk 24 KiB 计算 WebSocket capacity，默认 512 chunks 对应 12 MiB。

部署边界：page 状态保存在持有该 page 的进程内存中，框架不跨进程复制或搬运。多进程部署（`N>1`）不需要 sticky session：page token 前 16 hex 编码 owner 的 pinned tag，接入节点据此把 HTTP 消息、WebSocket 帧与上传票据透明代理给 owner。owner 退出后接入节点返回带 `event_id` 的 remount 信号，浏览器带着 store 快照与 DOM 脏值在新节点重挂；Rust 组件私有内存字段、Alpine 局部状态和进行中的上传不恢复。与官方 `SecurityPlugin` 同时装载时，CSP 至少是 `REQUIRED_CSP`：`default-src 'self'; script-src 'self' 'unsafe-inline' 'unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self' ws: wss:; base-uri 'none'; frame-ancestors 'none'`。`script-src` 的 `'unsafe-eval'` 不可省略，vendor 的 Alpine 标准构建用 AsyncFunction 求值 `x-data` 等表达式，缺它页面每个字段都抛 EvalError。`security.body_limit_bytes` 不得低于 Livecell 的 `max_upload_bytes`，否则启动期 fail-closed。`UploadHandler` 必须写全集群可读的共享存储。

完整合同与直接使用示例见仓库中的 `docs/LIVECELL.md`。

browser runtime 使用 Vite+ library toolchain：

```bash
vp run bundle
vp test
vp check
```

browser runtime 不发布类型声明。产物只有两件：`assets/runtime.js` 与它的 source map，都由一次 `vp pack` 从唯一入口 `browser/index.ts` 生成并供 Rust 内嵌。package 是 `private`，没有 `files`、`types` 与 `exports`，也不生成 `api.d.ts`。接入点是页面里的 `window.$kxed`：第三方用普通脚本注册插件，通过全局对象、lifecycle hook、directive 和 effect 扩展行为，不安装 npm 包，不导入也不打包第二份 runtime。

`vp run bundle` 缓存 browser source、配置和 lockfile 输入。TypeScript 只服务内部实现，类型归属各自的模块，`protocol/` 只保留通信数据合同，浏览器全局声明收在 `browser/globals.d.ts`；需要独立类型检查时使用同一个 `tsconfig.json` 执行 `tsc --noEmit`。上面这条产物合同由 `browser/tests/build-config.test.mjs` 钉住：它读 `vite.config.ts` 导出对象与 `package.json` 的实际取值，断言只有一条 pack、entry 是 `browser/index.ts`、`outDir` 是 `assets`、`clean` 不为真、`dts` 为假、package 为 `private`。Alpine 与 Morph 使用仓库内 vendor IIFE，不作为 npm dependency 打入 runtime。

Alpine magic 是 `$kxed`、`$get`、`$set` 与 `$theme`。`$get(path)` 与 `$set(path, value)` 读写 field store 且不发请求；`$theme` 是深色模式开关，`mode` 是当前档位，`resolved` 是生效配色，`set(mode)` 与 `toggle()` 改档位并写 localStorage，变化以 `kxed:theme.changed` window 事件广播，同一个对象也挂在 `window.$kxed.theme` 上。

API 文档：https://docs.rs/kxed-livecell
