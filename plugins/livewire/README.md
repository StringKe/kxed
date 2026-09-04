# kxed-livewire

`kxed-livewire` 是 Server-Driven UI (SDUI) framework 的组件 runtime 层：页面结构、验证和交互由服务端 Rust 定义，浏览器只做 morph 与事件回传。它提供 component lifecycle、类型化 HTML 构建、版本化 wire protocol、字段值存储、session notification、topic push 和内嵌 browser assets，不依赖 `kxed` facade 或 Fabric。

Filament 风格的 schema 层（字段、布局、动作、主题槽位）在 `kxed-livewire-sdui`，它依赖本 crate。只写自有 HTML 的应用可以只依赖 runtime 层。

```toml
[dependencies]
kxed-livewire = "0.1"
```

应用可以直接把 `LivewireRuntime` 和 `Layout` 接入自己的 transport，也可以启用 `kxed` 的 `livewire` feature，使用 `kxed::plugins::livewire::LivewirePlugin` 便利 adapter。自定义配置必须通过 `LivewireRuntime::try_new` 或 `LivewirePlugin::with_config` 构造，超出 browser protocol 上限或包含零容量的配置会在启动前返回错误。第三方 adapter、component 和 plugin 可以任意组装或替换 facade adapter。

自定义页面从 `kxed_livewire::elements` 使用 `HtmlAttributes`、typed `HtmlXXXX` 或 `HtmlElement`。产品层拆为 `schema`、`fields`、`layouts` 和 `actions`；crate 根只便利导出产品 API，不再把 HTML tag 与产品组件混成一套 glob。`Schema` 保存未 render 的产品节点，`Closure<T>` 是字段、布局和操作共用的求值内核。`LiveComponent::schema_state()` 提供跨字段结构化状态；通过 `RenderContext::render(...)` 求值时，`ClosureCtx::get(...)`、`viewer()` 和 `operation()` 分别提供点分 state path、当前身份和 `Direct/Mount/Event` render 阶段。

```rust,ignore
TextInput::make("domain").label("Domain").prefix("https://").suffix(".com").helper_text("Public hostname").required().live()
TextInput::make("email").label(|ctx| format!("Email ({})", ctx.name())).value(|ctx| default_for(ctx.name()))
Section::make("Profile").schema(Schema::new().component(TextInput::make("name").label("Name")))
Button::make("Load view")
    .action("loadUserView")
    .arguments([serde_json::json!(142), serde_json::json!({"page": 2})])
    .metadata(|ctx| serde_json::json!({"operation": format!("{:?}", ctx.operation())}))
```

Button 的 `arguments/metadata` 进入 wire `calls[].params/metadata`，不拼入 action 名称。browser runtime 通过 `data-livewire-*` 委托 input/change/focus/blur、action 和 navigation；同 target live update 会合并。Alpine Morph 对同 page 的稳定 key 保留 local state，navigation 使用新 page id 替换 page root，因此旧页面的 Alpine local state 不跨页保留。

event 默认 render 权威 page root。`EventContext::morph(target, html)` 在默认 page render 之外追加明确的 region morph，`patch(target, html)` 登记 region morph 并关闭默认 page render，`skip_render()` 只关闭自动 page render，`render_page()` 可重新启用它。validation error、显式 `Effect::Validation` 或 handler error 始终覆盖 partial/skip 选择，移除非 notification 的 partial morph，并 render 当前真实 page state。底座不扫描字段依赖或猜测 target 对应的 DOM region。

`Html` 携带 markup 与去重后的 assets。完整 event render、`EventContext::morph/patch`、`NotificationRenderer` 和 `LivewireRuntime::realtime` 都把动态 assets 随响应或 push 交付并在 morph 前安装；直接传递 `Effect` 的 `push/broadcast` 不携带 `Html` asset metadata。

`$kxed.request.get()` 查询 `GET /_livewire` capability，`query(...)` 使用只读 QUERY，`post(...)` 强制 HTTP mutation，`websocket(...)` 强制已连接的 WebSocket mutation；`call/update/batch` 默认优先 WebSocket，连接不可用时以同一个 event id 和 wire message 走 POST。四种 request mode 共用一套 response decoder 和 effect pipeline。

`FileUpload` 通过 `POST /_livewire/upload` 发送原始 bytes，并把 `UploadedFile` descriptor 交回普通结构化 update。应用使用 `UploadHandler` 决定存储和业务校验；browser 暴露 `$kxed.request.upload` 以及 `upload.started/progress/completed/failed` hook。`Action` 和 `Modal` 在产品层组合同一 call/schema，modal 开合由 Alpine 管理，不向核心 effect pipeline 增加 UI 分支。

普通 morph 失败会 reject command 并派发 `livewire:error`，不会自动刷新当前页面；只有 navigation response 带有通过同源和无 hash 校验的 `navigate` effect 时，才允许 navigation-specific 整页恢复。session notification 只对通知产生时已经打开的 page 可见，不把旧 toast 迁移到新 page；同一个成功 navigation event 产生的新通知随 new page 响应显示，new page 也继续接收同一 session 后续产生的通知。

默认 server 上限是 64 KiB request、128 operations、12 MiB response、8 MiB 单段 HTML、128 returns、128 assets、256 effects、256 dispatches 和 512 WebSocket chunks。browser response decoder 的总上限是 16 MiB，HTML 8 MiB，JSON depth 32、node 65,536；kxed adapter 以每 chunk 24 KiB 计算 WebSocket capacity，默认 512 chunks 对应 12 MiB。

部署边界：page 状态保存在持有该 page 的进程内存中，框架不跨进程复制或搬运。多进程部署（`N>1`）不需要 sticky session：page token 前 16 hex 编码 owner 的 pinned tag，接入节点据此把 HTTP 消息、WebSocket 帧与上传票据透明代理给 owner。owner 退出后接入节点返回带 `event_id` 的 remount 信号，浏览器带着 store 快照与 DOM 脏值在新节点重挂；Rust 组件私有内存字段、Alpine 局部状态和进行中的上传不恢复。与官方 `SecurityPlugin` 同时装载时，CSP 至少是 `REQUIRED_CSP`：`default-src 'self'; script-src 'self' 'unsafe-inline' 'unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self' ws: wss:; base-uri 'none'; frame-ancestors 'none'`。`script-src` 的 `'unsafe-eval'` 不可省略，vendor 的 Alpine 标准构建用 AsyncFunction 求值 `x-data` 等表达式，缺它页面每个字段都抛 EvalError。`security.body_limit_bytes` 不得低于 Livewire 的 `max_upload_bytes`，否则启动期 fail-closed。`UploadHandler` 必须写全集群可读的共享存储。

完整合同与直接使用示例见仓库中的 `docs/LIVEWIRE.md`。

browser runtime 使用 Vite+ library toolchain：

```bash
vp run bundle
vp test
vp check
```

`vp run bundle` 缓存 browser source、配置和 lockfile 输入。一次 `vp pack` 从唯一的运行时入口 `browser/index.ts` 生成供 Rust 内嵌的 `assets/runtime.js` 和 source map，并以 dts-only 输出从 `browser/api.ts` 生成同一 runtime 的 `assets/api.d.ts`。没有独立 SDK bundle 或第二套 types tsconfig；需要独立类型检查时使用同一个 `tsconfig.json` 执行 `tsc --noEmit`。第三方脚本通过全局 `$kxed`、lifecycle hook、directive 和 effect 接入，不导入或打包第二份 runtime。Alpine 与 Morph 使用仓库内 vendor IIFE，不作为 npm dependency 打入 runtime。

API 文档：https://docs.rs/kxed-livewire
