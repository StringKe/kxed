# Livecell runtime 合同

本文定义组件生命周期、HTML 与浏览器事件、transport、wire protocol、状态恢复和 host 接线。字段与布局见 [SDUI](SDUI.md)，Resource 与业务数据操作见 [Fly](FLY.md)，完整 CRUD 示例见 [Fly 教程](FLY-GUIDE.md)。遇到不认识的名字查 [术语表的 Livecell、SDUI 与 Fly](GLOSSARY.md#livecellsdui-与-fly)。

## 1. 定位

`kxed-livecell` 是 kxed 的官方 Server-Driven UI (SDUI) framework，Rust crate 名为 `kxed_livecell`。UI 结构、内容和行为由服务端 Rust 定义，浏览器只负责渲染与事件回传；目标客户端是浏览器，因此 schema 继续绑定 HTML 语义。

runtime、SDUI 和 Fly 分属独立 crate，再由官方 host adapter 接入 HTTP/WebSocket：

| package | 层 | 内容 |
|---|---|---|
| `kxed-livecell` | 组件 runtime | page、component lifecycle、HTML-over-the-wire、类型化 HTML 构建、morph、字段值存储、session、browser runtime |
| `kxed-livecell-sdui` | schema 层 | `Schema` 声明契约、字段、布局、动作、`ElementKind` 主题槽位 |
| `kxed-livecell-fly` | 应用层 | `Panel`、`ResourceContract`、CRUD、账户 service 契约与后台主题 |
| `kxed-plugin-livecell` | host adapter | `LivecellPlugin`、HTTP/WebSocket route、资产路由、Pinned 归址、跨节点转发、remount 决策、`livecell.*` 配置 |

基础分层是 `kxed-livecell <- kxed-livecell-sdui <- kxed-livecell-fly`。adapter 依赖 `kxed-core`、runtime 与可选 SDUI/Fly，不依赖 facade 或 Fabric。runtime、SDUI 和 Fly 都不依赖 adapter。

facade feature `livecell` 选入 adapter 与 runtime，`livecell-sdui` 追加基础组件，`livecell-fly` 再追加应用层；三层分别从 `kxed::plugins::livecell`、`sdui` 和 `fly` 路径导入。不使用 facade 的应用直接依赖所需 crate，在自己的组合根里注册 `LivecellPlugin::new()`。

SDUI 是类似 Flux UI 的通用组件库，提供面板外壳、表单和表格等组件，可独立用于不同产品。Fly 组合这些组件，提供管理应用的 Panel、Resource、账户流程和 Ant Design 后台主题；表单、表格和显示投影显式声明，不从数据库模型自动开放字段。

调用方声明 page、component、字段和 handler，不编写 Livecell transport route、WebSocket loop、snapshot、morph、CSRF、Layout runtime 或 topic subscription glue。

```text
application -> kxed facade -> kxed-plugin-livecell -> kxed-livecell
                                      |
                                      +-> kxed-core public plugin and transport contracts
```

engine crate 不依赖 facade `kxed`、`kxed-core` 或 Fabric，避免 `kxed -> kxed-livecell -> kxed` 的 Cargo cycle；第三方依赖按成熟度和维护状态选择。adapter 把公开 HTTP、WebSocket、Identity、Presence、topic、push 和 plugin lifecycle host contract 注入 engine。adapter 自己也不依赖 Fabric：跨节点投递抽象成 adapter 侧的 `LivecellMesh` SPI，由 facade 用 Fabric 实现并在 plugin 注册前反向注入。Pinned tag 归址与 `KIND_PLUGIN_SESSION` 消息面因此完成跨节点代理与重挂，而 `NodeId` 不出现在两层的公开 API 里，见「多进程与部署」和「kxed 通用接缝」。

## 2. 所有权边界

| 层 | 所有权 | 合同 |
| --- | --- | --- |
| Runtime | page、component、HTML、字段值存储、资产、协议、morph、通知与有界 session | 本文 |
| SDUI | Schema、字段、布局、动作、表格、详情、仪表盘、导航与账户表单 | [SDUI](SDUI.md) |
| Fly | Panel、Resource、CRUD、关联、动作执行、账户契约与后台主题 | [Fly](FLY.md) |
| Host adapter | HTTP/WebSocket 路由、配置、身份、Pinned 转发和 lifecycle | [adapter README](../plugins/livecell/plugin/README.md) |

Runtime 不认识字段或布局类型。`LiveComponent::schema_state()` 返回 `serde_json::Value`；SDUI 通过 `SchemaRender` 和 `ClosureCtx` 求值组件。渲染看到的是 field store 叠在 `schema_state()` 上的合并视图：对象逐层合并，数组与标量整值覆盖，`profile.name` 的一次写入不会抹掉 `profile` 下的其余字段。集合在 store 里的形态、引用与提交面见 [7.1 field store 与集合引用](#71-field-store-与集合引用)。组件在 event 中经 `EventCtx::field_store()` 读到本次操作落地后的 store，经 `EventCtx::fields()` 取得页面此刻展示的取值。Fly 使用基础组件，不复制它们。组件树不执行 SQL，异步取数和写入由 mount 或 event handler 调用 service，只读数据请求也可以使用 `query`。

kxed host 拥有 listener、request pipeline、身份、连接准入、Presence 和 managed task。adapter 只依赖公开 host 合同和 `LivecellMesh` SPI，不直接依赖 Fabric。

## 3. HTML 与浏览器运行时

组件一次 render 同时生成：

- DOM；
- CSS class；
- Alpine 指令；
- server event 指令。

样式使用普通 CSS 文件、语义 class 或组件内 `style!`，不使用 Tailwind CSS、utility CSS framework 或 PostCSS。HTML 可使用普通 builder 或 `html!`，两者必须保持 text 与 attribute 的上下文 escape：`html!` 在文本位置用 `@text`，在带引号的属性值里用 `@attr`，`@text` 不转义引号，不能用于属性值。

普通 builder 是 `HtmlAttributes`、`HtmlElement` 和 typed `HtmlXXXX`。`HtmlAttributes` 统一处理全局属性、boolean、`data-*`、`aria-*`、Alpine `x-*`、稳定排序和 attribute escape。属性名在运行期才确定时用 `attr(name, value)`，命中 `id`、`class`、`role`、`tabindex` 这类具名槽位的写进那个槽位而不是额外属性表，同一个属性因此只被写出一次。container 元素只接收 `Html` 子节点，void 元素不提供 child；未单独建模的 container tag 使用 `HtmlElement`。typed `href`、`src`、`action` setter 只做 attribute escape，不过滤 scheme：值来自用户输入或记录时先用 `kxed_livecell::url::is_safe_href` 判定（只放行相对路径与 http、https），不通过时不输出链接；SDUI 的 `Link`、表格链接列与动作链接已经这样做。页面 CSP 拒绝 `'unsafe-inline'` 脚本，是 `javascript:` 链接的第二道闸，不能代替这一步。

`Style` 与 `Script` 共用 `AssetSource::File` 与 `Remote` 两种来源，`style!`/`script!` 只接受 `file:` 与 `remote:`，一次性样式也写成 crate 内的文件，页面因此没有内联脚本与内联 `<style>`。`file:` 只接受相对调用方 crate 根的字符串字面量，宏展开为 `include_str!`，所以 rust-analyzer 可跳文件且缺文件会编译失败；不允许运行时磁盘路径。宏同时经 inventory 在链接期把资产登记进编译期资产表，任一节点都能按 `<hash>/<public path>` 服务它。Layout 先输出全部 Style，再输出 Script，并按 file content hash 或 remote URL 去重。

首屏资产标签带稳定的 `data-kxed-asset` key。导航响应在顶层 `assets` 中传递结构化 descriptor，File 使用相对 Livecell endpoint 的 content-hash URL，Remote 传 URL，wire 上没有其他 `source.kind`，`inline` 一律 fail closed；browser asset registry 在 morph 前安装并复用已有 key。动态导航只能新增 Application script；首屏未加载的 BeforeAlpine 或 Alpine script 会拒绝该响应，因为 Alpine 启动后已无法满足插件先于 core 注册的顺序合同。

浏览器 runtime 以 TypeScript 维护，由 Vite+ library packaging 从唯一的 `plugins/livecell/engine/browser/index.ts` 生成 ES2017 IIFE 和 source map，只有这一条产物链。runtime 不发布类型声明：接入点是页面里的 `window.$kxed`，第三方用普通脚本注册插件，不安装 npm 包。TypeScript 只用于内部实现，类型归属各自的模块，`protocol/` 只保留通信数据合同。源码按 `assets/`、`client/`、`protocol/`、`transports/`、`dom/` 和 `extensions/` 分责，目录 barrel 统一使用 `index.ts`。

`PageSession` 编排页面状态，`KxedClient` 是 `$kxed` facade，GET、QUERY、POST 和 WebSocket adapter 分别拥有自己的运输行为。第三方脚本通过全局 `$kxed` 和 lifecycle event 接入，不存在独立 SDK bundle，也不能 import 第二份 runtime。Layout 只加载打包后的一个 `runtime.js`。Alpine 与 Morph 使用钉版本（`ALPINE_VERSION` 为 `3.17.4`）、已提交到 `plugins/livecell/engine/assets/vendor/alpine-morph.min.js` 和 `plugins/livecell/engine/assets/vendor/alpine-csp.min.js` 的官方 IIFE，Alpine 是 CSP 构建，不从 npm import，也不打进 runtime bundle。`Assets::livecell()` 的脚本顺序固定为：

1. `plugins/livecell/engine/assets/theme.js`：同源首屏主题脚本，before_alpine 组，不带 `defer`，同步写入配色属性。
2. `plugins/livecell/engine/assets/vendor/alpine-morph.min.js`。
3. `plugins/livecell/engine/assets/runtime.js`。
4. 第三方 before_alpine 脚本。
5. `plugins/livecell/engine/assets/vendor/alpine-csp.min.js`（alpine_core 组）。
6. application 脚本。

Alpine CSP 构建在模块求值那一刻把 `window` 上全部属性记成禁止访问的全局量，所以 runtime 在 `alpine:init` 时才注册 `$kxed`、`$get`、`$set`、`$theme` 四个 magic 与内置 `Alpine.data` 组件、赋值 `window.$kxed`，页面有 page root 时再启动 transport。第三方 before_alpine 脚本顶层不能读 `window.$kxed`，注册组件写成 `document.addEventListener('alpine:init', () => Alpine.data('acmeX', (args) => ({...})))`；application 脚本可以直接用 `window.$kxed`。不要把对象挂到 `window` 上再在表达式里引用；runtime 在 Alpine 之后执行时抛 `Livecell runtime must load before Alpine`。

没有 page root 的宿主页面（例如 Fly 导入页）用 `Layout::head_tags()` 取同一组 head 元素：URL 按 endpoint、本地覆盖与资产前缀算出，脚本顺序同上，`HeadTag::to_html` 逐个渲染。这样的页面只用到主题、magic 与内置 Alpine 组件，不启动 transport；文档里没有 page root 时 runtime 不拦截 `data-livecell-navigate` 链接，由浏览器整页跳转。

browser toolchain 统一使用 `vp run bundle`、`vp test` 和 `vp check`。bundle task 对 browser source、配置、lockfile、`runtime.js` 和 source map 做 Vite Task 缓存；一次 `vp pack` 只产生页面 IIFE，不生成也不发布类型声明；`vp test` 使用 Vite+ 内置 Vitest；`vp check` 执行 Oxfmt 和 Oxlint，Oxfmt 使用 `printWidth = 320`。`vite.config.ts` 的 pack 段固定 `dts: false`、`clean: false`、`hash: false`，不设 `globalName`，`outDir` 是与 vendor IIFE 和主题 CSS 共用的 `assets/`；类型检查用该目录唯一的 `tsconfig.json` 执行 `tsc --noEmit`，不产出任何 `.d.ts`。

浏览器公开 API 统一为 `window.$kxed`，在 `alpine:init` 时同时注册 Alpine magic `$kxed`、`$get`、`$set` 与 `$theme`。`$get(path)` 与 `$set(path, value)` 读写 field store 且不发请求，`$set` 写勾选框、开关与布尔单选（`data-livecell-value="boolean"`）时与服务端 `is_truthy` 用同一套真值集合。

`$theme` 是深色模式开关，`$theme.mode` 是当前档位（`system`、`light` 或 `dark`），`$theme.resolved` 是生效配色，`$theme.set(mode)` 与 `$theme.toggle()` 改档位并写 localStorage，档位变化以 `kxed:theme.changed` window 事件广播。同一个对象也挂在 `window.$kxed.theme` 上，不用 Alpine 的页面走它。

业务 HTML 可调用并等待 `$kxed.send("save")` 或 `$kxed.navigate("/next")`，也可用 `$kxed.request.get/query/post/websocket/call/update/batch/upload` 表达运输策略、结构化操作和文件上传；Promise 返回首个 `value`、完整 `returns` 和响应 `revision`，不能构造 transport envelope。服务端 terminal command error 会在先应用 authoritative revision、assets 和 morph 后拒绝 Promise，并以 `KxedCommandError` 暴露 `code`、`operationIndex`、`target`、`field`、`returns` 和 `revision`。

组件错误合同见第 5 节「组件错误」。字段更新已写入 store 后组件对该更新返回 `Err` 时写入保留、命令不失败；错误带 `field` 时 runtime 同时写入该字段的校验信息。

第三方用 `$kxed.use(plugin)` 幂等安装有名称的 plugin，并在 disposer 或 runtime drop 时释放资源；plugin 通过带 priority 的 `hook`、`directive` 和 `effect` 扩展文档行为，所有 core hook 永远先于 extension hook。核心 runtime 只负责通信、委托交互、loading、history 和通用 effect application；`notify`、realtime、broadcast 和具体 UI 由独立 server capability 或 `script!(file:)` 扩展接入，不能把产品 UI 分支写回核心 `applyEffect`。

本地交互只使用 Alpine.js 的 CSP 构建，表达式子集与内置组件见下文「Alpine CSP 子集」。纯 UI 状态，例如菜单开合，保存在 Alpine；可分享、可回退、可粘贴的状态进 URL，包括筛选、排序、页码、tab 与 id；一次性且不可分享的状态留在 server component，包括表单未提交值、validation 与 wizard 步骤；身份来自经过认证的 request 或 WebSocket upgrade；realtime subscription 在 mount 建立，在显式 drop 或 resume 闲置期限 `resume_idle_timeout` 到期时释放。

浏览器不使用 WASM、React、Vue、Leptos hydration 或 Dioxus VDOM。Layout 集中注入 Alpine、CSS 和 Livecell runtime，component 不拥有独立 JS 工程。

### Alpine CSP 子集

Alpine CSP 构建不求值字符串，只解析一个表达式子集。服务端模板、`.alpine(directive, expression)` builder 与 `extra_attribute` 写入的表达式都只能用这个子集，3.17.4 实测如下：

| 可用 | 不可用 |
|---|---|
| 单个表达式，末尾可带 `;`；空表达式（如 `x-on:mousedown.prevent=""`） | 多语句、`if`/`const`/`let`、箭头函数与 `function` |
| 字面量、只含值的对象与数组字面量，键可以是带引号的字符串，字符串转义可用 | 模板字符串、展开、解构、`?.`、逗号表达式 |
| 标识符、成员访问与计算成员访问 | `new`、`typeof`、`in`、`instanceof` |
| 函数与方法调用，含 DOM 方法 `closest`、`querySelectorAll`、`click`、`focus`、`contains` | 全局对象：`window`、`document`、`navigator`、`localStorage`、`Math`、`JSON`、`setTimeout` 等 |
| `!`、`-`、`+`、`++`、`--`、算术、比较、`&&`、`||`、三元 | 给 DOM 对象、`dataset`、`style` 赋值，包括 `$el.indeterminate=` |
| `=` 赋值，目标是标识符或非 DOM 对象的成员 | `x-html` |

常见改写：`if (a) open=false` 写成 `open = a ? false : open`；点到触发区以外才切换写成 `open = $event.target.closest('[data-livecell-click]') ? open : !open`；`window.$kxed.request.update(...)` 写成 `$kxed.request.update(...)`；手风琴互斥改用原生 `<details name="同一组名">`。

渲染规则：

- 组件参数用 serde_json 生成，只在组件初始化时读一次，morph 不刷新；会随服务端重渲染变化的值放 data 属性，或在方法里从 DOM 现读。
- `x-bind` 值为 `false` 时删除属性（`aria-pressed`、`aria-checked`、`aria-expanded`、`aria-selected` 除外），CSS 只能匹配 `="true"` 或属性存在。
- `x-ref` 登记在最近的 `x-data` 根上。trigger、panel 这类 ref 不能写在自带 `x-data` 的元素上，也不能放进嵌套的 `x-data` 内部。
- runtime 派发的事件名带点号：`kxed:message.completed`、`kxed:upload.started`、`kxed:upload.progress`、`kxed:upload.completed`、`kxed:upload.failed`、`kxed:morph.updated`，模板写成 `x-on:kxed:message-completed.dot.window`。

需要多语句或 DOM 写入的交互由 runtime 注册的 `Alpine.data` 组件承担，模板写 `x-data="名字(参数)"`，方法在同一作用域里调用：

| 组件 | 用途 |
|---|---|
| `kxedDisclosure` | popover、浮层筛选、动作组、popconfirm 与动作弹窗的开合、焦点归还与 Tab 陷阱 |
| `kxedMenu`、`kxedSubmenu` | 菜单与子菜单的键盘导航和选择；菜单根元素保留 `data-livecell-menu` |
| `kxedDrawer` | 抽屉开合、焦点陷阱与可选的字段回写 |
| `kxedHover` | 悬停卡片与 tooltip 的延时开合 |
| `kxedNotification` | 通知自动消失，到点点击通知里的 `[data-kxed-notification-dismiss]` |
| `kxedCountdown` | 读 `data-kxed-deadline`、`data-kxed-format`、`data-kxed-finish` 的倒计时 |
| `kxedScrollShadow`、`kxedSpoiler` | 滚动阴影与表格行动作列实测宽度、折叠展开 |
| `kxedSidebar` | 侧栏开合，读写 localStorage 键 `kxed-sidebar` |
| `kxedSearch` | 搜索候选的键盘选择 |
| `kxedUploadStatus` | 字段上传状态与进度 |
| `kxedTagsInput`、`kxedMarkdown`、`kxedRichtext`、`kxedCodeEditor` | 标签输入、Markdown 插入、Trix 回写、代码编辑器上色与缩进 |

参数与方法以 `plugins/livecell/engine/browser/components/` 源码为准。只有纯值状态的组件（如 `x-data="{open:false}"`）保持原样，表达式在子集内即可。

不需要 `x-data` 的委托属性与 directive：

| 属性 | 行为 |
|---|---|
| `data-livecell-update="<路径>"` 加 `data-livecell-update-value="<JSON>"` | 表单控件在 change、其余元素在 click 时走 model 的 update 通道，loading 是元素自身，busy 时忽略 |
| `data-livecell-bind="field:<路径>"` | 写在没有 `.live()` 的字段控件上，控件值不逐键回传，改过的值随下一次动作批次送达，见第 6 节 |
| `data-livecell-copy="<文本>"` | 点击时写入剪贴板 |
| `data-livecell-hide-broken` | 写在 `img` 上，加载失败时隐藏，runtime 加载前已失败的图片也处理 |
| `data-livecell-indeterminate` | checkbox 首屏与每次 morph 后同步 `indeterminate`，属性不存在时清除 |
| `data-livecell-local-time="datetime"` 或 `"date"` | 写在带 `datetime` 的 `<time>` 上，首屏与每次 morph 后按浏览器时区与 `<html lang>` 把文字改写成 `YYYY-MM-DD HH:mm:ss` 加时区简称（`date` 只写日期）；`datetime` 不带 `Z` 或时差时不改写，保留服务端文本 |
| `data-livecell-shortcut='["mod+s"]'` | 写在触发按钮上，window keydown 命中任一绑定时 `preventDefault` 并点击它；`mod` 表示 Meta 或 Ctrl |
| `data-livecell-tabs` | 写在 tablist 上，方向键（尊重 `aria-orientation`）与 Home/End 移动焦点，带 `aria-keyshortcuts="Delete"` 的页签按 Delete 点击紧邻的关闭按钮 |
| `data-livecell-reorder="<动作>"` | 写在表格容器上，行带 `draggable="true"`、`data-livecell-reorder-index`、`data-livecell-reorder-key`，drop 时调用 `request.call(动作, [起点, 落点, key])`；拖动中被拖行带 `data-kxed-dragging="true"`，落点行带 `data-kxed-drop-position`，dragleave 与 dragend 时移除 |
| `data-livecell-submit="<动作>"` | 写在 `<form>` 上，submit 时 `preventDefault`，以 `data-livecell-params`（JSON 数组）与 `data-livecell-metadata`（JSON 对象）调用该动作，表单 busy 时忽略 |
| `data-livecell-loading`、`data-livecell-dirty`、`data-livecell-offline` | 连接态元素：命令在途、有未确认改动、断线时显示，其余时间 `hidden`；前两者可加 `data-livecell-target="<目标,...>"` 只看这些目标，`data-livecell-class` 列出随显隐切换的 class。SDUI 的 `StateAttrs` 写这一组 |
| `data-livecell-field="<字段名>"` | 字段外壳。runtime 据此找同组的 checkbox 与 radio 取值，移除已选项后把焦点交还同一字段 |
| `data-livecell-tag-remove="<已选项容器 id>"` | 已选项标签上的按钮叫移除键，class 是 `kxed-tag-close`，可访问名取文案 `sdui-remove-item`（Tag 与 TagsInput 取 `sdui-remove-tag`）；这个属性是触发器上的 Backspace 接线：写在多选控件的触发器上，聚焦触发器按 Backspace 点击该容器里最后一个未禁用的移除键；移除键随已选项被 morph 删掉后，焦点回到这个触发器。自定义多选字段可以复用 |
| `data-livecell-combobox`、`data-livecell-transfer`、`data-livecell-tree`，以及 `anchor`、`cascader`、`date-range`、`mentions`、`pin`、`mask` | SDUI 组件内部的接线，属性值与子元素结构随组件变化，不是公开接线点；自定义组件不要依赖 |
| `data-livecell-confirm-leave` | 布尔属性，写在新建与编辑页的表单上，只读页面不写。表单有未确认改动时（live 字段在回执前，非 live 字段在带上它的动作批次回执前，回执之后看服务端写的状态 `data-kxed-unsaved`；命令超时、断线或 fatal 失败不算回执，这些改动一直算未确认，直到同一路径的后续批次收到回执），点击离开本页的链接先作废这次点击，弹出 Modal 样式的确认对话框（`role="alertdialog"`，id `lc-livecell-leave`）：文案是 `leave` 一组，按[内置提示的文案](#内置提示的文案)从表单起向上查找。焦点落在主按钮「留在此页」上，Tab 在两个按钮间循环，Esc 与点遮罩等于留下并把焦点还给链接；选「离开」后重放同一个链接，站内导航照常接手。关页签与刷新只能用浏览器原生的 `beforeunload` 提示 |

命令在途时 runtime 立即给 loading 元素（触发按钮、表单或页面根）写 `aria-busy="true"` 与 `data-kxed-busy="true"`，按钮另写 `aria-disabled="true"`，结束时恢复命令开始前的值；命令期间该按钮被 morph 过时（`data-kxed-busy` 已被服务端 HTML 抹掉），保留服务端本次渲染的 `aria-disabled`，不写回旧值。不设原生 `disabled`，焦点因此留在按钮上。委托层在 busy 期间吞掉该元素的 click、submit 与 update，页面根 busy 时不发起新的站内导航。外观只在往返超过 `--kxed-delay-busy` 后变化：按钮保持底色与文字，左侧出现 16px 旋转指示；页面根不变暗，视口顶端出现 2px 主色进度条。

### 主题 token

基础主题 token 在 `plugins/livecell/engine/assets/tokens.css`，是 `Assets::livecell()` 与 `STYLE_CSS` 的第一份样式，SDUI、Fly 与第三方 CSS 只读这些 `--kxed-*` 变量，不写死色值。视觉取值对齐 Mantine 8 默认主题（`packages/@mantine/core/src/core/MantineProvider` 的 `default-colors.ts`、`default-theme.ts` 与 `default-css-variables-resolver.ts`）；字阶、行高、间距与动效取 Ant Design spec（`docs/spec/font`、`layout`、`motion` 与 seed 主题 token）。

| 组 | 变量 | 取值 |
| --- | --- | --- |
| 色阶 | `--kxed-<color>-0` .. `-9`，color 为 `dark gray red pink grape violet indigo blue cyan teal green lime yellow orange`；`--kxed-white`、`--kxed-black` | Mantine 默认色阶，不随配色方案变化 |
| 语义色 | `--kxed-<role>`、`-fg`、`-hover`、`-light`、`-light-hover`、`-light-color`、`-text`、`-outline-hover`，role 为 `primary`（blue）、`danger`（red）、`success`（green）、`warning`（orange）、`info`（cyan） | 实心与文字取满足 WCAG AA 的最浅一档（primary blue-8、danger red-8、info cyan-9；success 与 warning 保留 6 档并以 gray-9 作 `-fg`），hover 再深一档；light 底是 6 档 10%（dark 15%），hover 12%（dark 20%）；取档依据见 [SDUI 配色与对比度](SDUI.md#配色与对比度) |
| 中性色 | `--kxed-body`、`--kxed-surface`、`--kxed-subtle`、`--kxed-text`、`--kxed-bright`、`--kxed-muted`、`--kxed-placeholder`、`--kxed-border`、`--kxed-divider`、`--kxed-default-hover`、`--kxed-disabled`、`--kxed-disabled-color`、`--kxed-disabled-border`、`--kxed-readonly`、`--kxed-overlay` | 对应 Mantine `color-body`、`color-default`、`color-text`、`color-dimmed`、`color-default-border`、`color-default-hover` 等；`subtle` 与 `default-hover` 取 gray-1 / dark-5，`divider` 取 gray-3 / dark-4，`readonly` 是只读控件外框的底色，取 gray-3 / dark-9，与 `body`、`surface`、`subtle`、`disabled`、Switch 关闭轨道、Slider 底轨和 SegmentedControl 底槽都不同色，放在页面底与卡片底上都看得见 |
| 焦点 | `--kxed-ring`、`--kxed-focus-width`、`--kxed-focus-outline`、`--kxed-focus-offset`、`--kxed-focus-offset-inset` | 主色 2px 实线 outline，偏移 2px，会裁切的容器里偏移 -2px；输入框聚焦只换边框色 |
| 阴影与圆角 | `--kxed-shadow-xs` .. `-xl`（`--kxed-shadow` 即 xs），`--kxed-radius-xs/sm/md/xl` 为 2/4/8/32px（`--kxed-radius` 即 sm），`--kxed-radius-pill`（999px） | Mantine 默认值；药丸形状只用 `radius-pill` |
| 字体 | `--kxed-font`、`--kxed-font-mono`，`--kxed-font-size-xs/sm/md/lg/xl/h2/h1` 为 12/14/16/20/24/30/38px，`--kxed-line-height-*` 为字号加 8px（无单位数），`--kxed-line-box-xs/sm/md` 为对应行盒高度 20/22/24px，`--kxed-font-weight-regular/medium/semibold` | 字体栈取 Mantine；字阶是 Ant 的 14 × e^(i/5) 取偶数，正文 14/22 写在 `body` 上，rem 基准保持浏览器默认 |
| 间距 | `--kxed-space-half`、`--kxed-space-1` .. `-8` 为 2/4/8/12/16/24/32/48/64px | Ant 8px 网格；`space-half` 只用于徽标纵向与细缝 |
| 控件尺寸 | `--kxed-control-height-compact/xs/sm/md/lg` 为 22/24/30/36/42px，`--kxed-button-px-*`、`--kxed-input-px-*`、`--kxed-icon-button-xs/sm/md`（18/22/28px）、`--kxed-pill-height-*`、`--kxed-check-size-*`、`--kxed-switch-width-sm/md/lg`（32/38/46px）、`--kxed-icon-size-*`、`--kxed-row-height-dense/default/comfortable`（32/40/48px） | 组件按 `data-kxed-size` 取档，对照表见 [SDUI 尺寸体系](SDUI.md#尺寸体系) |
| 图形与媒体尺寸 | `--kxed-chevron-size` 7px，折角与行内图标的对齐位移 `--kxed-chevron-nudge` 0.1rem 与 `--kxed-inline-icon-baseline` -0.15rem，线条图形的粗细 `--kxed-icon-stroke` 1.5px，实心三角 `--kxed-caret-half`/`--kxed-caret-height` 为 4/4.8px、`--kxed-trend-arrow-half`/`--kxed-trend-arrow-height` 为 5.6/8px，`--kxed-dot-size-sm/md/lg` 为 6/10/12px，通知语义色条宽 `--kxed-notification-bar-width` 6px（Mantine Notification 同值），`--kxed-avatar-size-sm/md/lg` 为 26/38/56px，`--kxed-thumb-size-sm/md/lg` 为 44/72/96px，`--kxed-qr-size` 176px；组件几何 `--kxed-topbar-height` 56px，卡片头部最小高 `--kxed-card-header-height-sm/md/lg` 为 40/48/56px，抽屉头部最小高 `--kxed-drawer-header-height` 60px，环形进度外框宽 `--kxed-ring-size-sm/md/lg` 为 80/120/160px，`--kxed-spin-size-sm/md/lg` 为 22/36/44px，`--kxed-step-icon-sm/md/lg` 为 24/32/40px，`--kxed-timeline-bullet-size-sm/md/lg` 为 16/20/24px，`--kxed-empty-icon-sm/md` 为 40/64px | CSS 画的折角、圆点与叉号同一种图形全仓一个边长，折角、叉号与加载环的线条同取 icon-stroke；关闭与移除键的叉号是 `kxed-close-icon`，边长缺省 `--kxed-icon-size-sm`，Modal、Drawer 的关闭键取 md；勾选框里的勾与半选横线按 `--kxed-check-size` 等比推出；头像按 `data-kxed-size` 取档，缩略图、结果图标与骨架图块取 thumb 三档 |
| 滚动区域上限 | `--kxed-dropdown-max-height` 16rem，`--kxed-panel-max-height` 24rem，`--kxed-editor-min-height/max-height` 为 10rem/32rem | 下拉列表、Transfer 与 TreeSelect 面板取 dropdown；全局搜索、用户菜单与租户切换面板取 panel；代码、Markdown 与富文本编辑器共用 editor 两项 |
| 层级 | `--kxed-z-sticky/topbar/sidebar/overlay/dropdown/notification/tooltip/expired` 为 10/50/100/1000/1100/1200/1300/2147483000 | Panel 顶栏是 sticky 叠放上下文，里面的通知抽屉与用户菜单随它定层，顶栏因此高于表格从 z-sticky 起叠的固定列、固定表头与刷新遮罩，低于 Modal 遮罩与通知（固定格等吸顶容器里的 Modal 显示期间，容器抬到 overlay；固定格里的确认框与菜单展开期间，格子抬到 dropdown，首行的确认框不被顶栏盖住；只认带 `aria-haspopup` 的触发器，树节点与行详情的展开按钮不抬格子）；锚点浮层高于 Modal 与 Drawer；Modal 面板不裁切，里面的下拉完整可见；Drawer 整块面板滚动，下拉不被正文区单独截断；Card 与带边框的 Infolist 不裁切；区域滚动表格里的浮层锚定触发器 fixed 定位，见 SDUI.md「层级」 |
| 动效 | `--kxed-duration-fast/mid/slow` 为 0.1/0.2/0.3s，`--kxed-delay-busy` 0.3s，`--kxed-delay-hover-open/close` 0.1s；`--kxed-ease-out`、`-in`、`-in-out`、`-out-circ`、`-in-back`、`-out-quint`、`-out-back`；`--kxed-motion-scale-from` 0.96、`-scale-y-from` 0.8、`-shift` 0.5rem；`--kxed-loop-spin/pulse/stripes` 为 0.8/1.5/1s | Ant motion token；`prefers-reduced-motion: reduce` 下时长、缩放与位移归零，`loop-pulse` 与 `loop-stripes` 为 0，`loop-spin` 放慢到 1.6s，`delay-busy` 不变 |

`motion.css` 紧跟 `tokens.css` 加载，持有全仓仅有的六个 `@keyframes`：`kxed-fade`、`kxed-zoom`、`kxed-slide`、`kxed-pulse`（0% 与 100% 不透明，50% 为 0.4）、`kxed-spin` 与 `kxed-stripes`（进度条斜纹平移，时长读 `--kxed-loop-stripes`）。循环指示直接写 `animation: kxed-spin var(--kxed-loop-spin) linear infinite`。有开合的元素用 `x-show` 加 Alpine 的 class 写法 `x-transition:enter="kxed-motion-zoom-enter"` 与 `x-transition:leave="kxed-motion-zoom-leave"`，CSP 构建支持这种写法。class 对如下：

| class | 关键帧 | 进入 | 离开 | 用于 |
|---|---|---|---|---|
| `kxed-motion-zoom-enter` / `-leave` | `kxed-zoom` | mid，ease-out-circ | fast，ease-in-back | Popover、Popconfirm、HoverCard；Tooltip 进入时也用 `-enter`，由 overlay.css 定为 fast |
| `kxed-motion-fade-enter` / `-leave` | `kxed-fade` | mid，ease-out | mid，ease-in；Tooltip 由 overlay.css 定为 fast | 窄屏侧栏遮罩；Tooltip 离开只用 `-leave` |
| `kxed-motion-slide-enter` / `-leave` | `kxed-slide`，scaleY 从 0.8 起，原点贴上边 | mid，ease-out-quint | fast，ease-in-quint | Dropdown、Menu、Select、Picker、Cascader、TreeSelect、Autocomplete、日期面板、ActionGroup 溢出、LightFilter、用户菜单、租户切换、全局搜索与侧栏可折叠导航分组 |

离开 class 反向播放同一关键帧，曲线随之倒转，所以 CSS 里写的是进入方向的 out 曲线，屏幕上看到的是表中的 in 曲线。锚点浮层的缩放原点由 overlay.css 按 `data-placement` 指向触发器。class 里写 `transition: none`：Alpine 先读 `transition-duration`，为 0 才按 `animation-duration` 收尾。减少动态效果时时长为 0，开合立即完成。

Modal、Drawer 与通知要同时动遮罩和面板，或要按书写方向换位移方向，用组件自己的 `transition`，曲线同样是进入 out、离开 in：Modal 是 actions.css 的 `kxed-modal-enter`、`kxed-modal-leave` 与 `kxed-modal-hidden`，进入 slow ease-out-circ、离开 mid ease-in-back；Drawer 是 drawer.css 的 `kxed-drawer-enter`、`kxed-drawer-leave` 与 `kxed-drawer-hidden`，进入 slow ease-out、离开 slow ease-in，面板从所在边整幅进出，RTL 下 start 与 end 互换；通知用 `@starting-style` 从右侧 `--kxed-motion-shift` 处 mid ease-out 移入，40rem 以下通知栈在视口底部时改为从下方移入，离开时 morph 删掉带 key 的通知前 runtime 写 `data-state="leaving"` 并把它放回原位，`notification.css` 对这个状态反向播放 `kxed-fade`（mid，屏幕上是 in 曲线）并以 mid ease-in 收拢高度，`animationend` 后移出 DOM；时长为 0 时由 morph 直接移除。

Repeater 与 Builder 的条目体折叠也用 `transition`：collections.css 的 `kxed-item-body-enter`、`kxed-item-body-leave` 与 `kxed-item-body-hidden`，与 Collapse 同为 mid ease-in-out 的高度加透明度过渡，只在过渡中裁切；高度在 auto 与 0 之间靠 `interpolate-size`，不支持的浏览器只淡入淡出。

随配色方案变化的 token 先写纯 light 值，再写 `light-dark(light, dark)`。`:root` 声明 `color-scheme: light dark`，`color.css` 的 `:root[data-kxed-theme]` 把它改成单一方案，整页随之换档，组件不写第二套 class。

`color.css` 为每个 `.kxed-color-<name>` 设置角色变量：`--kxed-role`（文字色）、`--kxed-role-bg`、`--kxed-role-hover`、`--kxed-role-fg`（filled），`--kxed-role-light`、`--kxed-role-light-hover`、`--kxed-role-light-color`（light），`--kxed-role-outline`、`--kxed-role-outline-hover`（outline），以及兼容名 `--kxed-role-border`（等于 outline）与 `--kxed-role-soft`（等于 light）。语义名 `primary`、`danger`、`success`、`warning`、`info` 读对应语义 token，应用在 `:root` 覆盖语义 token 即可换主色；Mantine 的 14 个命名色按同一算法从色阶派生；`default` 对应 Mantine default variant，即中性底加默认边框。角色变量不在 `:root` 声明，消费处以 `var(--kxed-role-*, fallback)` 取值。


### 界面语言

界面文案用 Fluent（FTL）目录书写。`Locale`、`Catalog`、协商与回退由 [`kxed-i18n`](../plugins/i18n/catalog/README.md) 实现，`kxed_livecell::i18n` 再导出同一批类型，普通 HTTP 的 i18n plugin 用的也是它。`Catalog::builder().add_ftl(locale, source)` 逐份加入（`add_sources(&[(locale, source)])` 一次加入一张源表），语法错误或重复定义让构建失败，不带残缺目录启动；只有 `override_sources(&[(locale, source)])` 让后加入的条目替换同一语言里已有的同名 key。不开 `sdui` 的应用经 `LivecellPlugin::with_catalog(catalog)` 把目录交给 runtime；开了 `sdui` 的 plugin 不接线也装组件库内置的 `en` 与 `zh-CN`，有应用文案时写 `with_messages(&MESSAGES)`，同一份应用 `Builtin` 连同组件库内置文案一次装入，应用条目替换同名内置条目，写法见 [SDUI 界面语言](SDUI.md#界面语言)。

`i18n.default_locale`（默认 `en`）与 `i18n.supported`（默认 `["en"]`，环境变量可写逗号分隔文本）给出默认语言与可协商集合，这是应用里唯一的一份语言清单，`I18nPlugin` 读的也是它（`I18nConfig`，见 [kxed-plugin-i18n](../plugins/i18n/README.md#配置)）。集合必须包含默认语言，集合里每种语言都必须在目录里，否则 build 失败，报错写明补齐的接线；`LivecellPlugin::check_config` 用同一个 `kxed_livecell::i18n::check_setup` 判定，注册了实例时 `config check` 预检同样失败。

首屏与重挂各自按请求协商一次 locale，结果随 page 保存。协商顺序：

| 顺序 | 来源 |
|---|---|
| 1 | `kxed_locale` cookie（用户显式选择） |
| 2 | `Accept-Language`，按 q 值从高到低尝试，`q=0` 的范围不用，超过 1024 bytes 整条不用 |
| 都不在集合里 | `default_locale` |

每个来源独立判定，解析失败或不在集合里就落到下一个来源。协商发生在 mount 之前，`ViewerProfile` 这时还没取到，所以账户里保存的语言不参与协商，语言跟着浏览器上的 `kxed_locale` cookie 走。用户在界面上切换语言时，`$kxed.setLocale(tag)` 经 `POST {endpoint}/locale` 写这个 cookie。Fly 的内置登录不保存、也不下发账户语言，换一台设备登录时按 `Accept-Language` 协商。应用自己保存账户语言、要它跨设备生效时，在自建登录路由的成功响应里多加一个 `Set-Cookie` 头，值是 `locale_set_cookie(&locale, secure)` 的返回值；facade 里这个函数在 `kxed::plugins::i18n::locale_set_cookie`（要开 `i18n` feature），只开 `livecell` 时直接依赖 `kxed-livecell`，路径是 `kxed_livecell::i18n::locale_set_cookie`。首屏 `<html lang>` 写协商结果。N>1 时由接入进程协商、随转发帧带给 owner，owner 只按本机集合复核，不在集合里时回到默认语言。

render 用 `RenderCtx::t(key)` 与 `t_with(key, args)` 同步取文案。page 的语言与应用目录由 trait `kxed_livecell::PageLanguage` 给出：`RenderCtx`、`MountCtx`、`EventCtx` 与 `QueryCtx` 都实现它（`locale()` 与 `catalog()`，`catalog()` 都返回 `Option<&Catalog>`），取文案的方法都只收 `&impl PageLanguage`，直接把 ctx 传进去。ctx 之外只有一种值 `Language`：`title`、`heading` 这类没有 ctx 的同步方法要取文案时，组件在 mount 里存一份 `MountCtx::language()`；页面之外的入口见下文[页面之外的界面语言](#页面之外的界面语言)。测试与不需要应用目录的地方写 `Language::from(locale)` 或 `Language::parse(tag)?`，`Language::default()` 是不带应用目录的英文。组件声明期就要给出的文案写 `Text::msg(key)`，render 时按 page 的 locale 解析；普通字符串原样输出。`Text` 的几种写法按值从哪里来分工：

| 写法 | 用于 |
| --- | --- |
| `Text::msg(key)` | 按页面语言取应用目录里的文案；`const fn`，`TenantRoles::ROLES` 这类 `const` 里也能写，运行期拼出的 key 写 `Text::Message(key.into())` |
| `Text::literal("Owner")` | 写在源码里、不分语言的字面文案；`const fn`，`const` 里只能写这一种 |
| `"Owner".into()`、`name.into()` 或 `Text::plain(name)` | 运行期得到的字面文案（`String`、`Cow`）；收 `impl Into<Text>` 的参数直接传 `&'static str` 或 `String`，不必写 `Text::plain` |

三种字面写法得到的值相等，只是能写的位置不同。

`ctx.t`、`Text::resolve` 与 `kxed_livecell::i18n::app_text` 只查应用目录，组件库内置 key 按下文[内置提示的文案](#内置提示的文案)的顺序取。查不到的 key 依次查 `i18n.default_locale` 与 `en` 的目录，都没有时原样返回 key，同时计入 `kxed_livecell_i18n_miss_total{locale}`，每种语言第一次缺 key 时写一条 target 为 `kxed::i18n` 的 warn；规则与普通 HTTP 相同，见 [kxed-i18n 的回退规则](../plugins/i18n/catalog/README.md#回退规则)。

`POST {endpoint}/locale` 接收 `{"locale": "zh-CN"}`，只接受集合里的语言，否则回 422；请求体不是合法 JSON 时回 400 `invalid_json`，与 kxed 其他 `Json` 提取器同一形状；成功时写 `kxed_locale` cookie（`HttpOnly`、`SameSite=Lax`、一年有效，与 `kxed_livecell::i18n::locale_set_cookie` 同一写法），响应体的 `remount` 告诉浏览器原地重挂（recovery 开启）还是整页重新加载，`notices` 是新语言下[内置提示的文案](#内置提示的文案)（键为 `<组>-<项>`），原地重挂成功后浏览器把它写回 page root，与 `<html lang>` 一起换成新语言。浏览器侧入口是 `$kxed.setLocale(tag)`。SDUI 与 Fly 的内置文案与切换控件见 [SDUI 界面语言](SDUI.md#界面语言)。

### 页面之外的界面语言

API handler、宿主自己的 HTTP 页面、Task 与运维命令不经过 mount，取与页面同一种语言的写法只有下面两种，都带着与 page 相同的应用目录；handler 要与页面同一个可信 viewer 时另有参数 `RequestViewer`：

| 入口 | 写法 |
|---|---|
| HTTP handler | handler 参数 `RequestLanguage`（`kxed::plugins::livecell::RequestLanguage`，与 `kxed::plugins::i18n::RequestLanguage` 是同一个类型）：按上表的 cookie 与 `Accept-Language` 在 `i18n.supported` 里协商，它实现 `PageLanguage`，取文案时直接传 `&language`；没有注册 `I18nPlugin` 时带页面的应用目录；`LivecellPlugin` 与 `I18nPlugin` 都没有注册时 500、code `state_not_registered` |
| Task、命令与已知语言标签的入口 | `ctx.livecell()?.language(locale)`：`locale` 是提交时记下的标签解析出的 `Locale`，不在可协商集合里时与 mount 一样回到默认语言 |
| HTTP handler 要可信 viewer | handler 参数 `RequestViewer`（`kxed::plugins::livecell::RequestViewer`）：与首屏同一规则，按 `auth.guard_paths` 取路径所属 guard 的身份，带 guard、subject、租户与认证记录，没有身份时是带 guard 的匿名 viewer；`&viewer` 直接传给要 `&Viewer` 的 service；认证存储不可用时 503 `authentication_unavailable` |

<!-- 不编译：handler 片段，MESSAGES 是应用的 Builtin，validator 来自应用 -->
```rust,ignore
async fn import(viewer: RequestViewer, language: RequestLanguage, Json(data): Json<Value>) -> Result<Json<Value>, AppErr> {
    let checked: Result<(), ResourceError> = ResourceError::validate_localized(&validator, &data, &viewer, &language);
    let title = MESSAGES.text(&language, "import-title");
    // ..
}
```

首屏按 `LivecellRuntime::negotiate_locale(LocaleInputs { cookie, viewer, accept_language })` 协商，`RequestLanguage` 在同一份 `i18n.default_locale` 与 `i18n.supported` 上用同一个协商函数，两者对同一个请求得到同一种语言；应用自己保存了账户语言时，handler 写 `language.prefer(Some(tag))`，Task 把它作为 `viewer` 传入再交给 `runtime.language(..)`，顺序是 cookie、账户语言、`Accept-Language`。同时注册 `I18nPlugin` 时 `RequestLanguage` 取 `i18n.dir` 的目录，`MESSAGES.text(&language, key)` 这类先查应用目录、再查 `Builtin` 的写法仍取到页面文案，见 [kxed-plugin-i18n](../plugins/i18n/README.md#配置)。

### 内置提示的文案

runtime 自建的提示共五组，离开守卫见 [Alpine CSP 子集](#alpine-csp-子集) 的属性表，超限对话框见第 6 节，其余见第 7 节。每组的文案项、page root 上的属性与 FTL key 用同一组名字：属性是 `data-livecell-<组>-<项>`，key 是 `livecell-<组>-<项>`。同一元素上的 `data-livecell-guard` 是页面所属的认证 guard，与这些提示无关。

| 组 | 提示 | 项 |
|---|---|---|
| `expired` | page 失效的模态提示 | `title`、`message`、`action` |
| `leave` | 离开未保存表单的确认对话框 | `title`、`message`、`stay`、`discard` |
| `limit` | 动作批次超限的对话框 | `title`、`message`、`dismiss` |
| `command-failed` | 命令没有结论的失败通知 | `title`、`message`、`retry`、`dismiss` |
| `command-waiting` | 首段期限后的仍在等待通知 | `title`、`message` |

首次 mount（`MountReason::Initial`）按 page 协商出的 locale 逐项取这五组文案（`MountedPage::notices`，类型 `NoticeCopy`），`Layout::document` 把它们全部写到 page root 上；站内导航与重挂不换 page root，不解析这份文案。

组件库的内置文案只有一种查找顺序，`livecell-*`、`sdui-*` 与 `fly-*` 相同，render、mount、事件、首屏结果页与 Fly 账户页都按它取，实现是 `kxed_livecell::i18n::builtin_text(page, builtin, key, args)`：

| 顺序 | 目录 |
|---|---|
| 1 | runtime 目录（`with_messages` 或 `with_catalog` 交入，开了 `sdui` 而两者都没写时是组件库内置目录）里 page locale 这一种语言的同名 key，不沿目录的回退链 |
| 2 | 这个 key 所属的内置目录（engine、SDUI、Fly 或 host 的首屏结果页目录，都是 en 与 zh-CN） |
| 3 | 内置英文，page locale 不在内置目录里时取它 |

应用目录只查 page locale 本身，应用为 en 写的条目因此不会遮住内置的中文。支持第三种语言的应用在这种语言的 FTL 里写 `livecell-<组>-<项>` 就补齐了它，只写需要的几项，其余回到英文；替换 en 与 zh-CN 的内置文案也是在应用 FTL 的这种语言里写同名 key，`with_messages` 装入时应用条目替换预装的同名内置条目。不用 Fly、只用 runtime 或 SDUI 的页面不需要接线，同样随页面语言；runtime 自带的英文缺省、engine 的两份内置目录与 `NoticeCopy` 的文案项逐项相同，内置目录另外只多下文的通知关闭键一条。

浏览器取每一项时，从提示的起点元素向上找最近一个写了该属性的祖先，找不到时用 page root 上的值，`expired` 只看 page root。要特化某一处提示时，在更近的祖先上写同名属性，只写需要换的那几项。原地重挂切换语言时，`POST {endpoint}/locale` 的响应带回新语言的这组文案，浏览器在重挂成功后写回 page root，所以用 `Layout::with_document` 直接写在 page root 上的提示属性会在切换语言后被覆盖，全站替换要写进应用目录。

engine 自带的默认通知渲染器（`NotificationRenderer::default()`）的关闭键可访问名是 `livecell-notification-close`，按通知所在 page 的 locale 与上表同一顺序取，应用目录里写了这一项就用应用的文案。

### 资产交付

资产按 local path > binary 解析。`livecell.assets` 的三个键互相独立，都不设时行为与内嵌资产完全一致。

| 键 | 作用 |
| --- | --- |
| `livecell.assets.local_dir` | 本地覆盖目录。按已注册资产的 logical path 找同名文件，命中就用磁盘那一份，运维不重新编译 binary 就能替换主题 |
| `livecell.assets.publish_dir` | 导出目录。把当前生效的资产写成 `<hash>/<public path>`，供 nginx 或 CDN 直接服务，请求不再穿过应用进程 |
| `livecell.assets.base_url` | 引用前缀。设置后 Layout 的 `<link>` 与 `<script>` 指向它 |

三个键都用空串表示未设置。环境变量只能提供字符串，用 `null` 表达「不设」会让同一个键在文件与环境变量两条来源下写法不一致。

hash 按实际生效的内容算。覆盖生效后 `content_hash` 用磁盘那一份重算，descriptor URL、导出文件名与 `Assets::file()` 查找一起跟着变。换了本地文件 URL 就变，CDN 与浏览器的旧缓存自然失效，`immutable` 缓存头因此仍然安全。URL 不带 hash 的 `{endpoint}/runtime.js` 与 `{endpoint}/style.css` 只返回二进制内置版本，响应 `Cache-Control: no-cache`，升级后客户端重新验证；页面本身只引用带 hash 的地址。

读盘只在进程启动时发生一次。页面里写死的 hash 与后续资产请求同源，改了本地文件必须重启进程才生效。

`local_dir` 与 `publish_dir` 设了值却不存在或不是目录时，`LivecellPlugin::check_type_config` 与 build 用同一函数拒绝，`config check` 预检（注册实例或只声明类型都算）因此同样失败。覆盖文件不是 UTF-8、导出目录不可写这类要真正读写才知道的问题仍由 build 报出。

本地覆盖目录必须全集群一致。每个进程只读自己机器上的那一份，内容不同的节点会算出不同的 hash。浏览器被负载均衡切到新节点后，会拿旧节点给的 URL 去请求，结果是 404。

`base_url` 只改写 Layout 自己注册并导出的资产。渲染期由组件带进来的动态资产没有进 `publish_dir`，继续走 `/_livecell/assets/` fallback 路由。该路由先查本机注册表，再查编译期资产表，只接受带 16 位 hex hash 的 `<hash>/<public path>`，因此 `style!(file:)`/`script!(file:)` 声明的资产在任一节点都能取到，组件不必在 `styles()` 里重复声明。手工构造的 `AssetSource::File` 不在编译期表里，只有渲染它的节点能服务。

导出用同目录临时文件加 `fs::rename`，多进程写同一份内容因此幂等。旧 hash 目录不清理：滚动发布期间已经发出去的页面仍然引用旧 URL，删掉会让它们在下一次资产请求上直接 404。

路径安全 fail-closed。只有已注册资产的 logical path 参与磁盘拼接，逐段拒绝空段、`.`、`..`、`\`、`:`、NUL 与非普通路径分量。命中不安全路径时拒绝整次覆盖或导出，不跳过那一条继续。浏览器请求路径从头到尾不参与磁盘拼接。

`base_url` 只接受站内绝对路径或 http/https 绝对 URL。`//` 开头、其他 scheme、`..`、query、fragment、空白、控制字符与 HTML 定界符一律拒绝。目录不存在、不是目录、不可读或内容非 UTF-8 都在启动期给出明确错误，不静默降级。错误信息只说明规则，不回显运维配置的取值。


## 4. Transport 合同

统一入口是 `/_livecell`（可通过 `LivecellPlugin::with_endpoint` 改为其他绝对路径）：

| 请求 | 用途 |
|---|---|
| `GET /_livecell` | 返回 `protocol` version 和 `transport` 数组 `get/query/post/websocket`；不执行 component handler |
| `QUERY /_livecell` | 带 request content 的只读 component query，不允许 update、action、副作用或 revision 增长；`kind` 不是 `query` 的消息返回 400，N=1 与 N>1 一致 |
| `POST /_livecell` | HTTP event、update、navigation、drop 和 render response |
| `POST /_livecell/upload` | 原始文件字节上传；成功后的 descriptor 通过普通 update 进入组件状态 |
| `POST /_livecell/upload/direct` | `FileUpload::direct()` 申请直传授权，只签给页面渲染时登记为直传的字段，返回暂存前缀的签名 PUT URL、要带的 `Content-Type` 与授权 token；没有请求体，见[直传对象存储](#直传对象存储) |
| `POST /_livecell/upload/direct/complete` | 浏览器 PUT 完成后回报授权 token，返回与 `/upload` 同形的 descriptor |
| `GET /_livecell` with WebSocket Upgrade | 默认双向 event、patch、notify、navigation 和 realtime transport |

页面首屏使用业务 URL 的 GET route，不把所有页面伪装成 `/_livecell`。首屏 HTML 在本机渲染与跨节点转发两条路径上都携带 `Cache-Control: no-store`，登出后浏览器历史导航不会从缓存重放登录身份下的业务数据。WebSocket 是默认 mutation transport，未连接时同一个 logical message 可以走 POST fallback。GET 不执行 component handler。QUERY 使用独立 `QueryCtx` 和不可变 component receiver，协议拒绝 `updates`，响应不自动 morph，也不增加 revision。

首屏挂载复用发起该 GET 请求的业务 URL，因此天然经过 HTTP router 上 `AuthorizationPlugin` 对该 path 的裁决。`navigate` 与站内 `remount` 由客户端在 `/_livecell` 或 WebSocket 帧内自行指定目标路径，不再经过 HTTP router。engine 在解析出目标路径、查找 route 与 mount 组件之前，把路径连同 `Viewer` 交回宿主经 `NavigationAuthorizer` 重新裁决（宿主以 `LivecellRuntime::set_navigation_authorizer(authorizer)` 注入，实现方把 `authorize` 写成 `async fn`），语义与 `AuthorizationPlugin` 的 path rule 对齐；authz 按 viewer 所属 guard 的策略裁决。装载 `AuthPlugin` 时先比对 guard：首屏与目标路径都与 `AuthPlugin` 一样经 `canonical_path` 解码后按 `auth.guard_paths` 选 guard。

| 条件 | 裁决与行为 | 指标或日志 |
| --- | --- | --- |
| public path | 放行 | - |
| 无 subject，或策略拒绝 | 返回 `RuntimeError::Forbidden`（HTTP 403，WS 拒绝挂载）；组件自己在 mount 中拒绝时返回 `MountError::Component`，kind 为 `Forbidden` | - |
| 目标路径无法唯一解码 | 直接拒绝 | - |
| 目标路径属于另一个 guard | `NavigationDecision::Reload`：navigate 返回只含 `redirect` effect 的响应，旧 page 与 revision 不变，浏览器整页加载目标 URL，由首屏按目标路径重新取身份；event 中的 `navigate` 同样改为 `redirect` effect；remount 没有整页加载的出口，按拒绝处理 | - |
| 授权后端出错 | `NavigationDecision::Unavailable`，不是拒绝：navigate 与 remount 以可重试的 Busy 结束（HTTP 为带 `Retry-After` 的 503） | 计入 `kxed_livecell_navigation_unavailable_total`（快照字段同名），告警按窗口合并 |
| 既未装载 `AuthPlugin` 也未装载 `AuthorizationPlugin` | 没有裁决入口，这些路径保持放行，与首屏在同等情况下的行为一致 | - |

裁决按页面路径进行，覆盖不经过 HTTP router 的全部入口。`NavigationAuthorizeRequest.reason` 是 `#[non_exhaustive] AuthorizeReason`（engine 与 `kxed_plugin_livecell` 都导出），宿主据此区分裁决发生的位置：

| 入口 | `reason` | 裁决内容 | 拒绝时 |
|---|---|---|---|
| 站内 navigate | `Navigate` | 目标路径按 `auth.guard_paths` 选 guard，按 `auth.required_paths`、`auth.anonymous_paths` 与 `auth.default_policy` 判定是否要求登录，再按 `AuthorizationPlugin` 策略裁决 | 匿名 viewer 进入要求登录的路径或跨 guard 时改为整页加载（首屏按目标路径重新认证；未登录时目标路径的 primary guard 登记了登录页就 302 到 `login?return_to=..`，没有登记得到 HTTP 401，见 [AUTH](AUTH.md)）；策略拒绝为 403 |
| remount | `Remount` | 同上 | 没有整页加载的出口，回 forbidden |
| 已打开页面上的 event、query 与上传 | `Command` | 按页面当前路径复查，authz 的 action 一律按 GET，表示 viewer 仍可查看该页；撤销的权限因此在下一条命令就生效，不等页面关闭 | 回 forbidden；WebSocket 上 Event 与 Query 的 Forbidden 按既有合同关闭连接 |
| drop | 不复查 | 释放页面资源不需要授权 | 无 |

只装 `AuthPlugin`、不装 `AuthorizationPlugin` 时，required 路径同样拦住匿名 viewer，裁决依据是 `AuthGuards::requires_identity(path)`，与 HTTP 首屏使用同一策略。

业务页面 GET 通过 `HttpOnly`、`SameSite=Lax`、默认 `Secure`（`livecell.session_cookie.secure`）的 Livecell session cookie 复用同一 browser session，cookie token 仍与 request identity 绑定。多个 tab 因此能拥有不同 page id 和 connection，同时共享 session notification mailbox；DOM 不暴露该 session token。

QUERY、POST 和 WebSocket 共享同一个 versioned message、response decoder 和 effect pipeline，但各 adapter 保留自己的 method、连接和副作用约束，不形成第二套 DOM 模型。browser API 中，`$kxed.request.get()` 发现 capability，`query(...)` 强制只读 QUERY，`post(...)` 强制 HTTP mutation，`websocket(...)` 强制已连接的 WebSocket mutation，连接未 ready 时该命令立即以 `Livecell WebSocket is unavailable` 拒绝；`call/update/batch` 的默认 `auto` 策略优先使用 WebSocket，连接不可用时以同一个 event id 和同一份 wire message 走 POST。

文件字节不编码进 JSON 或 WebSocket frame。`FileUpload` 输出 `data-livecell-upload`，官方 `kxed:upload` extension 通过 `$kxed.request.upload` 上传原始 bytes 并提供 `upload.started/progress/completed/failed` hook；上传成功得到 `UploadedFile { token, name, content_type, size }` 后，通过现有 `$kxed.request.update` 写入字段并触发正常 validation、revision 和 morph；`keep_existing_files()` 的字段另带 `data-livecell-upload-mode="append"`，结果改经 `$field.append` 由服务端接在已有列表之后（见 7.2）；`direct()` 的字段带 `data-livecell-upload-direct`，`request.upload` 的 `direct` 选项改走[直传对象存储](#直传对象存储)。

`FileUpload` 的描述符结构检查与 `image()`、`max_size`、`min_size`、`token_prefix`、`verify_token` 同时登记为字段规则（key `file_upload`），被拒描述符除了渲染成被拒说明，也让 `Validator` 报带 `:attribute` 的字段错误（例如 `The :attribute file is larger than allowed`），handler 据此阻止它进入提交面；`size` 与 `content_type` 是客户端写回的值，真实类型与体积边界必须由 `UploadHandler` 或 `verify_token` 按实际字节判定。

`token` 同样由客户端写回：用户可以把任意形状合法的字符串（例如从别处看到的对象 key）写进字段值，`token_prefix` 只是形状检查。字段因此缺省 fail-closed：没有挂 `verify_token` 的字段拒绝每个条目，渲染成被拒说明，校验报 `file_upload` 规则错误。应用让 handler 签发可验证的 token，并在字段上挂 `verify_token`：回调收到 token 与本次渲染或校验的可信 viewer，拿不到 viewer 时条目一律被拒；官方 `ObjectStoreUploads` 签发绑定租户的 MAC token，`ObjectStoreUploads::verifier()` 可直接交给 `verify_token`，见第 8 节「共享存储」。token 本身不授予任何访问的单用户演示写 `unverified_tokens()`，显式接受只过结构检查的 token；两者都写时按 `verify_token` 判定。

`UploadHandler` 是应用注入的异步存储边界，`UploadHandler::new` 的 future 输出 `LiveResult<UploadedFile>`，`on_discard` 输出 `LiveResult`。底座不读取任意磁盘路径，也不决定本地磁盘、对象存储或临时文件策略。handler 本身作为 `livecell-upload-handler` managed task 执行到结束，不随连接取消。浏览器只从上传的 200 响应得到文件描述符，所以 handler 写完字节后任何没有返回 200 的结局都要回收文件；请求结束与 handler 写完之间只有一方负责删除，同一文件不会被删两次，也不会无人删除：

| 条件 | 行为 | 指标 |
|---|---|---|
| handler 返回 `LiveError::unavailable`（存储写入名额满或暂时不可达） | 暂时状态，HTTP 为带 `Retry-After` 的 503，浏览器按下文规则有界重试；warn 按时间窗口合并 | `{outcome="unavailable"}`，计入 `LivecellMetricsSnapshot::upload_handler_unavailable`，不计入 `failed` |
| handler 返回其他类别的 `LiveError` | 对这次上传的终局结论，HTTP 状态码按「组件错误」的表映射；`Invalid` 的 message 交给浏览器，`Internal` 只给固定文案，原文只进宿主日志 | `kxed_livecell_upload_handler_total{outcome="failed"}` |
| 写入成功但 handler 返回的描述符不合法 | 不返回 200，文件交给删除回调 | `{outcome="invalid"}` |
| 写完字节后 commit 校验失败、owner 拒绝、转发失败或客户端断开导致请求被取消 | 该 `UploadedFile` 交给 `UploadHandler::on_discard` 注册的删除回调；不注册时由应用的存储回收策略处理 | `kxed_livecell_upload_discard_total{outcome}`，失败的 warn 每窗口一条并带 `suppressed` |
| 请求被取消时 handler 仍在写 | 文件落地后同样交给删除回调 | 同上 |
| 停机时 Transport 的 HTTP drain 切片（剩余窗口的 10%，至少 100 ms，见 [`SPEC.md` 第 13 节](SPEC.md#13-生命周期)第 3 步）到期 | 连接被取消，浏览器看到连接错误而不是 HTTP 状态，Transport 记为退出错误，进程以非零状态退出；handler 到停机 deadline 仍未结束时由 task group 中止，已写出的字节交给存储回收策略 | 无 |
| 删除回调与跨节点票据归还 | 登记为 `livecell-upload-cleanup` managed task，plugin drain 在 transport 关闭连接之后按剩余 shutdown 窗口等它们完成；窗口耗尽时中止并记录超时，未删除的文件交给存储回收策略 | 无 |
| 收尾 task 的 `max_in_flight_uploads` 条名额用尽，或 task group 已停止接纳 | 收尾改为当前 tokio runtime 上的普通 task | `kxed_livecell_upload_cleanup_fallback_total`，快照字段 `LivecellMetricsSnapshot::upload_cleanup_fallback_total` |

handler 的耗时以秒累计进 `kxed_livecell_upload_handler_seconds_total`，快照里的同一累计值是 `LivecellMetricsSnapshot::upload_handler_nanos_total`（整数纳秒）。

`UploadHandler::locality(UploadLocality::{Unspecified, ProcessLocal, Shared})` 声明存储作用域，`LivecellRuntime::upload_locality()` 读回：

| 条件 | 行为 | 信号 |
|---|---|---|
| 进程启动时已在集群中，声明 `ProcessLocal` | `LivecellPlugin` start 失败 | 启动错误 |
| 运行期进入集群，声明 `ProcessLocal` | 写 error 日志 | `kxed_livecell_upload_store_degraded` 置 1，`LivecellMetricsSnapshot.upload_store_degraded` 为 true |
| 运行期进入集群，声明 `Unspecified`（默认） | 写 warn 日志 | 同上 |
| 声明 `Shared` | 不判定 | 无 |

N>1 下 handler 必须写全集群可读的共享存储，否则 owner 之外的节点读不到文件；宿主也可以调用 `LivecellRuntime::report_upload_store_degraded()` 自行报告。

浏览器的 `request.upload` 对单个文件的 429 与带 `Retry-After` 的 503 做有界重试：这两类都在 handler 执行之前拒绝，重发不会重复写入。每次等待以 `Retry-After` 为下限，再叠加 500 ms × 2^n（n 为已重试次数）的 full jitter，单次至多 10 s；同一文件至多重试 3 次、累计等待至多 30 s，`Retry-After` 超过 10 s 或越过累计上限时直接失败。504（核心 `server.http.handler_timeout` 到期）时 handler 可能已经写出文件，不重试。退避期间 `signal` 中止立即以中止失败；重挂同时结束退避，按 page 失效处理，重挂后对新 page 重传一次。多文件按顺序逐个上传，中途某个文件失败时，已得到 200 的文件已在服务端提交且没有归还接口，浏览器先按同一方式（`update`，`append` 模式为 `$field.append`）把它们写入字段，再发出 `upload.failed`，detail 带 `files`（已成功的描述符）、`committed`（是否已写入字段）与 `commitError`（写入失败的原因，否则为 null）；page 失效或 `signal` 已中止时不写入，`committed` 为 false，这些文件交给应用的存储回收策略。

浏览器上传没有固定总时长，按两段期限判超时：发送期两次进度之间超过 `upload_idle_timeout_ms` 没有进展即中止；字节全部交出后等待响应至多 `upload_response_timeout_ms`。两者由 GET capability 的 `limits` 下发，取值为 `server.http.body_idle_timeout` 加 10 s 与 `server.http.body_timeout` 加 30 s（默认 40 s 与 330 s），浏览器因此不会先于服务端读 body 的期限放弃；capability 未取到或旧节点不下发时用同样的默认值。浏览器中止后服务端按客户端断开处理，已写下的文件交给 `on_discard`。整条上传请求另受核心 `server.http.handler_timeout`（默认 30 s）约束，等待请求体的时间不计入，所以它只约束读完 body 之后的 handler 与 commit 耗时；到期回 504，浏览器不重试。

forward 开启时上传在读 body 之前先经接入节点与命令共用的准入闸（见 8.2），名额只持有到下文的字节预留成功：此后读 body、handler 与 commit 只受 `max_in_flight_uploads` 与字节预算约束，挂在慢存储上的上传不占命令的准入名额，`forward.max_in_flight` 不必大于 `max_in_flight_uploads`。

上传在读 body 之前按申报的 `Content-Length` 从进程级字节预算 `max_in_flight_upload_bytes` 预留，同时占一个进程级在途名额 `max_in_flight_uploads`；每条上传至少按 4096 字节（不超过 `max_upload_bytes`）计入预算，`Content-Length: 0` 也不例外。预留与名额一直保留到 handler 结束并删完请求已放弃时写下的文件，请求先断开时 handler 手里的字节仍然计入；存储挂起时卡住的 handler 因此至多占 `max_in_flight_uploads` 个 plugin task，加上收尾名额也只占 plugin task group 1024 个名额的一半以内，命令始终有名额可用，`max_in_flight_uploads` 大于 256 时 plugin build 失败。预算或名额不足时回带 `Retry-After` 的 503，不读 body，计入 `kxed_livecell_upload_budget_reject_total`，当前占用见 `kxed_livecell_upload_in_flight_bytes`。预留发生在票据或 owner 凭据校验之后，凭据不符的请求不占预算。上传前后都重新校验 page、connection、CSRF、revision 和 viewer，页面已关闭或 revision 已变化时 fail closed；请求头 `X-Kxed-Guard` 回显页面 guard，作用与消息的 `guard` 字段相同。

### 直传对象存储

`FileUpload::direct()` 的文件选择框带 `data-livecell-upload-direct`，`kxed:upload` extension 改用直传：字节从浏览器直接 PUT 进对象存储，不经过本进程，不占 `max_in_flight_upload_bytes` 与 `max_upload_bytes`。需要 facade feature `livecell-object-store`，并且 AppState 里有能签名的 `ObjectStoreUploads`（`with_object_store_uploads()` 接 S3 时自带签名器）；没有它时两个端点回 500，签名器缺失同样回 500。三步都发生在一次 `$kxed.request.upload` 里，`upload.started/progress/completed/failed` 与中转上传相同，进度来自 PUT：

1. `POST /_livecell/upload/direct` 带与 `/upload` 相同的凭据头，另带 `X-Kxed-Upload-Size`。page、connection、CSRF、revision 与 viewer 按 `/upload` 的授权段校验（外来 page 经 owner 的同一张票据校验，票据随即归还），另要求页面最近一次渲染把 `X-Kxed-Upload-Field` 登记为直传：只有渲染成可用选择框（未禁用、未只读、可见）的 `direct()` 字段才登记，其余字段回 403，普通上传字段因此不能借直传绕过 `max_upload_bytes`。申报大小为 0 或超过 `livecell.uploads.direct_max_bytes`（缺省 100 MiB）时回 413。通过后本机生成暂存 key `<prefix>/_staging/<page>/<uuid>-<清洗后的文件名>`，签一个 10 分钟有效的 PUT URL，`Content-Type` 固定为 `application/octet-stream` 并签进 URL，浏览器申报的类型不进存储。返回 `{url, content_type, token}`；`token` 是 `<暂存 key>/<申报大小>/<MAC>`，MAC 由 `UploadTokenKey` 计算，覆盖暂存 key、大小、page、字段与 viewer 的租户，与上传 token 分属两个域，互相顶替不了。
2. 浏览器不带 cookie，按 `content_type` 设 `Content-Type` 后 PUT 到 `url`。发送期与等响应的期限同中转上传；存储拒绝时不重试，授权按失败处理。
3. `POST /_livecell/upload/direct/complete` 带凭据头与 `X-Kxed-Upload-Token`。服务端只核对授权 token 与存储里的对象，不读 page 状态，任何节点都能处理：MAC 不是本 key 为请求里的 page、字段与当前 viewer 租户签发的，key 不在暂存前缀下，或暂存对象还没写入，一律回 404。通过后把暂存对象复制到新生成的最终 key `<prefix>/<page>/<uuid>-<清洗后的文件名>` 并删除暂存对象，再按最终对象核对：大小与授权不符或超过当前的 `direct_max_bytes` 时删除它并回 422。最后按最终对象前 8 KiB 判定类型，返回 `UploadedFile`，`token` 是绑定租户、指向最终对象的普通上传 token，浏览器再按中转上传的方式写进字段，字段的 `verify_token(uploads.verifier())` 照常校验它。

预签名 PUT 限制不了请求体长度（`object_store` 的签名器不接受签 `Content-Length`），有效期内也能反复写同一个 URL，所以浏览器只写得到暂存前缀：大小在签发时按申报值检查，在回报时按复制出的最终对象核对，最终对象只有服务端写，回报之后再 PUT 暂存 URL 改不到已提交的文件。拿到授权却没有回报的暂存对象（浏览器中途关闭、超大）不会进入任何字段，bucket 只对暂存前缀 `<prefix>/_staging/` 配置生命周期规则回收它们，规则不能覆盖整个 `<prefix>/`，否则已提交的文件会被删掉。浏览器直连存储的域名要加进页面 CSP 的 `connect-src`（`livecell.content_security_policy`），bucket 的 CORS 放行应用源的 `PUT` 与 `Content-Type` 请求头。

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
      "html": "<div data-livecell-id=\"counter\">...</div>"
    }
  ]
}
```

`error` 是可选 terminal command outcome。batch 前序操作已经改变状态而后续操作失败时，服务端不会伪造事务回滚，而是消费一次 revision、morph 当前真实状态、缓存该 event id 的失败结果，并返回 `error.code/message/operation_index/target`。相同请求重放得到相同 outcome，不重复前序副作用。WebSocket 上执行前以 Busy 拒绝的回执（`error.code` 为 `busy`）不是 terminal outcome，浏览器在原连接上退避重发（见本节下文的 Busy）。`error` 另有可选的 `field`，组件错误挂在某个表单字段上时出现。

### 组件错误

组件在 mount、event、query、`authorize_query`、导航与上传 handler 里返回 `LiveResult<T>`，错误类型是 `LiveError`。`kxed_livecell`、`kxed_plugin_livecell` 与 `kxed::plugins::livecell` 都导出 `LiveError`、`LiveErrorKind`、`LiveResult` 与 `LiveResultExt`。构造器按 kind 选：`invalid`、`forbidden`、`not_found`、`conflict`、`unconfirmed` 接收公开文案；`unavailable` 与 `internal` 接收原因（`String`、`&str` 或任意 `Error`），原因只进日志。`.on_field(f)` 挂到字段，`.with_source(e)` 附带原因，`.with_code(code)` 把下表按 kind 给的 wire `code` 换成同一类别下更具体的 code（`[a-z0-9_]`），kind、HTTP 状态码、文案与日志级别不变，`LiveResultExt::or_unavailable()` 把其他错误转成 `Unavailable`。`LiveError` 没有 `From<String>`。

| kind | wire `code` | wire `message` | HTTP | 日志 |
|---|---|---|---|---|
| `Invalid` | `component_invalid` | 原样 | 422 | debug |
| `Forbidden` | `component_forbidden` | 原样 | 403 | debug |
| `NotFound` | `component_not_found` | 原样 | 404 | debug |
| `Conflict` | `component_conflict` | 原样 | 409，不带 `Retry-After` | info |
| `Unconfirmed` | `component_unconfirmed` | 原样 | 409，不带 `Retry-After` | warn |
| `Unavailable` | `component_unavailable` | `livecell page dependency unavailable` | 503，带 `Retry-After` | 按进程窗口合并的 warn |
| `Internal` | `component_internal` | `livecell component failed` | 500 | 按进程窗口合并的 error |

mount、query、`authorize_query`、导航与上传 handler 共用这张表。runtime 请求（POST 与 WebSocket）的 HTTP 错误体在组件错误时是 `{error, code, field?}`。首屏 GET 失败时按 `Accept` 区分：含 `text/html`（浏览器整页打开）得到结果页，给状态标题、组件错误的公开文案（其他失败给固定说明）与画成按钮的出口；标题、固定说明与出口的文案是 `livecell-failure-*`，按[内置提示的文案](#内置提示的文案)的同一顺序取，应用在自己的 FTL 里写同名 key 即可替换或补齐第三种语言；装了 Fly 账户路由时首页指向 Panel 落点；只有 403 的路径在账户 home 的 `{tenant}` 段上写的是别的租户时，才另给账户页出口用于切换租户，同租户内的权限不足只给返回首页；未登录的访客在 401 与 403 上另得到本页 primary guard 登记的登录页（`login?return_to=..`，Fly 账户 guard 是 `{base}/login`，应用经 `with_login_page` 登记的也算），登录后回到这一页，这个 guard 没有登录页时不给登录出口，见 [AUTH 的签发与使用](AUTH.md#签发与使用) 与 [FLY 的账户与会话](FLY.md#账户与会话)。

开了 `livecell-sdui` 时结果页与 Fly 账户结论页同一外观：`AccountPage` 壳里放 `ResultView`，内联 `tokens.css`、按钮与反馈样式，有 Fly 时再加 `ADMIN_STYLE`；只用 runtime 层时内联同一份 token、按钮与配色样式。页面不加载脚本，配色跟随操作系统；不含 `text/html` 的脚本与探针仍得到上面的 JSON。两种响应的状态码与 `Retry-After` 相同，N>1 下接入节点按同一规则把 owner 的 JSON 错误体换成结果页。

带 `field` 的 `Invalid` 让 runtime 同时写入该字段的校验信息（`Effect::Validation`），组件不必再调用 `add_error`；已写入 store 的字段更新同样如此。只有带原因的命令错误（`Unavailable`、`Internal`、上传与序列化失败）写 warn，原因保存在 `CommandError::detail`，不上 wire。

重试规则：事件阶段的 `Unavailable` 不自动重发，handler 可能已产生副作用；mount、只读 query 与 `authorize_query` 的 `Unavailable` 回带 `Retry-After` 的 503，mesh 转发映射为 `LcReply::Busy`。`LiveComponent::query` 的默认实现返回 404 `component_not_found`（message 为 `query is not supported`）；`LiveComponent::event` 的默认实现同样返回 404 `component_not_found`（message 为 `unknown event <target>`），不处理事件的组件不必实现它。WebSocket 上 Navigate 的目标组件拒绝挂载（任意 kind）时只否定这次命令，回 `component_*` 命令错误，连接保持，旧 page 不变。

`updates` 表达字段状态同步，`calls` 表达显式方法调用，`returns` 与 `calls` 按顺序对应。handler 使用 `EventCtx::return_value` 返回值，使用 `dispatch` 或 `dispatch_self` 产生浏览器事件。一批操作在同一 page revision 内顺序执行，共用一个 `EventCtx`，最后只做一次整批 render decision。Event 和 Query 必须携带至少一个结构化 operation，服务端不会回退到 `target/payload` 调用 component；connect、navigate 和 drop 不携带 operation。Button 的 `arguments/metadata` 和 `$kxed.request.call/batch` 都进入同一 `calls` 结构，不存在另一套 action payload。

服务端持有 Rust component，因此不把完整组件状态序列化到浏览器，也不复制 PHP Livewire 的客户端 snapshot。`page`、`connection` 和 `revision` 共同定位并校验服务端状态。

核心 effect 集合是 `morph`、`redirect`、`navigate`、`validation`、`event`，事件中途追加片段的 `append`（`target`、`html`，见第 6 节的[事件中途追加片段](#事件中途追加片段)），以及列表差量的 `stream_insert`（`name`、`key`、`html`、`at` 为 `start` 或 `end`，可选正整数 `limit`）与 `stream_delete`（`name`、`key`），后两种见第 6 节的[列表差量](#列表差量)；`remount` 只由框架合成。这些 kind 都不能用作 `Effect::custom` 的 kind。其他 `kind` 在服务端表示为 `Effect::Custom`，浏览器先交给 `$kxed.effect(kind, handler)`；没有 handler 时派发 `kxed:effect`，核心不猜测第三方 UI。未知 version、request kind、target 或超限 payload 必须 fail closed。

响应中的 `assets` 是结构化 Style/Script descriptor。浏览器必须在任何 morph 前按 Style、BeforeAlpine、Alpine、Application 顺序安装并按稳定 key 去重；动态页面不能补装错过启动时机的 Alpine 前置脚本。外部 File 与 Remote 资产 10 s 内既无 load 也无 error 时按加载失败处理：移除该标签、拒绝这条响应，key 不记为已安装，后续响应可以重新安装。单个 WebSocket 文本帧仍受 kxed 的 64 KiB 上限，大响应由 Livecell transport 切成有界 chunk frame，浏览器重组为同一个 `ServerMessage`，不改变 effect 或 DOM 模型。每帧形如 `{"$kxed":"chunk","id","index","total","encoding":"base64","data"}`：原始 JSON 按 24 KiB 切块，每块独立做标准 base64（RFC 4648 字母表、带 `=` 填充），编码后 32 KiB；浏览器拒绝 `encoding` 不是 `base64`、字母表或填充不合法的帧，重组字符数上限按 16 MiB response 换算为 `ceil(16 MiB / 3) × 4`。

默认 server 限额和 browser 硬上限是协议合同的一部分：

| 资源 | server 默认 | browser 硬上限 |
|---|---:|---:|
| request JSON | 64 KiB | 由 HTTP/WebSocket request transport 限制 |
| 单文件上传 | 2 MiB，与核心 `server.http.max_body_bytes` 默认值相同 | server hard cap 64 MiB |
| 单批 `updates + calls` | 128 | 不适用 |
| 完整 response JSON | 12 MiB | 16 MiB |
| 单段 morph HTML | 8 MiB | 8 MiB |
| `returns` / `assets` | 各 128 | 各 128 |
| `effects` / `dispatches` | 各 256 | 各 256 |
| WebSocket chunks | 512 | 512 |

browser decoder 还限制 JSON depth 32、总 node 65,536、单 object 256 properties、单 array 4,096 items、通用 string 1 MiB、单 dispatch 128 params、wire field 256 UTF-8 bytes、effect kind 64 bytes、URL 16 KiB 和 asset key 1 KiB。server `LivecellLimits` 暴露对应的 request、response、HTML、数量和 chunk 限额；custom config 不能超过 64 KiB request、128 operations、browser 的 16 MiB response、8 MiB HTML、128 returns、128 assets、256 effects、256 dispatches 和 512 chunks 硬上限，response limit 不能低于 8 KiB，HTML 同时不能超过 server response limit。kxed adapter 还要求 response limit 不超过 `max_websocket_chunks × 24 KiB`，所以默认 512 chunks 对应 12 MiB WebSocket response capacity。超限 command 返回可发送的 terminal `resource_limit` outcome；navigation 额外预留 4 KiB 给失败结果，不能生成一个客户端无法接收的错误响应。

可选字段 `guard` 回显首屏 page root 的 `data-livecell-guard`，长度 1 到 32 字节，浏览器没有该属性时省略。宿主按它从请求已认证的多套身份中选取同一 guard 的身份构成 viewer，该 guard 没有登录时 viewer 是该 guard 的匿名者；省略时取请求的 primary 身份。字段只能在已认证身份之间选择，不能声明身份。WebSocket 连接的 viewer 由首帧的 `guard` 决定，之后各帧都按这个 viewer 比对页面。

`connection` 和 CSRF 是 opaque、不可预测并与 session/identity 绑定的值：两者各由 16 字节 `getrandom` 随机数编码为 32 个 hex 字符。`page` 在转发未激活时同样是 32 hex 的纯随机值；转发激活后前置 16 hex 的 pinned tag，见 8.1 节。`revision` 只在同一个 page 内单调递增；navigate 挂载新 page 后可以从 0 重新开始，浏览器不得跨 page 比较 revision。过期 request 返回 conflict。`event_id` 在有界窗口内去重，重复提交不能重复执行业务 action。page 级 revision 要求客户端同一时间只发送一个命令；尚未发送的同 target `live` event 可以替换，已经发送的 event 不能假装被浏览器取消。

host adapter 把每条会写状态的命令（Event、Navigate、Drop、Remount 等）作为 `livecell-command` managed task 登记进 plugin task group 并执行到结束，HTTP 客户端断开、WebSocket 连接被终止或转发方超时撤回请求都不会在 handler 中途丢弃它，已写出的状态必然连同 revision 与去重记录一起提交；task group 满额或已停止接纳时命令在执行前以 Busy 拒绝。

plugin drain 等在途命令的期限是剩余停机预算减去一段预留，预留留给 Livecell 自己的 shutdown 释放窗口与排在后面的 plugin，取 `shutdown_timeout` 的 50%（至少 1 s，不超过当时剩余预算的一半）。已开始执行的命令到这个期限仍未结束时由 task group 中止，handler 可能已写出副作用，结果未知。浏览器看到的结局取决于命令到达的路径：

| 命令路径 | 浏览器看到的结局 |
| --- | --- |
| 经 mesh 转发 | 不在停机的接入节点按结果未知回 409（`RuntimeError::Interrupted` 或 `OutcomeUnknown`），浏览器按 revision 分叉重挂而不重发 |
| 本机 HTTP | 受 Transport 的 HTTP drain 切片约束（见 [`SPEC.md` 第 13 节](SPEC.md#13-生命周期)第 3 步：剩余窗口的 10%，至少 100 ms）；切片到期时连接被取消，浏览器看到的是连接错误而不是 409。Transport 把被取消的连接记为退出错误，进程以非零状态退出；命令本身仍在 task group 里执行到结束或到 drain 期限被中止 |

`command_timeout` 默认 20 s，长于默认 12 s 的全局 shutdown 窗口，执行时间超过 drain 期限的命令都会被中止；要求在途命令在停机内正常收尾的应用，把 `command_timeout` 设为不超过 shutdown 窗口的一半，或让 handler 自身在更短期限内完成。只读的 `QUERY` 不写状态，在调用方的 future 里执行，调用方断开时随之取消并立即让出 page 锁。

每个 page 同时排队或执行的命令不超过 `max_queued_commands_per_page`：runtime 在等待 page 锁之前先比对不可变的 connection、CSRF 与 viewer，凭据不符直接 Unauthorized，名额已满直接 Busy，因此一个执行缓慢的 page 不会堆积无界的后台 task；同一 session 全部 page 合计同时排队或执行的命令另不超过 `max_queued_commands_per_session`，按同样的时机判定，超出同样直接 Busy，一个 session 的这些命令因此占不满全进程共用的 plugin task 名额。Remount 同样作为 `livecell-command` 占 task 名额，但不经这两级队列，它的在途上界由来源闸的 `source_requests_per_second` 与 `command_timeout` 决定；重挂的上界与各模式下的公平边界见 8.2。

Busy 在 HTTP 上是带 `Retry-After` 的 503，在 mesh 转发上是 `LcReply::Busy`；在 WebSocket 上（本机连接与跨节点代理相同）是一条回显 page、revision 与 `event_id`、`error.code` 为 `busy` 的命令错误回执，连接保持，浏览器在原连接上以同一 `event_id` 按 POST 遇 503 的节拍（见第 9 节）退避重发，重试用尽、或剩余命令预算容不下退避加服务端再等一轮 `command_timeout` 页锁时按命令错误失败，期间不断线、不改走 POST，也不派发 `livecell:disconnected` 与 `livecell:realtime-lagged`；connect 握手遇 Busy 时还没有可保的连接，仍关闭连接并由浏览器按断线退避重连。Busy 计入 `kxed_livecell_command_busy_reject_total`。

等页锁、命令与只读 query 的执行以及组件 `mount` 都以 `command_timeout` 为期限。一条命令的等锁与执行共用同一个截止时刻，从开始等锁算起，服务端总耗时不超过 `command_timeout` 加 100 ms mount 判定余量。排在慢命令后面的命令拿到页锁时，剩余时间不到 `command_timeout` 的一半就不执行（pagehide 发出的 Drop 不重发，照常执行），与等锁超时一样回 Busy、计入 `command_lock_timeout_total`，page 不摘除，结局是未执行，浏览器按 Busy 退避后以同一 `event_id` 重发；剩余时间够一半的命令照常执行，执行到期才摘除 page。要让排队命令也有完整执行时间的应用，把 `command_timeout` 设为不小于「页锁上最长持有时间 + 自身执行时间」。

WebSocket connect 与上传在 handler 之前的凭据校验（本机上传与票据申请）同样先比对不可变凭据，凭据不符直接 Unauthorized，再至多等 `command_timeout` 的页锁，重放已摘除命令时查验它换到的新 page 也至多等这么久：超时 connect 与重放回 Busy，上传回带 `Retry-After` 的 503；这几条路径不占每 page 的排队名额，每条 WebSocket 连接与每个上传请求同一时刻至多一次等锁，等锁超时与命令一起计入 `command_lock_timeout_total`。

handler 之后的上传复核、推送渲染与 page 摘除不设等锁期限：它们只排在已入队的命令之后，那些命令的等锁与执行共用一个截止时刻，每条至多持锁到它开始等锁后的 `command_timeout` 加 100 ms。

执行方面，执行超时的命令与 panic 同样摘除该 page，本条命令回 Busy；摘除时 `drop_component` 只在当场能完成时同步完成，否则组件进入待释放队列，由 sweep 或 shutdown 释放，持锁时间因此不会在执行期限之外再加 `drop_timeout`，之后排到锁的命令与重发只得到 page 已回收；mount 超时把组件交给待释放队列并以 `MountError::Timeout` 结束（HTTP 为带 `Retry-After` 的 503）。

navigate 与事件内导航的目标 mount 以所在命令的截止时刻为期限，命令外层期限在此之上多留 100 ms，mount 超时因此总由 mount 自己判定：目标组件进入待释放队列，旧 page 保持原状，命令以 `MountError::Timeout` 失败。目标 mount 成功后，旧组件的 `drop_component` 同样只等到命令截止时刻，到期未完成的旧组件进入待释放队列，命令照常返回新 page，响应的 command error 记下这次收尾失败，新 page 不会因外层期限被丢弃。

三类超时分别计入 `kxed_livecell_command_lock_timeout_total`、`kxed_livecell_command_timeout_total` 与 `kxed_livecell_mount_timeout_total`，`LivecellMetricsSnapshot` 的字段同名，告警按窗口合并。组件 mount、拒绝后的释放与摘除后的释放途中被取消（首屏 GET 断开、转发方撤回、命令期限）时，组件回到待释放队列，由 sweep 或 shutdown 执行 `drop_component`；摘除 page 的 page 表、topic 索引与 session 登记在释放之前同步完成。

runtime 调用组件代码的每个入口都截住 panic，panic 不会穿出 runtime：

| panic 发生在 | 结果 |
|---|---|
| 命令处理中（event、render、`authorize_query`、query、`schema_state`、styles 与 scripts） | 摘除该 page，命令以 component 错误结束；同一 `event_id` 重发只得到 page 已回收（`page_gone`），不再执行业务 action |
| 构造、mount 或首屏渲染（含 navigate 与 remount 的挂载） | mount 以 `MountError::Component` 失败，不登记 page，navigate 的旧 page 保持原状 |
| remount 回放后的渲染 | 回收刚挂上的 page 并返回 component 错误 |
| `drop_component` | 按释放失败处理，page 表、topic 索引与 session 登记照常清理 |

## 6. Render 和 morph

字段的 `.live()`、debounce、throttle、focus、blur、change 和 Enter 更新方式见 [SDUI 字段事件](SDUI.md#字段事件)。HTML 元素与 `HtmlAttributes` 也可直接调用 `.on(DomEvent, EventAction)`，绑定相同的原生事件与结构化参数。

`on(DomEvent, EventAction)` 独立绑定原生事件动作，适用于 HTML 元素、`HtmlAttributes` 和 SDUI 字段。支持 click、dblclick、submit、input、change、focus、blur、keydown 与 keyup。`arguments`、`metadata` 保留结构化数据，`value()` 把触发控件当前值追加到参数尾部，checkbox 与多选保留 bool 或数组。`key("Enter")` 按 `KeyboardEvent.key` 精确匹配，`self_only()` 排除子元素事件，`prevent_default()` 阻止浏览器默认行为；click 与 submit 动作自动阻止默认跳转或提交。参数按 JSON 解析，不执行表达式。

同一次事件同时命中字段绑定和动作时，字段更新与动作在一个请求中发送，使用动作的 debounce/throttle。其他待发送字段值在动作调用前一起取当前 DOM 值；显式 `$set` 暂存按既有规则合入。字段更新因超时、断线或 fatal 清队列没有送达时，该控件回到待发送集合，下一条命令按它的 DOM 当前值补发；服务端已执行并返回命令错误的更新不补发。离开页面、runtime 清理或元素脱离 DOM 后，待发送计时器不能把旧值带到新页面。业务 handler 仍必须验证参数和权限。

非 live 字段随表单提交：没有 `.live()` 的字段控件带 `data-livecell-bind="field:<路径>"`，disabled 时不带，与 `livecell.recovery` 开关无关，敏感字段同样带。click、submit 与 `on(...)` 动作发出调用时，浏览器在触发元素所在的 `<form>` 里收集这些控件，没有 `<form>` 时在整个 page 根里收集，Modal、Drawer、Wizard 各步与筛选表单都在其中。只收集用户改过的控件：当前值与服务端渲染值不同，或控件冒泡过 input、change 事件（`type="hidden"` 的值载体只能这样判断）；没碰过的字段服务端已有同一取值。服务端不知道这些值，morph 因此保留冒泡过事件的非 live hidden 载体在浏览器里的 `value`，同页 live 字段的往返不会把它打回渲染值；可见控件的值本来就不受 `value` 属性 patch 影响。取值按 7.2 第 5 条的形状规则读绝对值，同一绑定的单选组与 `data-livecell-value="array"` 勾选框组读成一个值。这些值排在批次的字段更新最前，待发送的 live 值与 `$set` 暂存覆盖同一路径，服务端先应用更新再执行调用，提交面因此拿到页面上的值。命令成功回执后，取值与送出时相同的控件不再算改过，同页之后的动作不重发它们；回执前又被改过的控件照常再发。8.3 的重挂抓取不读这组值，敏感字段不进重挂回放。

动作批次计入服务端单条消息的上限：字段更新条数加 1 条调用不超过 capability 的 `limits.operations`（默认 128），`{ updates, params, metadata }` 的 JSON 不超过 `limits.request_bytes` 的 3/4（默认 48 KiB，余下的留给信封）。runtime 在首屏（Alpine 初始化、transport 启动之前）取一次 capability，与命令期限共用这一次 GET；在它有结论之前发起的动作批次先等它（至多 capability 的 8 s 期限，等待期间同一触发元素只排一次），取不到时按默认值判断，之后的批次在后台再取、不再等待。应用调低的 `limits.operations` 与 `request_bytes` 因此从第一个批次起生效。超限的批次在浏览器里整批拒绝，不发给服务端：派发 `livecell:error`（`Error`，message 带实际条数、字节数与上限），并弹出 Modal 样式的提示（`role="alertdialog"`，id `lc-livecell-limit`），文案是 `limit` 一组，按[内置提示的文案](#内置提示的文案)从触发元素起向上查找，Fly 的新建与编辑页只把说明换成提到明细行的后台版本。输入、待发送的 live 值与 `$set` 暂存都留在页面上，离开守卫照旧生效；Repeater 行数或长文本超出上限时，应用应把表单拆成几次保存。

HTML text、attribute、URL 和 JSON script context 分别 escape，不能共用一个不区分上下文的 escape 函数。当前 `LiveComponent::event` 和 `query` 显式匹配 `ComponentEvent.target`；target、params 和 metadata 都来自不可信 request，未识别的 operation 必须由 component handler 明确拒绝。声明式 action registry 不属于当前底座公开 API，底座也不把任意字符串反射成 Rust 方法。

`MountError` 是 `#[non_exhaustive]`，应用按变体 `match` 时要带通配臂。`mount` 返回 `LiveError` 时 runtime 清理组件并以 `MountError::Component` 结束，状态码按上文「组件错误」的表映射，`MountCtx` 上没有单独的拒绝或不可用开关：`LiveError::forbidden` 拒绝挂载（HTTP 403）；组件取数或授权依赖暂时故障时返回 `LiveError::unavailable`，HTTP 为带 `Retry-After` 的 503，mesh 转发为 `LcReply::Busy`，浏览器按暂时故障重试；`LiveError::internal` 表示组件缺陷（HTTP 500）。`Unavailable` 与 `Internal` 的原始错误只进宿主日志。`LiveComponent::authorize_query` 在调用只读 query 或重放查询缓存前异步检查权限，返回 `LiveError::forbidden` 时不会构造业务 query future。这些钩子用于组合层的入口授权，具体记录和写入条件仍由业务 handler 或 service 检查。

`Viewer::auth_session()` 是宿主提供的登录 session 绑定，不来自客户端字段或 metadata。身份相等判定包含该绑定，登录轮换后的请求不能继续使用旧页面。`Viewer::guard()` 是页面所属的用户体系：首屏按 `auth.guard_paths` 确定，未登录时同样保留，写入 page root 的 `data-livecell-guard`；同一浏览器里其他 guard 的身份不能操作该页。`Viewer::impersonator()` 是模拟登录时真实操作者的 subject，组件回调与 Fly 资源写入的审计操作者取它，见 [AUTH 的模拟登录](AUTH.md#模拟登录)。adapter 转发头的版本为 6，包含 guard、此绑定与模拟者（没有模拟者时不写出该字段）；集群必须使用一致版本，未知版本直接拒绝。Fly 的共享 session 复核见 [账户合同](FLY.md#账户与会话)。

本文的 page root 只指带 `data-livecell-page` 的 `<main>`（Layout 名为 `main` 的 slot），它在整个页面会话里不换，连接凭据、guard 与内置提示文案都写在它上面；page region 指 page root 里 `id="lc-{page}"` 的那块，是组件 render 的产物，站内导航时随 page id 整块替换。

每个可 morph 的 region 使用稳定、安全的 token，同时输出 `id="lc-{token}"` 和 `data-livecell-id="{token}"`。browser runtime 使用 `getElementById` 定位，并在同一 animation frame 内按 target 合并 morph。Alpine Morph 的 key 优先级是 `data-livecell-key`、`data-livecell-id`、`id`：同一 page 和同一 region 的稳定 key 保留未被替换的 Alpine state、焦点、selection 和 dirty input；站内导航产生新的 page id，page region 的 key 改变并替换旧 subtree，因此旧页面的 Alpine local state 不会留到新页面。

`EventCtx` 默认启用 page render，并公开四个明确的 render control：

- `morph(target, html)` 登记指定 region 的 `morph`，但不关闭默认 page render；响应先应用 page region，再应用显式 region。
- `patch(target, html)` 等价于登记该 region morph 并关闭默认 page render，适合 handler 已经能够权威 render 该 region 的场景。
- `skip_render()` 只关闭自动 page region render，已经登记的 effect、dispatch 和 notification 仍会交付。
- `render_page()` 重新启用自动 page region render，可在同一批操作中覆盖更早的 `patch` 或 `skip_render` 选择。

底座不扫描字段依赖，也不猜测 event target 对应哪个 DOM region。没有显式 render control 时，event 产生完整 page region morph；选择 `patch` 时，region HTML 必须由 handler 明确提供。command handler 返回 error、`add_error(...)` 产生 validation error，或 handler 显式登记 `Effect::Validation` 时，server 无条件 render 当前真实 page state 和 validation state，即使此前调用过 `patch` 或 `skip_render`。该权威响应移除同一 command 中非 notification 的显式 region morph，以 page region 为准，避免部分成功状态或过期局部 HTML 覆盖错误页面。

`Html` 同时携带 markup 和去重后的 `Assets`。完整 component render、`EventCtx::morph/patch`、`NotificationRenderer` 返回值和 `LivecellRuntime::realtime(topic, target, html)` 都把动态 Style/Script descriptor 放入同一响应或 push，server 先校验并登记资产，browser 再在 morph 前安装。validation 或 command error 丢弃被撤销的 partial morph 及其专属 assets，改用权威 page render 的 assets。直接构造 `Effect::Morph`、`broadcast(topic, effect)` 或 `broadcast_all(effect)` 不携带 `Html` 的 asset metadata；需要动态 HTML 资产时必须使用接收 `Html` 的 API。

Alpine 未 ready 时 morph effect 排队。目标缺失或普通 command morph 失败时，runtime reject command、派发 `livecell:error` 并 fail closed，不自动 `reload` 或 `assign` 当前页面；navigation response 应用失败时，只有存在经过同源和无 hash 校验的 `navigate` effect 才执行 navigation-specific 整页恢复。morph 完成后 runtime 重新取得当前 page root，再向它派发 `dispatch_self` 事件，避免把事件交给已被替换的旧 DOM。

### 列表差量

聊天记录、动态流这类只增删单行的大列表不必放进组件状态再整页重渲染：`EventCtx::stream_insert(name, key, html, at)` 往浏览器里的列表插入一行，`stream_delete(name, key)` 删除一行，服务端不保留已插入的行。对应 LiveView 的 `stream`。

<!-- 不编译：本文不作为 doctest 引入，片段是组件 event 或 info 里调用的辅助函数 -->
```rust,ignore
use kxed_livecell::elements::{HtmlLi, ToHtml};
use kxed_livecell::{EventCtx, Html, StreamAt};

fn append_message(ctx: &mut EventCtx<'_>, id: u64, body: &str) {
    let row = HtmlLi::new().child(Html::text(body)).to_html();
    ctx.stream_insert("messages", id.to_string(), row, StreamAt::end().limit(200));
}
```

render 输出容器 `<ul data-kxed-stream="messages">`，容器的直接子元素是列表项，浏览器按项上的 `data-kxed-stream-key` 认 key：

| 操作 | 浏览器行为 |
|---|---|
| `stream_insert`，key 不存在 | 按 `StreamAt::start()` 插在容器开头，按 `StreamAt::end()` 接在末尾；`html` 的第一个元素是这一项，浏览器给它写上 key；`html` 里没有元素（空串、纯文本或只有注释）时服务端按 effect 校验失败拒绝，命令以终结错误结束，`broadcast` 返回 `RuntimeError::InvalidResponse`，relay 整帧拒绝 |
| `stream_insert`，key 已存在 | 原位替换这一项，位置不变，不会出现两份 |
| `.limit(n)` | 插入后只留 n 项，从插入的另一端裁掉：插在开头裁末尾，接在末尾裁开头；n 为 0 时按 1 计 |
| `stream_delete` | 删除这个 key 的项，没有时不做事 |
| 页面上没有该 `name` 的容器 | 不做事，订阅页不必都渲染这个列表 |

整页 morph（事件默认的 page render、`patch`、publish 后的重渲染）不进入容器的子节点：已插入的项保留，render 输出里带 `data-kxed-stream-key` 的项按 key 并入，已有的原位更新，没有的接到末尾，不带 key 的子元素不并入。首屏要显示的初始几项因此直接在 render 里输出并带上 key，之后的同 key 插入只替换不重复。站内导航与重挂换成新 page id，page region 整块替换，列表只剩新 page render 输出的项；需要跨重挂保留的行由组件在 `mount` 里重新取出并渲染。

同一回执里 effect 按顺序应用：随回执送达的 `append` 片段与 page region morph 在前，`stream_insert` 与 `stream_delete` 随后，`validation`、`event` 等不改 DOM 的 effect 最后。单条 `append` 或列表差量在浏览器里应用失败（目标元素不存在、列表项没有元素）时派发 `livecell:error`，同一响应里其余 effect 照常应用。handler 登记了列表差量后又返回 error 或校验失败时，权威整页渲染照常进行，列表差量与它所需的资产不随部分 morph 一起撤销。列表项 HTML 受单段 HTML 上限（默认 8 MiB）约束，`name` 与 `key` 是 1 到 256 字节的 wire 字段。

事件之外直接构造 `Effect::StreamInsert` 或 `Effect::StreamDelete`，经 `LivecellRuntime::broadcast(topic, effect)` 或 `ctx.livecell()?.broadcast(..)` 推给订阅页；在 `info` 里调用 `stream_insert` 时通常先 `skip_render()`。N>1 下这两种 effect 随 Relay 扇出到其他节点，接收节点按本机限额复核，`html` 与 morph 一样过可执行标记的结构检查（见[第 9 节](#9-安全合同)）；旧版本节点不认识它们，按无法解码拒绝整帧。

### 事件中途追加片段

耗时的事件（逐段生成的回答、长任务的进度行）可以在 handler 返回之前把结果一段段推给本页：`EventCtx::append_html(target, html)` 把 `html` 接到 `lc-{target}` 元素末尾，wire 上是一条只含 `append` effect、不带 `event_id` 的推送帧。

| 页面连接 | 片段到达方式 |
|---|---|
| 本机 WebSocket | 每次调用立即成帧，host adapter 在命令执行期间写出；命令返回后先写完剩下的帧，再写事件回执，帧总早于回执到达 |
| 超过 256 帧之后 | 一个事件（同一条消息里的全部操作）至多单独送出 256 帧，在途帧合计不超过 `max_response_bytes`；之后的片段改随回执送达 |
| POST、经 mesh 代理的 WebSocket、`info` | 片段按 target 合并成一个 `append` effect，排在回执或推送的 page region morph 之前；代理连接的回执走 mesh ask 回程、推送走 tell，两者之间没有先后保证，所以不逐帧送出 |

片段只在浏览器里，不进组件状态，也不进 store 快照与重挂回放。事件结束时默认的 page region render 会替换 `target` 所在区域：handler 要么把最终结果写进组件状态，让这次 render 输出完整内容，要么在流式输出前调用 `skip_render()` 或用 `patch` 只更新别的区域。浏览器找不到 `lc-{target}` 时派发 `livecell:error` 并跳过这一段，回执与其余 effect 照常应用。`html` 受单段 HTML 上限约束，`target` 是 1 到 256 字节的 wire 字段。

这里没有 Livewire 的 `wire:poll` 与 `wire:stream`：页面不轮询，SDUI 组件同样不轮询，事件之外的更新经 `publish`、`broadcast` 与 `realtime` 推送（第 10 节）。直接构造的 `Effect::Append` 也可以经 `broadcast` 推给订阅页，N>1 下随 Relay 扇出，`html` 过与 morph 相同的结构检查。

## 7. 页面和状态生命周期

```text
initial GET -> mount -> render -> connect
event -> validate -> handle -> render decision -> effects
navigate -> mount new -> finalize session state -> drop old -> morph -> update URL/history
disconnect -> retain within bounded resume window or drop
resume -> authenticate -> restore subscriptions -> continue
expiry/shutdown -> drop -> leave all topics -> release state
```

组件 `mount` 返回错误，或 mount 之后被拒（访问拒绝、topic 超限或未授权、响应预算、容量），runtime 都先调用该组件的 `drop_component` 再返回拒绝原因，mount 期间取得的资源不会残留。

站内导航必须更新 path/query 和 History API。`popstate` 重新请求目标 page。redirect 与 navigate 分开：redirect 执行浏览器级跳转，navigate 挂载新 server page 并返回新 connection、CSRF、assets 和 HTML，再由浏览器更新 History。`EventCtx::navigate` 是 deferred lifecycle outcome，只有整批 operation 无 command error 和 validation error 时才执行；失败响应保留旧 page，不能只改变 URL。导航 morph 的新 page region 使用新 page id，确保旧页面的 Alpine local state 和 pending live timer 一起退出。runtime 换页时记下离开那一页的滚动位置（键是路径加排序后的查询，每个标签页最多记 32 个地址），站内导航或 `popstate` 回到同一地址时在新 page 的 morph 之后恢复，用过一次即丢弃。404 与 403 是 page outcome，不伪装为成功空页面。

浏览器在 `pagehide` 时用 beacon 发送 `drop` 并销毁 runtime（触发 `runtime.destroyed`）。beacon 可能带着在途命令推进前的 revision，服务端对 `drop` 只校验 connection、CSRF 与 viewer，不比对 revision，等在途命令释放页锁后摘除 page。`beforeunload` 不结束页面：导航变成下载或被其他处理器取消时，页面保持可用。已 drop 的页面从 bfcache 恢复时，runtime 按当前 URL 整页重新加载。

page 无法再与服务端对齐时，runtime 按命令结论收口，只看 `event` 与 `remount` 命令，`navigate` 与 `query` 的 403/404 只是目标路径或查询被拒，页面保持可用：

| 服务端结论 | 浏览器动作 |
|---|---|
| HTTP 401 或 403（认证失效、会话被撤销、换了登录身份、CSRF 不符），或 WebSocket 回执的命令错误 `code` 为 `unauthorized` | 冻结命令泵并停止 transport，派发可取消的 `livecell:unauthorized`；未被 `preventDefault` 时按当前 URL 整页重载，由 HTTP pipeline 决定登录跳转或以新身份渲染。30 s 内再次被拒只派发 `livecell:expired`（`reason: "unauthorized"`），不形成重载循环 |
| HTTP 404 且 body 的 `code` 为 `page_gone`，或 WebSocket 回执的命令错误 `code` 为 `page_gone` | recovery 关闭时 page 已回收：冻结命令泵并停止重连，派发 `livecell:expired`（`reason: "gone"`），页面停在原处等待用户刷新 |
| HTTP 409（revision 分叉），或 WebSocket connect 回执的命令错误 `code` 为 `revision_conflict` | 发起一次重挂换成与服务端一致的新 page。connect 的分叉若来自握手期间经 HTTP 在途或已结算的命令（在途命令未结算，或本地 revision 已不同于握手所带值），先等该命令结算再带最新 revision 重新握手，同一次连接最多重试 3 次，仍冲突才重挂 |
| 重挂预算耗尽（60 s 内 3 次结构性失败） | 除 `livecell:error` 外派发 `livecell:expired`（`reason: "remount"`）。重挂由服务端 `MountReason::Remount` 保护，重发安全：429、502、503、504、网络中断（重挂 POST 立即失败，不等命令期限）与命令超时都只说明暂时到不了服务端，不计入预算，以响应的 `Retry-After` 为下限、再叠加从 0.5 s 起翻倍的 full jitter 退避（合计封顶 30 s）持续重挂，服务或网络恢复后页面自行恢复。退避期内 WebSocket 以旧 page token 重连得到的 Remount 信号、命令回执里的 Remount 信号与其他重挂请求只等这次退避到期后的重挂结论，不提前发送。结构性失败之间的重试退避同样带抖动 |

`livecell:expired` 是可取消事件，`detail` 为 `{ reason }`。未被 `preventDefault` 时，runtime 在 `<body>` 末尾挂一个 `role="alertdialog"`、`aria-modal="true"` 的提示（class `kxed-expired`，样式在 `livecell.css`），给 page root 加 `inert`，把焦点移到唯一的「重新加载」按钮，按钮执行 `location.reload()`；Esc 不关闭提示，Tab 停在按钮上。同一页面多次派发只挂一个提示。文案是 `expired` 一组，只读 page root（见[内置提示的文案](#内置提示的文案)）。应用在监听器里 `preventDefault` 即接管自己的 UI。断线重连中的页面不显示该提示，仍由 `[data-livecell-offline]` 表达。

`event` 命令（动作批次、字段更新与 `request.post`）没有得到服务端结论时，runtime 默认给出可见反馈。没有结论指命令超时（`LivecellTimeoutError`）、强制 `websocket(...)` 的命令断线（`LivecellDisconnectedError`）、不触发上表收口的 HTTP 错误状态（如 500、503、413），以及 2xx 却不是 JSON 的应答；带 `error` 的命令错误回执由页面自己渲染，401、403、`page_gone` 与 409 按上表收口，都不提示。runtime 先派发可取消的 `livecell:command-failed`（`detail` 为 `{ target, error }`），未被 `preventDefault` 时在页面的通知栈里挂一条通知样式的 danger 提示（`id="lc-livecell-command-failed"`，class `kxed-command-failed`，`role="alert"`，样式在 `notification.css`，不抢焦点），同一时刻只留最近一条命令的提示。通知栈是 `#lc-livecell-notifications` 里已有的 `.kxed-notifications`，还没有服务端通知时 runtime 在那里建一个同 class 的栈，Layout 去掉了通知区时建在 `<body>` 末尾；runtime 自建的通知带 `data-livecell-runtime`，服务端 morph 通知区后原样放回栈里，与服务端通知排在一起而不是另起一摞。

提示带「重试」与关闭两个按钮：重试把同一命令以原 `event_id` 重新排队，超时的命令若已在服务端执行，服务端按 `event_id` 回放原结果而不重复执行；同一 target 的后续命令收到回执、站内导航换页或点关闭时提示收起，收起与服务端删掉的通知播放同一段离场动画（`data-state="leaving"`），减少动态效果时直接移除。文案是 `command-failed` 一组，从触发元素起向上查找。输入、未保存标记与离开守卫照旧保留。

`event` 命令过了 8 s 的首段期限仍没有结论时（发出后 8.5 s，晚半秒避开期限到点时正好结算的命令），在同一位置先挂一条 info 级的「仍在等待服务器响应」（`id="lc-livecell-command-waiting"`，class `kxed-command-waiting`，`role="status"`，文案是 `command-waiting` 一组），触发元素保持原来的忙碌态；命令收到回执时它收起，没有结论时由上面的失败提示替换。服务端冻结（进程暂停、网络黑洞）时失败结论出现的时刻由下文的命令期限决定：WebSocket 连接正常但收不到接收确认时，8 s 后改走 POST，POST 首段再计 8 s，重放段等到 `max(8 s, 预算剩余)`，结论在 `max(24 s, 2 × command_timeout_ms + 2 s)` 时出现，默认 42 s；capability 还没取到时按固定节拍是 24 s。已经断线、改走 HTTP-only 的命令没有 WebSocket 段，结论在 `max(16 s, 2 × command_timeout_ms + 2 s)` 时出现。

`[data-livecell-offline]` 元素只在已建立的 WebSocket 断开超过 1 s 之后、重连握手完成之前显示；1 s 内重连成功的短暂断线不显示，首屏握手之前不算断线，降级为 HTTP-only 后仍按断线显示，直到某次重连成功。SDUI 的 `OfflineNotice` 是现成的这种元素（class `kxed-offline-notice`，内含 warning `Alert`），Fly 的 Panel 骨架放了一条：它是视口底部居中的覆盖层，不占文档流、不挡顶栏，显隐时淡入淡出，说明正在自动重连、实时更新已暂停，长时间没有恢复时刷新页面，见 [SDUI 反馈](SDUI.md#反馈)。

WebSocket 连接的每一回合复查认证。服务端 push 路径（含 lag 回执）对同一连接至多每秒查一次认证存储，间隔内只检查凭据本地过期时刻；keepalive 与客户端命令仍逐次查存储，撤销最迟在下一个间隔或 keepalive 生效。认证已失效（凭据过期或会话被撤销）时，服务端先写一条回显 page、revision 与最近一条命令 `event_id` 的 `unauthorized` 命令错误再关闭连接；认证存储不可用时只关闭连接，浏览器按断线退避重连。AuthPlugin 在非 required 路径上把认证存储故障的 guard 标为不可用（见 [`AUTH.md`](AUTH.md)）时，host adapter 不为该 guard 构造匿名 viewer：HTTP 命令、首屏与上传回带 `Retry-After` 的 503，WebSocket 首帧按存储不可用关闭连接，已登录用户不会因 viewer 不符得到 403 而整页重载。connect 的凭据相符而 revision 与服务端不一致时回 `revision_conflict` 后关闭。经 WebSocket 发出的 navigate 目标不存在或被拒时回一条 `code` 为 `not_found` 或 `forbidden` 的命令错误，只让该命令失败，连接与当前 page 保持可用。

收口后新提交的命令立即以 `Livecell page closed` 拒绝。recovery 关闭时，死 page 的 WebSocket connect 与转发命令回一条带 `error.code = "page_gone"` 并回显 page、revision 与 `event_id` 的响应后关闭连接；HTTP 命令保持 404，body 为 `{"error": ..., "code": "page_gone"}`。同为 404 的通知缺失不带该 code。

浏览器的命令期限按服务端最坏应答时间设定。服务端等页锁与执行共用一个截止时刻，合计至多 `command_timeout`（另加 100 ms mount 判定余量），执行超时或 panic 后摘除 page 不等未完成的 `drop_component`，GET capability 的 `limits.command_timeout_ms` 下发这个值，浏览器在首屏取一次（与动作批次上限共用），把每条命令的服务端预算定为 2 × `command_timeout_ms` + 2 s，默认 42 s；它比服务端上界宽出一个 `command_timeout_ms`，给 Busy 退避后的再一轮留出余量。

三条路径各自的上限：QUERY 不能重放，首段 8 s 后继续等到预算用尽，默认 42 s；POST 首段 8 s 后用同一 `event_id` 重放一次，重放段等到预算用尽，默认 42 s；WebSocket 见下段。capability 未取到或旧节点不下发 `command_timeout_ms` 时沿用固定节拍：QUERY 8 s，POST 两段共 16 s，WebSocket 8 s 后回落 POST 共 24 s；取失败的下一条命令再取一次。WebSocket 命令无论因 8 s 未确认还是因断线改走 POST，POST 首段都从改走时刻起重新计满 8 s，断线前在 WebSocket 上已等的时间不占用 POST 首段与那一次重放。

外来 page 的命令另受 `livecell.forward.timeout`（默认 5 s）约束，先于浏览器预算到期：owner 超时未回或 ask 被中止时，写命令与 `UploadCommit` 在 HTTP 上按结果未知回 409，只读 QUERY、首屏与上传票据申请仍回带 `Retry-After` 的 503，WebSocket 代理关闭连接，浏览器按断线回落 POST。

握手 `connect` 帧的 `payload` 带 `{"ack": true}` 的连接上，服务端每收到一条命令帧就先回一帧接收确认 `{"$kxed":"ack","id":<event_id>}`，早于身份复查与执行，跨节点代理时由接入节点在转发前确认；旧服务端忽略这个 payload，旧浏览器不声明它，因此都收不到确认帧。

浏览器另发探活帧 `{"$kxed":"ping","id":<非空字符串>}`：服务端在解码命令前识别它，只回同 `id` 的确认帧，不复查身份、不刷新连接存活、不执行，也不断开连接；跨节点代理时由接入节点就地应答、不转发给 owner，探活证明的是浏览器到接入节点这一跳，owner 的可达性由代理 keepalive 与成员视图判定。不认识探活帧的旧服务端把它当畸形命令帧关闭连接，浏览器按断线重连。

经 WebSocket 发出的命令按确认与应答情况处理：

| 条件 | 浏览器行为 |
| --- | --- |
| `auto` 命令 8 s 内连确认都没收到（按半开 socket 处理） | 改用同一 `event_id` 走 POST，服务端按 `event_id` 去重；同时弃掉旧 socket 并按断线处理，之后按 POST 规则再重放一次，仍无应答才进入 fatal |
| 收到确认，预算用尽仍无回执（socket 在确认之后才断开） | 同样按上面的规则回落 POST |
| 强制 `websocket(...)` 的命令 | 不改走 POST：未确认时 8 s、确认后预算用尽即进入 fatal |
| 建连（等待 `open`）或握手（`connect` 帧发出后等待回执）超过 10 s 客户端期限 | 弃掉 socket 按断线重连；握手推迟到在途 HTTP 命令结算期间不计时 |

网络切换留下的半开 socket 因此不会让命令失败。按断线处理时派发 `livecell:disconnected`，进入重连退避，新连接握手完成后派发 `livecell:realtime-lagged`；服务端命令作为 managed task 执行到结束，断连不会打断仍在执行的慢 handler。收到确认的命令改等服务端预算，执行慢的命令不再断线。

WebSocket 断线重连采用 full jitter：第 n 次的等待在 0 到 min(30 s, 250 ms × 2^n) 之间均匀随机。

| 条件 | 浏览器行为 |
| --- | --- |
| 连接已就绪时收到 `online` | 先弃掉当前 socket 按断线处理（网络切换后旧 socket 可能半开，没有出站数据就等不来 close） |
| 回到可见，且没有在途命令（WebSocket、POST 与 QUERY 都算） | 向已就绪的连接发一帧探活帧，8 s 内收不到任何服务端帧同样弃掉 socket 按断线处理，期间再次回到可见不重复发送 |
| `online` 或回到可见 | 清零退避，在 0-1 s 的随机延迟后重连，避免大量标签页同时压向服务端 |
| 降级为 HTTP-only 后的首次用户交互 | 立即探测 |

有在途命令时不发探活帧：服务端在当前命令返回后才读下一帧，推送渲染等页锁期间同样不读帧，而 POST 与 QUERY 执行时持有页锁；在途命令由它自己的期限判定半开。

`LivecellLimits` 对全局 page、每 session page、每 page topic、request/response/HTML、每批 operation、dedup/retired event、每 page 排队命令、命令与 mount 期限、`drop_component` 期限、待释放队列、进程在途上传字节与条数、每 page 上传票据、session notification、notification channel、session 推送字节、resume 闲置期限 `resume_idle_timeout`、未连接 page 的闲置期限 `unconnected_idle_timeout`、活跃连接存活窗口和 sweep 周期设置显式上限。`max_in_flight_upload_bytes` 不能小于 `max_upload_bytes`，否则一次满额上传永远无法获准。默认值：

| 字段 | 默认 |
|---|---:|
| `max_pages` | 4096 |
| `max_pages_per_session` | 32 |
| `max_topics_per_page` | 64 |
| `max_dedup_events` | 128 |
| `max_processed_bytes` | 1 MiB |
| `max_retired_events` | 4096 |
| `max_replay_bytes` | 64 MiB |
| `max_field_store_bytes` | 1 MiB |
| `max_queued_commands_per_page` | 8 |
| `max_queued_commands_per_session` | 32 |
| `command_timeout` | 20 s |
| `drop_timeout` | 10 s |
| `max_retiring_components` | 8192 |
| `max_in_flight_upload_bytes` | 256 MiB |
| `max_in_flight_uploads` | 128 |
| `max_pending_uploads_per_page` | 8 |
| `max_notifications_per_session` | 128 |
| `notification_channel_capacity` | 128 |
| `max_session_push_bytes` | 16 MiB |
| `resume_idle_timeout` | 300 s |
| `unconnected_idle_timeout` | 60 s |
| `connection_idle_timeout` | 30 s |
| `sweep_interval` | 30 s |
| WS 回推通道字节（接入节点常量，不是 `LivecellLimits` 字段） | 32 MiB |

`notification_channel_capacity` 按条数、`max_session_push_bytes` 按字节限制每个 session 的推送通道。一次 `broadcast`、`realtime`、`broadcast_all` 只构造一份载荷，发给多个 session 时共享同一份；每条推送按校验时算出的序列化字节计入目标 session 的预算，直到全部 receiver 读走并处理完或槽位被覆盖才归还。通道里已有未归还的字节、再加这一条会越过 `max_session_push_bytes` 时，这条推送不进入通道，改投一个落后标记，adapter 按通道 lagging 处理，向适用的连接投递 `livecell:realtime-lagged`，次数计入 `kxed_livecell_session_push_lag_total`；空通道总接纳一条，单条最大的推送不会被永远拒绝，被改投的 session 不计入 `broadcast` 等方法返回的投递数。

`connection_idle_timeout` 是活跃连接被视为存活的窗口：有连接且 `connection_seen` 在窗口内的 page 不按 `resume_idle_timeout` 过期，`broadcast`、`realtime`、`broadcast_all` 与 `notify` 也只把这样的 page 与 `resume_idle_timeout` 内有活动的 page 当作投递目标。本地 WebSocket 每 `connection_idle_timeout / 3` 刷新一次；跨节点代理的连接只靠接入节点的 keepalive 刷新，其周期是 `livecell.forward.connection_idle_timeout / 3`，必须短于 owner 的 `connection_idle_timeout`。

接入节点的 WebSocket 回推通道不在 `LivecellLimits` 里，每通道排队 32 条完整消息、组装中至多 4 条，排队中与组装中消息的帧字节合计不超过 32 MiB（2 × 浏览器 response 硬上限 16 MiB）；空通道总接纳一条消息，超出时与排队满一样整条丢弃，接入节点随即补一条 `livecell:realtime-lagged`，不等下一条推送。

自定义配置只能通过 `LivecellRuntime::with_limits` 或 `LivecellPlugin::with_limits` 进入运行时，零容量、零时长和超出 browser protocol 硬上限的组合会在启动前返回错误；`LivecellPlugin::build` 再次执行同一校验并追加 WebSocket chunk capacity 检查。任意业务 component 内部 Rust state 的内存大小不由 Livecell 自动计量，component 自身仍必须采用有界集合。

重放用的三个回放环按条数和序列化字节同时限额：每个 page 的已处理 outcome 队列不超过 `max_dedup_events` 条与 `max_processed_bytes` 字节，全局 retired 队列与 remount 回放队列各自不超过 `max_retired_events` 条与 `max_replay_bytes` 字节；超出时淘汰最旧条目，最新一条总保留。已处理 outcome 队列只服务浏览器对最近命令的重放，进程为它常驻的内存上界约为 `max_pages ×（max_processed_bytes + 一条 request 加 response）`，默认约 4096 × 1 MiB 再加每 page 最新一条。store 快照预算与待提交上传票据上限不在 `LivecellLimits` 里，唯一入口是 `LivecellRuntime::set_host_limits`，未调用时分别为 256 KiB 与 256。retired 队列只收退役 page 的结果：Navigate、Drop 与事件内导航写入自身结果，page 被摘除时只把它已处理 outcome 队列里最新的一条迁入（浏览器每个 page 同一时刻只有一条命令在途，更早的结果都已送达），普通事件不直接写入这只全局队列，每次退役至多占用两条名额。全局两只回放环按 page token 加 event_id 建索引，page 内队列按 event_id 建索引，每条命令查回放不随队列长度线性扫描。

resume lease 按 page 记录最近有效请求时间和活动连接数，page 在仍有连接或距最近活动不足 `resume_idle_timeout` 时视为存活；浏览器从未出示过本页凭据的 page 改按 `resume_idle_timeout` 与 `unconnected_idle_timeout` 的较小值判定，不带凭据的首屏 GET 因此不能按完整恢复窗口占住名额；WebSocket 握手与核对过 connection 和 CSRF 的 HTTP 命令都算出示凭据，导航与重挂产物继承同 session 旧 page 的这一状态，降级为 HTTP-only 的页面因此按 `resume_idle_timeout` 保留；同一 session 的在线 page 不能延长其他 page 的生命周期。

adapter 以 `livecell-page-sweep` managed task 按 `sweep_interval` 周期调用 `sweep_expired`，sweep 的睡眠与释放两段都响应 plugin stop，被打断的释放回到队列由 shutdown 收尾。runtime 只在 mount 遇到满载时全量清理过期 page 后再判定一次名额，常态 mount 不扫描 lease；connect 与 command handle 前只复核命令指向的 page（重放退役 page 时连同其后继 page），topic push 前只复核该 topic 的订阅 page；断线不能永久保留 component 或 topic membership。

过期判定是不可取消的同步步骤：page 从 page 表、topic 索引与 session 登记摘除并标记退役，component 换出进入待释放队列，mount、connect、command 与 push 路径被取消时不会留下半摘除的 page。待释放队列里的 `drop_component` 只由周期 sweep 与 shutdown 执行，执行中途被取消的条目放回队列，下一轮 sweep 或 shutdown 继续释放；队列长度见 `kxed_livecell_retiring_components`。sweep 与 shutdown 中的每次 `drop_component` 都以 `drop_timeout` 为期限，超时的组件按释放失败放弃，不再阻塞 sweep 或 shutdown，计入 `kxed_livecell_drop_timeout_total`；shutdown 窗口另按子预算封顶（见 8.3 的优雅下线），窗口先到时剩余组件只汇总告警，不计入 `drop_timeout_total`；队列长度达到 `max_retiring_components` 时新摘除的组件不再排队，直接放弃并计入 `retiring_overflow_total`，告警按窗口合并。

mount 在构造 component、调用 `component.mount()` 之前，在 page 表锁内按「已登记 page + 在途 mount」对照 `max_pages` 原子预留一个名额，登记完成或 mount 失败时归还；满载的 mount 不执行业务 mount 副作用，直接以容量拒绝结束，并发 mount 不会各自通过检查后一起越过上限。替换本进程仍在册旧 page 的重挂不占预留。

### 7.1 field store 与集合引用

field store 只记客户端写过的路径。下标写入与全部 `$field.*` 调用（`add`、`append`、`toggle`、`remove`、`reorder`、`duplicate`、`select`、`date`、`next`、`prev`、`loadMore`，后者的写入路径是 `{name}:page`）在 store 缺目标数组时先建立这份数组再改，建立只依据最近一次渲染的集合登记：集合字段渲染时调用 `store::rendered::show(path)`（按合并视图里的数组渲染）或 `store::rendered::declare(path, items)`（按声明值渲染），SDUI 的 Repeater、Builder、TagsInput、KeyValue 与 FileUpload 在字段可见时自动登记，自定义组件渲染集合时自行登记。设计要保证四条性质：

1. store 与快照不带页面没有为该 viewer 渲染的组件数据。按视图登记的集合里，组件 state 的条目只写成引用：有唯一绑定键（`id` 优先，其次 `key`，字符串或整数；组件 state 只由服务端改写，页面上改的 `key` 只落在 store 覆写里，不影响绑定）的对象写 `{"$ref": {"key": 绑定键}}`；没有唯一绑定键的对象与数组写 `{"$ref": {"fp": 指纹}}`，指纹是进程内随机 32 字节密钥的 BLAKE3 keyed hash（256 位，写成 64 个十六进制字符），不可逆；标量就是集合字段渲染出的值，按值拷入，只有整组选项写入保留的、页面没有渲染成选项的组件 state 标量同样写成指纹引用（见 7.2）。按声明值登记的集合拷入声明值。组件 state 里有数组却没有视图登记时，写入整条丢弃（`FieldApply::Dropped`），不建引用也不以只含一条的新数组盖掉其余条目。
2. 引用绑定身份，不绑定位置。合并视图与重挂回放都按 key 或指纹在同一层的组件 state 数组里找条目，再叠上 store 里的覆写；任一引用找不到条目，或同一条目被引用两次，整份 store 数组让位给组件 state，不会错位也不会出现 `null` 条目。保存后重挂、排序变化或并发删改因此只会让过期的集合整份回到新取回的记录。让位之后，任何落在这份数组上或下标穿过它的写入与 `$field.*` 调用先按渲染登记从当前组件 state 重建这份数组（组件 state 在那里已没有数组时删掉它，没有视图登记时整条丢弃），再定位与改写：下标、身份与新 `id` 都按页面展示的合并视图计算，不会改到过期 store 数组里同一下标上的另一条目，也不会写进一份仍然绑不上、页面看不到的数组。指纹只在同一进程内可匹配：没有身份的条目跨进程重挂时整份丢弃，需要跨进程保留编辑的集合条目应带 `id` 或 `key`。
3. 客户端写入的引用在落地前重新绑定：只接受落在按视图登记的集合（嵌套集合按下标换成 `*` 的路径形状比对）且绑得上、每个条目至多一次的引用，否则该数组整份丢弃；写入整条丢弃时 store 不变。引用按它绑定条目的序列化长度计入 `max_field_store_bytes`，该长度只存在于服务端 store（`$ref.bytes`），快照里去掉；路径段 `$ref` 只有服务端能写。数组元素之外位置上的 `$ref` 键与 `$field.add` 新条目里的引用一律去掉，`$field.append` 的参数数组里有引用时整条丢弃。
4. 表单提交页面展示的取值。`FieldView::merge(state, scope)` 先按 `merge_schema` 把 store 叠在组件 state 上，再为按声明值展示、视图里仍没有数组的集合补上声明值；`FormState::current(ctx.fields())` 与 `submit` 取的就是它，用户没动过的声明值集合同样进入提交面。

路径途中的数组下标越界时不补齐元素，过期的 remove、reorder、duplicate 不写 store，add 与 append 只新建末段数组；`select`、`next`、`prev`、`loadMore` 的名字里任一下标指向不存在的条目时整条丢弃（`FieldApply::Dropped`），Repeater 条目内控件发出的 `items.1.date` 这类名字因此不会补出空条目。

字段按禁用或只读渲染时用 `store::rendered::locked(path)` 登记，全部锁定路径整组记在 `:locked` 一个键下的 `RenderedCollection::Locked(paths)` 里；SDUI 字段在外壳渲染时自动登记，Repeater 与 Builder 条目里随外层锁定的子字段由外层路径覆盖。条目里的路径按 `store::item_path` 的身份形态登记（`lines.@a.price`，见 7.2），应用时先把写入路径按此刻的合并视图换回同一形态再比对。没有 `id` 的对象条目按 7.2 现算身份，这个身份会随别的条目增删或改 `id` 移动，所以浏览器写入落在其下有锁定的数组上或下标穿过它时，先把补给条目的 id 写成 store 覆写再改。于是同一条消息里先 `remove`、`reorder`、`duplicate`、`append` 或改写别的条目，再按新位置写，集合参数带不带身份都仍落在原来锁定的条目上。比对时身份重复的条目都按该身份算，写一个重复的 `id` 不会让锁定条目退回按位置比对。渲染时就没有唯一身份的条目，以及自定义组件按位置名登记的锁定，照旧按位置比对。浏览器发来的写入按最近一次渲染的登记判定，四种情况整条丢弃（`FieldApply::Dropped`），store 不变：

- 写入路径是锁定路径本身或在它之下，`field:`、`$field.select` 与 `$field.add`、`remove`、`reorder`、`duplicate`、`toggle` 都算。
- `field:`、`$field.select`、`date`、`next`、`prev` 这类整值写入落在锁定路径的祖先上，例如锁定 `lines.@a.parts` 时写 `field:lines.0`（`a` 此刻在第 0 位）或 `field:lines`，整值会连锁定的子路径一起覆盖。
- 写入落在其下有锁定的条目自己的 `id` 上或其下，例如锁定 `lines.@a.price` 时写 `field:lines.0.id`：改了 `id`，锁定登记就对不上这个条目。
- 外层集合的 `$field.add`、`remove`、`reorder`、`duplicate` 只增删或挪动条目，不算覆盖，照常执行；锁定的子路径随所在条目一起移动或删除。

路径里的数字段只认规范写法：`lines.00.price`、`lines.01` 这类带前导零的下标在身份解析与锁定判定之前整条丢弃，浏览器与 `EventCtx::write_field` 的写入同样如此，因此字段名与 store 键不能用带前导零的数字段。下一次渲染不再锁定时写入恢复。handler 经 `EventCtx::write_field` 发起的写入是服务端写入，不受锁定约束，只读的派生字段（合计、状态回显）由 handler 这样改写。

### 7.2 字段值读写合同

字段的权威值只有一份：page 持有进程里的合并视图 `merge_schema(schema_state(), field_store)`。field store 只记客户端写过的路径，集合里来自组件 state 的条目在 store 里只是引用，组件 state 不出服务端。凡是要读已有值才能算出新值的写入，都必须在拿得到合并视图的一侧完成。

根规则：控件把用户意图作为相对操作发出，服务端在应用那一刻对权威当前值求值；控件不发从渲染快照推出的新值。浏览器在一次往返里可以在同一次渲染上先后点两个按钮，第二个操作必须落在第一个的结果上。三侧分工如下：

1. 服务端 store 操作在 runtime 应用时对合并视图求值。各操作的规则：

   | 操作 | 应用时的求值 | 整条丢弃的情形 |
   |---|---|---|
   | `add` | 新 `id` 取合并视图数组里数字 `id` 的最大值加一 | 最大值已到 `u64::MAX` |
   | `append` | 参数数组原样接在合并视图数组之后 | 参数不是数组 |
   | `toggle [name, value]` | 合并视图数组里有等值条目（标量按文本比较，`1` 与 `"1"` 相等）时删掉它，否则追加；字段是标量时视作单元素数组 | 值不是标量 |
   | `remove [name, index, identity?]`、`reorder [name, index, direction, identity?]`、`duplicate [name, index, identity?]` | 下标指合并视图数组里的位置；带身份参数（对象按键子集匹配，标量按文本匹配）时，下标处的条目不是它就按身份找第一个匹配条目 | 按身份找不到条目；`reorder` 方向不是整数 |
   | `duplicate` | 把找到的条目在应用那一刻的值复制成一条新条目接在数组末尾，新 `id` 按 `add` 的规则取；只复制渲染时用 `store::rendered::copyable(path, key, fields)` 为该条目登记的字段（登记在 `{path}:copy`，空串代表整条），页面没渲染的键因此不会经复制进入 store | 没有复制登记 |
   | `date [name, date, time]` | 只换日期部分：合并视图里的当前值带 `T` 后的时刻时保留该时刻，否则用参数里的 `time`，再没有时用 `00:00` | `date` 不是 `YYYY-MM-DD` |
   | `next`、`prev` | 只带名字。字段渲染时用 `RenderedCollection::Cursor { shown, read }` 登记展示的计数与它依据的取值：当前值仍等于 `read` 时从 `shown` 起算，否则从当前整数起算，都没有时从 0 起算，结果不小于 0 | - |
   | `loadMore` | 页计数 `{name}:page` 只存在于 store，从 0 起算 | - |
   | `select`、`field:` 更新 | 只写不读，按整组选项渲染的字段例外（见第 5 条） | - |

   - 条目身份只认服务端给的 `id`（字符串或整数），不认 `key` 这类页面上可改的字段。`store::item_identities(items)` 给出每个条目按钮应带的 `{"id": …}`；标量与其余条目没有身份，按钮只带位置。
   - 没有 `id`（缺席或 null）的对象取服务端将要补给它的 id，即数组里数字 `id` 的最大值之后按出现顺序递增。`add` 与带 `{"id": …}` 身份的 `remove`、`reorder`、`duplicate` 应用前先把这些 id 写成 store 覆写，页面有锁定登记时其下有锁定的数组上的浏览器写入同样如此（见 7.1），此后它们出现在合并视图与提交面里。FileUpload 的 `{"token": …}` 这类控件自带身份，不触发补 id。
   - `store::item_keys(items)` 给出同一身份的文本（没有身份时是位置），用作 morph key 与复制登记键。
   - store 缺目标数组时先按 7.1 的渲染登记建立引用数组再改。
   - 下标参数只接受非负整数或纯数字串。解析不了的下标、不是整数的 `reorder` 方向、不是数组的 `append` 参数、不是标量的 `toggle` 值都在建立数组之前整条丢弃（`FieldApply::Dropped`），不按 0 处理。
   - `field:` 路径与 `$field.*` 的名字里，首段之后以 `@` 开头的段是条目身份段：`items.@3.note` 指合并视图 `items` 里身份文本为 `3` 的条目。身份按 `store::item_identities` 的同一规则算（没有 `id` 的对象取将要补给它的 id，命中这类条目时先把补的 id 写成 store 覆写），合并视图里还没有数组时按声明值登记算。
   - runtime 在应用时把身份段换成条目此刻的位置，交给组件的事件只带位置。身份找不到、不唯一或所在处不是数组时整条丢弃（`FieldApply::Dropped`）。因此首段之后以 `@` 开头的对象键不能用 `field:` 路径单独寻址。
2. 浏览器的 `$get` 依次读已渲染控件、`$set` 暂存与 store 快照。快照只在开启恢复且客户端写过值后才渲染，N=1 默认没有快照；快照里仍含 `$ref` 的值读出 `undefined`，身份段只在快照条目自带唯一 `id` 时找得到，否则同样读出 `undefined`。所以 `$get` 只用于界面联动，不能当作计算新值的底：浏览器看不到组件 state 里的已有值，自己拼出的整组值写回去会盖掉它们。要在已有值上追加时发 `$field.append`，`request.upload` 的 `append` 选项（FileUpload 渲染为 `data-livecell-upload-mode="append"`）就这样把上传结果交给服务端追加。重挂时快照按根键整值回放，引用由服务端重新绑定（见 8.3）。
3. SDUI 字段渲染时从合并视图取值，按钮参数只有意图：位置、身份、方向或用户选中的绝对值，不带整组新值。

   - 条目内控件的 `data-livecell-model`、`data-livecell-bind`、`data-livecell-restore`、上传目标与 `$field.*` 按钮参数里的字段名（首参）都经 `ClosureCtx::item_path`（即以页面合并视图为根的 `store::item_path`）把途经数组的下标换成身份段。例如 `field:members.@2.email`、嵌套 Repeater 内层新增按钮的 `["members.@2.phones"]`：渲染后外层前面的条目被删，写入和调用仍落在原条目上。`PreparedField::wire_target` 是它的 `field:` 形态。Repeater 与 Builder 在登记渲染方式之后、渲染条目之前为自己的数组建一份 `store::ItemPaths`（嵌套时链到外层的那份），条目里的字段换算时直接查表，每个数组每次渲染只扫一遍，换算结果与 `store::item_path` 相同。
   - 自定义（非 `$field.` 开头）动作的参数保持原样，控件的 `name`、校验错误键与组件看到的事件仍按位置。没有唯一身份的条目（标量、null、身份重复或含 `.`）保留位置。
   - KeyValue 同样为自己的数组建一份 `store::ItemPaths`，行内键、值输入框的 `field:` 目标查表换成身份段；Repeater、Builder 与 KeyValue 的条目按钮共用整组的一个集合目标，在条目循环之前算一次。Repeater 与 Builder 渲染时把声明条目按 key 建一次映射，store 里的条目查表取用，不逐条线性匹配。
   - 下标必须是条目在合并视图数组里的位置，渲染时跳过的条目也占位。例如 TagsInput 只画字符串条目，标签的下标仍按整个数组计数。

   各控件发出的操作：

   | 控件 | 发出的操作 |
   |---|---|
   | 多选 Select 面板的选项 | `toggle` |
   | FileUpload 多文件的删除与重排 | 带 `{"token": …}` 身份的 `remove` 与 `reorder`；单文件删除发 `select` 清空 |
   | Repeater、Builder 与 KeyValue 的删除与上下移 | 带 `store::item_identities` 身份的 `remove` 与 `reorder`。声明值渲染的条目按物化后的形状算身份，同一次渲染上先改 KeyValue 的 `key` 再删除仍落在这一行 |
   | Repeater 一维数组的条目 | 条目是可编辑的标量，没有身份，按位置 |
   | TagsInput 标签的移除键 | 带标签值本身。标签集合里值就是条目，页面没有逐个改标签的控件，文本框整组改写之后旧标签的移除找不到条目而整条丢弃 |
   | Repeater 与 Builder 的复制按钮 | `duplicate`，渲染时登记条目里页面可见渲染过的子字段（Builder 另加 `kind`） |
   | DateTime 日历的日格 | `date` |
   | Date 日历的日格 | `select` |
   | Wizard 的 Next 与 Back、日历翻月 | `next` 与 `prev`，并登记展示的步或月份；日历月份 `{name}:month` 存为 `year × 12 + month - 1` 的整数。Wizard 被校验拦住时展示的步落后于 store 里的目标步，Next 因此从展示的这一步起算 |
4. 不经 field store 的组件动作同样按应用时的状态求值。表格表头的整页选择发 `{"$page": true}`，`TableState::handle` 在应用时把它解析成那一刻这一页的 key，并经 `EventCtx::write_field` 把 key 数组写回选中路径，store 与快照里只留 key；清空发空数组。`EventCtx::write_field(path, value)` 是组件把应用时求出的值写回 field store 的通用入口，本条事件成功返回后按 `field:` 更新落地并计入 store 预算。行重排发 `[from, to, key]`，`TableState::reorder` 按 key 找被拖的行，落点按渲染时的位移平移。Fly 批量动作的按钮不带 key，执行对象是 `TableState::selection(ctx.field_store())` 给出的应用时选中集合。
5. 以下控件由浏览器从当前 DOM 收集整组值，经 `field:` 整值写回或随表单提交：CheckboxList、ToggleButtons 多选、原生多选 Select、表格筛选的多选 select、表格行选择框、表格列显隐勾选框（这六类渲染为 `data-livecell-value="array"`），以及 TagsInput 的文本框。它们保留整值写入，不改成 `toggle`。

   - 整组值的值域是页面此刻渲染出的全部选项、当前页全部行或全部可切换列，每一项的勾选状态都从合并视图渲染。所以收集到的集合就是用户直接表达的绝对值，不是从渲染快照推出的新值；TagsInput 文本框的内容是用户写下的整段文本。
   - 非 live 字段随表单提交（第 6 节）与 8.3 的重挂脏值回放都只能读控件上的绝对值，`toggle` 意图在这两处没有可回放的取值。
   - 收集到的集合只对渲染出的选项是绝对值，所以 CheckboxList、ToggleButtons 多选与原生多选 Select 在字段可见时用 `store::rendered::options(path, values)` 登记渲染出的全部选项取值（登记在 `{path}:options`）。

   这三类字段收到写入时按下表落地：

   | 条件 | 行为 |
   |---|---|
   | 有选项登记，收到不含引用的数组写入 | runtime 按应用时的合并视图重算整值：选项内的取值只留下写入里有的，选项外的取值按原顺序保留，写入里有而视图里没有的取值接在末尾，比较按标量文本。保留的取值来自组件 state 时写成指纹引用，不按值拷进 store 与快照 |
   | live 更新、表单提交与重挂回放 | 都走上一行的重算。回放按新 page 首屏的选项登记重算，快照里带引用的数组整值回放、按 7.1 重新绑定 |
   | 没有登记（字段不可见或自定义控件） | 整值写入原样落地 |

   表格筛选多选、行选择与列显隐不登记：它们由 `TableState` 直接按写入值改查询、按当前页 key 与已知列过滤，选项外的取值本就不属于表格状态。

`store/tests/contract/` 对全部操作 × 顶层与条目作用域 × 已有值、缺失下标、解析不了的下标、带引用的 store 与物化后组件 state 已变、引用绑不上的 store × 首屏与重挂，断言操作后的合并视图等于同一操作直接作用在操作前合并视图上的结果；另对同一次渲染上先后发出的两个意图（`toggle`、`next`、`prev`、`select`、`date`、带身份的 `remove`、`reorder` 与 `duplicate`、按身份段寻址的 `field:` 更新、整组选项写入），断言结果等于把两个操作依次作用在合并视图上。SDUI 侧由 `sdui/tests/integration/field_store/written/` 在首屏 HTML 上依次点页面渲染出的按钮验证。

## 8. 多进程与部署

### 8.1 状态位置与 Pinned 归址

`LivecellRuntime` 把组件运行状态保存在持有该 page 的进程内存中：

- page 表：每个 page 的 `connection`、`csrf`、`revision`、viewer、所属 session、topic 列表、Rust component 实例、field store 和有界的已处理 outcome 队列；
- session 表：每个 browser session 的 viewer、page lease（最近活动时间与活动连接数）、notification mailbox 和 push channel；
- retired event 队列、动态 asset registry 与 route registry。

转发未激活时 page token 是 32 hex 的随机值，engine 用默认的 `LocalAddressing`；转发激活后，adapter 把自己的 Pinned `PageAddressing` 实现装进 runtime，mint 出 48 hex 的 token：前 16 hex 是 `pinned_tag(NodeId, generation)`，后 32 hex 保持随机熵。`livecell.forward.enabled` 与 `livecell.recovery` 的激活条件如下：

| 条件 | 行为 |
|---|---|
| `forward.enabled` 不是 `false` 且进程接公开连接 | start 期就建好转发器并登记 owner 侧路由；N=1 下也输出全部 forward 指标 |
| 同上，启动配置已声明集群（`fabric.seeds` 非空） | 立即激活 pinned tag 归址、Relay 扇出与资产预热；`recovery = auto` 同时打开 |
| 同上，启动时是单进程 | 在运行期首次观察到集群成员（`is_cluster_observed`）时激活上述三项，`recovery = auto` 同时打开 |
| `forward.enabled` 不激活，`recovery = auto` | recovery 单独等待 membership 出现集群成员后打开 |
| `forward.enabled = true` 而进程不接公开连接 | build 失败，`config check` 预检同样报错 |
| `forward.enabled = false`，或 `auto` 且不接公开连接 | 不建转发器，不输出 `kxed_livecell_streams` 与 `kxed_livecell_stream_*` |
| 命令进程（`./app <command>` 的启动档命令） | 不建转发器，`forward.enabled` 的取值不参与判定 |

这几行由 `LivecellSwitchMode::should_build_forward` 一处判定，build、start 与预检共用。命令进程读的是服务进程的部署配置，又总是不接公开连接、不加入集群：配置里显式的 `forward.enabled = true` 在命令进程里按 `false` 处理，同一份配置下 `config check` 与每条启动档命令的结论一致，不必为命令另备一份配置。split 拓扑的后台进程（`server.public.enabled = false`、带 `fabric.seeds`）保持缺省 `auto` 即可启动：它不铸造 token，没有 page 会被转发进来。

激活前铸造的 page 不带 pinned tag，其他进程按本机 page 判定，找不到时经 recovery 重挂。`auto` 下的跨节点限额在 build 期按「可能开启」校验，运行期激活不会再因限额失败。`LivecellRuntime::is_recovery_enabled()` 读当前 recovery 是否已打开。

pinned tag 是固定 context 的 blake3 派生值，不具有完整性认证。客户端可以从合法 token 读出 tag，因此它只用于归址，不能作为身份凭证。owner 校验 page、session、connection、CSRF 与 Viewer；不存在的 page 返回 `PageNotFound`，不存在的 session 不能指定远端创建页面。接入节点的转发和重挂仍受并发、来源速率与 page 容量限制。

`Locality::Gone` 是活性超时，不证明 owner 已经终止。本机旧 page 在重挂时仍有命令持锁的，重挂照常建新页，旧页在命令结束后按同一 viewer 与 session 摘除；等锁至多 `command_timeout`，期限内拿不到锁时计入 `command_lock_timeout_total` 并按窗口合并告警，旧页留到 `resume_idle_timeout`；拿到锁时 runtime 已进入 drain 就不在这里摘除，旧页交给 shutdown 统一释放；摘除开始后才进入 drain 的，shutdown 在停机窗口内等这次 `drop_component` 结束，超过 `drop_timeout` 时计入 `drop_timeout_total`。重挂成功后，adapter 向可见 peer 发送旧 page 的 Retire 消息，消息携带发起重挂的浏览器 session cookie；接收方只在该 page 登记于这个 session 时幂等 drop，只知道 page token 的请求摘不掉别人的页面，没有 session cookie 的重挂不广播。该投递尽力而为，不是 fencing 或一致性屏障；分区、暂停或背压可能阻止作废到达，旧 page 仍按自己的 lease 与 `resume_idle_timeout` 回收。

因此短暂的页面并存仍然可能发生。页面 mount 不能承担全局唯一资源占用；业务副作用需要 service 的持久幂等约束。有状态实体的唯一归属与接管由独立的 [Resident 合同](RESIDENT.md) 保证。

### 8.2 跨节点透明代理与集群扇出

当网关或轮询负载均衡把后续请求打到非 owner 节点时，adapter 自动进行 Locality 判定并透明代理（路由与协议对浏览器不变；时限不同：外来 page 的命令受 `livecell.forward.timeout` 约束，执行超过它的写命令在 owner 上照常完成，代理侧按结果未知回 409，见第 7 节）：

1. **HTTP 消息转发**：外来节点通过 Fabric `KIND_PLUGIN_SESSION`（kind 29）segmented 帧向 owner 节点发起 `ask_owner(Message)`；大报文通过两阶段分段流式传输（stream stage）；owner 执行 handler 并将 morph 结果返回给代理节点输出给浏览器。
2. **WebSocket 跨节点代理**：非 owner 节点接收到客户端 WebSocket 连接时，通过 `KIND_PLUGIN_SESSION` 的 `Connect`/`Message` ask 与回推 tell 在 mesh 上双向代理客户端帧与服务端 response/push 流。

   - 接入节点每 `connection_idle_timeout / 3` 发一次空载 keepalive tell。会话从登记通道起持有一份租约，任何退出路径（包括 host 在握手 ask 或帧循环中途丢弃 handler future）都同步 tell 一次 `Detach`。
   - `Detach` 先于 `Connect` 落地时，owner 留下存活 `connection_idle_timeout` 的墓碑，随后的 `Connect` 回 Busy 而不附着。

   连接摘除的条件：

   | 条件 | 行为 |
   |---|---|
   | owner 侧：来源节点连续缺席 live 集合满一个保持期（`connection_idle_timeout / 3`，至少 1 s），且缺席期间没有收到该连接的任何帧 | owner 摘除 attachment |
   | owner 侧：keepalive 停止超过 `connection_idle_timeout` | owner 摘除 attachment |
   | owner 侧：plugin drain | owner 摘除 attachment |
   | owner 摘除之后 | owner 以接入节点自己的 epoch 回告一条 `Detach` tell；回告丢失时，下一次 keepalive 命中未知 attachment 会再触发一次回告。接入节点收到回告后，recovery 开启时向浏览器推一条 `unavailable` 重挂信号并保持连接，之后的帧不再转发，同样回显该帧 `event_id` 的 `unavailable` 信号后关闭；recovery 关闭时直接关闭该浏览器连接 |
   | 接入侧：owner 离开 live 集合 | 同样等满保持期，期间 owner 回到集合就继续代理，满期仍缺席才向浏览器发 `page_gone` 并关闭连接；握手完成时按当时的 live 集合起算一次，握手期间已离开的 owner 不必等下一次成员变化 |
   | 接入侧：keepalive tell 连续被拒满 `connection_idle_timeout` | 同样按 owner 离开处理：此时 owner 已按 keepalive 停止摘除 attachment，成员视图却可能仍显示它存活 |
   | mesh 单向半开（tell 被接受却送不到） | 不在此判据内 |

   浏览器重连握手后按第 10 节派发 `livecell:realtime-lagged`，page 已失效时拿到重挂信号或 `page_gone`。
3. **上传三段式**：外来节点收到 `POST /_livecell/upload` 时，首先向 owner 节点申请票据（`UploadAuth` 校验 page/CSRF/revision 凭据）；凭据合法后在本机调用 `UploadHandler` 将文件字节写入全集群共享存储；最后向 owner 发起 `UploadCommit` 挂载已上传文件。原始文件字节永不过 mesh，mesh 只传输凭据、票据和摘要。`UploadAuth` 带接入节点生成的 128 位随机 nonce，owner 以它登记票据；票据申请失败或超时（owner 可能已签票而回复未到）、读 body 失败、handler 失败或请求被取消时，接入节点按 nonce 向 owner 发 `UploadRelease` 立即归还票据，owner 回 page 不存在或 4xx 拒绝申请时不发。票据没有到期时刻：慢速 body 与慢 handler 之后的 commit 照常成立；只有 `max_pending_uploads` 或单 page 的 `max_pending_uploads_per_page` 满载时，签发超过 60 s 或所属 page 已回收的票据才被淘汰。淘汰后仍满载是暂时状态，以 Busy 拒绝（HTTP 为带 `Retry-After` 的 503），一个 page 占不满全进程的票据表。
4. **集群扇出**：`broadcast` 与 `broadcast_all` 经 Fabric relay tell 扇出到全部存活节点，各节点在本地内存遍历匹配的 page/session 完成渲染投递；`publish` 只扇出消息，由持有 page 的节点执行 `info` 并渲染（见第 10 节）。跨节点 relay 是尽力而为的 tell，不 ack、不重传。

   `LcRelay` 携带按 `(NodeId, Topic)` 递增的 `seq`，接收侧按 relay header 的发送进程 epoch 与 `seq` 记录每个来源。丢帧与乱序的处理：

   | 条件 | 行为 | 指标或日志 |
   |---|---|---|
   | 发送侧对端 peer credit 耗尽 | 整帧丢弃 | - |
   | 接收侧发现 `seq` 不连续 | 判定发生过丢帧，在本地投递前先补一条 `livecell:realtime-lagged` effect 帧，语义与本机 broadcast lagging 一致 | - |
   | 发送侧序号表满 | 整表清空，被清掉的 topic 从本进程已发出的最大序号续号，同一进程内序号只增不减 | - |
   | 发送节点以同一 NodeId 重启 | epoch 改变，接收侧重置该来源记录并补 lagged | - |
   | 同一 epoch 内不大于已投递序号的帧 | 是被超车的旧帧，放弃投递并同样补 lagged。大载荷的拉取并发进行，序号判定与本地投递串行 | - |
   | 通道满或组装冲突 | 整条丢弃并立即补 `livecell:realtime-lagged`，不等下一条推送，不会出现半份组装 | `kxed_livecell_push_drop_total{reason="channel"}` |
   | owner 回推配额耗尽或某一帧 tell 被拒 | 整条推送丢弃、不再发送剩余分块；下一条推送前先补 lagged，之后没有推送时每 500 ms 重试补发一次直到送出，补发失败不另计 | `kxed_livecell_push_drop_total{reason}` |

   owner 回推的帧携带接入节点 epoch，接入节点校验后才投递。

   分块与暂存：

   - 分块帧在接入节点重组成整条消息后才投递给浏览器。超过内联上限的回复与 relay 同样由 owner 暂存、接入节点分块拉回，只有 200 Inline 回程算作分块。
   - owner 回报暂存条目已过期或任一块拉取失败时，整条按转发失败处理：写命令此时已在 owner 执行，回不带 `Retry-After` 的 409；QUERY 回可重试的 503。
   - 暂存寿命为接入侧拉取总预算加一次 ask timeout。
   - 请求回复与 relay 扇出的暂存各有一份 `livecell.forward.stream_budget_bytes` 预算，未被拉取的扇出不会让首屏与命令回复被拒。
   - 一条 relay 载荷对全部 peer 只暂存一份、只计一次预算，送达的 peer 全部取完或寿命到期后释放，tell 被拒的 peer 不占用该条目。

   回复预算耗尽时，owner 按命令是否已生效回不同信号，接入节点再按收到的信号处理重挂：

   | 条件 | 行为 | 指标或日志 |
   |---|---|---|
   | 首屏 | owner 回收刚挂上的 page 后回 Busy | - |
   | 已执行并记入去重的写命令 | owner 回 HTTP 409（body 为 `livecell reply undelivered`），浏览器据此重挂取回已生效的状态，而不是把它当成执行前被拒而重发 | - |
   | 只读 QUERY | owner 回 Busy | - |
   | 已完成的重挂 | owner 回收新建的 page 后回 Busy | `kxed_livecell_remount_total{outcome="capacity"}` |
   | 接入节点收到重挂的 Busy 或 Draining，或重挂转发确知未送达 | 接入节点在本机重挂 | `outcome="session_forked"` |
   | 重挂转发超时或中断（结果不明） | 接入节点不在本机重挂，回带 `Retry-After` 的 503；浏览器以同一 `event_id` 重发，由 owner 按重挂回放给出同一结果 | 不计 `session_forked` |

   `notification_action` 不广播：按 session token 的 pinned tag 单跳 `ask` 归属节点，session 判 Gone/Unsettled 时直接返回 `SessionNotFound`、不重试、不广播。按收件人寻址的 `notify` 不经 session token，走 relay 扇出，见[第 10 节](#10-通知和-realtime)。

Pinned 放置按精确 `(NodeId, generation)` 查找，不受 `fabric.placement.quorum` 约束（见 [`RESIDENT.md` 第 5 节](RESIDENT.md#5-放置)）。因此放置面 degraded 期间 page 继续可用，而同一页面内发起的 Resident 调用返回 `Unavailable`。

准入闸的覆盖范围按 forward 与 recovery 的组合区分：

| 模式 | 准入闸 | 覆盖范围 |
| --- | --- | --- |
| forward 开启 | 接入节点的准入闸 | `/_livecell` 的全部 POST 与 QUERY 命令（在读取与解析 body、归址判定之前，本机 page 的命令同样计入，来源取请求的 primary 身份）；首屏渲染（在按 cookie 归址之前，不带 cookie 或 cookie 落入 Gone/Unsettled 而在本机 mount 的首屏同样计入）；WebSocket 中继；`POST /_livecell/upload`，名额在字节预留成功后即释放，读 body 与 handler 期间不再计入（见第 4 节上传） |
| forward 关闭 | 一只同参数（`max_in_flight`、`source_requests_per_second`）、同一限流 key 的本机独立闸 | 首屏 GET 只在本机建 page，在 mount 之前经这只闸准入，不带 cookie 的 GET 因此不能不限速地占 page 名额 |
| forward 关闭、recovery 开启 | 同一只本机闸 | 在上一行之外，不带 cookie 的重挂 POST 同样在本机建 page，`/_livecell` 的 POST 命令在读取 body 之前经这只闸准入；QUERY 不计入 |

HTTP 面的并发闸 `try_acquire` 失败直接 503 不排队。WebSocket 中继使用独立的并发额度，取 `max_in_flight` 的一半且至少 1；握手即时判定，逐帧转发时等待并发额度与令牌，等满 `livecell.forward.timeout` 仍拿不到才断开。

按来源限流使用定长 4096 桶的令牌桶，速率为 `source_requests_per_second`，突发为它的 2 倍。限流 key 按哈希落桶，桶数与来源基数无关，因此没有清扫路径，远端可控的字符串也推不高内存；落桶哈希使用每进程随机密钥，攻击者无法离线构造与指定来源同桶的字符串来定向耗尽其配额。

HTTP 面的限流 key 依次取：

| 顺序 | 限流 key |
| --- | --- |
| 1 | SecurityPlugin 在 `security.trusted_proxy.policy = "forwarded_headers"` 下写入请求扩展的 `ClientIp`：按 `security.trusted_proxy.cidrs` 从 `X-Forwarded-For` 右侧跳过各层可信代理，连接对端不在 `cidrs` 里时就是对端，规则见 [SECURITY.md](../SECURITY.md)。没有注册 Security、策略不是 `forwarded_headers` 或转发头取不到时没有这一项，Livecell 不自己读转发头 |
| 2 | 已认证 viewer 的 guard 加 subject |
| 3 | 连接对端 IP |
| 都没有 | 共用一个桶 |

第 1 项与第 3 项的 IP 按同一口径聚合：IPv4 按单个地址，IPv6 按 /64 前缀，IPv4-mapped IPv6 按其 IPv4 地址，同一 /64 换后缀仍落进同一个桶。

配置了集群（N>1）且建好转发器的进程在本进程没有注册 SecurityPlugin 或 `security.trusted_proxy.policy = "unset"` 时，start 期写一条 `category=security` 的 warn：同机反向代理之后所有匿名访客共用代理 IP 与同一份 `source_requests_per_second`。给 Security 写明 `peer` 或 `forwarded_headers` 后不再告警。单进程没有跨节点转发，按来源的转发准入不起作用，不写这条 warn。

身份 key 按 [`AUTH.md`](AUTH.md) 的身份合同带 guard，不同 guard 下的同名 subject 不共用桶；地址与身份使用不同前缀，subject 取值与某个 IP 相同时也不落进该 IP 的桶。请求自带的 page 或 session token 由客户端决定，不参与分桶。部署在 L7 代理之后而 Security 策略不是 `forwarded_headers` 时，匿名请求共享代理 IP 的同一个桶。WebSocket 中继按本机通道号分桶。

命令执行的公平边界：会写状态的命令在 owner 上作为 `livecell-command` 与其他 plugin task 共用 task group 的 1024 个名额（见第 5 节）。本机 POST、本机 WebSocket 连接上的命令帧与经 mesh 转发进来的命令走同一个执行入口，在等页锁之前依次判定每 page 的 `max_queued_commands_per_page` 与每 session 的 `max_queued_commands_per_session`，超出回 Busy、计入 `kxed_livecell_command_busy_reject_total`，被拒命令占用的 task 名额随即归还；QUERY 同样计入这两级队列，但不占 task 名额。这一层在 forward 与 recovery 的四种组合下都生效，保证单个 session 的这些命令占不满 task group，同进程其他 session 的命令仍被接纳。

Remount 不计入这两级队列：它在 owner 上同样占 task 名额，每条至多执行 `command_timeout`，只受上文的准入闸约束（forward 开启时是接入节点的闸，forward 关闭而 recovery 开启时是本机闸；recovery 关闭时没有 Remount），单个来源同时在途的重挂因此约为 `source_requests_per_second × command_timeout` 加令牌桶突发，与一个来源铸造多个 session 的情形同属来源闸的上界。

session 之上没有按来源的在途上限，各模式只多出上文的准入闸：

| 模式 | 经闸的请求 |
| --- | --- |
| forward 开启 | 接入节点的闸覆盖 POST、QUERY、首屏、WebSocket 中继与上传；`max_in_flight` 是全局并发额度，`source_requests_per_second` 只限来源速率 |
| forward 关闭、recovery 开启 | 本机闸覆盖首屏 GET 与 POST 命令，QUERY 不计入 |
| 两者都关闭 | 只有首屏 GET 经本机闸，POST 命令不经任何闸 |

本机 WebSocket 连接上的命令帧在任何模式下都不经闸。一个来源铸造多个 session 只受首屏闸的 `source_requests_per_second` 与 `max_pages` 约束，足够多的 session 合计仍能占满 task group，这时其他命令同样回 Busy，浏览器按 Busy 的重试预算退避，慢命令最迟在 `command_timeout` 结束后归还名额。上传的 handler 另受 `max_in_flight_uploads` 约束（见第 4 节上传）。

### 8.3 状态恢复

`livecell.recovery.max_store_bytes` 与 `livecell.forward.max_pending_uploads` 在 plugin start 期经 `LivecellRuntime::set_host_limits` 注入 engine，分别约束 store 快照体积与待提交上传票据数；票据在 commit 时消费，其余结局由宿主经 `LivecellRuntime::upload_release`（转发上传在 owner 侧为 `upload_release_nonce`）立即归还。

这一层只约束序列化后的快照大小。客户端经 Event 或 Remount 提交的字段路径（如 `a.100000000.b`）在写入 store 之前另受路径级上限约束，三项同时成立才允许写入，否则整条操作拒绝：

| 上限 | 取值 |
| --- | --- |
| 路径段数 | `<= 32` |
| 单个数组下标 | `<= 4095` |
| 按下标估算的全路径可新建元素总量 | `<= 4096` |

判定只看路径本身、不查现有长度、不分配任何内存。`$field.*` 调用的首参是同一种字段路径，`$field.add`、`$field.append`、`$field.toggle`、`$field.remove`、`$field.reorder`、`$field.duplicate` 按 `.` 分段定位目标数组（例如嵌套 Repeater 发出的 `members.@2.phones`，身份段按 7.2 换成条目此刻的位置后再判定），受同样的路径上限约束。段数先于身份解析、锁定比对与数组物化判定，这些逐段计算的成本因此有上界。这道检查排在实际 `Vec`/`Map` 扩容之前，防止一个深下标路径在检查体积上限前就把单条 store 撑到数 GB。

每个 page 的 field store 另有字节上限 `max_field_store_bytes`，按序列化长度加上每条引用绑定条目的长度计账（见 7.1），`$field.add`、`$field.append`、`$field.toggle` 与 `$field.duplicate` 的目标数组最多 4096 项；会越过任一上限的写入在落地前整条拒绝，除写入前已物化、不改变渲染视图的数组外 store 保持原样；Event 的响应带 `resource_limit` command error，Remount 回放越过字节、路径结构或数组条目上限时只丢弃该条（见下文重挂流程）。

优雅下线分三段。

| 阶段 | 行为 |
| --- | --- |
| `begin_drain` 起 | 本机不再建新 page：本地与经 mesh 转发的首屏和重挂得到 Draining（本机 HTTP 为可重试的 503），经 mesh 代理的新 WebSocket 握手同样得到 Draining，已有 page 与已附着的连接照常处理命令和推送。已有 page 的 navigate 命令与事件内导航不再在本机挂载目标页，改回 `Redirect` 整页加载，由负载均衡送到存活节点；事件已提交的写入照常推进 revision 并记入去重，重发同一 `event_id` 只拿回同一个 `Redirect` |
| Mailbox drain 之后 | owner 不再接收转发命令，mesh ask 回 `Closed`，表示请求没有到达 handler：经 mesh 转发的首屏与 Draining 同样回落本机全新 mount；命令在 recovery 开启时由接入节点与 Draining 同样合成 `unavailable` 重挂信号（HTTP 与 WebSocket 代理一致），关闭时 HTTP 回可重试的 503、WebSocket 代理断开连接；owner 回 `Busy` 时 HTTP 仍是可重试的 503 |
| plugin drain | 回收全部远端 attachment，此后代理帧同样得到 Draining：recovery 开启时接入节点先主动推一条 `unavailable` remount 信号，连接保持，之后的帧按 `unavailable` 合成 remount 信号；关闭时断开连接由浏览器重连 |

shutdown 清空 topic 与 session 索引，并发调用各 page 与待释放队列中过期 component 的 `drop_component`，并等待重挂后在命令结束时才开始摘除的旧页释放完毕，每次调用以 `drop_timeout` 为期限，超时计入 `LivecellMetricsSnapshot::drop_timeout_total`。

整个释放窗口是 `ctx.slice(0.25, 500 ms)` 取的子预算（`shutdown_timeout` 的 25%，至少 500 ms，不超过剩余预算），不用到共享 deadline；plugin drain 等在途命令时已为这个窗口与排在后面的 plugin 留出预留（见第 5 节），卡住的命令与卡住的 `drop_component` 都不会让排在后面的 plugin（如关连接池的 SeaORM）失去预算。

窗口结束时仍未完成的 page 放弃、仍在进行的延后摘除被取消（与 page 的释放 future 一样在 `drop_component` 途中丢弃），放弃的 page 数与取消的延后摘除数分别计数、汇总成一条告警，单个 page 的收尾失败（返回错误或 panic）带 page token 告警；这些都与 sweep 的释放失败一样只告警，不让 Livecell 的 shutdown hook 报错，也不改变进程退出码。

当 owner 节点崩溃、优雅下线（drain）或实例被置换时，旧 page 状态随之消失。开启 `livecell.recovery`（默认 `auto`）后，系统由 `Effect::Remount` 驱动 store 快照重挂：

- 当代理节点确认 owner 节点已离线并走完 `gone_grace` 时，返回 `StatusCode::OK` 且携带 `{"kind":"remount","reason":"gone"}` 的 remount 信号；owner 可达但拒绝服务时 `reason` 为 `unavailable`；
- 信号体回显触发命令的 `event_id`。HTTP 转发、WebSocket 代理与本机死 page 三条合成路径都回显，没有触发命令的推送帧不带该字段。浏览器靠它让在途命令失败并复位命令队列；缺了它 remount 命令发不出去；
- 浏览器 runtime 拦截 remount 信号后，抓取当前 DOM 表单脏值并与服务端此前同步的 `data-livecell-store` 快照合并，发起全新的 `remount` 请求。合并结果展开成 `field:` 更新时，对象只在每个键都是普通路径段（非空、不含 `.`、不是 `$ref`、数字键或以 `@` 开头的键）且子路径不超出段数上限时逐键展开，否则与数组一样整值写回；根层无法寻址的键（含 `.`、空串或 `$ref`）不回放。超出条数或字节预算时整个集合一起丢弃、由新组件 state 生效，不会在数组中间留下空条目；指向快照里没有的数组的脏值下标路径单独发送，由服务端按新 page 首屏渲染的集合登记建立数组。带身份段的脏值路径不写进快照数组，单独发送并排在它所在的整份数组之后，由服务端在回放时按身份找条目。回放数组里的引用按 7.1 绑定到新取回的组件 state，绑不上的集合整份丢弃；某条更新会使 store 越过 `max_field_store_bytes`，或路径超出段数、单个下标与可新建元素总量上限时只丢弃这一条，store 保持该条之前的样子、对应字段显示新组件 state，后续放得下的更新照常回放，重挂不因这些上限失败（浏览器原样重发同一份快照只会耗尽重挂预算）。`Remounted::restored` 只计实际写入的更新；
- 新节点重新 `mount` 组件，重挂后恢复表单输入值与页面布局。重挂在 `resume_idle_timeout` 内按 `(旧 page token, event_id)` 幂等回放，重复提交返回同一结果而不新建 page。本机旧 page 仍存活时，只有同一 viewer 且携带同一 session cookie 的重挂才摘除它并复用它的容量名额，缺 cookie 的请求只新建自己的 page；
- `livecell.forward` 关闭而 `livecell.recovery` 开启时，`ClientKind::Remount` 的 POST 直接走本地重挂并返回 morph，不会再回一条 remount 信号。
- 一次重挂进行中时，后到的重挂请求（上传 Gone、revision 分叉、另一条 remount 信号）不另起一次，等待同一次重挂的结论；重挂在抓取表单态阶段抛错时按一次失败计入预算，命令泵恢复。

服务端 store 快照超过 `livecell.recovery.max_store_bytes` 时 page region 带 `data-livecell-store-truncated`。浏览器消费该标记：超预算时派发 `livecell:restore-truncated`，detail 为 `{paths, store}`；`livecell:remounted` 的 detail 为 `{restored, truncated, store}`。

字段可以用 `.sensitive()` 标记为敏感、用 `.restorable()` 撤销该标记。`TextInput::password()` 默认敏感：值不进 `data-livecell-store` 快照，控件也不带 `data-livecell-restore`，因此重挂后该字段为空；非 live 的敏感字段仍带 `data-livecell-bind`，值照常随动作批次提交。需要旧行为的调用方在 `.password()` 之后显式接 `.restorable()`。

#### 恢复范围

| 类别 | 项目 | 行为与原因 |
| :--- | :--- | :--- |
| **能保** | 表单已输入字段（field_store） | 服务端实时回显 store 快照，重挂时合并回组件 schema 字段；标记 `.sensitive()` 的字段除外 |
| **能保** | 客户端 DOM 脏值与未防抖输入 | 浏览器 `captureFormState` 在重挂前抓取 pending 键入优先覆盖 |
| **能保** | 页面 URL、路由与 Query | 浏览器携带当前页面真实 path 发起 remount 请求 |
| **不能保** | Rust 组件 struct 私有内存字段 | 纯内存字段未持久化，重挂时执行全新 `mount` 重新初始化 |
| **不能保** | Alpine 局部前端态 | 纯前端 UI 状态（如 `x-data="{open:true}"` 模态框展开状态）重置为初始 DOM 默认值 |
| **不能保** | 进行中的大文件上传流进度 | 重挂中止在途上传；`request.upload` 在重挂结束后对新 page 从头重传一次，进度重新计算 |
| **不能保** | `.sensitive()` 字段与 `password()` 输入 | 值不进 store 快照，重挂后为空；显式 `.restorable()` 可换回可恢复行为 |
| **不能保** | 已退役的 event id 去重环 | 实例重建后拥有全新的去重 ring，不追溯历史 event id |
| **不能保** | 节点崩溃瞬间网络中断的未送达通知 | 随旧进程 session mailbox 丢失 |

上传凭据已签发、但提交时目标 page 已消失或票据已被淘汰，返回 HTTP 409 `UploadRaced`：此时字节已写入存储，文件交给 `on_discard`，浏览器不自动重传。签发票据之前发现 page 已回收时，recovery 开启返回 200 加 remount 信号，关闭返回 HTTP 404 且 body 顶层 `code` 为 `page_gone`；浏览器把两者都当作 page 失效，重挂后对新 page 重传一次。

page 与 Resident 实体是两套独立归属：page 归属由铸造进程的 pinned tag 决定，与 Resident 的 HRW 归属互不相关，两者之间没有任何集成信号。Resident 实体迁移不会向持有相关 page 的进程发出任何通知，页面感知实体不可用的唯一途径是调用 `ResidentRef` 返回的 `ResidentCallError::Unavailable`；业务应把这个错误翻译成一次显式的 UI 重试或重挂提示，不能假定 page 会自动跟随实体迁移刷新。

### 8.4 部署硬约束

1. **共享存储**：`UploadHandler` 必须写入全集群可读位置（如 S3/OSS 对象存储、NFS/EFS 共享卷或集中数据库），禁止写入单机临时目录。`kxed-plugin-livecell` 的 `object-store` feature（facade `livecell-object-store`）提供现成的 `ObjectStoreUploads`：`LivecellPlugin::with_object_store_uploads()` 复用已注册的 `ObjectStorePlugin` 的 S3 兼容连接（`KXED__OBJECT_STORE__S3__*`，没有注册它时启动失败），前缀与超时取 `livecell.uploads.prefix` 和 `livecell.uploads.timeout`，对象 key 为 `<prefix>/<page>/<uuid>-<清洗后的名字>`，以 `PutMode::Create` 写入，存储超时或 5xx 回带 `Retry-After` 的 503；缺省存储是带 `mirror_to` 的 disk 而镜像写失败时回 500，`code` 是 `object_store_mirror_failed`，浏览器不重发，主存储上刚写的对象（直传回报还有暂存对象）随即删除，见[镜像](../plugins/object-store/README.md#镜像)。

   写入（直传回报是复制）超时回 503 时请求已经发给存储，存储恢复后它照样会落盘，留下没有 token 指向的对象。所以超时只结束这次请求，原请求交给登记为 `livecell-upload-late-write` 的 managed task 继续等结局：至多等 10 倍 `livecell.uploads.timeout`，plugin drain 开始后至多再等一个 `livecell.uploads.timeout`，然后按 key 删除一次（删除幂等，对象不在也算完成）。迟到落盘并被删掉时记一条 info，删除失败或超时记 warn，日志带对象 key。同时接管的写入至多 `max_in_flight_uploads` 个，每个仍持有这次上传的字节；名额用尽、task group 已停止接纳，或进程在删除前退出（drain 窗口耗尽时 task 被中止）时只记 warn，迟到的对象留在 `<prefix>/<page>/` 下。它与已提交的文件同前缀，bucket 生命周期规则区分不了，由应用的存储回收策略按业务记录里的 token 对账删除。不经 `with_object_store_uploads()`、用 `ObjectStoreUploads::new` 直接构造的实例没有 plugin task group，同样的等待与删除跑在当前 Tokio runtime 的普通 task 上，至多 128 个，停机不等它们。直传回报在复制之后、返回 token 之前失败时（读不到最终对象或大小不符），最终对象同样删除，暂存对象已删，浏览器无从再回报。

   返回给浏览器的 token 是 `<对象 key>/<64 位 hex MAC>`：MAC 由 `kxed_livecell::UploadTokenKey` 计算，是 BLAKE3 keyed hash；密钥缺省从 `app.key` 按用途 `livecell upload token` 派生，显式写 `livecell.uploads.token_key`（与 `app.key` 同一写法，标准 base64，可带 `base64:` 前缀，解码后至少 32 字节）时只用它，两者都没有或显式值过短时 `config check` 预检（注册了开启 `with_object_store_uploads()` 的实例时）与 build 同样失败。MAC 覆盖对象 key 与上传 viewer 的租户（没有租户的 viewer 共用一个范围）。`get(token, viewer)`、`signed_url(token, viewer, ttl)`、上传失败时的删除以及 `accepts(token, viewer)` 都先验 MAC 再核对前缀，未签名、被改动或其他租户的 token 一律按 404 处理，因此只拿到对象 key（例如预签名 URL 的路径部分）的人读不出、也贴不进别的租户的文件。token 不绑定 subject 与 page：同租户的其他用户编辑同一条记录时原 token 仍然有效。

   密钥必须全集群一致且跨重启不变。签发只用当前密钥，校验依次尝试当前与旧密钥（`UploadTokenKey::with_previous`）：派生密钥的旧值来自 `app.previous_keys`，显式值的旧值写 `livecell.uploads.previous_token_keys`；旧 key 删掉后它签发的 token 按 404 处理。token 存在业务记录里，框架找不到也改不了它们，所以只要还有记录引用旧 key 签发的文件，就把旧 key 留在列表里。

   框架不提供上传文件的下载路由；`get` 只返回字节，存下的 `content_type` 是 host 按内容前 8 KiB 判定的类型（`kxed_core::detect_mime`，与 `Multipart::next_part` 同一判定），不是浏览器申报的 `X-Kxed-Upload-Type`，判定结果可以是 `text/html`。应用自建同源下载 handler 时必须带 `Content-Disposition: attachment`，Content-Type 取服务端按实际字节判定的白名单类型或 `application/octet-stream`（不回放存下的 `content_type`），并带 `X-Content-Type-Options: nosniff`；否则用户上传的 `text/html` 或 SVG 会在应用源下渲染，没有注册 SecurityPlugin 的部署（缺全站 CSP 与 nosniff）上就是存储型 XSS。需要浏览器内联预览时改用 `signed_url`，让浏览器从独立的存储域名读取：它签进 `response-content-disposition=attachment`，直接打开 URL 时下载而不在存储域名下渲染，`<img>` 这类子资源照常加载；签名器因此要支持 `signed_url_opts` 的附加查询参数，S3 支持，只实现 `signed_url` 的自建签名器返回 500。

   开了 `livecell-object-store` 时不必手写这些响应头：上传对象与 `ctx.object_store()?` 在同一个存储里。handler 用 `ctx.livecell_uploads()?` 取到 `ObjectStoreUploads` 实例，先用 `accepts(token, viewer)` 核对 token 属于这个 viewer 的租户，再取 token 最后一个 `/` 之前的部分作对象 key，交给 `download(&ObjectPath::from(key), filename, &headers)` 作附件下发，或交给 `inline(&ObjectPath::from(key), &file.content_type, &headers)` 只对白名单类型内联显示；两者自带 `attachment`、`nosniff`、CSP `sandbox` 与单段 `Range`，见 [object-store README 的下载与内联显示](../plugins/object-store/README.md#下载与内联显示)。只用自定义 `UploadHandler` 时按上一段自建 handler。

2. **集群容量上限**：集群节点数与滚动升级 `maxSurge` 之和不得超过 32，符合 Fabric `MAX_NODES` 容量约束。`KIND_PLUGIN_SESSION` 路由头的 `version`（`LC_VERSION`）当前为 6，接收方拒绝其他版本，不同版本的节点不能混跑，滚动升级期间跨版本的转发帧由接收方拒绝。
3. **能力要求**：启用 Livecell 转发的进程必须具有 `PUBLIC_CONNECTIONS` capability（`server.public.enabled: true`），否则启动失败。
4. **页面 CSP**：Livecell router 与 Fly 账户 router 下发 `livecell.content_security_policy`，默认值是 `kxed_livecell::REQUIRED_CSP`：`default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'`。这个头只在响应还没有 CSP 时写入，handler 自己设的值优先；SecurityPlugin 的全站 `security.headers.content_security_policy`（默认 `default-src 'none'`）同样只补缺，不覆盖页面策略。build 期按 CSP3 回落链取生效值，下列任一成立时启动失败：
   - 封死 Livecell：`script-src`、`style-src`、`connect-src` 的生效值是 `'none'`，或 style 按 `style-src-elem` 与 `style-src-attr` 两条回落链取到的值没有真正放行 `'unsafe-inline'`。同一 directive 带 `'nonce-'` 或 `'sha256-'`、`'sha384-'`、`'sha512-'` 时 `'unsafe-inline'` 失效，按缺失报 `style-src ('unsafe-inline')`。
   - 放得过宽：`script-src-elem` 或 `script-src-attr` 的回落链生效值含 `'unsafe-eval'`、`'unsafe-inline'`、`*`、`data:`、`blob:`、`http:`、`https:` 或 host 为 `*` 的来源（`https://*`、`*:443`），或两条链都取不到值；策略里缺 `base-uri` 或 `frame-ancestors`。`https://*.example.com` 这类子域通配不算过宽。
   - `script-src` 只需 `'self'`，style 保留 `'unsafe-inline'` 的依据见 [`SECURITY.md`](../SECURITY.md)。CSP Level 3 下 `connect-src 'self'` 覆盖同源的 `ws:` 与 `wss:`；运维写更宽的 `connect-src` 不会被拒绝。`form-action` 不回落 `default-src`，默认值单独收窄到 `'self'`，Fly 账户表单都提交回本站；自定义策略缺 `form-action` 不判过宽。
   - 与官方 SecurityPlugin 同时装载时，`security.max_body_bytes` 必须不小于 Livecell 的 `max_upload_bytes`。注册了 `SecurityPlugin`（含 `App::plugins_with` 闭包返回的与 `App::declare_plugin` 声明的）时按 `security` section 的生效值判定，运维没有显式写 `security` 段时也覆盖默认值；判定在 `LivecellPlugin::check_config` 中，build 与 `config check` 预检共用；上传上限是实例的构造参数，预检只在注册了 `LivecellPlugin` 实例时拒绝，`LivecellPlugin` 由 `App::plugins_with` 的闭包构造或只经 `App::declare_plugin::<LivecellPlugin>()` 声明时由 build 判定。两个 plugin 的默认值相同（都是 2097152），同时用默认值时直接通过。
   - 核心 `server.http.max_body_bytes`（默认 2MiB）对全部路由生效，同样约束上传请求体。它小于 `max_upload_bytes` 时 `LivecellPlugin` 在 build 失败，注册了实例时 `config check` 预检同样拒绝（结论见 [配置预检](CONFIGURATION.md#配置预检)），错误只写这两个键名，不写取值。该校验读 `ProcessLocalProbe::http_body_limit`：build 期取 facade 以 framework state 注入的 `kxed_core::HttpBodyLimit`，预检取同一份配置算出的值；host 没有注入时不校验。
   - 框架不自动取两者较大值：transport 在 plugin 启动前已经按这个值固定，放大它会让全部路由接受更大的请求体，这个决定留给运维。需要上传超过 2MiB 的文件时，同时调大 `LivecellLimits::max_upload_bytes` 与 `server.http.max_body_bytes`，装载 SecurityPlugin 时再调大 `security.max_body_bytes`。
5. **共享密钥**：`fabric.psk` 保护 mesh 成员资格与节点间流量，不给浏览器持有的 page token 提供完整性；Livecell 的伪造边界见 8.1 节。

部署时逐项核对的动作清单（Fabric 加密与 seeds、共享 session 与认证存储、上传与资产目录、代理设置）见 [Livecell 多进程](../deploy/README.md#livecell-多进程)。

## 9. 安全合同

- WebSocket upgrade 和每个 HTTP request 都经过 kxed Security、Session、Authentication 和 Authorization pipeline。
- WebSocket identity 在 upgrade 时固定并存入 connection context，不能从 client frame 声明或替换；首帧的 `guard` 只在 upgrade 已认证的身份之间选择。
- private topic subscription 由 server policy 使用 connection identity 判定；topic 字符串本身不是授权证明。policy 是 `TopicAuthorizer`，见第 10 节「topic 授权」。
- POST event 验证 CSRF；WebSocket handshake 绑定同一 session 和 CSRF proof，重连重新验证。connection 与 csrf 用 `subtle` 做常量时间比较，两项都比完再合并结果，耗时不随公共前缀长度变化。
- navigate、remount、event、query 与上传按页面路径重新裁决授权，规则见第 4 节。
- N>1 时 owner 对转发来的已认证 viewer 按本机 `AuthGuards` 复核 guard、subject、tenant 与认证记录 ID，首屏渲染、WebSocket 接入、命令、上传授权与上传提交在执行前检查，不符回 `Unauthorized`，认证存储故障回 `Busy`。只接受 JWT 的 guard 没有记录可查，这时依赖 Fabric 准入保证转发头来自经 PSK Noise 握手的 mesh 成员。
- 入站 relay 帧按不可信输入准入：来源必须是存活的非本机成员；effect 只限服务端主动推送的 morph、event、custom、redirect、navigate、append 与列表差量的两种，并按本机限额复核；携带的资产 descriptor 必须与本机注册的同 key 源逐字节一致。morph、append 与 stream_insert 的 HTML 还要通过结构检查：含 `script`、`base`、`meta`、`link`、`iframe`、`object`、`embed` 元素，`on*` 内联事件属性，`srcdoc`，`href`、`src`、`action`、`formaction`、`xlink:href`、`data` 里的 `javascript:` 或 `vbscript:` URL，`attributeName` 指向 `href`、`xlink:href`、事件属性或含 `&` 的 `animate`/`set`，Alpine 的 `:href`、`x-bind:on*` 等绑定到脚本属性的写法、不带目标的 `x-bind` 与 `x-html`，以及注释、声明、未闭合标签和 raw text 元素内的 `<` 都会被拒绝，因此 N>1 下 relay 的 morph 不能带 iframe、object、embed、link 与 meta。任一不符时整帧拒绝，计入 `kxed_livecell_relay_total{target,outcome="rejected"}`。持有集群 PSK 的成员因此不能借 relay 向别的进程的页面注入脚本资产或任意 effect。
- 页面 CSP 的 `script-src` 只需 `'self'`：Alpine 是 CSP 构建，不求值字符串，页面没有内联脚本，`Document::to_html` 不注入任何内联脚本。模板表达式限于 Alpine CSP 子集，防线仍是服务端类型化 HTML 统一转义属性与文本。
- event payload、component id、page id、revision、URL、redirect 和 notification action 全部不可信。
- upload field、文件名、浏览器申报的 content type、字节长度、字段值里的 token 和存储 handler 返回值全部不可信；host 交给 `UploadHandler` 的 `UploadRequest::content_type` 已按内容前 8 KiB 判定（`kxed_core::detect_mime`），`accept` 只是浏览器提示，业务允许类型由 `UploadHandler` 按这个判定值检查。字段值里的 token 由浏览器写回，handler 要签发可验证的 token，读取前按当前 viewer 验证，见第 8 节「共享存储」与 `UploadTokenKey`。
- client 不能用新 `event_id` 猜测性重试 action；POST response-loss recovery 只能重放相同 `event_id` 和原始 message，browser runtime 在 8 s command timeout 后最多重放一次，server deduplication 返回原 outcome 而不重复执行业务副作用。POST 收到 HTTP 错误状态时，只有 429 与带 `Retry-After` 的 503 表示服务端在执行前拒绝，runtime 对这两种做最多两次有界抖动重试，每次等待取本地退避与响应 `Retry-After`（秒数或 HTTP 日期，封顶 5 s）的较大值，醒来时刻越过自本次发送（首发或超时重放）起的 8 s 命令期限就不再等待、直接让命令失败；WebSocket 命令收到 `busy` 回执时按同一本地退避在原连接上重发，至多两次，剩余命令预算容不下退避加服务端再等一轮 `command_timeout` 时不再重发、直接让命令失败，不等超时计时器到期把连接当半开 socket 改走 POST；退避中的命令被 command timeout、重放或 transport 停止取消时，醒来不再重发；服务端的满载、drain、归址不可用、命令与 mount 超时、组件声明的依赖不可用、导航授权后端不可用和页面 guard 的认证存储不可用都以带 `Retry-After` 的 503 回复；其他 5xx 与 408 可能发生在 handler 已写出副作用之后，直接让命令失败，不重发。
- error response 不泄露 snapshot secret、CSRF、session id、Identity metadata 或业务 payload。
- 多租户部署下，框架只在路径授权这一层做租户隔离，数据隔离由 service 在每条查询与每次写入里表达，见 [Fly 租户合同](FLY.md#租户与页面恢复)。
- `Link` 组件的 href 只接受相对路径与 `http`/`https` scheme（与 `Effect::Redirect`/`Effect::Navigate` 复用同一校验）；`javascript:`、`data:`、`vbscript:` 等其他 scheme 被拒绝，渲染为 `href="#"` 并带 `aria-disabled="true"`，不再输出 `data-livecell-navigate`。属性转义单独防 breakout，不防已转义字符串本身是可执行 scheme，两者是互补的两道闸。应用自己用 typed `href`、`src`、`action` setter 写不可信 URL 时要先经 `kxed_livecell::url::is_safe_href` 判定，见第 3 节。

## 10. 通知和 realtime

会话通知的记录和分发属于 session，可见性按来源分两种。组件 `event` 与 `info` 里的 `ctx.notify` 是对本次操作的反馈，只挂在发起它的 page 上：随本次响应显示，同一 session 里其他已打开的标签页收不到推送，重连时也看不到。按收件人寻址的 `notify`（见[事件之外通知用户](#事件之外通知用户)）挂到产生时该会话已经打开的全部 page，并推给其中在线的 page。新开的并行 page 不追溯继承旧通知；站内导航也不会把旧 page 已显示的 toast 迁移到 new page，old page 从可见集合移除后，无其他可见 page 的旧通知会被清理。handler 在同一个成功 navigation event 中产生的新通知由 server 挂到 new page，并随导航响应显示。导航后的 new page 继续属于同一 session，仍会收到之后按收件人产生的通知。关闭和已读是结构化、经过验证的 call。

page 在 mount 声明 topic subscription，底座在认证后授权。显式 page drop、page lease expiry 和 plugin shutdown 释放订阅，drain 期间仍在服务的 page 保留订阅并照常接收推送；瞬时 WebSocket 断线只在有界的 resume 闲置期限 `resume_idle_timeout` 内保留对应 server page。reconnect 必须重新验证同一 identity、CSRF、revision 和服务端保存的 topic，不能盲信 client 提交的 topic 集合。

### topic 授权

page 的 topic 由 `TopicAuthorizer` 判定。它收 async 闭包 `|viewer: Viewer, topic: String| async move { Ok::<bool, LiveError>(..) }`，可以查库；mount 时与每次 WebSocket connect（含断线后的重连）都 await 它，page 的全部 topic 放行才算通过。connect 在比对 connection 与 CSRF 之后、取页锁之前 await 它，回调查库期间同一 page 的命令照常执行。回调返回 `Err`、panic，或超过期限（mount 是 mount 的期限，connect 是 `command_timeout`）都按拒绝处理，mount 回 403，connect 回 `Unauthorized`。

| 应用的装配 | 判定规则 |
| --- | --- |
| `LivecellPlugin::with_topic_authorizer(TopicAuthorizer::new(..))` | 应用给的回调 |
| 没有给 authorizer，登记了 `App::channel` 规则 | `App::channel` 的规则表，与 `Ws::subscribe`、`Sse::from_topic` 同一结论；没有规则匹配的 topic 拒绝。facade 同时开 `livecell-fly` 与 `notify` 时表里另有 Fly 通知中心只放行本人的规则，见 [FLY 的通知中心](FLY.md#通知中心) |
| 两者都没有 | engine 缺省规则：`private:` 开头的 topic 要求已认证 viewer，其余放行 |

桥接到规则表时，plugin 按 viewer 的 guard、subject、tenant 与认证记录 ID 重建 `Identity`（`scheme` 是 `livecell`，没有 metadata）交给规则回调，规则里 `ctx.require_identity()` 读到它；凭据是否仍有效由 connect 的身份复查负责，不在规则里重读认证存储。规则返回 403、401 时拒绝，返回 5xx 时同样拒绝并写 warn。N>1 时 mount 与 connect 都在 page 所在进程执行，那里只有转发来的 viewer，所以两种部署的结论相同。

session push channel 的容量是 `notification_channel_capacity` 条且 `max_session_push_bytes` 字节，消费落后或字节预算已满时 adapter 向该连接投递 `livecell:realtime-lagged` client event 而不是静默丢弃。推送只经 WebSocket 投递、不补发，断开期间的推送丢失。

| 条件 | 浏览器行为 |
| --- | --- |
| 重连握手完成 | 派发一次 `livecell:realtime-lagged` |
| 网络恢复（`online`），连接已就绪 | 按断线弃掉重连，握手后派发 `livecell:realtime-lagged` |
| 回到可见，已就绪连接没有在途命令（WebSocket、POST 与 QUERY 都算） | 发探活帧，8 s 内没有任何服务端帧同样弃掉重连，握手后派发 `livecell:realtime-lagged` |

页面一直可见且没有 `online` 时，空闲连接在网络黑洞下半开，要等下一条命令 8 s 未收到确认才回落 POST 并重连。推送不推进 page revision，其 revision 只是投递时的戳：跨节点代理可能把推送排在更新 revision 的命令回程之后写出，浏览器照常应用这类推送而不回退 revision。

`broadcast`、`realtime`、`broadcast_all`、`publish` 与 `notify` 按 mount 时建立的 topic 索引定位目标，不等待任何 page 锁，component handler 可以直接调用，包括向自己订阅的 topic 推送；`handle`、`handle_encoded`、`handle_decoded`、`drop_page` 与 `shutdown` 会等待 page 锁，不能在 handler 里对自身 page 调用。

topic 消息转换为核心可消费的结果：

- `morph`：`LivecellRuntime::realtime` 接收 `Html` 并更新指定 realtime region，同时交付该 HTML 登记的动态 assets；
- notification：先以 `kxed_livecell::NotificationRecord`（`kxed_plugin_livecell` 与 `kxed::plugins::livecell` 再导出同一类型）写入 session mailbox，由可替换的 Rust `NotificationRenderer` 以 `&[NotificationRecord]` 生成 `Html`（`NotificationRenderer::new_localized` 的回调另外收到目标 page 的 `Language`，带着 mount 时协商出的 locale 与应用目录，`NotificationRenderer::new` 的回调不关心语言；默认 renderer 的条目根元素写 `data-livecell-click="$notifications.read"`，关闭键写 `data-livecell-click="$notifications.close"`，两者都带 `data-livecell-params='[{"id":"..."}]'`，不用 Alpine 表达式），`LivecellRuntime::notify_viewer` 返回本进程写入的会话数；SDUI 的 `Notification` 是另一个类型，是构造富通知的 builder，再把 markup 和动态 assets 作为一次 `morph` delivery 投递；renderer 只在该 session 自己的通知锁内运行，同一 session 的通知按提交顺序投递，慢 renderer 不阻塞其他 session 的 connect、通知与推送；
- `event`：向 Alpine/browser 派发受限 client event。

`LivecellRuntime::publish(topic, name, payload)` 发的是消息而不是渲染好的 HTML：每个订阅该 topic 的 page 在自己的页锁内、以 mount 时的 viewer 执行 `LiveComponent::info(&TopicMessage, &mut EventCtx)`，再按 `EventCtx` 的结论整页渲染（默认）、`patch` 局部更新或 `skip_render`，结果只经该 page 的 WebSocket 送达。`TopicMessage` 带 `topic`、`name` 与 JSON `payload`，`is(name)` 判断消息名，`decode::<T>()` 取回发布方的类型。

| 规则 | 行为 |
| --- | --- |
| 返回值 | 本进程内排进处理队列的订阅 page 数。`info` 在后台执行，`publish` 不等它完成，handler 与 `info` 里也可以向本页订阅的 topic 发布，本页的处理排在当前命令释放页锁之后 |
| 顺序 | 同一 page 按 `publish` 的调用顺序处理，与浏览器命令排同一个页锁队列；跨节点不保证顺序 |
| 排队上限 | 占用 `max_queued_commands_per_page` 与 `max_queued_commands_per_session` 的名额，满载时这条消息对该 page 丢弃，计入 `LivecellMetricsSnapshot::command_busy_reject_total` |
| 期限 | 等锁与执行共用 `command_timeout`。拿到锁时余量不足一半则不执行，计入 `command_lock_timeout_total`；执行超时或 panic 时摘除 page，与命令相同 |
| 授权 | 执行前按 mount 路径复查导航授权，明确拒绝时摘除该 page；`info` 返回 `LiveError::forbidden` 同样只摘除该 page，其余订阅者照常收到 |
| 其他错误 | `info` 返回其余类别的错误时 page 保持原状、不渲染，字段写入作废；公开类别记 debug，依赖故障与内部错误按窗口合并成 warn |
| revision | 不推进 page revision，浏览器在途命令不因此冲突。整页渲染送达前若有命令推进过 revision，按送达时的状态重新渲染再发出，不会盖掉命令之后的页面 |
| 输出 | `effect`、`morph`、`patch`、`notify` 与 `write_field` 生效；`navigate`、`dispatch` 与 `add_error` 只属于命令回执，在 `info` 里被丢弃，换页用 `redirect` |
| 大小 | `topic`、`name` 与序列化后的 `payload` 合计不超过 `MAX_TOPIC_MESSAGE_BYTES`（32 KiB），超出时返回 `RuntimeError::ResourceLimit`，本机与集群都不投递 |
| 空 topic | 返回 `RuntimeError::InvalidMessage`：空 topic 只属于下文 `load_async` 交给本页的结果，宿主据此认出它们 |
| 没有实现 `info` 的页面 | 收到消息时什么也不做，不重渲染 |
| WebSocket 断开、page 仍在 `resume_idle_timeout` 内 | `info` 照常执行、组件状态已变，渲染与推送一样随断线丢失，`connect` 不补发，浏览器页面到下一条命令的整页渲染或下一次 `publish` 才追上 |

N>1 时 `publish` 在本机分发之后，经 relay tell 把消息本身发给其余存活节点，接收节点调 `LivecellRuntime::publish_relayed` 只在本机分发、不再扇出，渲染始终发生在持有 page 的节点上，同一份按某个 viewer 渲染的 HTML 不会离开本机。发送与投递计入 `kxed_livecell_relay_total{target="topic"}`；tell 尽力而为，丢失的消息不补发；新旧节点混跑时旧节点按畸形帧丢弃这类 relay。

`#[on]` 订阅把业务 Event 变成页面刷新时写 `ctx.livecell()?.publish(topic, name, payload).await?`：默认订阅只在一个进程执行，集群扇出把消息带到其余节点。

在 N>1 集群下，`broadcast`、`broadcast_all` 与 `notify` 经 Fabric relay tell 扇出到全部存活节点并在各节点本地内存遍历投递；`notification_action` 按 session token 的 pinned tag 单跳 `ask` 归属节点，不广播，session 判 Gone/Unsettled 时直接返回 `SessionNotFound`。

### mount 期异步加载

慢数据不拖住首屏时，在 `mount` 里写 `ctx.load_async(key, future)`，首屏按加载态渲染，future 在后台执行。future 的输出要实现 `Serialize`；完成后 runtime 把它序列化成 `TopicMessage { topic: "", name: key, payload }`，交给本页的 `info`。`Remount` 下不登记加载，同一段 `mount` 要在重挂时直接取完，否则页面停在加载态：

<!-- 不编译：组件方法片段，orders 是应用的 service -->
```rust,ignore
async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
    let orders = self.orders.clone();
    let viewer = ctx.viewer().clone();
    if ctx.reason() == MountReason::Remount {
        self.summary = Some(orders.summary(&viewer).await.ok());
        return Ok(());
    }
    ctx.load_async("summary", async move { orders.summary(&viewer).await.ok() });
    Ok(())
}

async fn info(&mut self, message: &TopicMessage, _ctx: &mut EventCtx<'_>) -> LiveResult {
    if message.is("summary") {
        self.summary = Some(message.decode()?);
    }
    Ok(())
}
```

| 规则 | 行为 |
| --- | --- |
| 首屏 | 不等 future，`mount` 返回后照常渲染、登记 page；future 在 page 登记之后才开始执行 |
| 交付 | 只投给登记它的那一页，不经 topic 索引、不扇出到其余节点。完成的结果先进本页的收件箱，由一个任务等到页锁后把已到的全部结果按到达顺序逐条交给 `info`，整批只渲染一次；不占 `max_queued_commands_per_page` 与 `max_queued_commands_per_session` 的名额，等锁不设期限，同时到达的一批不会因排队被丢 |
| 执行 | 每条 `info` 从开始执行起有 `command_timeout`，超时或 panic 时摘除 page；授权复查、错误与输出规则同 `publish` 的表，复查每批做一次 |
| 失败 | future 的结果由应用自己表达，取数失败写进输出类型（如 `Result` 或 `Option`）。结果没能交给 `info` 时（输出序列化失败、future panic、页面授权复查暂时失败）记 warn 或 error，页面保持原状，条数计入 `kxed_livecell_async_load_drop_total`（快照字段 `async_load_drop_total`） |
| 同一个 key | 只采用最后一次登记，先登记的 future 在登记被替换时丢弃，不会执行 |
| 取消 | 页面摘除（`drop`、闲置到期、导航离开、shutdown）时尚未完成的 future 被丢弃 |
| `MountReason` | 只在 `Initial` 与 `Navigate` 生效；`Remount` 下不登记，future 直接丢弃，重挂需要数据时照上面的示例在 `mount` 里按 `ctx.reason()` 直接 `await` |
| 完成时这一页没有 WebSocket 连接（首屏还没握手，或断线重连中） | 渲染结果随这一页下一次 `connect` 的回执作为 morph 送达，不随断线丢失；有连接时走推送 |
| 经 `Navigate` 进入、在导航命令回复之前完成 | 连接在命令执行期间不取推送，切到新页面后再取，结果作为推送送达；本机连接与经跨节点代理的连接相同。整页推送送达后这一页不再记作待补发，之后断线重连的 `connect` 回执不重复带这次渲染 |
| revision | 与 `publish` 相同，不推进 page revision |

### 在 handler 与 Task 里投递

handler、Task、`#[on]` 订阅与命令里的 `ctx.livecell()?` 返回句柄 `Livecell`，只有下表的方法，错误都已是 `AppErr`，直接 `?`。按用户投递收 `Uid`、按 topic 投递收 topic，与 `ctx.push(uid, event)`、`ctx.broadcast(topic, event)` 的寻址一致，把 uid 当 topic 传错时编译不过，不会投给 0 个页面。句柄不解引用到 `LivecellRuntime`；组件与 plugin 要用返回 `RuntimeError` 的完整面（`realtime`、`notification_action`、`notify_viewer`）时取 `ctx.require_state::<LivecellRuntime>()?`，错误写 `.map_err(runtime_error_of)?`。`LivecellRuntime` 上同名的 `broadcast`、`broadcast_all`、`publish` 与 `language` 寻址、参数和同步异步都与句柄相同，错误是 `RuntimeError` 而不是 `AppErr`；runtime 上按 viewer 投通知的方法叫 `notify_viewer(&viewer, notice)`，收 `Viewer` 而不是 `Uid`。

| 句柄方法 | 投给 | 形状 |
| --- | --- | --- |
| `notify(uid, notice)` | 这个登录用户的全部会话，见[事件之外通知用户](#事件之外通知用户) | `async`，`.await?` |
| `broadcast(topic, effect)` | 订阅这个 topic 的全部 page | `async`，`.await?` |
| `broadcast_all(effect)` | 本集群此刻打开的全部 page，不按 topic 也不按用户筛选 | 同步，直接 `?` |
| `publish(topic, name, payload)` | 订阅这个 topic 的每个 page 执行 `info` 后重渲染 | `async`，`.await?` |
| `language(locale)` | 不投递，返回页面之外的界面语言，见[页面之外的界面语言](#页面之外的界面语言) | 同步，不返回错误 |

返回值都只数本进程，N>1 时其余节点各自投递、不计入。句柄与 runtime 上都没有按用户投递 effect 的 `push`：engine 只按 topic 或全部 page 扇出 effect，给一个用户的页面推更新时让页面订阅该用户的 topic 再 `broadcast`；`push` 这个名字只属于 core 的 `ctx.push(uid, event)`。

### 事件之外通知用户

事件里写 `ctx.notify(level, message)`，SDUI 富通知写 `notification.send(ctx)`，通知随本次响应只显示在发起它的 page 上。事件之外给用户弹通知只有一种写法：handler、Task、`#[on]` 订阅与命令里写 `ctx.livecell()?.notify(to, notice).await?`，`to` 是收件人的 `Uid`，`notice` 是 `(level, message)` 或 SDUI 的 `&Notification`（两者都转成 `LiveNotice`）。`notify` 的错误已经是 `AppErr`，直接 `?`。同一个 `Uid` 值也直接交给 notify plugin 的站内信 `ctx.notify(&to, n)`，两处不必各拼一个收件人。同名的 `ctx.notify(..)` 在组件事件里是这里的会话通知，在 handler 里是 notify plugin 的站内信，几个 `notify` 的区别见 [GLOSSARY 的 notify 多义词](GLOSSARY.md#notify)。

<!-- 不编译：三行取自 handler 与 Task 的方法体，完整可运行的写法在 crates/kxed/tests/integration/livecell_notify.rs 与 examples/livecell-cluster -->
```rust,ignore
// handler：登录身份就是收件人。
ctx.livecell()?.notify(identity.uid(), ("success", "Saved")).await?;
// Task 与订阅里没有请求身份：guard 取 auth.default_guard，不写死名字。
ctx.livecell()?.notify(Uid::of(&ctx.default_guard()?, &self.user), ("success", "Export ready")).await?;
// SDUI 富通知：与事件里的 send(ctx) 是同一个值。
ctx.livecell()?.notify(identity.uid(), &Notification::success("Export ready").body("3 files")).await?;
```

| 规则 | 行为 |
| --- | --- |
| 收件人 | 与 `to` 同一 guard、同一 subject 的每个会话，tenant 与认证会话不参与匹配；会话表按 guard 与 subject 建索引，只取该用户的会话。登录用户的 uid 一定带 guard，`to` 是不带 guard 的裸连接 uid 时是调用错误，与 notify plugin 的站内信 `ctx.notify` 同一个结局：400、code `notify_invalid_request`，本机与集群都不投递 |
| 返回值 | 本进程写入的会话数；N>1 时其余节点各自写入，不计入 |
| 渲染 | 每个会话的在线 page 各按自己的语言渲染，写法同事件里的 `notify` |
| 持久化 | 不落库，会话不在线时收不到；用户回来还要看到的通知用 notify plugin 的站内信 |
| 大小 | level 与 message 合计不超过 32 KiB，超出时返回 `ResourceLimit`（`notification bytes`），本机与集群都不投递 |
| 部分失败 | 某个会话写不进时其余照常写入并返回成功的会话数，全部失败才返回错误，重发不会让已写入的会话多出一条 |
| 命令进程 | 不持有会话也不接入集群，返回 0 |

N>1 时 `notify` 先写本机持有的会话，再经 relay tell 把收件人与通知发给其余存活节点，接收节点调 `notify_relayed` 只写本机会话、不再扇出。tell 尽力而为、不 ack、不重传，所以没有结果未知的情形，代价是分区或接收队列满时那些节点上的会话收不到。发送与投递计入 `kxed_livecell_relay_total{target}` 的 `notify`，接收节点没有该收件人的会话时记 `skipped`，写不进时记 `rejected`；发送节点上 header 或 body 编码失败、编码后超过单帧上限 `LC_INLINE_BYTES`（60 KiB，控制字符经 JSON 转义后会膨胀到 6 倍，32 KiB 以内的原文也可能超出）或 tell 被拒时，按每个对端记一次 `rejected`，本机会话照常写入，调用照常返回。富通知片段的转发规则见 [SDUI 的反馈](SDUI.md#反馈)。新旧节点混跑时旧节点按畸形帧丢弃 `notify` relay，旧节点上的会话收不到，全部升级后恢复。

不经 kxed 宿主时直接调 engine 的 `LivecellRuntime::notify_viewer(&viewer, notice)`，`notice` 同样是 `(level, message)` 或 `&Notification`，错误是 `RuntimeError`。

### 运行期错误转成 AppErr 与 LiveError

`runtime_error_of`（facade 路径 `kxed::plugins::livecell::runtime_error_of`）把 `RuntimeError` 映射成 `AppErr`，状态码与浏览器拿到的 Livecell 响应相同，文案按同一规则脱敏。`OutcomeUnknown`、`Interrupted`、`UploadRaced` 与组件的 `Unconfirmed` 是 409、分类 `Indeterminate`；`Busy`、`Addressing` 这类暂时状态是 503、分类 `NotExecuted`，并带 `Retry-After`；`PageNotFound`、`SessionNotFound` 与 `NotificationNotFound` 是 404、分类 `Settled`，确知没有执行；没装上传 handler 的 `UploadUnavailable` 是部署缺陷，500、分类 `Settled`，不带 `Retry-After`；组件错误带它的 `component_*` code。跨进程转交的四种结局另带 code：`OutcomeUnknown` 是 `livecell_outcome_unknown`，`Interrupted` 是 `livecell_interrupted`，`Addressing` 是 `livecell_unavailable`，`SessionNotFound` 是 `livecell_session_not_found`，JSON 客户端按 code 区分结果未知、可重试与会话失效。

`ctx.livecell()?` 句柄的方法已经用它；直接调 `LivecellRuntime` 的 `publish`、`broadcast`、`broadcast_all`、`realtime` 与 `notification_action` 返回 `RuntimeError`，在返回 `AppErr` 的上下文里写 `.map_err(runtime_error_of)?`。`RuntimeError` 是 `#[non_exhaustive]`，按变体 `match` 时要带通配臂。组件里 `RuntimeError` 直接 `?` 成 `LiveError`：组件错误原样返回，结局未知是 `Unconfirmed`，暂时状态是 `Unavailable`，其余是内部错误。

### 通知动作的转交

`notification_action` 把一条通知标为已读或关闭，按 session token 转交给持有进程，owner 在本进程执行、不再转交。owner 上的失败随回复带回错误种类，调用方得到与本地调用相同的 `RuntimeError` 变体（如 `ResourceLimit` 及其上限）；原始错误串只在 owner 侧日志中：跨节点的 `RemoteFailure::Component` 携带 kind、公开 message 与 field，`Internal`、`Unavailable` 与 `Serialization` 不携带原文。

ask 超时或被中止时 owner 可能已经改动，调用方得到 `RuntimeError::OutcomeUnknown`（HTTP 409，不带 `Retry-After`）；动作已在 owner 提交而回复编码失败或超过内联上限 `LC_INLINE_BYTES`（60 KiB）时，owner 不暂存，同样回 `OutcomeUnknown`。只有确知没有执行的失败（无路由、对端失联、繁忙、owner 已停止收发，以及 owner 回 Busy 或 Draining）返回可重试的 `Addressing`。

## 11. kxed 通用接缝

kxed adapter 通过两个不绑定 Livecell 产品语义的通用能力接入 engine：

1. official/application plugin 能在 Transport graph seal 前注册由 kxed 管理的 typed WebSocket route（`WsRoutes::ws_with_get`），并与 HTTP route 一起经过完整 pipeline、listener、admission、budget 和 shutdown；
2. `Ws` 暴露 upgrade 时捕获的 `request_context()`、`identity()` 和 typed `state::<T>()` lookup。

### 页面动作调用 kxed 能力

组件、Resource service 与 Fly `Panel` 通常在 `App::run` 之前构造，那时还没有 `AppCtx`；engine 不依赖 `kxed-core`，`EventCtx` 与 `MountCtx` 因此也不带 `AppCtx`。桥由 adapter 提供：`LivecellPlugin::app_ctx()` 返回 `LivecellAppCtx` 句柄（facade 路径 `kxed::plugins::livecell::LivecellAppCtx`），构造期把它交给组件或 service，克隆共享同一个槽位。

| 调用 | 结果 |
| --- | --- |
| `call(\|app\| async move { .. })` | `LivecellPlugin` start 之后取本进程的 `AppCtx` 交给闭包，闭包返回任何能转成 `AppErr` 的 kxed 错误；结果是 `Result<T, PageCallError>`，在返回 `LiveResult` 的 `event` 与 Fly Resource service 里都直接 `?`。失败按进程级窗口写 warn 日志，只记错误码与失败分类，不写原文。start 之前（包括脱离 App 直接驱动 `LivecellRuntime` 的测试）调用时转成 `LiveErrorKind::Unavailable`，原因只进日志，浏览器看到固定文案 |
| `authorize(viewer, action, &resource)`、`can(viewer, action, &resource)` | viewer 换回 kxed 身份后按 `App::policy` 登记的 Policy 判定（`AppCtx::authorize_as`）。拒绝与匿名 viewer 是 `Forbidden`，`Decision::NotFound` 是 `NotFound`，判定依赖故障可重试，未登记 Policy 是内部错误；授权拒绝是预期结果，不记 warn。`can` 把拒绝、`NotFound` 与匿名 viewer 映射为 `false` |
| `record_access(viewer, &record)`（`fly` feature） | 按 Policy 的 `view`、`update`、`delete` 给出 Fly 的 `ResourceAccess`，`view` 为 `NotFound` 时返回 NotFound，匿名 viewer 得到 `ResourceAccess::none()`，供 `ResourceContract::access` 在 `id` 为 `Some` 时直接返回 |

Livecell 只在取 `AppCtx` 这一步与其他上下文不同，取到之后能调用的能力相同。页面动作调用 kxed 能力只有一种写法：`self.app.call(|app| async move { app.submit(task).await }).await?`。

`?` 在页面 `event` 里把失败转成 `LiveError`，按 `into_live_error`（facade 路径 `kxed::plugins::livecell::into_live_error`）与 `into_resource_error` 同一口径按 `CallFailure::class` 映射：`NotExecuted` 是 `Unavailable`，浏览器看到可重试的固定文案；`Indeterminate` 与可能已执行的 5xx 是 `Unconfirmed`，提示用户先核对再重试，不能当作可重试；`Settled` 按状态码归到 `NotFound`、`Forbidden`、`Conflict` 或 `Invalid`。页面只看到固定文案，`source` 只记错误码，原文不进页面也不进日志；业务要给出具体文案时自己按 `class` 映射。

闭包拿到的 `AppCtx` 与后台任务用的一样：没有 request scope，`identity()` 为 `None`，当前用户以 `EventCtx::viewer()` 为准，需要时写进 Task 输入或 Event 字段。引入 `kxed::prelude::*` 后，页面动作可以 `submit` Task、`emit` Event、取 `ResidentRef` 调用 Resident、按 `Uid` push，也可以用 `state::<T>()`、`require_state::<T>()` 读 `App::provide` 与 `App::provide_with` 放入的业务 state，用 `config::<T>()` 读配置 section。

耗时工作提交成 Task 后立即返回，不要在 `event` 里等 `TaskHandle::output`；完成后的回推在 Task 里写 `ctx.livecell()?.publish(topic, name, payload).await?` 让订阅页按自己的状态重渲染，或写 `ctx.livecell()?.notify(Uid::of(&ctx.default_guard()?, &self.user), (level, message)).await?`，写法见[事件之外通知用户](#事件之外通知用户)。N>1 时 Task 可能在任一进程执行，handler 读写的数据必须在共享存储里，`App::provide` 的进程内 state 只对本进程可见。

可运行的写法在 `examples/livecell-foundation`：自有组件 `PageB`（`src/pages/mod.rs`）的 `export` 事件写 `self.app.call(|app| async move { app.submit(ExportNotes).await }).await?`，失败经 `?` 转成 `LiveError`；Resource service 方法 `Notes::export`（`src/notes/export.rs`）返回 `Result<_, ResourceError>`，写 `Ok(self.app.call(..).await?)`。两处提交同一个 `ExportNotes` Task，Task 写回一条导出便签。

Fly Resource service 里 `?` 把 `call` 的失败按 `into_resource_error(error)`（`livecell-fly` feature，facade 路径 `kxed::plugins::livecell::fly::into_resource_error`，与 `ResourceError` 同处导入）转成 `ResourceError`。它接受任何能转成 `AppErr` 的 kxed 错误，按 `CallFailure` 的分类选 `ResourceErrorKind`，文案用 Fly 内置的通用文案、按 page locale 显示，不带错误原文；直接调用 `into_resource_error` 时原文由调用方写日志。

| 分类 | `ResourceErrorKind` | 页面反应 |
| --- | --- | --- |
| `NotExecuted`（如 `Reject::Busy`、存储不可用） | `Failed` | danger 通知，用户可直接重试 |
| `Indeterminate`（如 `TaskSubmitError` 的 `CommitUnknown`），以及没有记录分类的 5xx（如 `AppErr::internal`，与持久重试的口径相同） | `Unconfirmed` | warning 通知，提示先核对结果再重提 |
| `Settled`，状态 404 或 410 | `NotFound` | 空态或 warning 通知 |
| `Settled`，状态 401 或 403 | `Denied` | 拒绝态 |
| `Settled`，状态 409 或 412 | `Conflict` | danger 通知 |
| `Settled`，其余 4xx | `Invalid` | warning 通知 |
| `Settled`，5xx，`may_have_executed()` 为 true（`#[derive(CallFailure)]` 的 `Settled` 变体缺省如此） | `Unconfirmed` | warning 通知，提示先核对结果再重提 |
| `Settled`，5xx，`may_have_executed()` 为 false | `Failed` | danger 通知 |

要换成产品自己的文案时用 `ResourceError::new(into_resource_error(error).kind(), "..")`，种类不变。

这些能力属于通用 protocol plugin SPI。当前边界：Pinned 归址、HTTP/WebSocket 跨节点转发与 remount 决策全部在 adapter（`plugins/livecell/plugin`）内部完成，但 adapter 不直接访问 Fabric，它只认识自己声明的 `LivecellMesh` SPI（`OwnerId`、`PinnedTag`、ask 与 tell、存活成员 watch）。facade 在 `crates/kxed/src/assembly/livecell_mesh/mod.rs` 用 `FabricHandle` 实现这个 SPI，并在 plugin 注册前放进 framework state；`N=1` 未注入时使用本地实现；集群进程缺少 `InstalledLivecellMesh` 时启动失败，不静默退回本地。`NodeId` 不进入 `kxed_livecell` 与 `kxed-plugin-livecell` 的公开 API；engine 不引入 Fabric 依赖；engine 的第三方依赖按成熟度和维护状态选择，不以依赖数量本身为目标。

## 12. 底座验收

1. 两页 A/B 可站内切换和后退，URL、Alpine 下拉和输入状态符合合同。
2. `live` 输入到 server，validation error 留在当前页并正确 morph。
3. 保存成功产生 redirect，重复 event id 不重复保存。
4. topic push 更新指定 region，Alpine 开合、焦点和输入不丢。
5. A 页 `notify` 出 toast，切到 B 后不保留 A 的旧 toast；B 仍能接收同一 session 后续产生的通知。
6. page close/drop 后退订，后续 push 不投递到已关闭 page。
7. WebSocket 断线重连、重新认证和订阅后能接收下一条消息。
8. anonymous connection 订阅 private topic 得到明确拒绝且没有 membership 残留。
9. 浏览器从未出示过凭据的 page 在 `resume_idle_timeout` 与 `unconnected_idle_timeout` 的较小值后被 managed sweep 丢弃，`drop_component` 被调用；只走 HTTP 命令的页面按 `resume_idle_timeout` 保留。
10. 第三方 crate 不改 schema 层源码就能定义字段类型与 `ElementKind` 主题槽位，并拿到框架 chrome、kxed-input 基类、全套链式 builder 与 `Schema` 组合能力。
11. 导航在 mount 里 `resolve` 出可见树，被拒条目连同子树不出现在渲染结果里，`render` 期间不发起任何裁决。
12. `MountReason::Remount` 下不重复执行 `Initial` 的一次性副作用。
13. 编辑器字段的 vendor 资产只在页面用到对应字段时出现在 `<head>`，Prism 的 core 排在 language component 之前。
14. 配置了 `livecell.assets.local_dir` 后，页面引用的 hash 按磁盘那一份内容重算，旧 URL 不再出现在新页面里。

多进程场景由 `crates/kxed/tests/integration/livecell_forward`、`livecell_fanout`、`livecell_publish` 与 `cargo xtask livecell-cluster-smoke` 证明。cluster smoke 启动两个真实 OS 进程，等 `kxed_fabric_live_nodes` 收敛后依次断言：非 owner 节点上的事件转发、三段式上传落共享目录、转发指标非零、owner 被 SIGKILL 后 gone 信号携带 `event_id`、带 store 快照与 DOM 脏值的 `ClientKind::Remount` POST 拿回真 morph 并恢复表单值、同 `event_id` 重放返回同一结果、以及新 mount 的 token 仍是 48 hex 且指向存活节点。按收件人的会话通知另有一组断言：带 JWT 的登录用户页面与 WebSocket 都在 Node A，Node B 上的 handler 调 `notify` 返回本进程写入数 0、relay `sent` 涨 1，通知写进 Node A 的页面；Node A 被 SIGSTOP 时 Node B 的调用照常返回、relay 尝试计一次，SIGCONT 后新通知送达；Node A 被 SIGKILL 时调用照常返回，Node B 判它离开后不再 tell；Node A 重启后新开的页面收到新通知。上传途中 SIGKILL owner：接入节点已取得票据、还在收 body 时 owner 死掉，上传以非 200 有界结束，已写的文件经 `on_discard` 删除，重挂后的页面能重新上传。

cluster smoke 包含跨进程 push 到目标节点本地 WebSocket 的断言。落在非 owner 节点上的 WebSocket 双向代理另由 `cargo xtask fly-cluster`（[RELIABILITY 的 C3](RELIABILITY.md#c3-fly-多租户后台)）在真实多进程下验证：WebSocket 连在节点 2、page 归节点 0，经代理发出的命令得到保存结果；handler 按收件人发出的会话通知由 owner 推出，经这条代理连接送达；SIGKILL 节点 0 后，同一条代理连接收到 gone 信号；page 归节点 1 时 SIGTERM 节点 1，同一条代理连接上的下一条命令收到 `unavailable` 信号；另一节点上登出后，节点 1 上该页面的下一条命令收到 `unauthorized` 回执，连接随后关闭。最近的运行记录见 [`d12a3841` Linux reliability](verification/2026-10-08-d12a3841-linux-reliability.md)，之后加入的代理推送与登出两步见 [BACKLOG goal 收尾记录](verification/2026-10-23-d4217a26-goal-backlog.md#批内运行)。

Fly 的页面组装、授权、校验、保存、动作与 URL 行为由框架测试验证。具体 service 的业务权限、租户条件、事务和副作用由应用验证，详见 [Fly 合同](FLY.md)。

### 组件测试驱动

`runtime.test(path, viewer).await` mount 一张页面并返回 `LiveTest`，`path` 可以带 `?query`；mount 被拒时返回 `MountError`。`LiveTest` 走浏览器同一条 `$batch` 命令路径：`set(path, value)` 先攒字段更新，`call(method, params)` 连同这些更新调用动作，`sync()` 只发更新。revision、csrf 与事件 id 由驱动维护，协议与授权失败返回 `RuntimeError`，组件返回的业务错误在 `response().error`。`html()` 是首屏 HTML 或最近一次整页重渲染的结果；导航后驱动换到新页面。页面在 `mount` 里用了 `load_async` 时，`wait_loaded(limit)` 等这一页的全部加载结果交给 `info`，再把整页按当前状态渲染进 `html()`，测试里 `limit` 传 `EVENT_LIMIT`；`limit` 内没完成或页面已摘除时 panic。断言有 `assert_see`、`assert_dont_see`、`assert_redirect(url)`、`assert_has_errors`、`assert_no_errors`、`assert_dispatched(name)`，失败时 panic 并带上 HTML 或 Effect。驱动只比较文本与 Effect，不做 DOM 选择器。

<!-- 不编译：片段，runtime 是测试里构建的 LivecellRuntime，ACTION_SAVE 来自 Fly Resource -->
```rust,ignore
let mut page = runtime.test("/notes/create", Viewer::anonymous()).await?;
page.set("field:title", "Third note").call(ACTION_SAVE, []).await?;
page.assert_no_errors();
```

### 浏览器测试驱动

`LiveBrowser` 用真实 headless Chrome 驱动一个已在运行的应用，覆盖 `LiveTest` 测不到的部分：浏览器 runtime、表单提交、整页跳转、cookie 与 WebSocket 连接。它在 `kxed-livecell` 的 `testing` feature 下，facade 开 `testing` 与 `livecell` 时从 `kxed::plugins::livecell::LiveBrowser` 导入。`kxed-livecell` 不依赖 facade，所以 `LiveBrowser` 不负责起应用：测试先用 `TestApp::start` 起应用，再把 `app.url("")` 交给 `LiveBrowser::launch`。

- `launch(base_url)` 为每个实例启动一个独立临时 profile 的 Chrome，经 `--remote-debugging-port=0` 写出的 `DevToolsActivePort` 连上 CDP WebSocket；请求的 `Accept-Language` 与页面 locale 固定为 en-US，不随系统语言变化；启动参数带 `--disable-features=MacAppCodeSignClone`，免得 macOS 上每次启动都复制一份 Chrome。Chrome 的查找顺序与 `cargo xtask doctor` 相同：`KXED_BROWSER_CHROME`，然后是 `/Applications/Google Chrome.app`、PATH 上的 `google-chrome` 与 `chromium`。找不到时 panic，用例不会被计为通过。
- `visit(path)` 打开页面并等它加载完；Livecell 页面还要等 WebSocket 连上。
- `click(text)` 用鼠标点击文字、`aria-label`、`value` 或 `title` 等于 `text` 的第一个可见按钮、链接或其他可点击元素，被禁用或被遮住时继续等。`fill(label, value)` 填写 `<label>` 文字（末尾必填星号不计）、`aria-label` 或 `aria-labelledby` 等于 `label` 的输入框、文本框或下拉框，并触发 `input` 与 `change`。
- `assert_see(text)`、`assert_dont_see(text)` 比较空白折叠后的页面可见文字，`assert_path(path)` 比较当前地址的路径。
- 每个动作与断言都轮询到条件成立，上限 20 秒，超时 panic 并带上页面当时的文字。点击引起的整页跳转与 Livecell 命令不在 `click` 里等：每个文档带一个随机 id，`click` 记下点击所在的文档，派发鼠标事件后让出一个宏任务，让点击排进队列的表单提交先开始；下一步动作在同一文档上发现跳转已开始（`beforeunload` 已派发）或 Livecell 命令在途（有 `data-kxed-busy="true"` 的元素）时继续等，直到新页面就绪或命令结束，因此不会在跳转前的旧页面上判定。跳转开始后被取消（例如 204 响应或下载）时文档留在原页，驱动从 CDP 看到点击之后主 frame 开始的加载已经停下而文档没有换，就清掉这个文档的离开标记，下一步照常在原页上执行。
- `close()` 关闭浏览器并等进程退出；不调用时 drop 强制结束进程，临时 profile 一并删除。

驱动只认用户看得见的文字与标签，不提供 DOM 选择器 DSL；要测的元素没有可见文字或标签时，给它补 `aria-label`，同时改善了无障碍。

<!-- 不编译：片段，app 是 TestApp，种子账户 alice 的密码是 PASSWORD -->
```rust,ignore
let mut browser = LiveBrowser::launch(app.url("")).await;
browser.visit("/account/login").await;
browser.fill("Username", "alice").await.fill("Password", PASSWORD).await;
browser.click("Sign in").await.assert_path("/t/acme/orders").await;
browser.close().await;
```

完整用例见 [fly-tenant 的 `src/tests/browser.rs`](../examples/fly-tenant/src/tests/browser.rs)。
